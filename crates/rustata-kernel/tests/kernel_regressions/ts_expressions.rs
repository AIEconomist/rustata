//! Time-series operators inside `generate`, `replace`, `if` and loops.
//!
//! The expected values are results of Stata/SE 19.5 on the same statements, run as a black box.

use rustata_kernel::session::{StataScalar, StataSession};

const DATA: &str = "clear
quietly set obs 8
gen byte id = 1 + (_n > 4)
gen int t = 2000 + _n - 4 * (_n > 4) + (_n == 4)
gen double x = _n^2
gen byte b = _n
quietly xtset id t
";

fn values(session: &mut StataSession, var: &str) -> Vec<Option<f64>> {
    (1..=session.dataset().n_obs())
        .map(|row| {
            session
                .run_script(&format!("scalar cell = {var}[{row}]"))
                .expect("read cell");
            match session.scalar("cell") {
                Some(StataScalar::Float(v)) => Some(*v),
                _ => None,
            }
        })
        .collect()
}

fn after(script: &str, var: &str) -> Vec<Option<f64>> {
    let mut session = StataSession::new(std::env::temp_dir());
    session
        .run_script(&format!("{DATA}{script}"))
        .unwrap_or_else(|err| panic!("{script}: {err}"));
    values(&mut session, var)
}

fn numbers<const N: usize>(values: [i32; N]) -> Vec<Option<f64>> {
    // -1 stands for a missing value.
    values
        .iter()
        .map(|&v| (v != -1).then_some(f64::from(v)))
        .collect()
}

/// `replace` works through the rows in order, so an operator on the variable it changes reads the
/// rows above as already changed and the rows below as not yet changed.
#[test]
fn replace_reads_its_own_earlier_changes() {
    for (script, var, want) in [
        ("replace x = L.x", "x", numbers([-1; 8])),
        ("replace x = D.x", "x", numbers([-1; 8])),
        ("replace b = L.b * 100", "b", numbers([-1; 8])),
        (
            "replace x = F.x",
            "x",
            numbers([4, 9, -1, -1, 36, 49, 64, -1]),
        ),
        (
            "replace x = x + L.x if t > 2001",
            "x",
            numbers([1, 5, 14, -1, 25, 61, 110, 174]),
        ),
        (
            "replace x = 0 if L.x > 3 & L.x < .",
            "x",
            numbers([1, 4, 0, 16, 25, 0, 49, 0]),
        ),
    ] {
        for threads in [1, 4] {
            let script = format!("set processors {threads}\n{script}");
            assert_eq!(after(&script, var), want, "{script}");
        }
    }
}

/// An abbreviated target that needs a wider storage type was r(111) with an operator in the `if`.
#[test]
fn an_abbreviated_target_is_promoted() {
    let got = after(
        "gen byte other = 1\nreplace oth = 1000 if L.b > 2 & L.b < .",
        "other",
    );
    assert_eq!(got, numbers([1, 1, 1, 1, 1, 1000, 1000, 1000]));
}

/// The operator follows the data when the same statement runs again in a loop.
#[test]
fn a_loop_sees_the_changed_variable() {
    let got = after(
        "gen double y = 0
forvalues i = 1/3 {
    quietly replace x = x + `i'
    quietly replace y = y + L.x if L.x < .
}
",
        "y",
    );
    assert_eq!(got, numbers([0, 13, 22, 0, 0, 85, 118, 157]));
}

#[test]
fn unsorted_or_unset_data_are_errors() {
    for (script, rc) in [
        ("sort x\ngen y = L.x", 5),
        ("sort x\ncount if L.x > 0", 5),
        ("sort x\nreplace b = 1 if L.x > 0", 5),
        ("xtset, clear\ngen y = L.x", 111),
        ("gen y = L.nosuch", 111),
    ] {
        let mut session = StataSession::new(std::env::temp_dir());
        let err = session
            .run_script(&format!("{DATA}{script}"))
            .expect_err(script);
        assert_eq!(err.rc(), rc, "{script}");
    }
}
