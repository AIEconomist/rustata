//! Clean-room synthetic differential parity tests: `bsqreg`,
//! and the quantile-regression simplex it shares with `qreg` and `_qreg`.
//!
//! - Return codes of the options, the sample checks, and replay; which estimates survive an
//!   error, and where the random-number generator stands afterwards.
//! - `e()`, `r(table)`, and the postestimation commands.
//! - Which resamples are replaced by the next draw.
//! - The vertex, the basis, and the convergence of the fit in integer data, where many bases are
//!   optimal; in several hundred rows also where rows with the same values tie.
//! - `qreg`: `c(level)`, display options, and what a fit that did not converge leaves behind.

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
        .unwrap_or_else(|e| panic!("wave2c_m22 parity failed for {}: {e:?}", case.case_id));
}

const DATA: &str = r#"
clear all
set more off
set seed 11
set obs 40
generate double x = round(rnormal(), .01)
generate double z = round(rnormal(), .01)
generate double y = round(1 + x + rnormal(), .01)
generate g = 1 + mod(_n, 2)
generate h = 1 + mod(_n, 3)
generate x2 = 2 * x
generate con = 5
generate neg = _n - 5
generate double ym = cond(_n < 4, ., y)
generate empty = .
generate str1 s = "a"
generate t = _n
tsset t
"#;

// =============================================================================================
// Return codes
// =============================================================================================

/// A command, its return code, and the estimates it leaves behind: its own, those of the
/// `regress` before it, those of the `qreg` it starts with, or none.
#[derive(Clone, Copy)]
enum Left {
    Own,
    Regress,
    Qreg,
    Nothing,
}
use Left::{Nothing, Own, Qreg, Regress};

/// What follows `bsqreg`.
const COMMAND_RC: &[(&str, i32, Left)] = &[
    ("", 301, Regress),
    (", reps(5)", 301, Regress),
    ("if x > 0", 100, Regress),
    ("in 1/5, level(90)", 100, Regress),
    ("[fw=g]", 100, Regress),
    ("y x", 0, Own),
    ("y", 0, Own),
    ("y (x), reps(3)", 0, Own),
    ("c.y x, reps(3)", 0, Own),
    ("y x-z, reps(3)", 0, Own),
    ("y con x, reps(3)", 0, Own),
    ("y x x2, reps(3)", 0, Own),
    ("ym x, reps(3)", 0, Own),
    ("y nope, reps(3)", 111, Regress),
    ("nope x, reps(3)", 111, Regress),
    ("s x, reps(3)", 109, Regress),
    ("y s, reps(3)", 109, Regress),
    ("s x, bogus", 109, Regress),
    ("s nope, bogus", 111, Regress),
    ("y L.x, reps(3)", 101, Regress),
    ("y L.x, bogus", 101, Regress),
    ("L.y x, reps(3)", 101, Regress),
    // Weights are refused, after unknown variables and before options.
    ("y x [fw=g], reps(3)", 101, Regress),
    ("y x [pw=g], reps(3)", 101, Regress),
    ("y x [g], bogus", 101, Regress),
    ("nope x [fw=g], reps(3)", 111, Regress),
    ("y nope, bogus", 111, Regress),
    ("y x if nope == 1, bogus", 111, Regress),
    // The sample.
    ("y x if g > 5, reps(3)", 2000, Nothing),
    ("y empty, reps(3)", 2000, Nothing),
    ("y i.neg, reps(3)", 452, Nothing),
    ("y i.neg, bogus", 198, Regress),
    ("y x in 1/2, reps(3)", 2001, Nothing),
    ("y in 1/2, reps(3)", 2001, Nothing),
    ("y x in 1/3, reps(3)", 0, Own),
    ("y x if g > 5, reps(1)", 198, Regress),
    ("y x in 50/60, reps(3)", 198, Regress),
    ("y x if, reps(3)", 198, Regress),
    // The fit to the sample does not converge: an exact fit.
    ("y y, reps(3)", 430, Qreg),
    ("con x, reps(3)", 430, Qreg),
];

