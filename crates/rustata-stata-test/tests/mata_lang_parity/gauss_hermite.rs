//! `_gauss_hermite_nodes()`.
//!
//! The numbers are from StataNow/MP 19.5 on Windows, shown with `%21.15g`.

use rustata_stata_test::{DiffCase, GoldenStore, ScalarValue, run_case_from_env};

/// Runs `script`, where the scalars should be `expected` to a relative 1e-12.
fn check(name: &'static str, script: &str, expected: &[(&str, f64)]) {
    let names = expected.iter().map(|(name, _)| format!("scalar({name})"));
    let case = DiffCase::new(name, format!("{script}\n* @OBSERVE\n")).require_scalars(names);
    let seen = run_case_from_env(&case, &GoldenStore::workspace_default())
        .unwrap_or_else(|err| panic!("{name}: {err}"));
    assert_eq!(seen.observed_rc, 0);
    for (name, expected) in expected {
        let value = &seen.scalars[&format!("scalar({name})")];
        assert!(
            matches!(value, ScalarValue::Float(v) if (v - expected).abs() <= 1e-12 * expected.abs()),
            "{name} is {value}, not {expected}"
        );
    }
}

/// The nodes in ascending order, and below them the weights for `exp(-x^2)`.
#[test]
fn gauss_hermite_nodes_values() {
    check(
        "gauss_hermite_nodes_values",
        r#"clear all
mata:
st_numscalar("x1_1", _gauss_hermite_nodes(1)[1, 1])
st_numscalar("w1_1", _gauss_hermite_nodes(1)[2, 1])
st_numscalar("x2_1", _gauss_hermite_nodes(2)[1, 1])
st_numscalar("w2_2", _gauss_hermite_nodes(2)[2, 2])
st_numscalar("x3_1", _gauss_hermite_nodes(3)[1, 1])
st_numscalar("x3_2", _gauss_hermite_nodes(3)[1, 2])
st_numscalar("w3_1", _gauss_hermite_nodes(3)[2, 1])
st_numscalar("w3_2", _gauss_hermite_nodes(3)[2, 2])
st_numscalar("x4_1", _gauss_hermite_nodes(4)[1, 1])
st_numscalar("x4_3", _gauss_hermite_nodes(4)[1, 3])
st_numscalar("w4_2", _gauss_hermite_nodes(4)[2, 2])
st_numscalar("w4_4", _gauss_hermite_nodes(4)[2, 4])
st_numscalar("x7_1", _gauss_hermite_nodes(7)[1, 1])
st_numscalar("x7_6", _gauss_hermite_nodes(7)[1, 6])
st_numscalar("w7_1", _gauss_hermite_nodes(7)[2, 1])
st_numscalar("w7_4", _gauss_hermite_nodes(7)[2, 4])
st_numscalar("x20_2", _gauss_hermite_nodes(20)[1, 2])
st_numscalar("x20_11", _gauss_hermite_nodes(20)[1, 11])
st_numscalar("w20_3", _gauss_hermite_nodes(20)[2, 3])
st_numscalar("w20_10", _gauss_hermite_nodes(20)[2, 10])
st_numscalar("x100_1", _gauss_hermite_nodes(100)[1, 1])
st_numscalar("x100_99", _gauss_hermite_nodes(100)[1, 99])
st_numscalar("x100_50", _gauss_hermite_nodes(100)[1, 50])
st_numscalar("w100_51", _gauss_hermite_nodes(100)[2, 51])
st_numscalar("x195_1", _gauss_hermite_nodes(195)[1, 1])
// The weights far from 0 are tiny, so these are in units of Stata's.
st_numscalar("tail100", _gauss_hermite_nodes(100)[2, 1] / 5.90806786503085e-79)
st_numscalar("tail195", _gauss_hermite_nodes(195)[2, 195] / 3.9076472079251e-159)
end"#,
        &[
            ("x1_1", 0.0),
            ("w1_1", 1.77245385090552),
            ("x2_1", -std::f64::consts::FRAC_1_SQRT_2),
            ("w2_2", 0.886226925452758),
            ("x3_1", -1.22474487139159),
            ("x3_2", 0.0),
            ("w3_1", 0.295408975150919),
            ("w3_2", 1.18163590060368),
            ("x4_1", -1.65068012388578),
            ("x4_3", 0.52464762327529),
            ("w4_2", 0.804914090005513),
            ("w4_4", 0.0813128354472452),
            ("x7_1", -2.65196135683523),
            ("x7_6", 1.67355162876747),
            ("w7_1", 0.00097178124509952),
            ("w7_4", 0.810264617556807),
            ("x20_2", -4.60368244955074),
            ("x20_11", 0.245340708300901),
            ("w20_3", 1.08606937076928e-07),
            ("w20_10", 0.46224366960061),
            ("x100_1", -13.4064873381449),
            ("x100_99", 12.8237997494878),
            ("x100_50", -0.11079587242244),
            ("w100_51", 0.218892629587439),
            ("x195_1", -19.085051378043),
            ("tail100", 1.0),
            ("tail195", 1.0),
        ],
    );
}

/// What the function takes: a whole number from 1 to 195, or a fraction that it cuts off.
#[test]
fn gauss_hermite_nodes_arguments() {
    let script = r#"clear all
mata:
void shape(string scalar name, real matrix X) {
    st_numscalar(name, 1000*rows(X) + cols(X))
}
real matrix nodes(real scalar n) return(_gauss_hermite_nodes(n))
shape("whole", _gauss_hermite_nodes(195))
shape("one", _gauss_hermite_nodes(1.5))
shape("two", _gauss_hermite_nodes(2.9))
shape("top", _gauss_hermite_nodes(195.9))
n = 2.9
shape("in_function", nodes(n))
st_numscalar("argument", n == 2.9)
end
local i = 0
foreach n in 0 -1 0.5 . .a 196 1e6 1e9 {
    local ++i
    capture mata: _gauss_hermite_nodes(`n')
    scalar range`i' = _rc
}
capture mata: _gauss_hermite_nodes("a")
scalar text = _rc
capture mata: _gauss_hermite_nodes(C(3))
scalar complex = _rc
capture mata: _gauss_hermite_nodes((1,2))
scalar vector = _rc
capture mata: _gauss_hermite_nodes(J(0,0,.))
scalar empty = _rc
capture mata: _gauss_hermite_nodes()
scalar none = _rc
capture mata: _gauss_hermite_nodes(3, 1)
scalar both = _rc"#;
    check(
        "gauss_hermite_nodes_arguments",
        script,
        &[
            ("whole", 2195.0),
            ("one", 2001.0),
            ("two", 2002.0),
            ("top", 2195.0),
            ("in_function", 2002.0),
            ("argument", 1.0),
            ("range1", 3300.0),
            ("range2", 3300.0),
            ("range3", 3300.0),
            ("range4", 3300.0),
            ("range5", 3300.0),
            ("range6", 3300.0),
            ("range7", 3300.0),
            ("range8", 3300.0),
            ("text", 3253.0),
            ("complex", 3253.0),
            ("vector", 3204.0),
            ("empty", 3204.0),
            ("none", 3000.0),
            ("both", 3000.0),
        ],
    );
}
