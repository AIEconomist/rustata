//! Differential parity suite:
//! 1. `_rmcoll ..., force` (and `forcedrop`/`expand`/`collinear`/`noconstant`/`noskipline`,
//!    exact Stata 19.5 collinearity tolerance, weights, `o.`/`c.`/`L.`, `version < 11` legacy mode,
//!    and error contracts).
//! 2. `margins` after `biprobit`, `heckman` (ML & `twostep`), and `heckprobit` (`predict(p11)`,
//!    `predict(ycond)`, `yexpected`, `psel`, `mills`/`nshazard`, `xbsel`, `p10`/`p01`/`p00`,
//!    `pmarg`/`pmarg1`/`pmarg2`, `pcond`/`pcond1`/`pcond2`, `xb`/`xb1`/`xb2`, `nooffset`,
//!    `dydx(*)`, `at()`, `atmeans`, `over()`, `eydx`/`eyex`, contrasts, `pwcompare`, `estpost`).
//! 3. `margins ..., post coeflegend` / `coefl` and `margins` replay (`margins`, `coeflegend`,
//!    `level()`, `mcompare()`, `pwcompare`/`contrast`/`nose`/`df()`/`svy: ologit`/`estimates restore`).
//!
//! All tests use deterministic clean-room synthetic data verified black-box against Stata 19.5.

use rustata_kernel::StataSession;
use rustata_stata_test::{DiffCase, GoldenStore, run_workflow_from_env};

fn run_bundle(case: &DiffCase) {
    run_workflow_from_env(case, &GoldenStore::workspace_default())
        .unwrap_or_else(|e| panic!("parity failed for {}: {e:?}", case.case_id));
}

fn strings(keys: &[&str]) -> Vec<String> {
    keys.iter().map(|k| (*k).to_string()).collect()
}

fn packed_r_script(fixture: &str, bodies: &[&str]) -> String {
    let mut script = format!("{fixture}\n");
    for body in bodies {
        script.push_str("estimates clear\npreserve\n");
        script.push_str(body);
        script.push_str("\n* @OBSERVE\nrestore\n");
    }
    script
}

const M5_FIXTURE: &str = r#"
clear all
set more off
set obs 360
gen int id = _n
gen int firm = 1 + mod(_n - 1, 24)
gen byte g = 1 + mod(_n - 1, 3)
gen byte h = 1 + mod(int((_n - 1) / 3), 2)
gen double x1 = sin(_n * 0.57 + 0.4) * 1.2 - cos(_n * 1.31) * 0.5
gen double x2 = cos(_n * 0.83 - 0.2) * 1.1 + sin(_n * 1.49) * 0.4
gen double z1 = sin(_n * 0.73) * 1.3 + cos(_n * 0.29) * 0.6
gen double u  = cos(_n * 1.91 + 0.7) * 0.9 - sin(_n * 0.47) * 0.5
gen double off1 = 0.14 * sin(_n * 0.61)
gen double off2 = 0.18 * cos(_n * 0.97)
gen double pw = 0.6 + 1.8 * mod(_n * 19 + 5, 41) / 41
gen int fw = 1 + mod(_n - 1, 3)
gen double e1 = invnormal(0.03 + 0.94 * mod(_n * 37 + 11, 101) / 101)
gen double e_ind = invnormal(0.03 + 0.94 * mod(_n * 53 + 29, 97) / 97)
gen double e2 = 0.6 * e1 + sqrt(1 - 0.36) * e_ind
gen byte by1 = (0.1 + 0.6 * x1 + 0.4 * (g == 2) - 0.3 * (g == 3) + e1 > 0)
gen byte by2 = (-0.2 + 0.5 * x1 + 0.8 * z1 + 0.3 * (h == 2) + e2 > 0)
gen byte ry1 = (-0.3 + 0.6 * x1 + 0.8 * by2 + 0.4 * (g == 2) - 0.3 * (g == 3) + e1 > 0)
gen byte sel = (0.3 + 0.5 * x1 + 0.8 * z1 + 0.4 * (h == 2) + e2 > 0)
gen double y = 2.0 + 0.9 * x1 + 0.5 * x2 + 0.4 * (g == 2) - 0.3 * (g == 3) + 1.2 * e1 if sel == 1
gen double x2_miss = cond(sel == 1, x2, .)
gen byte yh = (0.2 + 0.6 * x1 + 0.4 * (g == 2) + e1 > 0) if sel == 1
gen double ylin = 1.0 + 0.5 * g - 0.3 * h + 0.8 * x1 - 0.4 * x2 + e1
gen byte y3 = 1 + (ylin > 1.8) + (ylin > 3.2)
tsset id
"#;

