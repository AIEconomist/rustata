//! Clean-room synthetic parity tests for time-series operators in rows whose time is missing.
//!
//! In Stata 19.5 such rows are neighbours of each other: `L.x` reads the row before if both have the
//! same missing time (`.` and `.a` differ) in the same panel. A longer shift that leaves these rows
//! reads one of them all the same.

use rustata_stata_test::{DiffCase, GoldenStore, run_case_from_env};

const PANEL: &str = r#"set obs 200
generate int id = 1 + int((_n - 1) / 10)
generate int t = 1 + mod(_n - 1, 10)
replace t = . if t > 6 & mod(id, 2)
generate double x = mod(_n * 37, 101) / 20 + cos(_n)
generate double z = mod(_n * 53, 89) / 20 + sin(_n)
generate double y = 1 + .5 * x - .3 * z + mod(_n * 31, 47) / 15
generate byte d = y + mod(_n * 13, 17) / 9 > 3.4
xtset id t
"#;

fn run(case: &DiffCase) {
    run_case_from_env(case, &GoldenStore::workspace_default())
        .unwrap_or_else(|e| panic!("parity failed: {e:?}"));
}

/// Panels with no missing time, some and only missing ones, a missing panel, and gaps.
#[test]
fn operators_in_rows_without_a_time() {
    let script = r#"clear all
set obs 40
generate byte id = cond(_n > 36, ., ceil(_n / 9))
generate int t = 2 * mod(_n - 1, 9)
replace t = . if id == 2 & t > 5
replace t = .a if id == 2 & t == . & mod(_n, 9) > 5
replace t = .b if id == 3
replace t = . if id == . & _n > 38
replace t = t + 2 if id == 1 & t > 2
replace t = . if id == 1 & t > 9
sort id t, stable
generate double x = _n^2 + mod(_n * 7, 5)
replace x = .c in 14
xtset id t, delta(2)
generate double running = 1
replace running = 1 + L.running if L.running < .
generate byte picked = L.x < F.x if t >= .
generate str12 op = ""
generate str400 values = ""
local at 0
quietly foreach op in L L2 L3 L4 L5 L6 L7 L9 L12 L30 F F2 F3 F5 F6 F20 D D2 S S2 S5 LD FS2 plain running picked {
    local ++at
    capture generate double v = `op'.x
    if _rc generate double v = cond("`op'" == "plain", x, cond("`op'" == "running", running, picked))
    local line
    forvalues row = 1/40 {
        local line `line' `=v[`row']'
    }
    replace op = "`op'" in `at'
    replace values = "`line'" in `at'
    drop v
}
keep op values
"#;
    run(&DiffCase::new("missing_times_operators", script).compare_dataset(true));
}

/// Most commands keep such rows. `newey` and `xtreg, fe` leave them out.
#[test]
fn fits_with_rows_without_a_time() {
    let script = format!(
        "clear all\n{PANEL}{}",
        r#"
matrix FITS = J(10, 4, .)
local at 0
quietly foreach fit in "regress y L.x" "regress D.y D.x" "logit d L.x" "xtreg y L.x, fe" "xtreg y L.x, re" "areg y L.x, absorb(id)" ///
    "ivregress 2sls y (x = L.x)" "newey y x, lag(1) force" "newey y L.x, lag(0) force" "regress y F.x if t >= ." {
    local ++at
    capture `fit'
    matrix FITS[`at', 1] = _rc
    if _rc continue
    matrix FITS[`at', 2] = e(N), e(b)[1, 1], sqrt(e(V)[1, 1])
}
clear
"#
    );
    let case = DiffCase::new("missing_times_fits", script).require_matrices(["FITS"]);
    run(&case.tolerances(1e-7, 1e-6));
}

/// Measured with the community commands in Stata, which the test harness does not have: `xtivreg2`
/// leaves such rows out, `ivreg2` and `ivreghdfe` only with an operator in a list or `dkraay()`.
#[test]
fn community_fits_with_rows_without_a_time() {
    let mut session = rustata_kernel::session::StataSession::new(".");
    session.run_script(PANEL).unwrap();
    for (fit, options, leaves_out) in [
        ("ivreg2 y (x = L.x)", "", true),
        ("ivreg2 y L.z (x = z)", "cluster(id)", true),
        ("ivreg2 y (x = z)", "", false),
        ("ivreghdfe y (x = L.x)", "absorb(id)", true),
        ("ivreghdfe y (x = z)", "absorb(id)", false),
        ("xtivreg2 y (x = z)", "fe", true),
    ] {
        let script = format!(
            "quietly {fit}, {options}\nscalar rows = e(N)\nscalar slope = _b[x]\n\
             quietly {fit} if t < ., {options}\n"
        );
        session
            .run_script(&script)
            .unwrap_or_else(|e| panic!("{fit}: {e}"));
        let check = match leaves_out {
            true => "assert rows == e(N) & reldif(slope, _b[x]) < 1e-12",
            false => "assert rows == 200 & e(N) == 160",
        };
        session.eval(check).unwrap_or_else(|e| panic!("{fit}: {e}"));
    }
}
