//! Clean-room synthetic differential parity tests: the
//! `kiss32` random numbers and the `qreg` of old `version`s, and the variance of `qreg`.
//!
//! - Which generator a `version` and `set rng` select, its draws, its state codes, and the
//!   resampling commands that use it.
//! - `qreg` below `version 12.1`: analytic weights, its variance, `e(beta)`, and the regressors it
//!   leaves out.
//! - The rank of `e(V)` where cells collapse, and `vce(robust)` on small scales.
//! - Weighted fits in integer data, where many bases are optimal.
//! - Which nearly collinear regressors stay, with and without weights.
//! - The order statistic behind `e(q_v)` and `e(r2_p)`, by command and sample size.
//! - Which residuals count as zero in the old variance and in `e(df_r)` of `bsqreg`.
//! - Which observations have no weight in the second start fit of `qreg`, and so where it starts.
//! - Which resamples `bsqreg` keeps when a regressor is nearly collinear.
//! - Edges of the density window of the old variance, and windows without width.
//! - Which coefficients keep a variance in `vce(robust)` when the Hessian is singular.
//! - What `bsqreg` leaves behind when its fit to the sample does not converge.
//! - Regressors that are listed twice.
//! - Names and values of the options, and the bits of the bandwidth they give.
//! - Return codes of small samples and options, which error comes first, and what they leave behind.

use std::fmt::Write as _;
use std::sync::{Mutex, MutexGuard};

use rustata_stata_test::{DiffCase, GoldenStore, live_engine_lock, run_case_from_env, scalar_key};

static ENGINE_LOCK: Mutex<()> = Mutex::new(());

fn engine_lock() -> Option<MutexGuard<'static, ()>> {
    live_engine_lock(&ENGINE_LOCK)
}

fn run(case: &DiffCase) {
    let _guard = engine_lock();
    run_case_from_env(case, &GoldenStore::workspace_default())
        .unwrap_or_else(|e| panic!("wave2c_m23 parity failed for {}: {e:?}", case.case_id));
}

// =============================================================================================
// Random numbers
// =============================================================================================

/// Draws and states under one version. The version digit in the state code, and with it the
/// draws of `rnormal()`, change at 11.2; the generator changes at 14.
const VERSIONS: &[&str] = &[
    "6", "9.2", "11", "11.2", "11.3", "12", "12.1", "13.1", "14", "19",
];

const SWITCHES: &str = r#"
* Every generator keeps its state while another one is in use.
version 12
set seed 7
scalar sw1 = runiform()
version 19
set seed 7
scalar sw2 = runiform()
version 13
scalar sw3 = runiform()
version 19
scalar sw4 = runiform()
set rng kiss32
scalar sw5 = runiform()
scalar rng5 = "`c(rng)' `c(rng_current)'"
set seed 11
scalar state5 = c(rngstate)
scalar sw6 = rnormal()
set rng mt64
version 12
scalar sw7 = runiform()
scalar rng7 = "`c(rng)' `c(rng_current)'"
set rng default
scalar rng8 = "`c(rng)' `c(rng_current)'"
local kiss = c(rngstate)
scalar sw8 = runiform()
set rngstate `kiss'
scalar sw9 = runiform()
* The version of a program or a prefix does not select the generator.
version 19
program define old_draw
    version 12
    scalar sw10 = runiform()
    scalar rng10 = c(rng_current)
end
old_draw
version 12: scalar sw11 = runiform()
local twister = c(rngstate)
matrix rc = J(12, 1, .)
local i = 0
foreach c in "rngstate `kiss'" "seed `kiss'" "rngstate `twister'" "rng KISS32" "rng kiss" "rng mt" "rng" {
    local ++i
    capture set `c'
    matrix rc[`i', 1] = _rc
}
version 12
foreach c in "rngstate `twister'" "rngstate `kiss'" "seed `kiss'" "rngstate `kiss'0" "rngstate X123" {
    local ++i
    capture set `c'
    matrix rc[`i', 1] = _rc
}
* The start state of the default seed.
set seed 123456789
scalar state12 = c(rngstate)
* What counts as a value, and the names that count.
version 19
matrix values = J(23, 2, .)
local i = 0
foreach c in "seed -3" "seed 2.7" "seed 1e3" "seed abc" "seed 5+5" "seed" "seed 5, permanently" "seed 2147483648" "rngstate 5" "rngstate" "rng mt64, permanently" "rng mt64 5" "rng foo, permanently" "rng 5" "rng default" "rngstate `fresh'" "se 42" "see 42" "se" "SEED 42" "Se 42" "RNG mt64" "RNGSTATE `fresh'" {
    local ++i
    quietly set seed 99
    capture set `c'
    matrix values[`i', 1] = _rc
    matrix values[`i', 2] = runiform()
}
"#;

const RESAMPLING: &str = r#"
clear
version 11
set obs 40
set seed 3
generate double x = rnormal()
generate double y = x + rnormal()
generate float f = uniform()
quietly bootstrap r(mean), reps(20) seed(3): summarize y
matrix V1 = e(V)
quietly bootstrap _b, reps(10): regress y x
matrix V2 = e(V)
quietly bsqreg y x, reps(10)
matrix V3 = e(V)
drawnorm a b, seed(4)
bsample 25
scalar last = runiform()
"#;

#[test]
fn wave2c_m23_kiss32_random_numbers_parity() {
    // The state code of a fresh session says that nobody has set a seed yet.
    let mut script = String::from(
        "clear all\nset more off\nset obs 60\nlocal fresh = c(rngstate)\n\
         scalar fresh_end = substr(\"`fresh'\", -40, .)\nscalar first = runiform()\n",
    );
    let mut scalars = vec!["fresh_end".to_string(), "first".to_string()];
    for (k, version) in VERSIONS.iter().enumerate() {
        writeln!(
            script,
            "version {version}\nset seed {seed}\ngenerate double u{k} = runiform()\n\
             generate double n{k} = rnormal()\ngenerate double m{k} = rnormal(2, 3) + uniform()\n\
             generate long i{k} = runiformint(1, 1000000)\ngenerate f{k} = runiform()\n\
             local code = substr(\"`c(rngstate)'\", 1, 41)\nlocal cur = c(rng_current)\n\
             version 19\nscalar code{k} = \"`code'\"\nscalar cur{k} = \"`cur'\"",
            seed = 1000 * k + 5,
        )
        .unwrap();
        scalars.extend([format!("code{k}"), format!("cur{k}")]);
    }
    script.push_str(SWITCHES);
    scalars.extend((1..=11).map(|k| format!("sw{k}")));
    scalars.extend(["rng5", "rng7", "rng8", "rng10", "state5", "state12"].map(String::from));
    let case = DiffCase::new("wave2c_m23_kiss32_random_numbers", script)
        .require_scalars(scalars.iter().map(|s| scalar_key::scalar(s)))
        .require_matrices(["rc", "values"])
        .compare_dataset(true)
        .tolerances(0.0, 0.0);
    run(&case);
}