#[test]
fn wave2c_m5_rmcoll_force() {
    let script = format!(
        r#"{M5_FIXTURE}
gen double x_dup = x1
gen double x_big = 1000 * x1
gen double x_small = 0.001 * x1
gen double x_const = 5
gen double x_zero = 0
gen double x_near_hi = x1 + 5e-5 * u
gen double x_near_lo = x1 + 2e-5 * u
gen double x_huge_near = 1e9 * (x1 + 1e-8 * u)
gen double x_tiny = 1e-8 * x2
gen double w_col = cond(_n <= 180, 1, 0)
gen double x_subcol = cond(_n <= 180, x1, x2)
gen double w_nonint = 1.5

tempname fh
file open `fh' using "rmcoll_force_out.txt", write replace
foreach spec in ///
    "x1 x_dup, force" ///
    "x_dup x1, force" ///
    "x1 x_big, force" ///
    "x1 x_small, force" ///
    "x1 x_const x2, force" ///
    "x1 x_const x2, force noconstant" ///
    "x1 x_zero x2, force noconstant" ///
    "x1 x_near_hi, force" ///
    "x1 x_near_lo, force" ///
    "x1 x_huge_near x2, force" ///
    "x1 x_tiny, force" ///
    "x1 x_subcol [aw=w_col], force" ///
    "x1 x_subcol [fw=w_col], force" ///
    "x1 x_subcol [pw=w_col], force" ///
    "x1 x_subcol [iw=w_col], force" ///
    "o.x1 x2, force" ///
    "o.x1 x_dup, force" ///
    "c.x1 x2, force" ///
    "x1 L.x1, force" ///
    "x1 x_dup, force col" ///
    "x1 x_dup, force noskip" ///
    "x1 x_const, force nocon" ///
    "x1 x_dup, forced" ///
    ", force" ///
    "x1 x2 [fw=w_nonint], force" ///
    "x1 x_dup, forc" ///
    "x1 x_dup, FORCE" ///
    "x1 x_dup, force forcedrop" ///
    "x1 x_dup, force expand" ///
    "x1 x_dup, force force" ///
    "i.g x1, force" ///
    "c.x1#c.x2, force" ///
    "x1 in 1/1, force" {{
    capture _rmcoll `spec'
    local rc = _rc
    local vl `"`r(varlist)'"'
    local ko = r(k_omitted)
    file write `fh' "RM [`spec'] rc=`rc' ko=`ko' vl=[`vl']" _n
}}
foreach spec in ///
    "x1 x_dup" ///
    "x1 x_big" ///
    "x1 x2, collinear" ///
    "x1 x2, force" ///
    "x1 x2, expand" ///
    "o.x1 x2" {{
    capture version 10: _rmcoll `spec'
    local rc = _rc
    local vl `"`r(varlist)'"'
    local ko = r(k_omitted)
    file write `fh' "V10 [`spec'] rc=`rc' ko=`ko' vl=[`vl']" _n
}}
file close `fh'
_rmcoll x1 x_dup, force
* @OBSERVE
"#
    );
    let case = DiffCase::workflow("wave2c_m5_rmcoll_force", script)
        .require_scalars(strings(&["r(k_omitted)"]))
        .capture_output_files(["rmcoll_force_out.txt"]);
    run_bundle(&case);
}

#[test]
fn wave2c_m5_biprobit_margins() {
    let mut script = format!(
        "{M5_FIXTURE}\ntempname fh\nfile open `fh' using \"biprobit_labels.txt\", write replace\nfile close `fh'\n"
    );
    let bodies: &[(&str, &str)] = &[
        ("def", "biprobit (by1 = x1 i.g) (by2 = x1 z1 i.h)\nmargins"),
        (
            "p11",
            "biprobit (by1 = x1 i.g) (by2 = x1 z1 i.h)\nmargins, predict(p11)",
        ),
        (
            "p10",
            "biprobit (by1 = x1 i.g) (by2 = x1 z1 i.h)\nmargins, predict(p10)",
        ),
        (
            "p01",
            "biprobit (by1 = x1 i.g) (by2 = x1 z1 i.h)\nmargins, predict(p01)",
        ),
        (
            "p00",
            "biprobit (by1 = x1 i.g) (by2 = x1 z1 i.h)\nmargins, predict(p00)",
        ),
        (
            "pmarg1",
            "biprobit (by1 = x1 i.g) (by2 = x1 z1 i.h)\nmargins, predict(pmarg1)",
        ),
        (
            "pmarg2",
            "biprobit (by1 = x1 i.g) (by2 = x1 z1 i.h)\nmargins, predict(pmarg2)",
        ),
        (
            "pcond1",
            "biprobit (by1 = x1 i.g) (by2 = x1 z1 i.h)\nmargins, predict(pcond1)",
        ),
        (
            "pcond2",
            "biprobit (by1 = x1 i.g) (by2 = x1 z1 i.h)\nmargins, predict(pcond2)",
        ),
        (
            "xb1",
            "biprobit (by1 = x1 i.g) (by2 = x1 z1 i.h)\nmargins, predict(xb1)",
        ),
        (
            "xb2",
            "biprobit (by1 = x1 i.g) (by2 = x1 z1 i.h)\nmargins, predict(xb2)",
        ),
        (
            "dydx_p11",
            "biprobit (by1 = x1 i.g) (by2 = x1 z1 i.h)\nmargins, dydx(*) predict(p11)",
        ),
        (
            "dydx_pm1",
            "biprobit (by1 = x1 i.g) (by2 = x1 z1 i.h)\nmargins, dydx(*) predict(pmarg1)",
        ),
        (
            "dydx_pm2",
            "biprobit (by1 = x1 i.g) (by2 = x1 z1 i.h)\nmargins, dydx(*) predict(pmarg2)",
        ),
        (
            "dydx_pc1",
            "biprobit (by1 = x1 i.g) (by2 = x1 z1 i.h)\nmargins, dydx(*) predict(pcond1)",
        ),
        (
            "g_at",
            "biprobit (by1 = x1 i.g) (by2 = x1 z1 i.h)\nmargins g, at(x1=(0 1)) predict(p11)",
        ),
        (
            "at_eq2",
            "biprobit (by1 = x1 i.g) (by2 = x1 z1 i.h)\nmargins, at(z1=(-1 1) h=(1 2)) predict(p11)",
        ),
        (
            "atmeans",
            "biprobit (by1 = x1 i.g) (by2 = x1 z1 i.h)\nmargins, atmeans predict(pcond1)",
        ),
        (
            "over_h",
            "biprobit (by1 = x1 i.g) (by2 = x1 z1 i.h)\nmargins, over(h) predict(p11)",
        ),
        (
            "eydx",
            "biprobit (by1 = x1 i.g) (by2 = x1 z1 i.h)\nmargins, eydx(x1 g) predict(p11)",
        ),
        (
            "eyex",
            "biprobit (by1 = x1 i.g) (by2 = x1 z1 i.h)\nmargins, eyex(x1) predict(p11)",
        ),
        (
            "multi_pred",
            "biprobit (by1 = x1 i.g) (by2 = x1 z1 i.h)\nmargins, predict(p11) predict(p00)",
        ),
        ("single_list", "biprobit by1 by2 x1 i.g\nmargins, dydx(*)"),
        (
            "recursive_cl",
            "biprobit (ry1 = x1 i.g by2) (by2 = x1 z1), vce(cluster firm)\nmargins, dydx(x1 by2 z1) predict(p11)",
        ),
        (
            "offsets",
            "biprobit (by1 = x1 i.g, offset(off1)) (by2 = x1 z1, offset(off2))\nmargins, predict(p11)",
        ),
        (
            "nooffset",
            "biprobit (by1 = x1 i.g, offset(off1)) (by2 = x1 z1, offset(off2))\nmargins, predict(p11 nooffset)",
        ),
        (
            "pw",
            "biprobit by1 by2 x1 i.g [pw=pw]\nmargins, predict(p11)",
        ),
        (
            "fw",
            "biprobit by1 by2 x1 i.g [fw=fw]\nmargins, predict(p11)",
        ),
        (
            "nocons",
            "biprobit (by1 = x1 i.g, noconstant) (by2 = x1 z1, noconstant)\nmargins, predict(p11)",
        ),
        (
            "quad_dydx",
            "biprobit (by1 = c.x1##c.x1 i.g##c.x1) (by2 = c.x1##c.x1 i.g z1)\nmargins, dydx(x1 g) predict(p11)",
        ),
        (
            "contrast",
            "biprobit (by1 = c.x1##c.x1 i.g##c.x1) (by2 = c.x1##c.x1 i.g z1)\nmargins r.g, predict(p11)",
        ),
        (
            "pwcompare",
            "biprobit (by1 = c.x1##c.x1 i.g##c.x1) (by2 = c.x1##c.x1 i.g z1)\nmargins g, pwcompare predict(p11)",
        ),
        (
            "ts_lag",
            "biprobit by1 by2 x1 L.x1\nmargins, dydx(L.x1) predict(p11)",
        ),
    ];
    for (tag, body) in bodies {
        script.push_str("estimates clear\npreserve\n");
        script.push_str(body);
        script.push_str(&format!(
            "\nlocal pl `\"`r(predict_label)'\"'\nlocal cn : colnames r(b)\nfile open `fh' using \"biprobit_labels.txt\", write append\nfile write `fh' \"{tag}: pl=[`pl'] cn=[`cn']\" _n\nfile close `fh'\n* @OBSERVE\nrestore\n"
        ));
    }

    let case = DiffCase::workflow("wave2c_m5_biprobit_margins", script)
        .require_scalars(strings(&["r(N)"]))
        .require_matrices(strings(&["r(b)", "r(V)", "r(error)"]))
        .optional_matrices(strings(&["r(b_vs)", "r(V_vs)"]))
        .capture_output_files(["biprobit_labels.txt"])
        .tolerances(1e-4, 1e-4);
    run_bundle(&case);
}

