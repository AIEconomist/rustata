//! `factor, ml` with many variables takes its second derivatives from a formula and, from 12
//! variables on, its eigenvalues from a faster solver. `matrix symeigen` keeps the one it had.

use rustata_kernel::session::{MatrixCell, StataSession};

/// Uniqueness and both loadings of `v1`, `v2`, ... from Stata 19.5 with tight tolerances
const STATA: [[f64; 3]; 30] = [
    [0.3900858472, 0.7643235460, -0.1603860023],
    [0.5071085102, 0.5669714999, 0.4140468670],
    [0.5411716544, 0.5651910713, -0.3733462181],
    [0.2147785294, 0.8858953831, 0.0202692097],
    [0.2898603294, 0.6860749182, 0.4893269636],
    [0.4554001117, 0.6789727825, -0.2891294674],
    [0.5917806604, 0.6206840384, 0.1515607604],
    [0.9205111918, 0.2816846305, -0.0119405670],
    [0.3235608577, 0.8075156538, -0.1560692514],
    [0.4285903591, 0.6919147107, 0.3044070859],
    [0.9490214565, 0.1540474193, 0.1650694887],
    [0.1681732693, 0.9118818282, 0.0172702648],
    [0.8261445538, 0.3055208341, -0.2837471870],
    [0.3957152256, 0.7299570495, -0.2672966148],
    [0.5313737776, 0.6719786151, 0.1306558964],
    [0.7445235772, 0.5053386287, -0.0104543367],
    [0.2747152357, 0.8378973361, -0.1523575349],
    [0.3771053901, 0.7380720641, 0.2795429092],
    [0.9090525330, 0.2609729511, 0.1511310219],
    [0.1374074458, 0.9287175112, 0.0087371967],
    [0.7208725801, 0.4552575934, -0.2680819717],
    [0.7499038243, 0.3409245236, 0.3658779098],
    [0.5276888895, 0.6856788569, 0.0464286081],
    [0.5594155081, 0.6631703446, -0.0280995721],
    [0.2302455760, 0.8664417700, -0.1379604409],
    [0.6809525196, 0.4098365234, -0.3886920432],
    [0.8484813882, 0.3569445896, 0.1552712843],
    [0.1136179558, 0.9414781577, -0.0009606506],
    [0.6100341286, 0.5678086844, -0.2599214674],
    [0.6851779595, 0.4463843929, 0.3399456048],
];

fn session() -> StataSession {
    let mut session = StataSession::new(std::env::temp_dir());
    run(
        &mut session,
        "quietly set obs 400
forvalues j = 1/30 {
    quietly generate double v`j' = sin(_n * .7) * mod(`j' * 7, 11) / 11 + cos(_n * 1.3) * mod(`j' * 5, 13) / 13 + sin(_n * (`j' + 2.1) * 1.7) * (.4 + mod(`j', 4) / 5)
}
",
    );
    session
}

fn run(session: &mut StataSession, script: &str) {
    session
        .run_script(script)
        .unwrap_or_else(|err| panic!("{script}: {err}"));
}

fn matrix(session: &StataSession, name: &str) -> Vec<f64> {
    let matrix = session.matrix(name).unwrap();
    let value = |cell: &MatrixCell| match cell {
        MatrixCell::Finite(v) => *v,
        other => panic!("{name} holds {other:?}"),
    };
    matrix.values.iter().map(value).collect()
}

#[test]
fn thirty_variables_give_the_solution_of_stata() {
    let mut session = session();
    run(
        &mut session,
        "quietly factor v*, ml factors(2) tolerance(1e-10) ltolerance(1e-12) nrtolerance(1e-10)
matrix P = e(Psi)
matrix L = e(L)
",
    );
    let (psi, loadings) = (matrix(&session, "P"), matrix(&session, "L"));
    for (i, stata) in STATA.iter().enumerate() {
        let ours = [psi[i], loadings[2 * i], loadings[2 * i + 1]];
        for (a, b) in ours.iter().zip(stata) {
            assert!(
                (a - b).abs() < 1e-8,
                "v{}: {ours:?}, Stata {stata:?}",
                i + 1
            );
        }
    }
}

/// The solver of `matrix symeigen` was once shared with `factor, ml`. Whichever it is, it must do this.
#[test]
fn symeigen_of_a_larger_matrix_solves_its_equation() {
    let mut session = session();
    run(
        &mut session,
        "quietly correlate v*
matrix A = r(C)
matrix symeigen X v = A
matrix D = A * X - X * diag(v)
matrix O = X' * X - I(30)
matrix B = I(15)
matrix symeigen Y w = B
matrix E = Y - I(15)
",
    );
    for name in ["D", "O", "E"] {
        let largest = matrix(&session, name)
            .into_iter()
            .fold(0.0, |a: f64, b| a.max(b.abs()));
        assert!(largest < 1e-12, "{name}: {largest}");
    }
    let values = matrix(&session, "v");
    assert!(values.is_sorted_by(|a, b| a >= b), "{values:?}");
    let vectors = matrix(&session, "X");
    for c in 0..30 {
        assert!(
            (0..30).map(|r| vectors[r * 30 + c]).sum::<f64>() >= 0.0,
            "vector {c}"
        );
    }
}