#[test]
fn wave2c_m23_kiss32_resampling_parity() {
    let case = DiffCase::new(
        "wave2c_m23_kiss32_resampling",
        format!("clear all\nset more off\n{RESAMPLING}"),
    )
    .require_scalars([scalar_key::scalar("last")])
    .require_matrices(["V1", "V2", "V3"])
    .compare_dataset(true)
    .tolerances(1e-12, 1e-12);
    run(&case);
}

// =============================================================================================
// `qreg` below version 12.1
// =============================================================================================

const DATA: &str = r#"
clear all
set more off
set seed 11
set obs 60
generate double x = round(rnormal(), .01)
generate double z = round(rnormal(), .01)
generate double y = round(1 + x + rnormal(), .01)
generate double twice = 2 * x
generate double con = 5
generate byte g = 1 + mod(_n, 4)
generate byte w = 1 + floor(4 * runiform())
generate double v = .2 + runiform()
generate double tiny = y * 1e-7
"#;

const KEEP: &str = r#"
program define keepall
    args k
    foreach s in N sum_w df_m df_r f_r q q_v sum_rdev sum_adev convcode r2_p rank sparsity bwidth {
        scalar `s'`k' = e(`s')
    }
    matrix b`k' = e(b)
    matrix V`k' = e(V)
    * A missing value where there is no such matrix: `lists' tells the two apart.
    capture matrix beta`k' = e(beta)
    foreach m in cmd cmdline depvar predict properties marginsnotok vce vcetype wtype wexp denmethod {
        scalar `m'`k' = "`e(`m')'"
    }
    scalar names`k' = "`: colfullnames e(b)'"
    local s : e(scalars)
    local s : list sort s
    local m : e(macros)
    local m : list sort m
    local mat : e(matrices)
    local mat : list sort mat
    scalar lists`k' = "`s' | `m' | `mat'"
end
"#;
const KEPT_SCALARS: &[&str] = &[
    "N",
    "sum_w",
    "df_m",
    "df_r",
    "f_r",
    "q",
    "q_v",
    "sum_rdev",
    "sum_adev",
    "convcode",
    "r2_p",
    "rank",
    "sparsity",
    "bwidth",
    "cmd",
    "cmdline",
    "depvar",
    "predict",
    "properties",
    "marginsnotok",
    "vce",
    "vcetype",
    "wtype",
    "wexp",
    "denmethod",
    "names",
    "lists",
];

/// `(version, command)`.
const OLD_MODELS: &[(&str, &str)] = &[
    ("12", "qreg y x"),
    ("12", "qreg y x z [aw=v], quantile(.25)"),
    ("11", "qreg y x z [aw=w] if _n > 3, quantile(80)"),
    ("8", "qreg y x z [fw=w], quantile(.3) level(90)"),
    ("12", "qreg y x twice z con"),
    // Analytic weights keep their sum in factor-variable notation.
    ("12", "qreg y x twice i.g [aw=v]"),
    ("12", "qreg y, quantile(.4)"),
    ("12", "qreg y [aw=v], quantile(.7)"),
];
const NEW_MODELS: &[(&str, &str)] = &[
    ("12.1", "qreg y x z [iw=v], quantile(.25)"),
    ("19", "qreg y x i.g [pw=v]"),
    ("19", "qreg y x twice i.g [fw=w], vce(robust) quantile(.4)"),
    // The fitted quantiles are 1e-7 apart: far above the limit of `vce(robust)`.
    ("19", "qreg tiny x z, vce(robust)"),
];

/// One operation per statement: Stata adds and multiplies in another order within one.
const CORNER_DATA: &str = r#"
clear all
set more off
set seed 5
set obs 64
generate double x = rnormal()
generate double z = rnormal()
generate double y = rnormal()
replace y = y + x
forvalues j = 1/7 {
    generate double x`j' = rnormal()
}
generate double level = cond(_n < 48, 1, x)
generate double offset = 1e5 + x
generate int year = 1980 + mod(_n, 30)
generate double year2 = year^2
generate double year3 = year^3
* Large frequency weights leave residuals of rounding size at the fit.
generate int fw = 1 + floor(300 * runiform())
generate byte one = 1
generate byte half = 1 + mod(_n, 2)
generate double small = 1e-8 * fw
generate double outlier = cond(_n == 7, 1e9, y)
generate double shifted = 1e7 + y
"#;
const OLD_DENSITIES: &[(&str, &str)] = &[
    ("12", "qreg y x z [fw=fw]"),
    ("12", "qreg y x [fw=fw], quantile(.8)"),
    ("9", "qreg y x z x1 [fw=fw], quantile(.25)"),
    // A window without width has no density. (With `[fw]` the variances are missing; no case here,
    // because Stata's own matrix commands then fail.)
    ("12", "qreg y x1-x7 in 1/16, quantile(.25)"),
    // The weights reach the quantile, or an end of the window, exactly.
    ("12", "qreg y x [aw=one] in 1/20, quantile(.3)"),
    ("12", "qreg y x [aw=half] in 1/16, quantile(.25)"),
];
const OLD_CORNERS: &[(&str, &str)] = &[
    // A constant fit has no standardized coefficients.
    ("12", "qreg level x z"),
    ("12", "qreg y offset z"),
    ("12", "qreg y z offset x"),
    ("12", "qreg y year year2"),
    ("12", "qreg y [aw=one] in 1/10"),
    // Rows on the fit are those within 1e-9 of the mean distance from it.
    ("12", "qreg outlier x z, quantile(.4)"),
    ("12", "qreg shifted x i.half, quantile(.4)"),
    ("12", "bysort half (x): qreg y x z, quantile(.4)"),
];
const NEW_CORNERS: &[(&str, &str)] = &[
    // Regressors far from zero: `regress` keeps them all.
    ("19", "qreg y year year2"),
    ("19", "qreg y c.year##c.year z"),
    ("19", "qreg y year year2 year3"),
    // Only the first basis of the simplex has a limit for its pivots.
    ("19", "qreg y c.year##c.year [pw=small]"),
    ("19", "bysort half (x): qreg y x"),
    ("19", "bysort half (x): qreg y x z [fw=fw], quantile(.3)"),
];

#[test]
fn wave2c_m23_old_version_qreg_parity() {
    models("wave2c_m23_old_version_qreg", DATA, OLD_MODELS, true);
}

#[test]
fn wave2c_m23_old_version_qreg_corners_parity() {
    models(
        "wave2c_m23_old_qreg_densities",
        CORNER_DATA,
        OLD_DENSITIES,
        true,
    );
    models(
        "wave2c_m23_old_qreg_corners",
        CORNER_DATA,
        OLD_CORNERS,
        true,
    );
}