/// Options of `bsqreg y x`.
const OPTION_RC: &[(&str, i32, Left)] = &[
    ("reps(2)", 0, Own),
    ("r(3)", 0, Own),
    ("reps(1e1)", 0, Own),
    ("reps( 4 )", 0, Own),
    ("reps(1)", 198, Regress),
    ("reps(-5)", 198, Regress),
    ("reps(2.5)", 198, Regress),
    ("reps(2+2)", 198, Regress),
    ("reps()", 198, Regress),
    ("reps(.)", 198, Regress),
    ("reps(2147483648)", 198, Regress),
    ("reps(3) reps(3)", 198, Regress),
    ("q(25) reps(3)", 0, Own),
    ("quant(.25) reps(3)", 0, Own),
    ("q(1) reps(3)", 0, Own),
    ("q(99.9) reps(3)", 0, Own),
    ("q(.0001) reps(3)", 0, Own),
    ("q(0)", 198, Regress),
    ("q(100)", 198, Regress),
    ("q(-1)", 198, Regress),
    ("q(.25 .5)", 198, Regress),
    ("q(1/4)", 198, Regress),
    ("q()", 198, Regress),
    ("q(.)", 198, Regress),
    ("q(.5) q(.5)", 198, Regress),
    ("wls(3) reps(3)", 0, Own),
    ("wl(3) reps(3)", 198, Regress),
    ("wlsiter(1.5)", 198, Regress),
    ("wlsiter()", 198, Regress),
    ("wlsiter(1) wlsiter(1)", 198, Regress),
    // The bound of `wlsiter()` is checked after the previous estimates are gone.
    ("wlsiter(0) reps(3)", 198, Nothing),
    ("wlsiter(-1) reps(3)", 198, Nothing),
    ("dots reps(3)", 0, Own),
    ("do reps(3)", 0, Own),
    ("nodots reps(3)", 0, Own),
    ("nodo reps(3)", 0, Own),
    ("nod reps(3)", 198, Regress),
    ("dots(2) reps(3)", 198, Regress),
    ("dots nodots reps(3)", 198, Regress),
    ("level(90) reps(3)", 0, Own),
    ("l(99.99) reps(3)", 0, Own),
    ("level() reps(3)", 0, Own),
    ("level(5)", 198, Regress),
    ("level(99.995)", 198, Regress),
    ("level(abc)", 198, Regress),
    // The coefficient table refuses a second `level()` when the results are in place.
    ("level(90) level(80) reps(3)", 198, Own),
    ("coeflegend reps(3)", 0, Own),
    (
        "cformat(%9.3f) sformat(%5.2f) pformat(%5.2f) reps(3)",
        0,
        Own,
    ),
    ("cformat(abc)", 7, Regress),
    ("cformat(%9.2f) cformat(%9.2f)", 198, Regress),
    ("noci nopvalues", 198, Regress),
    ("nopvalues reps(3)", 0, Own),
    ("vsquish noemptycells noomitted nolstretch reps(3)", 0, Own),
    ("baselevels allbaselevels reps(3)", 0, Own),
    ("fvwrap(1) fvwrapon(word) nofvlabel reps(3)", 0, Own),
    ("fvwrap(-1)", 198, Regress),
    ("fvwrapon(abc)", 198, Regress),
    ("citype(xyz) reps(3)", 198, Own),
    ("log", 198, Regress),
    ("nolog", 198, Regress),
    ("iterate(5)", 198, Regress),
    ("vce(robust)", 198, Regress),
    ("seed(3)", 198, Regress),
    ("noconstant", 198, Regress),
    ("noheader", 198, Regress),
    ("notable", 198, Regress),
    ("eform", 198, Regress),
    ("REPS(3)", 198, Regress),
    ("bogus", 198, Regress),
];