#[test]
fn wave2c_m5_heckman_margins() {
    let mut script = format!(
        "{M5_FIXTURE}\ntempname fh\nfile open `fh' using \"heckman_labels.txt\", write replace\nfile close `fh'\n"
    );
    let bodies: &[(&str, &str)] = &[
        (
            "def",
            "heckman y x1 x2 i.g, select(sel = x1 z1 i.h)\nmargins",
        ),
        (
            "ycond",
            "heckman y x1 x2 i.g, select(sel = x1 z1 i.h)\nmargins, predict(ycond)",
        ),
        (
            "yexpected",
            "heckman y x1 x2 i.g, select(sel = x1 z1 i.h)\nmargins, predict(yexpected)",
        ),
        (
            "psel",
            "heckman y x1 x2 i.g, select(sel = x1 z1 i.h)\nmargins, predict(psel)",
        ),
        (
            "mills",
            "heckman y x1 x2 i.g, select(sel = x1 z1 i.h)\nmargins, predict(mills)",
        ),
        (
            "xbsel",
            "heckman y x1 x2 i.g, select(sel = x1 z1 i.h)\nmargins, predict(xbsel)",
        ),
        (
            "yc_abbr",
            "heckman y x1 x2 i.g, select(sel = x1 z1 i.h)\nmargins, predict(yc)",
        ),
        (
            "ye_abbr",
            "heckman y x1 x2 i.g, select(sel = x1 z1 i.h)\nmargins, predict(ye)",
        ),
        (
            "ps_abbr",
            "heckman y x1 x2 i.g, select(sel = x1 z1 i.h)\nmargins, predict(ps)",
        ),
        (
            "ns_abbr",
            "heckman y x1 x2 i.g, select(sel = x1 z1 i.h)\nmargins, predict(ns)",
        ),
        (
            "xbs_abbr",
            "heckman y x1 x2 i.g, select(sel = x1 z1 i.h)\nmargins, predict(xbs)",
        ),
        (
            "dydx_xb",
            "heckman y x1 x2 i.g, select(sel = x1 z1 i.h)\nmargins, dydx(*) predict(xb)",
        ),
        (
            "dydx_yc",
            "heckman y x1 x2 i.g, select(sel = x1 z1 i.h)\nmargins, dydx(*) predict(ycond)",
        ),
        (
            "dydx_ye",
            "heckman y x1 x2 i.g, select(sel = x1 z1 i.h)\nmargins, dydx(*) predict(yexpected)",
        ),
        (
            "dydx_ps",
            "heckman y x1 x2 i.g, select(sel = x1 z1 i.h)\nmargins, dydx(*) predict(psel)",
        ),
        (
            "dydx_mi",
            "heckman y x1 x2 i.g, select(sel = x1 z1 i.h)\nmargins, dydx(*) predict(mills)",
        ),
        (
            "eq2_factor_h",
            "heckman y x1 x2 i.g, select(sel = x1 z1 i.h)\nmargins h, predict(ycond)",
        ),
        (
            "g_at",
            "heckman y x1 x2 i.g, select(sel = x1 z1 i.h)\nmargins g, at(x1=(0 1)) predict(ycond)",
        ),
        (
            "at_eq2",
            "heckman y x1 x2 i.g, select(sel = x1 z1 i.h)\nmargins, at(z1=(-1 1) h=(1 2)) predict(ycond)",
        ),
        (
            "atmeans",
            "heckman y x1 x2 i.g, select(sel = x1 z1 i.h)\nmargins, atmeans predict(ycond)",
        ),
        (
            "imp_yc",
            "heckman y x1 i.g, select(x1 z1 i.h)\nmargins, predict(ycond)",
        ),
        (
            "imp_ye",
            "heckman y x1 i.g, select(x1 z1 i.h)\nmargins, predict(yexpected)",
        ),
        (
            "offsets",
            "heckman y x1 i.g, offset(off1) select(sel = x1 z1, offset(off2))\nmargins, predict(ycond)",
        ),
        (
            "nooffset",
            "heckman y x1 i.g, offset(off1) select(sel = x1 z1, offset(off2))\nmargins, predict(ycond nooffset)",
        ),
        (
            "pw",
            "heckman y x1 i.g [pw=pw], select(sel = x1 z1 i.h)\nmargins, predict(ycond)",
        ),
        (
            "fw",
            "heckman y x1 i.g [fw=fw], select(sel = x1 z1 i.h)\nmargins, predict(ycond)",
        ),
        (
            "cluster",
            "heckman y x1 i.g, select(sel = x1 z1 i.h) vce(cluster firm)\nmargins, predict(ycond)",
        ),
        (
            "nocons",
            "heckman y x1 i.g, noconstant select(sel = x1 z1, noconstant)\nmargins, predict(ycond)",
        ),
        (
            "miss_yc",
            "heckman y x1 x2_miss i.g, select(sel = x1 z1 i.h)\nmargins, predict(ycond)",
        ),
        (
            "miss_ps",
            "heckman y x1 x2_miss i.g, select(sel = x1 z1 i.h)\nmargins, predict(psel)",
        ),
        (
            "miss_mi",
            "heckman y x1 x2_miss i.g, select(sel = x1 z1 i.h)\nmargins, predict(mills)",
        ),
        (
            "miss_xbs",
            "heckman y x1 x2_miss i.g, select(sel = x1 z1 i.h)\nmargins, predict(xbsel)",
        ),
        (
            "selonly_empty",
            "gen byte sel2 = sel\nreplace sel2 = 0 if g == 3 & h == 2\ngen double y2 = 2.0 + 0.9*x1 + 0.4*(g==2) - 0.3*(h==2) + 1.2*e1 if sel2 == 1\nheckman y2 x1 i.g##i.h, select(sel2 = x1 z1 i.g i.h)\nmargins g#h, predict(ycond)",
        ),
        (
            "quad_dydx",
            "heckman y c.x1##c.x1 i.g##c.x1, select(sel = c.x1##c.x1 i.g z1)\nmargins, dydx(x1 g) predict(ycond)",
        ),
        (
            "contrast",
            "heckman y c.x1##c.x1 i.g##c.x1, select(sel = c.x1##c.x1 i.g z1)\nmargins r.g, predict(ycond)",
        ),
        (
            "twostep_xb",
            "heckman y x1 x2 i.g, select(sel = x1 z1 i.h) twostep\nmargins, predict(xb)",
        ),
        (
            "twostep_psel",
            "heckman y x1 x2 i.g, select(sel = x1 z1 i.h) twostep\nmargins, predict(psel)",
        ),
        (
            "twostep_mills",
            "heckman y x1 x2 i.g, select(sel = x1 z1 i.h) twostep\nmargins, predict(mills)",
        ),
        (
            "twostep_xbsel",
            "heckman y x1 x2 i.g, select(sel = x1 z1 i.h) twostep\nmargins, predict(xbsel)",
        ),
    ];
    for (tag, body) in bodies {
        script.push_str("estimates clear\npreserve\n");
        script.push_str(body);
        script.push_str(&format!(
            "\nlocal pl `\"`r(predict_label)'\"'\nlocal cn : colnames r(b)\nfile open `fh' using \"heckman_labels.txt\", write append\nfile write `fh' \"{tag}: pl=[`pl'] cn=[`cn']\" _n\nfile close `fh'\n* @OBSERVE\nrestore\n"
        ));
    }

    let case = DiffCase::workflow("wave2c_m5_heckman_margins", script)
        .require_scalars(strings(&["r(N)"]))
        .require_matrices(strings(&["r(b)", "r(V)", "r(error)"]))
        .capture_output_files(["heckman_labels.txt"])
        .tolerances(1e-4, 1e-4);
    run_bundle(&case);
}

