//! Sums over groups (clusters, panels, covariate patterns) give the same bits in every run. They
//! were added in the order of a `HashMap`, which is another one for every map, so
//! the last digits of these commands changed from call to call.

use rustata_kernel::session::{MatrixCell, StataScalar, StataSession};

/// 90 rows: panels `g` (negative and positive), times `t`, `h` with 7 levels, `name` as text.
const DATA: &str = r#"
clear all
set obs 90
gen double g = ceil(_n / 6) - 7.5
gen t = mod(_n - 1, 6) + 1
gen h = mod(_n * 5, 7)
gen name = "n" + string(mod(_n, 11))
gen double z1 = sin(_n * 1.7) + 0.3 * sin(g)
gen double z2 = cos(_n * 2.3)
gen double z3 = sin(_n * _n * 0.37)
gen double u = cos(_n * 0.9) + sin(g * 2.1) + 0.4 * h
gen double x1 = 0.5 * z1 + 0.3 * z2 + 0.4 * u + sin(_n * 3.1)
gen double x2 = 0.2 * z1 - 0.6 * z3 + 0.3 * u + cos(_n * 4.7)
gen double y = x1 - 0.5 * x2 + u + sin(_n * 5.3)
gen double p1 = mod(_n * 3, 7) * 0.1 - 0.3
gen double p2 = mod(_n * 7, 5) * 0.3
gen d = 0.4 * p1 - 0.3 * p2 + sin(_n * 2.9) > 0
gen double order = mod(_n * 37, 97)
gen double id = _n - 40.5
gen text = string(_n)
"#;

fn session(setup: &str) -> StataSession {
    let mut session = StataSession::new(".");
    let out = session.run_script(setup).expect("setup");
    assert_eq!(out.rc, 0);
    session
}

/// The bits of the numbers that `command` leaves under `names` (`r.` or `e.` and the name).
fn results(session: &mut StataSession, command: &str, names: &[&str]) -> Vec<(String, u64)> {
    let out = session.run_script(command).expect(command);
    assert_eq!(out.rc, 0, "{command}");
    let mut bits = Vec::new();
    for name in names {
        let (class, bare) = name.split_once('.').expect("r. or e.");
        let store = match class {
            "r" => session.r_returns(),
            _ => session.e_returns(),
        };
        if let Some(StataScalar::Float(v)) = store.get_scalar(bare) {
            bits.push(((*name).to_string(), v.to_bits()));
            continue;
        }
        let matrix = store.get_matrix(bare).unwrap_or_else(|| panic!("{name}"));
        for (at, cell) in matrix.values.iter().enumerate() {
            let MatrixCell::Finite(v) = cell else {
                panic!("{name}[{at}] is missing after {command}")
            };
            bits.push((format!("{name}[{at}]"), v.to_bits()));
        }
    }
    bits
}

/// `_robust` leaves its result in the matrix `V`; `ereturn post` makes it readable.
fn robust(cluster: &str) -> String {
    format!(
        "matrix V = I(2)
matrix colnames V = a:_cons b:_cons
matrix rownames V = a:_cons b:_cons
_robust x1 z1, variance(V) cluster({cluster})
matrix b = (1, 1)
matrix colnames b = a:_cons b:_cons
ereturn post b V"
    )
}

#[test]
fn a_repeated_call_gives_the_same_bits() {
    let ranktest = |options: &str| format!("ranktest (x1 x2) (z1 z2 z3), {options}");
    let weak: &[&str] = &["e.idstat", "e.idp", "e.rkf", "e.widstat"];
    let chi2: &[&str] = &["r.chi2", "r.p"];
    let ivreg2 = "ivreg2 y (x1 = z1 z2), cluster(g h) gmm2s".to_string();
    let ivreghdfe = "ivreghdfe y (x1 = z1 z2), absorb(h) cluster(g name)".to_string();
    let cases: [(&str, String, &[&str]); 9] = [
        ("", robust("g"), &["e.V"]),
        ("", robust("name"), &["e.V"]),
        ("logit d p1 p2", "estat gof".to_string(), chi2),
        (
            "xtset g t\nxtreg u z2, re",
            "xttest0".to_string(),
            &["r.lm", "r.p"],
        ),
        ("", ranktest("cluster(g)"), chi2),
        ("", ranktest("cluster(g name)"), chi2),
        ("tsset g t", ranktest("cluster(g t) bw(2)"), chi2),
        ("", ivreg2, weak),
        ("", ivreghdfe, weak),
    ];
    let mut moved = Vec::new();
    for (before, command, names) in &cases {
        let mut session = session(&format!("{DATA}{before}"));
        let first = results(&mut session, command, names);
        assert!(first.len() >= 2, "{command}");
        if (0..40).any(|_| results(&mut session, command, names) != first) {
            moved.push(command);
        }
    }
    assert!(moved.is_empty(), "other bits in a later call: {moved:#?}");
}

/// Black-box (StataNow/SE 19.5): with one row in each cluster the bits don't depend on where the
/// rows lie, so Stata adds the clusters in the order of their values.
#[test]
fn single_row_clusters_give_the_same_bits_in_any_order_of_the_rows() {
    for cluster in ["id", "text"] {
        let command = robust(cluster);
        let sorted = results(&mut session(DATA), &command, &["e.V"]);
        let mut shuffled = session(&format!("{DATA}sort order"));
        assert_eq!(
            sorted,
            results(&mut shuffled, &command, &["e.V"]),
            "{cluster}"
        );
    }
}
