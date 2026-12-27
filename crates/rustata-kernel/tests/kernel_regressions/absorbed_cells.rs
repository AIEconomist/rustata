//! `areg` with state-by-year cells, where most values are zero once the group means are out.

use rustata_kernel::session::{StataScalar, StataSession};

const DATA: &str = "clear
set seed 12
quietly set obs 480
gen id = ceil(_n / 6)
quietly bysort id: gen year = _n
gen st = mod(id, 8)
gen double x1 = rnormal()
gen double x2 = x1 / 3 + rnormal()
gen double w = 1 + mod(_n, 4) / 3
gen double y = x1 - x2 / 2 + id / 40 + st * year / 9 + rnormal()
quietly drop if st == 3 & year == 2
";

/// The absorbed groups are dummies: `regress` finds the same slopes, covariance and fit.
#[test]
fn absorbed_groups_are_dummies() {
    for weight in ["", "[aw=w]"] {
        for vce in ["", "vce(robust)", "vce(cluster year)"] {
            let script = format!(
                "quietly areg y x1 x2 i.st#i.year {weight}, absorb(id) {vce}
matrix A = e(b)
matrix V = e(V)
matrix A = A[1, 1..2]
matrix V = V[1..2, 1..2]
quietly predict double fit_a, xbd
quietly regress y x1 x2 i.id i.st#i.year {weight}, {vce}
matrix B = e(b)
matrix W = e(V)
matrix B = B[1, 1..2]
matrix W = W[1..2, 1..2]
quietly predict double fit_b
gen double gap = abs(fit_a - fit_b)
quietly summarize gap
scalar gap_fit = cond(r(N) == _N, r(max), .)
scalar gap_b = mreldif(A, B)
scalar gap_v = mreldif(V, W)
"
            );
            let mut session = StataSession::new(std::env::temp_dir());
            session
                .run_script(&format!("{DATA}{script}"))
                .unwrap_or_else(|err| panic!("{weight} {vce}: {err}"));
            for gap in ["gap_fit", "gap_b", "gap_v"] {
                match session.scalar(gap) {
                    Some(StataScalar::Float(v)) if *v < 1e-9 => {}
                    other => panic!("{weight} {vce}: {gap} is {other:?}"),
                }
            }
        }
    }
}

/// `predict` needs the estimation sample as it was: a new order is fine, a changed cell is not.
#[test]
fn a_changed_cell_ends_the_absorbed_effects() {
    let script = "quietly areg y x1 x2 i.st#i.year, absorb(id)
gsort -x1
capture predict double d1, d
scalar sorted = _rc
quietly replace year = 7 - year in 9
capture predict double d2, d
scalar changed = _rc
";
    let mut session = StataSession::new(std::env::temp_dir());
    session.run_script(&format!("{DATA}{script}")).unwrap();
    let code = |name: &str| match session.scalar(name) {
        Some(StataScalar::Float(v)) => *v,
        other => panic!("{name} is {other:?}"),
    };
    assert_eq!((code("sorted"), code("changed")), (0.0, 459.0));
}

/// Whatever names the groups, the fit and the effects are the same, also in a new order.
#[test]
fn the_names_of_the_groups_do_not_matter() {
    let keys = [
        "gen double key = id / 3 - 9",
        "gen double key = id * 1e10",
        "gen double key = cond(id == 1, cond(mod(_n, 2), 0, 0 * -1), id)",
        "gen str key = \"firm \" + string(id)",
        "gen str key = char(200) + string(id)",
        "gen strL key = \"firm \" + string(id)",
    ];
    for key in keys {
        for command in ["areg", "reghdfe"] {
            let script = format!(
                "{key}
quietly {command} y x1 x2 if year < 6, absorb(id) vce(cluster id)
matrix A = e(b)
matrix V = e(V)
quietly {command} y x1 x2 if year < 6, absorb(key) vce(cluster key)
scalar gap_b = mreldif(A, e(b))
scalar gap_v = mreldif(V, e(V))
gsort -x1
scalar gap_d = 0
if \"{command}\" == \"areg\" {{
    quietly predict double effect, d
    quietly areg y x1 x2 if year < 6, absorb(id) vce(cluster id)
    quietly predict double effect_id, d
    quietly gen double gap = abs(effect - effect_id)
    quietly summarize gap
    scalar gap_d = cond(r(N) == e(N), r(max), .)
}}
"
            );
            let mut session = StataSession::new(std::env::temp_dir());
            session
                .run_script(&format!("{DATA}{script}"))
                .unwrap_or_else(|err| panic!("{key} {command}: {err}"));
            for gap in ["gap_b", "gap_v", "gap_d"] {
                match session.scalar(gap) {
                    Some(StataScalar::Float(v)) if *v < 1e-12 => {}
                    other => panic!("{key} {command}: {gap} is {other:?}"),
                }
            }
        }
    }
}