#[test]
fn wave2c_m5_heckprobit_margins() {
    let mut script = format!(
        "{M5_FIXTURE}\ntempname fh\nfile open `fh' using \"heckprobit_labels.txt\", write replace\nfile close `fh'\n"
    );
    let bodies: &[(&str, &str)] = &[
        (
            "def",
            "heckprobit yh x1 x2_miss i.g, select(sel = x1 z1 i.h)\nmargins",
        ),
        (
            "pmarg",
            "heckprobit yh x1 x2_miss i.g, select(sel = x1 z1 i.h)\nmargins, predict(pmarg)",
        ),
        (
            "p11",
            "heckprobit yh x1 x2_miss i.g, select(sel = x1 z1 i.h)\nmargins, predict(p11)",
        ),
        (
            "p10",
            "heckprobit yh x1 x2_miss i.g, select(sel = x1 z1 i.h)\nmargins, predict(p10)",
        ),
        (
            "p01",
            "heckprobit yh x1 x2_miss i.g, select(sel = x1 z1 i.h)\nmargins, predict(p01)",
        ),
        (
            "p00",
            "heckprobit yh x1 x2_miss i.g, select(sel = x1 z1 i.h)\nmargins, predict(p00)",
        ),
        (
            "pcond",
            "heckprobit yh x1 x2_miss i.g, select(sel = x1 z1 i.h)\nmargins, predict(pcond)",
        ),
        (
            "psel",
            "heckprobit yh x1 x2_miss i.g, select(sel = x1 z1 i.h)\nmargins, predict(psel)",
        ),
        (
            "xb",
            "heckprobit yh x1 x2_miss i.g, select(sel = x1 z1 i.h)\nmargins, predict(xb)",
        ),
        (
            "xbsel",
            "heckprobit yh x1 x2_miss i.g, select(sel = x1 z1 i.h)\nmargins, predict(xbsel)",
        ),
        (
            "dydx_p11",
            "heckprobit yh x1 i.g, select(sel = x1 z1 i.h)\nmargins, dydx(*) predict(p11)",
        ),
        (
            "atmeans_pcond",
            "heckprobit yh x1 i.g, select(sel = x1 z1 i.h)\nmargins g, atmeans predict(pcond)",
        ),
        (
            "over_pmarg",
            "heckprobit yh x1 i.g, select(sel = x1 z1 i.h)\nmargins, over(h) predict(pmarg)",
        ),
    ];
    for (tag, body) in bodies {
        script.push_str("estimates clear\npreserve\n");
        script.push_str(body);
        script.push_str(&format!(
            "\nlocal pl `\"`r(predict_label)'\"'\nfile open `fh' using \"heckprobit_labels.txt\", write append\nfile write `fh' \"{tag}: pl=[`pl']\" _n\nfile close `fh'\n* @OBSERVE\nrestore\n"
        ));
    }

    let case = DiffCase::workflow("wave2c_m5_heckprobit_margins", script)
        .require_scalars(strings(&["r(N)"]))
        .require_matrices(strings(&["r(b)", "r(V)"]))
        .capture_output_files(["heckprobit_labels.txt"])
        .tolerances(1e-4, 1e-4);
    run_bundle(&case);
}