/// Replay after `bsqreg y x, reps(3) level(80)`, and what is then in `r(level)` (0: nothing).
const REPLAY_RC: &[(&str, i32, f64)] = &[
    ("bsqreg", 0, 95.0),
    ("bsqreg, level(90)", 0, 90.0),
    ("bsqreg, coeflegend", 0, 95.0),
    ("bsqreg if x > 0", 100, 0.0),
    ("bsqreg, level(5)", 198, 0.0),
    ("bsqreg, level(90) level(80)", 198, 0.0),
    ("bsqreg, citype(xyz)", 198, 0.0),
    ("bsqreg, reps(3)", 198, 0.0),
    ("bsqreg, quantile(.5)", 198, 0.0),
    ("bsqreg, nodots", 198, 0.0),
    ("bsqreg, bogus", 198, 0.0),
    ("qreg", 301, 0.0),
    ("qreg, level(90)", 301, 0.0),
];

#[test]
fn wave2c_m22_bsqreg_return_codes_parity() {
    let own = COMMAND_RC
        .iter()
        .map(|&(c, rc, left)| (format!("bsqreg {c}"), rc, left));
    let options = OPTION_RC
        .iter()
        .map(|&(o, rc, left)| (format!("bsqreg y x, {o}"), rc, left));
    let commands: Vec<_> = own.chain(options).collect();
    let mut script = format!("{DATA}matrix RC = J({}, 6, .)\n", commands.len());
    for (i, (command, rc, left)) in commands.iter().enumerate() {
        let k = i + 1;
        let left = match left {
            Own => "bsqreg",
            Regress => "regress",
            Qreg => "qreg",
            Nothing => "",
        };
        writeln!(
            script,
            "quietly regress z x\nset seed 42\ncapture noisily {command}\n\
             matrix RC[{k}, 1] = _rc\nmatrix RC[{k}, 2] = {rc}\nmatrix RC[{k}, 6] = r(level)\n\
             matrix RC[{k}, 3] = \"`e(cmd)'\" == \"{left}\"\nquietly count if e(sample)\n\
             matrix RC[{k}, 4] = r(N)\nmatrix RC[{k}, 5] = runiform()"
        )
        .unwrap();
    }
    writeln!(script, "quietly bsqreg y x, reps(3) level(80)").unwrap();
    writeln!(script, "matrix RP = J({}, 4, .)", REPLAY_RC.len()).unwrap();
    for (i, (command, rc, level)) in REPLAY_RC.iter().enumerate() {
        let k = i + 1;
        writeln!(
            script,
            "quietly summarize x\ncapture noisily {command}\nmatrix RP[{k}, 1] = _rc\n\
             matrix RP[{k}, 2] = {rc}\nmatrix RP[{k}, 3] = r(level)\n\
             matrix RP[{k}, 4] = {level}"
        )
        .unwrap();
    }
    script.push_str(
        "mata: st_numscalar(\"bad\", sum(st_matrix(\"RC\")[., 1] :!= st_matrix(\"RC\")[., 2]) \
         + sum(st_matrix(\"RC\")[., 3] :!= 1))\n\
         mata: st_numscalar(\"badreplay\", sum(st_matrix(\"RP\")[., 1] :!= st_matrix(\"RP\")[., 2]) \
         + sum(editmissing(st_matrix(\"RP\")[., 3], 0) :!= st_matrix(\"RP\")[., 4]))\n\
         assert bad == 0 & badreplay == 0\n",
    );
    let case = DiffCase::new("wave2c_m22_bsqreg_return_codes", script)
        .require_scalars(["bad", "badreplay"].map(scalar_key::scalar))
        .require_matrices(["RC", "RP"]);
    run(&case);
}

// =============================================================================================
// Results
// =============================================================================================

/// What a model leaves in `e()` and `r()`, and the next uniform.
const KEEP: &str = r#"
program define keepall
    args k
    scalar next`k' = runiform()
    scalar level`k' = r(level)
    matrix T`k' = r(table)
    matrix b`k' = e(b)
    matrix V`k' = e(V)
    foreach s in N df_r q q_v sum_rdev sum_adev convcode r2_p rank reps {
        scalar `s'`k' = e(`s')
    }
    foreach m in cmd cmdline depvar predict properties marginsnotok {
        scalar `m'`k' = "`e(`m')'"
    }
    scalar names`k' = "`: colfullnames e(b)'"
    scalar seeded`k' = "`e(seed)'" == "$start"
    local s : e(scalars)
    local m : e(macros)
    scalar slist`k' = "`: list sort s'"
    scalar mlist`k' = "`: list sort m'"