#[test]
fn wave2c_m23_weighted_and_robust_qreg_parity() {
    models(
        "wave2c_m23_weighted_and_robust_qreg",
        DATA,
        NEW_MODELS,
        false,
    );
}

#[test]
fn wave2c_m23_new_version_qreg_corners_parity() {
    models(
        "wave2c_m23_new_qreg_corners",
        CORNER_DATA,
        NEW_CORNERS,
        false,
    );
}

/// `near`, `shift` and `copy` differ from `far` or `z` in the last row, whose weight decides.
const COLLINEAR_DATA: &str = r#"
clear all
set more off
set seed 5
set obs 30
generate double z = mod(_n * 7, 11) - 5
generate double far = 1000 + z
generate double near = far + cond(_n == 30, .1, 0)
generate double shift = z + cond(_n == 30, 1, 0)
generate double copy = z + cond(_n == 30, .00125, 0)
generate double small = z * 1e-4
generate double y = (2 * z) + cond(_n == 30, 3, -1)
replace y = y + (.1 * mod(_n, 5))
generate byte g = 1 + mod(_n, 3)
generate byte heavy = cond(_n == 30, 29, 1)
generate double light = cond(_n == 30, 1e-11, 1)
generate double tiny = 1e-15 * (1 + mod(_n, 3))
"#;
const COLLINEAR_MODELS: &[(&str, &str)] = &[
    ("19", "qreg y far near [fw=heavy]"),
    ("19", "qreg y z shift [pw=light]"),
    ("19", "qreg y z copy i.g"),
    // In factor-variable notation the coefficients come from a `regress` that leaves `copy` out,
    // but the quantile regression has it.
    ("19", "bsqreg y z copy i.g, reps(3)"),
    ("12", "qreg y z copy i.g"),
    ("12", "qreg y z copy"),
    ("12", "qreg y far near [fw=heavy]"),
    // Analytic weights count relative to their mean.
    ("12", "qreg y small [aw=tiny]"),
];

#[test]
fn wave2c_m23_nearly_collinear_regressors_parity() {
    models(
        "wave2c_m23_nearly_collinear",
        COLLINEAR_DATA,
        COLLINEAR_MODELS,
        false,
    );
}

fn models(case_id: &str, data: &str, models: &[(&str, &str)], old: bool) {
    let mut script = format!("{data}{KEEP}");
    let mut scalars = Vec::new();
    let mut matrices = Vec::new();
    for (i, (version, command)) in models.iter().enumerate() {
        let k = i + 1;
        writeln!(
            script,
            "version {version}\nquietly {command}\nversion 19\nkeepall {k}\npredict double fit{k}\n\
             predict double res{k}, residuals"
        )
        .unwrap();
        scalars.extend(
            KEPT_SCALARS
                .iter()
                .map(|n| scalar_key::scalar(&format!("{n}{k}"))),
        );
        matrices.extend(["b", "V"].map(|n| format!("{n}{k}")));
        if old {
            matrices.push(format!("beta{k}"));
        }
    }
    let case = DiffCase::new(case_id, script)
        .require_scalars(scalars)
        .require_matrices(matrices)
        .compare_dataset(true)
        .tolerances(1e-10, 1e-9);
    run(&case);
}

// =============================================================================================
// Return codes
// =============================================================================================

/// `(version, command, return code, whether it leaves its own estimates)`.
const RETURN_CODES: &[(&str, &str, i32, bool)] = &[
    ("12", "qreg y x [aw=v]", 0, true),
    ("12.1", "qreg y x [aw=v]", 101, false),
    ("19", "qreg y x [aw=v]", 101, false),
    ("12", "qreg y x [pw=v]", 101, false),
    ("12", "qreg y x [iw=v]", 101, false),
    ("12.1", "qreg y x [pw=v]", 0, true),
    ("12", "qreg y x, vce(robust)", 198, false),
    ("12", "qreg y x, vce(iid)", 198, false),
    ("12.05", "qreg y x, vce(robust)", 0, true),
    ("12.1", "qreg y x, vce(robust)", 0, true),
    ("19", "qreg y x, vce()", 0, true),
    ("19", "qreg y x [pw=v], vce()", 0, true),
    ("19", "qreg y x, vce() vce(robust)", 198, false),
    ("12", "qreg y x, vce()", 198, false),
    ("19", "bsqreg y x, vce() reps(3)", 198, false),
    ("12", "bsqreg y x [aw=v], reps(3)", 101, false),
    ("19", "qreg y x in 1/2", 2001, false),
    ("19", "qreg y x z in 1/3", 498, false),
    ("19", "qreg y x, cnsreport", 0, true),
    ("19", "qreg y x, cnsr", 0, true),
    ("19", "qreg y x, cns", 198, false),
    ("19", "qreg y x, nocnsreport", 0, true),
    ("19", "qreg y x, fullcnsreport", 0, true),
    ("19", "qreg y x, nofullcnsreport", 0, true),
    ("19", "qreg y x, cnsreport nocnsreport", 198, false),
    ("19", "qreg y x, nocnsreport fullcnsreport", 198, false),
    ("19", "qreg y x, bogus", 198, false),
    ("19", "qreg y x, noconstant", 198, false),
    ("19", "bsqreg y x, reps(3) fullcnsreport", 0, true),
    // As many cells as rows: `regress` reproduces the sample.
    ("19", "bsqreg y i.g in 1/4, reps(3)", 2000, false),
    ("19", "bsqreg y x twice z in 1/3, reps(3)", 2000, false),
    // A cell with one outcome value ends one of the neighbouring fits.
    ("19", "qreg flat i.g, vce(robust)", 498, false),
    ("19", "qreg flat i.g [pw=v]", 498, false),
    // No density in factor-variable notation: a constant outcome, a window without width.
    ("12", "qreg con i.g", 2000, false),
    ("12", "qreg y i.eight in 1/16, quantile(.25)", 2000, false),
    (
        "19",
        "bsqreg y i.eight in 1/16, quantile(.25) reps(3)",
        2000,
        false,
    ),
    ("19", "by g: qreg y x", 5, false),
    // Replay is not for `by`. `bsqreg` looks for its own results first.
    ("19", "bysort g: qreg", 190, false),
    ("19", "bysort g: bsqreg", 301, false),
];