#[test]
fn wave2c_m5_margins_coeflegend_and_replay() {
    let script = packed_r_script(
        M5_FIXTURE,
        &[
            // Fresh post coeflegend
            "regress ylin i.g i.h c.x1 c.x2\nmargins g h, post coeflegend",
            "regress ylin i.g i.h c.x1 c.x2\nmargins g, dydx(x1 x2) post coefl",
            // Replay: coeflegend, coefl, level(90), mcompare(bonferroni), adjustall, sidak
            "regress ylin i.g i.h c.x1 c.x2\nmargins g h, post\nmargins, coeflegend",
            "regress ylin i.g i.h c.x1 c.x2\nmargins g h, post\nmargins, coefl level(90)",
            "regress ylin i.g i.h c.x1 c.x2\nmargins g h, post\nmargins, mcompare(bonferroni)",
            "regress ylin i.g i.h c.x1 c.x2\nmargins g h, post\nmargins, mcompare(bonferroni adjustall)",
            "regress ylin i.g i.h c.x1 c.x2\nmargins g h, post\nmargins, coeflegend mcompare(sidak) level(90)",
            "regress ylin i.g i.h c.x1 c.x2\nmargins g, dydx(x1 x2) post\nmargins, mcompare(bonferroni)",
            // Replay after pwcompare, contrast, nose, df(50), df(.)
            "regress ylin i.g c.x1\nmargins g, pwcompare post\nmargins, mcompare(bonferroni)",
            "regress ylin i.g c.x1\nmargins g, pwcompare post\nmargins, coeflegend",
            "regress ylin i.g c.x1\nmargins r.g, post\nmargins, coeflegend",
            "regress ylin i.g c.x1\nmargins g, post nose\nmargins, coeflegend",
            "regress ylin i.g c.x1\nmargins g, df(50) post\nmargins, level(90)",
            "regress ylin i.g c.x1\nmargins g, df(.) post\nmargins, level(90)",
            // Replay after ologit & svy: ologit (t-distribution df_r preserved!)
            "ologit y3 i.g c.x1\nmargins g, post coeflegend\nmargins, coeflegend",
            "svyset firm [pw=pw]\nsvy: ologit y3 i.g c.x1\nmargins g, post\nmargins, level(90)",
            "svyset firm [pw=pw]\nsvy: ologit y3 i.g c.x1\nmargins g, post\nmargins, coeflegend",
            // Adjacent parenthesized numlists inside `at()` with no intervening space + coeflegend replay
            "regress ylin i.g c.x1 c.x2\nmargins, at(x1=(0(1)1)x2=(0(1)1)) post\nmargins, coeflegend",
            // Replay after non-estimable cell, estimates restore, biprobit & heckman post
            "drop if g == 3 & h == 2\nregress ylin i.g##i.h c.x1\nmargins g#h, post\nmargins, coeflegend",
            "biprobit (by1 = x1 i.g) (by2 = x1 z1 i.h)\nmargins g, predict(p11) post\nestimates store m_bip\nregress ylin x1\nestimates restore m_bip\nmargins, coeflegend",
            "heckman y x1 i.g, select(sel = x1 z1 i.h)\nmargins g, predict(ycond) post coeflegend\nmargins, coefl level(90)",
        ],
    );
    let case = DiffCase::workflow("wave2c_m5_margins_coeflegend_and_replay", script)
        .require_scalars(strings(&["r(level)"]))
        .require_matrices(strings(&["e(b)", "r(table)"]))
        .optional_matrices(strings(&["r(table_vs)"]))
        .tolerances(1e-4, 1e-4);
    run_bundle(&case);

    // Also verify `estpost margins` after `biprobit` and `heckman` live against Stata 19.5
    let estpost_script = packed_r_script(
        M5_FIXTURE,
        &[
            "biprobit (by1 = x1 i.g) (by2 = x1 z1 i.h)\nestpost margins, dydx(x1 g) predict(p11)",
            "heckman y x1 i.g, select(sel = x1 z1 i.h)\nestpost margins, dydx(x1 g) predict(ycond)",
        ],
    );
    let estpost_case = DiffCase::workflow("wave2c_m5_estpost_sel_margins", estpost_script)
        .require_addons(strings(&["estout"]))
        .require_matrices(strings(&["e(b)", "e(V)"]))
        .tolerances(1e-4, 1e-4);
    run_bundle(&estpost_case);
}