end
program define model
    gettoken k 0 : 0
    set seed 42
    global start = c(rngstate)
    quietly `0'
    keepall `k'
end
"#;

const MODELS: &[&str] = &[
    "bsqreg y x",
    "bsqreg y x z, quantile(.25) reps(12) level(90)",
    "bsqreg y x z, quantile(90) reps(7) wlsiter(4)",
    "bsqreg y, reps(6) quantile(.3)",
    "bsqreg ym x if g == 1 | _n > 20, reps(5)",
    "bsqreg y c.x##i.h, reps(8)",
    "bsqreg y z x2 x i.g, reps(9)",
    "bsqreg y ib2.h c.x#c.x, reps(5) quantile(.6)",
    "bysort g (t): bsqreg y x, reps(4)",
    "xi: bsqreg y x i.h, reps(5)",
];
const MORE_MODELS: &[&str] = &[
    // `e(rank)` counts the pivots of `e(V)` that are more than noise.
    "bsqreg tiny x, reps(6)",
    // A cell with as many rows as coefficients: they do not count in `e(df_r)`.
    "bsqreg y c.x##ib3.pair, reps(6)",
    // Enough rows for the resamples to be fitted in parallel.
    "bsqreg score age i.g##i.h, reps(25) quantile(.25)",
];
const MORE_DATA: &str = "
generate double tiny = y * 1e-17
generate byte pair = cond(_n < 3, 1, 1 + g)
set obs 900
replace g = 1 + mod(_n, 2)
replace h = 1 + floor(3 * runiform())
generate int age = 18 + floor(50 * runiform())
generate int score = round(50 + 4 * h + 10 * rnormal())
";

#[test]
fn wave2c_m22_bsqreg_results_parity() {
    results("wave2c_m22_bsqreg_results", "", MODELS);
}

#[test]
fn wave2c_m22_bsqreg_more_results_parity() {
    results("wave2c_m22_bsqreg_more_results", MORE_DATA, MORE_MODELS);
}

fn results(case_id: &str, more_data: &str, models: &[&str]) {
    let mut script = format!("{DATA}{more_data}{KEEP}");
    let mut scalars = Vec::new();
    let mut matrices = Vec::new();
    for (i, model) in models.iter().enumerate() {
        let k = i + 1;
        writeln!(script, "model {k} {model}").unwrap();
        let names = [
            "next",
            "level",
            "N",
            "df_r",
            "q",
            "q_v",
            "sum_rdev",
            "sum_adev",
            "convcode",
            "r2_p",
            "rank",
            "reps",
            "cmd",
            "cmdline",
            "depvar",
            "predict",
            "properties",
            "marginsnotok",
            "names",
            "seeded",
            "slist",
            "mlist",
        ];
        scalars.extend(names.map(|n| scalar_key::scalar(&format!("{n}{k}"))));
        matrices.extend(["T", "b", "V"].map(|n| format!("{n}{k}")));
    }
    let case = DiffCase::new(case_id, script)
        .require_scalars(scalars)
        .require_matrices(matrices)
        .tolerances(1e-10, 1e-9);
    run(&case);
}