/// `_qreg` empties `r()` also when it stops, and `e()` when an option other than `level()` is
/// wrong; a state code of `mt64s` has to be complete.
const LEFT_BEHIND: &str = r#"
version 19
matrix left = J(9, 3, .)
local row = 0
foreach command in "y x" "y x [pw=v]" "y nope" "y x, nonsense" "y x if x > 99" "y x if x > 99, nonsense" "y x in 1/1, nonsense" "y x, level(5) nonsense" "y x, level(90) level(90)" {
    quietly regress z x
    quietly summarize x in 1/7
    capture _qreg `command'
    local rc = _rc
    local ++row
    matrix left[`row', 1] = `rc'
    matrix left[`row', 2] = r(N)
    matrix left[`row', 3] = "`e(cmd)'" == "regress"
}
set rng mt64s
set seed 5
capture set rngstate XBA
scalar short = _rc
local code = c(rngstate)
capture set rngstate `code'
scalar intact = _rc
local n = length("`code'")
local digit = cond(substr("`code'", 101, 1) == "1", "2", "1")
local last = cond(substr("`code'", -1, 1) == "1", "2", "1")
local c1 = substr("`code'", 1, 40) + "z" + substr("`code'", 42, .)
local c2 = substr("`code'", 1, 100) + "`digit'" + substr("`code'", 102, .)
local c3 = substr("`code'", 1, `n' - 1) + "`last'"
local c4 = substr("`code'", 1, `n' - 1)
local c5 "`code'0"
local c6 = substr("`code'", 1, 4995)
local c7 "`c6'zzzzzzzzzzzzzzzz"
local c8 = "XBA" + upper(substr("`code'", 4, .))
matrix damaged = J(8, 2, .)
forvalues i = 1/8 {
    capture set rngstate `c`i''
    matrix damaged[`i', 1] = _rc
    matrix damaged[`i', 2] = c(rngstate) == "`code'"
}
set rng default
"#;

/// Option names and the words within `vce()` are case-sensitive, most options come once, and
/// `level()` has at most two decimals. Rows: the return code, whose estimates stay behind, `r(N)`,
/// and `r(level)`, for `qreg` now and up to version 12, `_qreg`, and `bsqreg`.
const OPTIONS: &[&str] = &[
    "quantile(.3)",
    "q(.3)",
    "Quantile(.3)",
    "Q(.3)",
    "quantile(.3) quantile(.3)",
    "wlsiter(2)",
    "WLSITER(2)",
    "wl(2)",
    "wlsiter(2) wlsiter(2)",
    "wlsiter(1) wlsiter()",
    "wlsiter()",
    "wlsiter(0)",
    "wlsiter(1.5)",
    "wlsiter(1e1)",
    "wlsiter(2147483648)",
    "wlsiter(1e20)",
    "nolog",
    "nolo",
    "NOLOG",
    "nolog nolog",
    "nolog log",
    "vsquish",
    "VSQUISH",
    "vsquish vsquish",
    "vce(robust)",
    "vce(r)",
    "vce(ROBUST)",
    "VCE(robust)",
    "vc(robust)",
    "vce(iid)",
    "vce(ii)",
    "vce(IID)",
    "vce(bogus)",
    "vce(cluster g)",
    "vce(robust,)",
    "vce(, )",
    "vce(iid robust)",
    "vce(iid, fitted)",
    "vce(, fit hsheather)",
    "vce(iid, fi)",
    "vce(iid, fitted fitted)",
    "vce(robust, FITTED)",
    "vce(robust, residual)",
    "vce(iid) vce(iid)",
    "vce(bogus) bogus",
    "iterate()",
    "iterate(abc)",
    "ite(50)",
    "level(90)",
    "l(90)",
    "Level(90)",
    "level(90.50)",
    "level(90.500)",
    "level(9.05e1)",
    "level()",
    "level(5)",
    "level(5) bogus",
    "level(90) level(90)",
    "level(90) level(95)",
    "level(95) level(90)",
    "level(90) level(85)",
    "fvwrapon(w)",
    "fvwrapon(wo)",
    "fvwrapon(wid)",
    "fvwrapon(words)",
    "fvwrapon(WORD)",
    "fvwrap(1e1)",
    "fvwrap(1.5)",
    "fvwrap(-1)",
    "fvwrap(2147483648)",
    "citype(nor)",
    "citype(norm)",
    "citype(norm x)",
    "citype(normall)",
    "citype(wald)",
    "cformat(%16H)",
    "cformat(%9s)",
    "wlsiter(1d0)",
    "wlsiter(-2147483648)",
    "wlsiter(-2147483649)",
    "quantile(5d-1)",
];

/// Which of two errors is reported: the one of the weights or the sample, or the one of the
/// options. Columns: the return code, whether the previous estimates are there, and `r(N)`.
const ERROR_ORDER: &str = r#"
generate double half = 1.5
generate double none = 0
matrix EO = J(288, 3, .)
local row = 0
foreach c in "qreg" "version 12: qreg" "bsqreg" "_qreg" {
    local reps = cond("`c'" == "bsqreg", "reps(2)", "")
    foreach body in "y x [fw=half]" "y x [fw=half] in 1/1" "y x [fw=none]" "y x if x > 99" "y x in 1/1" "y x in 1/2" "y x in 1/3" "con x" {
        foreach o in "" "bogus" "level(5)" "wlsiter(0)" "vce(bogus)" "nolog log" "citype(bogus)" "level(5) bogus" "wlsiter(0) bogus" {
            quietly regress z x
            quietly summarize x in 1/7
            capture `c' `body', `o' `reps'
            local ++row
            matrix EO[`row', 1] = _rc
            matrix EO[`row', 2] = "`e(cmd)'" == "regress"
            matrix EO[`row', 3] = r(N)
        }
    }
}
"#;

/// The quantile and one less the level have 16 decimals in Stata, which the last bits show.
const BANDWIDTHS: &str = r#"
scalar levels = ""
foreach l in 10 12.5 22.22 33.3 41.07 50 57.13 66.67 68.27 75 80 85.01 90 92.5 95 97.5 99 99.5 99.9 99.99 {
    quietly qreg y x, level(`l')
    scalar levels = levels + string(e(bwidth), "%21x")
}
scalar quantiles = ""
foreach q in 14 14.3 15.7 21.9 23 28.5 29 33.33 35.1 44.4 55 56 57 58 64.1 66.67 70.1 78.9 .3 .57 .8425 {
    quietly qreg y x, quantile(`q')
    scalar quantiles = quantiles + string(e(q), "%21x")
}
"#;

#[test]
fn wave2c_m23_option_names_parity() {
    let mut script = format!(
        "{DATA}program define given\nargs k o\nlocal j = 0\n\
         foreach c in \"qreg\" \"version 12: qreg\" \"_qreg\" \"bsqreg\" {{\n\
         quietly regress z x\nquietly summarize x in 1/7\nset seed 1\n\
         local reps = cond(\"`c'\" == \"bsqreg\", \"reps(2)\", \"\")\n\
         capture `c' y x, `o' `reps'\n\
         matrix GR[`k', 1 + 4 * `j'] = _rc\n\
         matrix GR[`k', 2 + 4 * `j'] = cond(\"`e(cmd)'\" == \"regress\", 1, \"`e(cmd)'\" != \"\")\n\
         matrix GR[`k', 3 + 4 * `j'] = r(N)\nmatrix GR[`k', 4 + 4 * `j'] = r(level)\n\
         local ++j\n}}\nend\nmatrix GR = J({}, 16, .)\n",
        OPTIONS.len()
    );
    for (i, option) in OPTIONS.iter().enumerate() {
        writeln!(script, "given {} \"{option}\"", i + 1).unwrap();
    }
    // An error in `vce()` comes before the ones of the weights and the sample, the clash of `log`
    // and `nolog` after them.
    script.push_str(
        "matrix WR = J(20, 3, .)\nlocal row = 0\n\
         foreach o in \"vce(bogus)\" \"vce(iid)\" \"nolog log\" \"bogus\" {\n\
         foreach s in \"[pw=v]\" \"[aw=v]\" \"if x > 99\" \"in 1/2\" \"[pw=v] in 1/2\" {\n\
         quietly regress z x\nquietly summarize x in 1/7\nlocal ++row\n\
         capture qreg y x `s', `o'\nmatrix WR[`row', 1] = _rc\nmatrix WR[`row', 2] = r(N)\n\
         matrix WR[`row', 3] = \"`e(cmd)'\" == \"regress\"\n}\n}\n",
    );
    script.push_str(ERROR_ORDER);
    script.push_str(BANDWIDTHS);
    let case = DiffCase::new("wave2c_m23_option_names", script)
        .require_scalars(["levels", "quantiles"].map(scalar_key::scalar))
        .require_matrices(["GR", "WR", "EO"])
        .tolerances(1e-12, 1e-12);
    run(&case);
}

/// How many `level()`s a command takes, which one it shows, and the results of the variance step
/// that a refused one leaves in `r()`. A replay keeps the previous `r()` when it is refused.
/// Columns: the return code, whose estimates are there, `r(level)`, `r(bwidth)`, `r(sparsity)`,
/// `r(N)`, `r(mean)`, and how far `r(V)` is from `e(V)`.
const LEVELS: &str = r#"
matrix LV = J(364, 8, .)
local row = 0
foreach usual in 95 80 {
    set level `usual'
    foreach levels in "90" "90 70" "90 95" "90 80" "80 90" ". 90" "90 ." "80 90 95" "80 90 80" "80 90 ." "80 . 70" "90 95 95 95" "90 90 90" {
        local o ""
        foreach l of local levels {
            local o "`o' level(`=cond("`l'" == ".", "", "`l'")')"
        }
        foreach command in "qreg y x," "qreg y x, vce(robust)" "version 12: qreg y x," "bsqreg y x, reps(2)" "qreg y x, citype(xyz)" "qreg," "bsqreg," {
            foreach noise in "" "noisily" {
                quietly regress z x
                if "`command'" == "qreg," quietly qreg y x, quantile(.3)
                if "`command'" == "bsqreg," quietly bsqreg y x, reps(2)
                quietly summarize x in 1/7
                set seed 1
                capture `noise' `command' `o'
                local ++row
                matrix LV[`row', 1] = _rc
                matrix LV[`row', 2] = cond("`e(cmd)'" == "regress", 1, 2 + ("`e(cmd)'" == "bsqreg"))
                matrix LV[`row', 3] = r(level)
                matrix LV[`row', 4] = r(bwidth)
                matrix LV[`row', 5] = r(sparsity)
                matrix LV[`row', 6] = r(N)
                matrix LV[`row', 7] = r(mean)
                if "`r(bwmeth)'" == "hsheather" {
                    matrix R = r(V)
                    matrix V = e(V)
                    matrix LV[`row', 8] = mreldif(R, V)
                }
            }
        }
    }
}
set level 95
"#;

#[test]
fn wave2c_m23_repeated_levels_parity() {
    let case = DiffCase::new("wave2c_m23_repeated_levels", format!("{DATA}{LEVELS}"))
        .require_matrices(["LV"])
        .tolerances(1e-12, 1e-12);
    run(&case);
}

#[test]
fn wave2c_m23_return_codes_parity() {
    let mut script = format!(
        "{DATA}generate double flat = cond(g == 2, 3, y)\n\
         generate byte eight = 1 + mod(_n, 8)\nmatrix RC = J({}, 6, .)\n",
        RETURN_CODES.len()
    );
    for (i, (version, command, rc, own)) in RETURN_CODES.iter().enumerate() {
        let k = i + 1;
        let own = u8::from(*own);
        writeln!(
            script,
            "version 19\nquietly regress z x\nset seed 42\nversion {version}\n\
             capture noisily {command}\nmatrix RC[{k}, 1] = _rc\nmatrix RC[{k}, 2] = {rc}\n\
             matrix RC[{k}, 3] = cond(\"`e(depvar)'\" == \"z\", -1, regexm(\"`e(cmd)'\", \"qreg\"))\n\
             matrix RC[{k}, 4] = {own}"
        )
        .unwrap();
        if own == 1 {
            writeln!(
                script,
                "matrix RC[{k}, 5] = e(df_r)\nmatrix V = e(V)\nmatrix RC[{k}, 6] = trace(V)"
            )
            .unwrap();
        }
    }
    script.push_str(
        "mata: st_numscalar(\"bad\", sum(st_matrix(\"RC\")[., 1] :!= st_matrix(\"RC\")[., 2]) \
         + sum((st_matrix(\"RC\")[., 3] :== 1) :!= st_matrix(\"RC\")[., 4]))\nassert bad == 0\n",
    );
    script.push_str(LEFT_BEHIND);
    let case = DiffCase::new("wave2c_m23_return_codes", script)
        .require_scalars(["bad", "short", "intact"].map(scalar_key::scalar))
        .require_matrices(["RC", "left", "damaged"])
        .tolerances(1e-10, 1e-9);
    run(&case);
}

// =============================================================================================
// Vertices of weighted fits, and collapsed cells
// =============================================================================================

/// The return code, the coefficients, the variances, and the residual degrees of freedom in
/// integer data, for 25 seeds. In `cells`, one cell has a single outcome value.
const VERTICES: &str = r#"
clear all
set more off
program define vertices
    args name command n
    matrix `name' = J(25, 14, .)
    forvalues s = 1/25 {
        clear
        quietly set obs `n'
        set seed `s'
        generate double x = rnormal()
        generate byte ix = floor(5 * runiform())
        generate byte d = runiform() < .3
        generate byte g = 1 + floor(3 * runiform())
        generate int iy = floor(8 * runiform()) + ix
        generate int cells = cond(g == 2, 4, iy)
        generate byte w = 1 + floor(4 * runiform())
        generate double v = .1 + runiform()
        local q : word `=1 + mod(`s', 3)' of .5 .3 .8
        capture `command' quantile(`q')
        matrix `name'[`s', 1] = _rc
        if inlist(_rc, 0, 430) {
            matrix b = e(b)
            matrix V = e(V)
            forvalues j = 1/`=colsof(b)' {
                matrix `name'[`s', 2 * `j'] = b[1, `j']
                matrix `name'[`s', 2 * `j' + 1] = V[`j', `j']
            }
            matrix `name'[`s', 14] = e(df_r)
        }
    }
end
vertices v_fw "qreg iy ix [fw=w]," 30
vertices v_iw "qreg iy ix d [iw=v]," 40
vertices v_pw "qreg iy x d [pw=v]," 50
vertices v_factor "qreg iy i.g [iw=v]," 40
vertices r_cells "qreg cells i.g, vce(robust)" 60
vertices r_weighted "qreg cells i.g [pw=v]," 60
vertices r_slope "qreg cells i.g x, vce(robust)" 60
version 12
vertices o_cells "version 12: qreg iy ix d," 40
vertices o_factor "version 12: qreg iy x i.g," 50
"#;

#[test]
fn wave2c_m23_weighted_vertices_and_collapsed_cells_parity() {
    let case = DiffCase::new("wave2c_m23_weighted_vertices", VERTICES)
        .require_matrices([
            "v_fw",
            "v_iw",
            "v_pw",
            "v_factor",
            "r_cells",
            "r_weighted",
            "r_slope",
            "o_cells",
            "o_factor",
        ])
        .tolerances(1e-10, 1e-9);
    run(&case);
}

// =============================================================================================
// Order statistics
// =============================================================================================

const ORDER_STATISTICS: &str = r#"
clear all
set more off
matrix ranks = J(48, 9, .)
local row = 0
foreach n of numlist 30 40 41 74 99 100 {
    clear
    quietly set obs `n'
    set seed `n'
    generate double y = _n
    generate double x = rnormal()
    generate byte f = 1 + mod(_n, 3)
    foreach q of numlist .2 .25 .3 .5 .65 .7 .75 .8 {
        local ++row
        matrix ranks[`row', 1] = `n'
        quietly qreg y x, quantile(`q')
        matrix ranks[`row', 2] = e(q_v)
        matrix ranks[`row', 3] = e(r2_p)
        quietly qreg y x [fw=f], quantile(`q')
        matrix ranks[`row', 4] = e(q_v)
        matrix ranks[`row', 5] = e(r2_p)
        quietly _qreg y x, quantile(`q')
        matrix ranks[`row', 6] = r(q_v)
        matrix ranks[`row', 7] = r(sum_rdev)
        quietly bsqreg y x, quantile(`q') reps(2)
        matrix ranks[`row', 8] = e(q_v)
        matrix ranks[`row', 9] = e(sum_rdev)
    }
}
* `_qreg` uses analytic weights as shares, whatever their scale. A constant alone ends at a vertex.
matrix shares = J(24, 6, .)
local row = 0
foreach n in 10 11 {
    clear
    quietly set obs `n'
    generate double y = mod(_n * 3, `n')
    generate double x = mod(_n * 5, 7)
    generate double big = 10 * (1 + mod(_n, 3))
    generate double share = big / 1000
    foreach weight in "" "[aw=big]" "[aw=share]" {
        foreach q of numlist .2 .3 .5 .8 {
            local ++row
            quietly _qreg y `weight', quantile(`q')
            matrix b = e(b)
            matrix shares[`row', 1] = b[1, 1]
            matrix shares[`row', 2] = r(q_v)
            matrix shares[`row', 3] = r(sum_adev)
            matrix shares[`row', 4] = r(sum_rdev)
            quietly _qreg y x `weight', quantile(`q')
            matrix shares[`row', 5] = r(q_v)
            matrix shares[`row', 6] = r(sum_rdev)
        }
    }
}
"#;

#[test]
fn wave2c_m23_order_statistics_parity() {
    let case = DiffCase::new("wave2c_m23_order_statistics", ORDER_STATISTICS)
        .require_matrices(["ranks", "shares"])
        .tolerances(1e-10, 1e-9);
    run(&case);
}

/// A constant-only fit through 0 in the old version, and a cell of `bsqreg` around its fit: the
/// residuals next to the fit grow from 1e-13 on.
const ON_THE_FIT: &str = r#"
clear all
set more off
matrix on = J(3, 3, .)
local row = 0
foreach far in 1 1000 {
    clear
    quietly set obs 61
    generate double k = _n - 31
    generate double y = sign(k) * 10^((abs(k) / 2) - 15.5)
    quietly replace y = 0 if k == 0
    quietly replace y = `far' * sign(k) if abs(k) == 30
    local ++row
    version 12
    quietly qreg y
    version 19
    matrix V = e(V)
    matrix on[`row', 1] = V[1, 1] * (e(f_r)^2)
}
generate byte w = 1 + (abs(k) == 30)
version 12
quietly qreg y [fw=w]
version 19
matrix V = e(V)
matrix on[3, 1] = V[1, 1] * (e(f_r)^2)
matrix counts = J(20, 2, .)
local row = 0
foreach q in .3 .5 {
    foreach size in 1e-13 1e-12 1e-11 1e-10 2e-10 3e-10 4e-10 1e-9 1e-8 1e-7 {
        clear
        set seed 4
        quietly set obs 60
        generate byte g = 1 + (_n > 40)
        generate double y = 1000 + rnormal()
        quietly replace y = 2 + (`size' * (mod(_n, 5) - 2)) if g == 2
        set seed 5
        quietly bsqreg y i.g, reps(2) quantile(`q')
        local ++row
        matrix counts[`row', 1] = e(df_r)
        matrix counts[`row', 2] = e(rank)
    }
}
"#;

#[test]
fn wave2c_m23_rows_on_the_fit_parity() {
    let case = DiffCase::new("wave2c_m23_rows_on_the_fit", ON_THE_FIT)
        .require_matrices(["on", "counts"])
        .tolerances(1e-10, 1e-9);
    run(&case);
}

/// An observation counts as on the first fit when its residual is at most `1e-10` of its own
/// outcome. In `start`, that decides at which end of the interval of medians `qreg` stops: the
/// observation next to the mean has a residual of `.9 * t * |base|`. The other designs are tied.
const START_ORDER: &str = r#"
clear all
set more off
matrix start = J(56, 1, .)
local row = 0
foreach base in 0 .001 1 -7 100 {
    foreach spread in .001 1 1000 {
        foreach t in 5e-11 1.05e-10 1.2e-10 1e-8 {
            if `base' == 0 & `spread' < 1 continue
            clear
            quietly set obs 10
            generate double d = -5
            quietly replace d = .5 in 5
            quietly replace d = 4 in 6
            quietly replace d = 5 in 7/8
            quietly replace d = 5.5 in 9
            quietly replace d = 0 in 10
            generate double y = `base' + (`spread' * d)
            quietly replace y = `base' + (`t' * cond(`base' == 0, `spread', abs(`base'))) in 10
            quietly qreg y
            local ++row
            matrix start[`row', 1] = round((_b[_cons] - `base') / `spread', .01)
        }
    }
}
matrix small = J(60, 4, .)
local row = 0
forvalues s = 41/60 {
    clear
    quietly set obs 12
    local seed = 12000 + `s'
    set seed `seed'
    generate byte d = runiform() < .3
    generate byte e = runiform() < .5
    generate byte g = 1 + floor(3 * runiform())
    generate byte g2 = g == 2
    generate byte g3 = g == 3
    generate double x = round(rnormal(), .1)
    generate double y = floor(4 * runiform())
    generate double z = max(0, round(2 * rnormal() + d, .1))
    foreach model in "y g2 g3" "z d e" "z i.g" {
        local ++row
        capture quietly qreg `model'
        matrix small[`row', 1] = _rc
        if _rc == 0 {
            tokenize `e(basis)'
            forvalues j = 1/3 {
                if "``j''" != "" matrix small[`row', 1 + `j'] = ``j''
            }
        }
    }
}
matrix copies = J(24, 4, .)
local row = 0
foreach m in 1 2 {
    forvalues s = 1/12 {
        clear
        quietly set obs 61
        generate double z = mod(_n * 7, 11) - 5
        generate double copy = z + cond(_n > _N - `m', .01, 0)
        generate double e = mod(_n * 13, 17) / 8
        generate double y = (2 * z) + e
        set seed `s'
        bsample
        local ++row
        capture quietly qreg y z copy
        matrix copies[`row', 1] = _rc
        if _rc == 0 {
            tokenize `e(basis)'
            forvalues j = 1/3 {
                if "``j''" != "" matrix copies[`row', 1 + `j'] = ``j''
            }
        }
    }
}
"#;

#[test]
fn wave2c_m23_start_order_parity() {
    let case = DiffCase::new("wave2c_m23_start_order", START_ORDER)
        .require_matrices(["start", "small", "copies"])
        .tolerances(1e-12, 1e-12);
    run(&case);
}

/// The density of the old variance where an edge of its window falls on a rank or the window has
/// no width: sizes that are square numbers, with quantiles that are not exact in binary.
const WINDOWS: &str = r#"
clear all
set more off
matrix windows = J(210, 6, .)
local row = 0
foreach n in 9 16 25 36 49 64 100 {
    clear
    quietly set obs `n'
    set seed 31
    generate double x = rnormal()
    generate double y = x + rnormal()
    generate byte w = 1 + mod(_n, 3)
    foreach q in .1 .28 .3 .34 .55 .58 .7 .72 .9 .95 {
        foreach model in "y x" "y" "y x [fw=w]" {
            local ++row
            quietly version 12: qreg `model', quantile(`q')
            matrix V = e(V)
            matrix windows[`row', 1] = `n'
            matrix windows[`row', 2] = `q'
            matrix windows[`row', 3] = e(f_r)
            matrix windows[`row', 4] = e(df_r)
            matrix windows[`row', 5] = trace(V)
            matrix windows[`row', 6] = _b[_cons]
        }
    }
}
"#;

#[test]
fn wave2c_m23_density_windows_parity() {
    let case = DiffCase::new("wave2c_m23_density_windows", WINDOWS)
        .require_matrices(["windows"])
        .tolerances(1e-10, 1e-9);
    run(&case);
}

/// `vce(robust)` where the neighbouring quantiles of some cells coincide, so that the Hessian is
/// singular: which coefficients keep a variance, a tie that rounding decides. The sums differ
/// between dummies and factor-variable notation, which an omitted variable brings along.
const SINGULAR_HESSIANS: &str = r#"
clear all
set more off
matrix singular = J(288, 5, .)
local row = 0
forvalues s = 1/16 {
    clear
    local n : word `= 1 + mod(`s', 4)' of 40 63 100 24
    quietly set obs `n'
    set seed `= 400 + `s''
    local k = 3 + mod(`s', 3)
    generate byte g = 1 + floor(`k' * runiform())
    generate double y = round(rnormal(), `= cond(mod(`s', 2), .5, 1)')
    generate byte w = 1 + mod(_n, 3)
    generate double v = .3 + round(runiform(), .01)
    generate byte x = mod(_n, 5)
    generate byte c = 3
    quietly tabulate g, generate(d)
    drop d1
    foreach q in .25 .5 .9 {
        foreach model in "y d*" "y i.g" "y d* c" "y i.g x" "y d* [fw=w]" "y i.g [pw=v]" {
            local ++row
            capture quietly qreg `model', vce(robust) quantile(`q')
            matrix singular[`row', 1] = _rc
            if _rc continue
            matrix V = e(V)
            local zeros = 0
            forvalues j = 1/`= colsof(V)' {
                local zeros = (2 * `zeros') + (V[`j', `j'] == 0)
            }
            matrix singular[`row', 2] = `zeros'
            matrix singular[`row', 3] = trace(V)
            matrix singular[`row', 4] = e(rank)
            matrix singular[`row', 5] = e(bwidth)
        }
    }
}
"#;

#[test]
fn wave2c_m23_singular_hessians_parity() {
    let case = DiffCase::new("wave2c_m23_singular_hessians", SINGULAR_HESSIANS)
        .require_matrices(["singular"])
        .tolerances(1e-12, 1e-12);
    run(&case);
}

/// `bsqreg` whose fit to the sample does not converge leaves the results of an old `qreg`.
/// `cells`: `e(beta)` of that `qreg` where a cell of the interaction is empty.
const NOT_CONVERGED: &str = r#"
clear all
set more off
program define tied
    args n s
    clear
    quietly set obs `n'
    set seed `= 5000 + `s''
    generate byte g = 1 + floor(3 * runiform())
    generate byte d = runiform() < 0.4
    generate int y = floor(3 * runiform())
    generate double x = rnormal()
    generate byte g2 = g == 2
    generate byte g3 = g == 3
    generate byte d2 = 2 * d
end
matrix left = J(90, 17, .)
local row = 0
foreach n in 20 35 {
    forvalues s = 1/12 {
        tied `n' `s'
        foreach q in .25 .75 {
            local j = 0
            foreach model in "d g2 g3" "d i.g" "d g2 g3 d2" "i.g if _n > 2" {
                local ++j
                local base : subinstr local model " d2" " o.d2"
                capture version 12: qreg y `base', quantile(`q')
                if _rc != 430 continue
                quietly regress y x
                capture bsqreg y `model', quantile(`q') reps(2) level(90)
                local rc = _rc
                local ++row
                matrix left[`row', 1] = (`n', `s', `q', `j', `rc', e(convcode), e(f_r), e(rank))
                matrix left[`row', 9] = (e(df_r), e(df_m), e(sum_w), e(r2_p), e(q_v))
                matrix V = e(V)
                matrix b = e(b)
                matrix beta = e(beta)
                matrix left[`row', 14] = (trace(V), b[1, 2], beta[1, 2], colsof(b) + r(level))
                scalar text`row' = "`e(cmd)' `e(marginsprop)' `e(marginsnotok)' `e(basis)'"
            }
        }
    }
}
scalar fits = `row'
matrix cells = J(18, 7, .)
local row = 0
foreach s in 38 46 51 55 17 19 {
    tied 20 `s'
    quietly replace x = 0 if g == 1 & mod(`s', 2)
    foreach model in "i.g#c.d" "c.x##i.g" "x g2 o.g3" {
        local ++row
        capture version 12: qreg y `model'
        matrix beta = e(beta)
        matrix cells[`row', 1] = beta
    }
}
"#;

#[test]
fn wave2c_m23_unconverged_bootstrap_parity() {
    let texts = (1..=40).map(|k| scalar_key::scalar(&format!("text{k}")));
    let case = DiffCase::new("wave2c_m23_unconverged_bootstrap", NOT_CONVERGED)
        .require_scalars(texts.chain([scalar_key::scalar("fits")]))
        .require_matrices(["left", "cells"])
        .tolerances(1e-10, 1e-8);
    run(&case);
}

/// `(data, model and options)` of `bsqreg`. A resample counts when the same coefficients as in the
/// sample are nonzero, whichever step leaves a regressor out.
const RESAMPLED: &[(&str, &str)] = &[
    // Only the linear program finds `copy` collinear with `z`, in the sample or in resamples.
    ("near", "y z copy i.g, reps(20)"),
    ("near", "y z copy dup, reps(15)"),
    ("near", "y z wide i.g, reps(20)"),
    ("near", "y z wide, reps(20)"),
    // The observation that tells `z` from `last` is missing from a third of the resamples.
    ("near", "y z last i.g, reps(20)"),
    ("near", "y z last, reps(20)"),
    ("near", "y last z i.g, reps(20) quantile(.25)"),
    ("offset", "y x i.g, reps(2)"),
    ("offset", "y x i.g, reps(20)"),
    ("offset", "y x x2 i.g, reps(10)"),
    // The linear program leaves `t` out of most resamples, but only next to an earlier `cube`.
    ("trend", "y t cube, reps(10)"),
    ("trend", "y cube t, reps(10)"),
    ("trend", "y z cube t, reps(10)"),
];

#[test]
fn wave2c_m23_resamples_with_near_copies_parity() {
    let mut script = String::from(
        "clear all\nset more off\nprogram define near\nclear\nquietly set obs 30\n\
         generate double z = mod(_n * 7, 11) - 5\n\
         generate double copy = z + cond(_n == 30, .00125, 0)\n\
         generate double wide = z + cond(_n >= 29, .01, 0)\n\
         generate double last = z + cond(_n == 30, 1, 0)\n\
         generate byte g = 1 + mod(_n, 3)\ngenerate double dup = 2 * z\n\
         generate double y = (2 * z) + cond(_n == 30, 3, -1)\n\
         quietly replace y = y + (.1 * mod(_n, 5))\nend\n\
         program define offset\nclear\nquietly set obs 40\nset seed 7\n\
         generate double z = rnormal()\ngenerate double x = 30000 + z\n\
         generate double x2 = x^2\ngenerate double e = rnormal()\n\
         generate byte g = 1 + mod(_n, 3)\ngenerate double y = (2 * z) + e\nend\n\
         program define trend\nclear\nquietly set obs 70\nset seed 77\n\
         generate double t = 1150 + mod(_n, 25)\ngenerate double cube = t^3\n\
         generate double e = rnormal()\ngenerate double z = rnormal()\n\
         generate double y = (.1 * (t - 1150)) + e\nend\n",
    );
    let mut matrices = Vec::new();
    for (i, (data, command)) in RESAMPLED.iter().enumerate() {
        let k = i + 1;
        writeln!(
            script,
            "{data}\nset seed 42\nquietly bsqreg {command}\nmatrix b{k} = e(b)\nmatrix V{k} = e(V)"
        )
        .unwrap();
        matrices.extend(["b", "V"].map(|n| format!("{n}{k}")));
    }
    // How many draws the replacements took.
    script.push_str("scalar next = runiform()\n");
    let case = DiffCase::new("wave2c_m23_resamples", script)
        .require_scalars([scalar_key::scalar("next")])
        .require_matrices(matrices)
        .tolerances(1e-9, 1e-7);
    run(&case);
}

/// A regressor that is listed twice counts as an omitted one: the products behind the variance are
/// not rounded as in a plain list, which decides about pivots. Columns: the return code, the next
/// draw, `e(df_r)`, `e(rank)`, and up to five coefficients and variances.
const LISTED_TWICE: &str = r#"
clear all
set more off
matrix LT = J(576, 14, .)
local row = 0
forvalues s = 1/12 {
    clear
    set seed `= 700 + `s''
    local n : word `= 1 + mod(`s', 4)' of 24 30 40 63
    quietly set obs `n'
    generate double u = runiform()
    generate byte g = 1 + floor(3 * u)
    generate double e = rnormal()
    generate double z = mod(_n * 7, 11) - 5
    generate double x = mod(_n * 13, 17) - 8
    generate double y = (2 * z) + e
    generate double ty = round(e, `= cond(mod(`s', 2), .5, 1)')
    generate byte d2 = g == 2
    generate byte d3 = g == 3
    generate byte w = 1 + mod(_n, 3)
    generate double con = 5
    foreach m in "y x x z" "y x o.x z" "y x z x" "ty d2 d3 d2" "ty d3 o.d3 d2" "ty x x" "con x x" "con x" "ty x x [fw=w]" "ty d2 d2 d3 [fw=w]" "y x x z if g != 2" "y d2 d2 z" {
        foreach c in "qreg" "robust" "bsqreg" "version 12: qreg" {
            local ++row
            if "`c'" == "bsqreg" & strpos("`m'", "[") continue
            local command = cond("`c'" == "robust", "qreg", "`c'")
            local o "quantile(.3)"
            if "`c'" == "robust" local o "`o' vce(robust)"
            if "`c'" == "bsqreg" local o "`o' reps(3)"
            set seed 42
            quietly regress x z
            capture quietly `command' `m', `o'
            local rc = _rc
            matrix LT[`row', 1] = `rc'
            matrix LT[`row', 2] = runiform()
            if `rc' continue
            matrix LT[`row', 3] = e(df_r)
            matrix LT[`row', 4] = e(rank)
            matrix b = e(b)
            matrix V = e(V)
            forvalues j = 1/`= colsof(b)' {
                matrix LT[`row', 4 + `j'] = b[1, `j']
                matrix LT[`row', 9 + `j'] = V[`j', `j']
            }
        }
    }
}
"#;

#[test]
fn wave2c_m23_regressors_listed_twice_parity() {
    let case = DiffCase::new("wave2c_m23_listed_twice", LISTED_TWICE)
        .require_matrices(["LT"])
        .tolerances(1e-9, 1e-8);
    run(&case);
}