#[test]
fn wave2c_m5_error_contracts_and_legend_output() {
    let mut s = StataSession::new(std::env::temp_dir());
    s.run_script(M5_FIXTURE)
        .expect("M5 fixture should run cleanly");
    s.run_script("gen double w_nonint = 1.5\ngen double x_dup = x1")
        .expect("extra vars");

    let assert_rc = |s: &mut StataSession, cmd: &str, expected: i32| {
        let err = s
            .run_script(cmd)
            .expect_err(&format!("expected r({expected}) for `{cmd}`"));
        assert_eq!(
            err.rc(),
            expected,
            "wrong rc for `{cmd}`: got r({}) ({err}), expected r({expected})",
            err.rc()
        );
    };

    // 1. `_rmcoll ..., force` exact Stata 19.5 error contracts + r() cleared on error
    s.run_script("_rmcoll x1 x_dup, force").unwrap();
    assert_eq!(s.r_returns().get_macro("varlist"), Some("x1"));
    for (cmd, rc) in [
        ("_rmcoll x1 x_dup, forc", 198),
        ("_rmcoll x1 x_dup, FORCE", 198),
        ("_rmcoll x1 x_dup, co", 198),
        ("_rmcoll x1 x_dup, noco", 198),
        ("_rmcoll x1 x_dup, noski", 198),
        ("_rmcoll x1 x_dup, ex", 198),
        ("_rmcoll x1 x_dup, force(1)", 198),
        ("_rmcoll x1 x_dup, force forcedrop", 198),
        ("_rmcoll x1 x_dup, force expand", 198),
        ("_rmcoll x1 x_dup, expand forcedrop", 198),
        ("_rmcoll x1 x_dup, force force", 198),
        ("_rmcoll x1 x_dup, collinear collinear", 198),
        ("_rmcoll i.g x1, force", 101),
        ("_rmcoll c.x1#c.x2, force", 101),
        ("_rmcoll x1 x2 [fw=w_nonint], force", 401),
        ("_rmcoll x1 in 1/1, force", 2001),
        ("_rmcoll x1 if x1 > 1e9, force", 2000),
        ("version 10: _rmcoll x1 x2, force", 198),
        ("version 10: _rmcoll x1 x2, forcedrop", 198),
        ("version 10: _rmcoll x1 x2, expand", 198),
        ("version 10: _rmcoll x1 x2, noskip", 198),
        ("version 10: _rmcoll i.g x1, noskip", 101),
        ("version 10: _rmcoll o.x1 x2, noskip", 101),
        ("version 10: _rmcoll o.x1 x2", 101),
        ("_rmcoll x1 x2 [fw=fw] in 1/1, force", 2001),
    ] {
        assert_rc(&mut s, cmd, rc);
        assert!(
            s.r_returns().get_macro("varlist").is_none(),
            "`{cmd}` should clear r(varlist) on error"
        );
    }
    // `[iw]` with 1 physical row succeeds (rc 0, drops all columns) matching Stata 19.5.
    s.run_script("_rmcoll x1 x2 [iw=fw] in 1/1, force").unwrap();
    assert_eq!(s.r_returns().get_macro("varlist"), Some(""));

    // 2. `biprobit`, `heckman`, `heckprobit` margins error & fail-closed contracts
    s.run_script("biprobit (by1 = x1 i.g) (by2 = x1 z1 i.h)")
        .unwrap();
    assert_rc(&mut s, "margins, predict(pr)", 198);
    assert_rc(&mut s, "margins, predict(ycond)", 198);
    assert_rc(&mut s, "margins, vce(unconditional)", 322);
    assert_rc(&mut s, "margins, eyex(x1) predict(xb1)", 459);
    assert_rc(&mut s, "margins, eydx(x1) predict(xb2)", 459);

    s.run_script("gen double y_mix = 0.5 + 1.0 * x1 - 0.5 * x2 + e1 if sel == 1")
        .unwrap();
    s.run_script("heckman y_mix x1 x2 i.g, select(sel = x1 z1 i.h)")
        .unwrap();
    assert_rc(&mut s, "margins, predict(pr)", 198);
    assert_rc(&mut s, "margins, predict(p11)", 198);
    assert_rc(&mut s, "margins, vce(unconditional)", 322);
    assert_rc(&mut s, "margins, eyex(x1)", 459);
    assert_rc(&mut s, "margins, eydx(x1)", 459);
    assert_rc(&mut s, "margins, eyex(x1) predict(xbsel)", 459);
    assert_rc(&mut s, "margins, eydx(g) predict(ycond)", 459);
    assert_rc(&mut s, "margins, eyex(x1) predict(ycond) at(x1=-10)", 504);
    assert_rc(
        &mut s,
        "margins, eyex(x1) predict(ycond) at(x1=(-10 0))",
        504,
    );
    assert_rc(
        &mut s,
        "margins, eyex(x1) predict(ycond) atmeans at(x1=-10)",
        504,
    );
    s.run_script("heckman y x1 x2 i.g, select(sel = x1 z1 i.h) twostep")
        .unwrap();
    assert_rc(&mut s, "margins, predict(ycond)", 322);
    assert_rc(&mut s, "margins, predict(yexpected)", 322);

    s.run_script("heckprobit yh x1 i.g, select(sel = x1 z1 i.h)")
        .unwrap();
    assert_rc(&mut s, "margins, predict(pr)", 198);
    assert_rc(&mut s, "margins, predict(ycond)", 198);
    assert_rc(&mut s, "margins, eyex(x1) predict(xbsel)", 459);

    // 3. `margins, coeflegend` & replay error contracts + printed legend output
    s.run_script("regress ylin i.g i.h c.x1 c.x2").unwrap();
    assert_rc(&mut s, "margins g, coeflegend", 198);
    assert_rc(&mut s, "margins g, coefl", 198);
    assert_rc(&mut s, "estpost margins g, coeflegend", 198);
    assert_rc(&mut s, "estpost margins g, post coeflegend", 198);

    s.clear_output();
    s.run_script("margins g, dydx(x1 x2) post coeflegend")
        .unwrap();
    let out_fresh = s.output().to_string();
    assert!(
        out_fresh.contains("_b[x1:1bn.g]") && out_fresh.contains("_b[x2:3.g]"),
        "fresh coeflegend output missing expected legend entries:\n{out_fresh}"
    );
    s.clear_output();
    s.run_script("margins, coefl").unwrap();
    let out_replay = s.output().to_string();
    assert!(
        out_replay.contains("_b[x1:1bn.g]") && out_replay.contains("_b[x2:3.g]"),
        "replay coeflegend output missing expected legend entries:\n{out_replay}"
    );

    // Replay error contracts preserve e()
    for (cmd, rc) in [
        ("margins g", 322),
        ("margins if g == 1", 322),
        ("margins in 1/10", 322),
        ("margins, post", 198),
        ("margins, dydx(x1)", 198),
        ("margins, at(x1=0)", 198),
        ("margins, over(h)", 198),
        ("margins, atmeans", 198),
        ("margins, predict(xb)", 198),
        ("margins, nose", 198),
        ("margins, notable", 198),
        ("margins, noheader", 198),
        ("margins, coefl coeflegend", 198),
        ("margins, noci nopvalues", 198),
        ("margins, baselevels nobaselevels", 198),
        ("margins, omitted noomitted", 198),
        ("margins, level(5)", 198),
        ("margins, cformat(bad)", 7),
        ("margins, mcompare(bogus)", 198),
    ] {
        assert_rc(&mut s, cmd, rc);
        assert_eq!(
            s.e_returns().get_macro("cmd"),
            Some("margins"),
            "failed replay `{cmd}` must leave e(cmd) == margins intact"
        );
    }

    // Multi-outcome `ologit` coeflegend display
    s.run_script("ologit y3 i.g c.x1").unwrap();
    s.clear_output();
    s.run_script("margins g, post coeflegend").unwrap();
    let out_ologit = s.output().to_string();
    assert!(
        out_ologit.contains("_b[1bn._predict#1bn.g]") && out_ologit.contains("_b[3._predict#3.g]"),
        "ologit coeflegend output missing expected legend entries:\n{out_ologit}"
    );

    // 2-level factor `pwcompare` keeps `1vs0.d` (no `bn`), while 3-level factor keeps `2vs1bn.g`;
    // `dydx(factor) pwcompare` strips omission marks (`o`) from `_vs` row/col names while keeping them in `r(L)` columns;
    // matrix lookup (`colnumb`, `rownumb`, scalar & range subscripts, `e(b_vs)`) resolves BOTH plain `2vs1.g` and `2vs1bn.g`,
    // and slice normalization updates `bn` identically to Stata 19.5.
    s.run_script(
        r#"gen byte d = mod(_n, 2)
regress ylin x1 i.d##i.g
margins d, pwcompare
matrix B = r(b_vs)
scalar c1 = colnumb(B, "1vs0.d")
scalar v1 = B[1, "1vs0.d"]
assert c1 == 1 & !missing(v1)
margins d, dydx(g) pwcompare
matrix BD = r(b_vs)
assert colnumb(BD, "1b.g:1vs0.d") == 1
margins g, pwcompare
matrix T = r(table_vs)
assert colnumb(T, "2vs1.g") == 1
assert colnumb(T, "2vs1bn.g") == 1
assert colnumb(T, "3vs1bn.g") == 2
assert missing(colnumb(T, "2vs1b.g"))
assert missing(colnumb(T, "2vs1o.g"))
assert missing(colnumb(T, "2vs1bno.g"))
scalar v_plain = T[1, "2vs1.g"]
scalar v_bn = T[1, "2vs1bn.g"]
assert abs(v_plain - v_bn) < 1e-12
matrix S1 = T[1..., "2vs1.g"]
local cn1 : colnames S1
assert "`cn1'" == "2vs1.g"
matrix S2 = T[1..., "2vs1.g".."3vs1.g"]
local cn2 : colnames S2
assert "`cn2'" == "2vs1bn.g 3vs1.g"
matrix S3 = T[1..., "3vs1.g".."3vs2.g"]
local cn3 : colnames S3
assert "`cn3'" == "3vs1bn.g 3vs2.g"
matrix L = r(L)
assert rownumb(L, "2vs1.g") == 1
assert rownumb(L, "2vs1bn.g") == 1
matrix LR1 = L["2vs1.g", 1...]
local rl1 : rownames LR1
assert "`rl1'" == "2vs1.g"
margins g, dydx(d) pwcompare
matrix BG = r(b_vs)
assert colnumb(BG, "0b.d:2vs1bn.g") == 1
assert colnumb(BG, "0b.d:2vs1.g") == 1
assert colnumb(BG, "0.d:2vs1.g") == 1
assert colnumb(BG, "1.d:2vs1.g") == 4
assert colnumb(BG, "1.d:2vs1bn.g") == 4
assert missing(colnumb(BG, "1b.d:2vs1.g"))
assert missing(colnumb(BG, "1o.d:2vs1.g"))
margins g, pwcompare post
matrix E = e(b_vs)
scalar ve = E[1, "2vs1.g"]
assert !missing(ve)
regress ylin x1 i.d##i.g
margins d#g, pwcompare
matrix BI = r(b_vs)
assert colnumb(BI, "0vs0.d#2vs1.g") == 1
assert colnumb(BI, "0vs0bn.d#2vs1bn.g") == 1
assert colnumb(BI, "2vs1.g#0vs0.d") == 1"#,
    )
    .unwrap();
}