const AFTER: &str = r#"
set seed 3
quietly bsqreg y x i.h in 1/35, reps(10) quantile(.4)
predict double p_default
predict double p_xb, xb
predict double p_res, residuals
predict double p_se, stdp
predict double p_in if e(sample), xb
quietly test x 2.h
matrix m_test = (r(F), r(p), r(df), r(df_r))
quietly lincom x + 3.h
matrix m_lincom = (r(estimate), r(se), r(p), r(lb), r(ub))
quietly nlcom exp(_b[x])
matrix m_nlcom = r(table)
quietly estat vce
matrix m_vce = r(V)
matrix m_rc = J(5, 1, .)
local i = 0
foreach o in stddp score cooksd pr nope {
    local ++i
    capture noisily predict double bad`i', `o'
    matrix m_rc[`i', 1] = _rc
}
estimates store first
quietly bsqreg y z, reps(3)
quietly estimates restore first
quietly bsqreg, level(80)
matrix m_replay = r(table)
* The state in e(seed) repeats the replications.
matrix V0 = e(V)
local state "`e(seed)'"
set rngstate `state'
quietly bsqreg y x i.h in 1/35, reps(10) quantile(.4)
matrix V1 = e(V)
scalar again = mreldif(V0, V1)
* The replications are fits of `qreg` to resamples of `bsample`.
matrix R = J(4, 2, .)
set seed 9
quietly bsqreg y x, reps(4)
matrix V = e(V)
scalar u1 = runiform()
set seed 9
forvalues r = 1/4 {
    preserve
    bsample
    quietly qreg y x
    matrix R[`r', 1] = e(b)
    restore
}
scalar u2 = runiform()
mata: st_numscalar("byhand", mreldif(variance(st_matrix("R")), st_matrix("V")))
mata: st_numscalar("same", st_numscalar("byhand") < 1e-10 & st_numscalar("again") == 0)
set seed 9
quietly bootstrap _b, reps(4): bsqreg y x, reps(2)
matrix m_nested = e(V)
drop x2 con neg ym empty s t
"#;

#[test]
fn wave2c_m22_bsqreg_postestimation_parity() {
    let script = format!("{DATA}{AFTER}");
    let case = DiffCase::new("wave2c_m22_bsqreg_postestimation", script)
        .require_scalars(["again", "u1", "u2", "same"].map(scalar_key::scalar))
        .require_matrices([
            "m_test", "m_lincom", "m_nlcom", "m_vce", "m_rc", "m_replay", "m_nested", "V0", "R",
        ])
        .compare_dataset(true)
        .tolerances(1e-9, 1e-8);
    run(&case);
}

// =============================================================================================
// Resamples and vertices
// =============================================================================================

/// For 12 seeds and each design, the diagonal of `e(V)` and the next uniform: it tells how many
/// resamples were drawn. In most designs some are replaced, because a dummy is constant, a cell
/// is empty, or a coefficient is zero.
const RESAMPLES: &str = r#"
clear all
set more off
set seed 5
set obs 61
generate double x = round(rnormal(), .01)
generate double y = round(1 + x + rnormal(), .01)
generate byte rare = _n <= 3
generate byte half = runiform() < .5
generate byte cell = 1 + (_n > 4) + (_n > 30)
generate int count = floor(4 * runiform()) * (runiform() < .7)
generate int score = floor(9 * runiform()) + 3 * half
program define draws
    args name model q
    local p : word count `model'
    matrix `name' = J(12, `p' + 1, .)
    forvalues s = 1/12 {
        set seed `s'
        quietly bsqreg `model', reps(4) quantile(`q')
        matrix V = e(V)
        forvalues j = 1/`=`p' - 1' {
            matrix `name'[`s', `j'] = V[`j', `j']
        }
        matrix `name'[`s', `p'] = el(e(V), colsof(e(V)), colsof(e(V)))
        matrix `name'[`s', `p' + 1] = runiform()
    }
end
draws d_rare "y rare" .5
draws d_rarex "y x rare" .25
draws d_cell "y i.cell" .5
draws d_cellx "y x i.cell" .75
draws d_zero "count half" .5
draws d_high "count half" .8
draws d_slope "score half" .9
draws d_noise "score x half" .5
draws d_mixed "score c.x##i.half" .5
"#;

#[test]
fn wave2c_m22_bsqreg_replaced_resamples_parity() {
    let case = DiffCase::new("wave2c_m22_bsqreg_replaced_resamples", RESAMPLES)
        .require_matrices([
            "d_rare", "d_rarex", "d_cell", "d_cellx", "d_zero", "d_high", "d_slope", "d_noise",
            "d_mixed",
        ])
        .tolerances(1e-10, 1e-9);
    run(&case);
}