// Good test, 2026-12-23: a margins change dropped the omitted markers from r(L) column names after
// dydx with pwcompare.
#[test]
fn wave2c_m5_r2_elasticity_pwcompare_and_missing_factor() {
    let fixture = format!(
        r#"{M5_FIXTURE}
gen byte d = mod(_n, 2)
gen byte k = 5 + 5 * d
gen double y_mix = 0.5 + 1.0 * x1 - 0.5 * x2 + 0.3 * (g == 2) + e1 if sel == 1
gen double y_pos = 10.0 + 0.4 * x1 - 0.2 * x2 + 0.3 * (g == 2) + 0.2 * e1 if sel == 1
gen byte gms = cond(sel == 1, g, .)
"#
    );
    let script = packed_r_script(
        &fixture,
        &[
            // Mixed-sign heckman ycond/yexpected continuous elasticities drop <= 0 obs
            "heckman y_mix x1 x2, select(sel = x1 z1)\nmargins, eyex(x1) predict(ycond)",
            "heckman y_mix x1 x2, select(sel = x1 z1)\nmargins, eydx(x1) predict(ycond)",
            "heckman y_mix x1 x2, select(sel = x1 z1)\nmargins, eyex(x1) predict(yexpected)",
            "heckman y_mix x1 x2, select(sel = x1 z1)\nmargins, eydx(x1) predict(yexpected)",
            "heckman y_mix x1 x2, select(sel = x1 z1)\nmargins, eyex(x1) predict(ycond) at(x2=0)",
            "heckman y_mix x1 x2, select(sel = x1 z1)\nmargins, eyex(x2) predict(ycond) at(x1=-2)",
            "heckman y_mix x1 x2, select(sel = x1 z1)\nmargins, eyex(x1) predict(ycond) over(sel)",
            "heckman y_mix x1 x2, select(sel = x1 z1)\nmargins, eyex(*) predict(ycond)",
            "heckman y_mix x1 x2 [fw=fw], select(sel = x1 z1)\nmargins, eyex(x1) predict(ycond)",
            "heckman y_mix x1 x2 [pw=pw], select(sel = x1 z1)\nmargins, eyex(x1) predict(ycond)",
            "heckman y_mix x1 x2, select(sel = x1 z1)\nmargins, eyex(x1) predict(ycond) atmeans",
            // All-positive heckman linear & ycond elasticities
            "heckman y_pos x1 x2 i.g, select(sel = x1 z1)\nmargins, eyex(x1)",
            "heckman y_pos x1 x2 i.g, select(sel = x1 z1)\nmargins, eydx(x1)",
            // Explicit `predict(xb)` elasticities compute over all rows (no r(459) drop)
            "heckman y_mix x1 x2, select(sel = x1 z1)\nmargins, eyex(x1) predict(xb)",
            "heckman y_mix x1 x2, select(sel = x1 z1)\nmargins, eydx(x1) predict(xb)",
            "heckman y_mix x1 x2, select(sel = x1 z1) twostep\nmargins, eyex(x1) predict(xb)",
            "heckprobit yh x1 x2, select(sel = x1 z1)\nmargins, eyex(x1) predict(xb)",
            "biprobit (by1 = x1) (by2 = x1 z1)\nmargins, eyex(x1) predict(xb)",
            // Missing factor outcome covariate on non-selected rows (`psel`/`xbsel` estimable!)
            "heckman y_mix x1 x2 i.gms, select(sel = x1 z1 i.d)\nmargins, predict(psel)",
            "heckman y_mix x1 x2 i.gms, select(sel = x1 z1 i.d)\nmargins, predict(xbsel)",
            "heckman y_mix x1 x2 i.gms, select(sel = x1 z1 i.d)\nmargins, dydx(x1) predict(psel)",
            "heckprobit yh x1 x2 i.gms, select(sel = x1 z1 i.d)\nmargins, predict(psel)",
            // 2-level vs 3-level factor `pwcompare` stripes across b_vs/V_vs/table_vs/L/post
            "regress ylin x1 i.d\nmargins d, pwcompare",
            "regress ylin x1 i.k\nmargins k, pwcompare",
            "regress ylin x1 i.d i.g\nmargins d g, pwcompare",
            "regress ylin x1 i.d\nmargins d, dydx(x1) pwcompare",
            "regress ylin x1 i.d i.g\nmargins d g, pwcompare mcompare(bonferroni) post\nmargins, mcompare(bonferroni)",
        ],
    );
    let case = DiffCase::workflow(
        "wave2c_m5_r2_elasticity_pwcompare_and_missing_factor",
        script,
    )
    .optional_scalars(strings(&["r(N)"]))
    .optional_matrices(strings(&[
        "r(b)",
        "r(V)",
        "r(_N)",
        "r(error)",
        "r(b_vs)",
        "r(V_vs)",
        "r(table_vs)",
        "r(L)",
    ]))
    .tolerances(1e-4, 1e-4);
    run_bundle(&case);

    // `margins <factor>, dydx(<factor>) pwcompare` strips `o` from `_vs` names while preserving `r(L)` columns
    let dydx_pw_script = packed_r_script(
        &fixture,
        &[
            "regress ylin x1 i.d##i.g\nmargins d, dydx(g) pwcompare",
            "regress ylin x1 i.d##i.g\nmargins g, dydx(d) pwcompare",
            "regress ylin x1 i.d##i.g\nmargins d, dydx(g) pwcompare post\nmargins, mcompare(bonferroni)",
        ],
    );
    let dydx_pw_case = DiffCase::workflow("wave2c_m5_r2_dydx_pwcompare", dydx_pw_script)
        .optional_matrices(strings(&["r(b_vs)", "r(V_vs)", "r(table_vs)", "r(L)"]))
        .tolerances(1e-4, 1e-4);
    run_bundle(&dydx_pw_case);
}