/// `qreg` and `_qreg` over data with many optimal vertices (integers, or a few observations in
/// each cell, on ordinary and extreme scales): the return code and the coefficients.
const VERTICES: &str = r#"
clear all
set more off
program define vertices
    args name cmd option model n
    matrix `name' = J(30, 11, .)
    forvalues s = 1/30 {
        clear
        quietly set obs `n'
        set seed `s'
        generate double x = rnormal()
        generate byte ix = floor(5 * runiform())
        generate byte iz = floor(12 * runiform())
        generate byte d = runiform() < .3
        generate int iy = floor(8 * runiform()) + ix
        generate int hy = 100 * floor(1 + 20 * runiform())
        generate byte g = 1 + floor(3 * runiform())
        generate double tiny = round(rnormal() + d, .01) * 1e-7
        generate double far = round(rnormal() + d, .01) + 1e6
        local q : word `=1 + mod(`s', 3)' of .5 .25 .8
        capture `cmd' `model', `option'(`q')
        matrix `name'[`s', 1] = _rc
        if inlist(_rc, 0, 430) {
            matrix b = e(b)
            forvalues j = 1/`=colsof(b)' {
                matrix `name'[`s', 1 + `j'] = b[1, `j']
            }
            if "`cmd'" == "qreg" matrix `name'[`s', 11] = e(convcode)
            else matrix `name'[`s', 11] = r(convcode)
        }
    }
end
vertices v_cells qreg quantile "iy d" 24
vertices v_steps qreg quantile "iy ix iz" 40
vertices v_mixed qreg quantile "iy x d" 50
vertices v_hundreds qreg quantile "hy ix d" 80
vertices v_large qreg quantile "iy x iz d" 300
vertices v_few qreg quantile "iy x d" 9
vertices v_factor qreg quantile "iy i.g" 14
vertices v_factors qreg quantile "iy x i.g i.d" 25
vertices v_products qreg quantile "iy i.d##c.x" 14
vertices v_tiny qreg quantile "tiny i.g" 12
vertices v_far qreg quantile "far x d" 12
vertices u_cells _qreg quant "iy d" 24
vertices u_steps _qreg quant "iy ix iz" 40
vertices u_mixed _qreg quant "iy x d" 50
vertices u_large _qreg quant "iy x iz d" 300
"#;

#[test]
fn wave2c_m22_qreg_vertices_in_integer_data_parity() {
    let case = DiffCase::new("wave2c_m22_qreg_vertices", VERTICES)
        .require_matrices([
            "v_cells",
            "v_steps",
            "v_mixed",
            "v_hundreds",
            "v_large",
            "v_few",
            "v_factor",
            "v_factors",
            "v_products",
            "v_tiny",
            "v_far",
            "u_cells",
            "u_steps",
            "u_mixed",
            "u_large",
        ])
        .tolerances(1e-11, 1e-11);
    run(&case);
}

/// Integer outcomes in 200 and 800 rows: coefficients and basis. Many rows share a breakpoint, so
/// the basis depends on the order in which the ratio test meets them.
const TIES: &str = r#"
clear all
set more off
program define ties
    args name cmd option model
    matrix `name' = J(18, 25, .)
    local i = 0
    foreach n in 200 800 {
        foreach q in .5 .25 .75 {
            forvalues s = 1/3 {
                local ++i
                clear
                quietly set obs `n'
                set seed `s'
                generate byte female = runiform() < .5
                generate byte region = 1 + floor(5 * runiform())
                generate int age = 18 + floor(50 * runiform())
                generate int score = round(50 + 4 * region + 10 * rnormal())
                `cmd' `model', `option'(`q')
                matrix b = e(b)
                local basis = cond("`cmd'" == "qreg", "`e(basis)'", "`r(basis)'")
                forvalues j = 1/`=colsof(b)' {
                    matrix `name'[`i', `j'] = b[1, `j']
                }
                local j = 14
                foreach row of local basis {
                    matrix `name'[`i', `++j'] = `row'
                }
            }
        }
    }
end
quietly ties t_cells qreg quantile "score i.region i.female"
quietly ties t_mixed qreg quantile "score female age i.region"
quietly ties t_slopes qreg quantile "score i.region##c.age"
quietly ties p_cells _qreg quant "score i.region i.female"
quietly ties p_mixed _qreg quant "score female age i.region"
"#;

#[test]
fn wave2c_m22_qreg_tied_rows_parity() {
    let case = DiffCase::new("wave2c_m22_qreg_tied_rows", TIES)
        .require_matrices(["t_cells", "t_mixed", "t_slopes", "p_cells", "p_mixed"])
        .tolerances(1e-11, 1e-11);
    run(&case);
}

/// `c(level)` also sets the bandwidth of `qreg`. The fit of `bsqreg` to a sample that `y` fits
/// exactly leaves the results of `qreg` with a zero `e(V)`.
const STATE: &str = r#"
set level 80
matrix L = J(4, 4, .)
local i = 0
foreach o in "" "level(90)" "vce(robust)" "quantile(.3) noci baselevels" {
    quietly qreg y x, `o'
    local ++i
    matrix L[`i', 1] = (e(bwidth), el(e(V), 1, 1), r(level))
    quietly qreg
    matrix L[`i', 4] = r(level)
}
matrix Q = J(14, 3, .)
local i = 0
foreach o in "vsquish" "nopvalues cformat(%9.3f)" "coeflegend" "allbaselevels noomitted" "citype(normal)" "citype(xyz)" "cformat(abc)" "level(90) level(70)" "nodots" "noheader" "notable" {
    quietly regress z x
    capture qreg y x, `o'
    local ++i
    matrix Q[`i', 1] = (_rc, r(level), "`e(cmd)'" == "qreg")
}
foreach c in "_qreg y x, bogus" "_qreg y x [pw=g], bogus" "_qreg y nope, bogus" {
    capture `c'
    local ++i
    matrix Q[`i', 1] = _rc
}
set level 95
capture bsqreg y y, reps(3) quantile(.4) level(90)
matrix F = J(9, 2, .)
matrix F[1, 1] = (_rc, r(level))
matrix fT = r(table)
matrix fb = e(b)
matrix fV = e(V)
foreach m in cmd properties marginsnotok vce {
    scalar f_`m' = "`e(`m')'"
}
local line "`e(cmdline)'"
scalar f_cmdline = strtrim(substr("`line'", strpos("`line'", ","), .))
foreach s in N df_r q convcode f_r sum_adev {
    scalar f_`s' = e(`s')
}
local i = 1
foreach c in "predict double p_xb, xb" "predict double p_res, residuals" "predict double p_se, stdp" "lincom y" "estat vce" "estimates store bad" "qreg, level(80)" "bsqreg" {
    capture `c'
    local ++i
    matrix F[`i', 1] = _rc
}
quietly summarize p_se
matrix F[2, 2] = r(max)
quietly summarize p_xb
matrix F[3, 2] = r(sd)
drop x2 con neg ym empty s t p_res
"#;

// Good test, 2026-12-23: a fix to repeated level() handling in qreg broke an earlier level and
// failed-fit case, returning 80 where Stata has missing.
#[test]
fn wave2c_m22_qreg_level_and_failed_fit_parity() {
    let scalars = [
        "cmd",
        "cmdline",
        "properties",
        "marginsnotok",
        "vce",
        "N",
        "df_r",
        "q",
        "convcode",
        "f_r",
        "sum_adev",
    ];
    let case = DiffCase::new(
        "wave2c_m22_qreg_level_and_failed_fit",
        format!("{DATA}{STATE}"),
    )
    .require_scalars(scalars.map(|s| scalar_key::scalar(&format!("f_{s}"))))
    .require_matrices(["L", "Q", "F", "fT", "fb", "fV"])
    .tolerances(1e-10, 1e-9);
    run(&case);
}
