//! Loops of `mata:` outside of functions whose calls change the global variables or the functions
//! that the loop uses.

use rustata_kernel::session::{StataScalar, StataSession};

/// The scalars `names` after `script`.
fn scalars_after(script: &str, names: &[&str]) -> Vec<f64> {
    let mut session = StataSession::new(std::env::temp_dir());
    session
        .run_script(script)
        .unwrap_or_else(|err| panic!("{script}: {err}"));
    let value = |name: &&str| match session.scalar(name) {
        Some(StataScalar::Float(value)) => *value,
        other => panic!("{name} is {other:?}"),
    };
    names.iter().map(value).collect()
}

#[test]
fn a_function_behind_a_pointer_replaces_a_variable_of_the_loop() {
    let script = r#"mata:
void reset_x() {
    rmexternal("x")
    *crexternal("x") = 999
}
p = &reset_x()
x = 1
z = 0
for (i = 1; i <= 600; i++) {
    if (i == 550) (*p)()
    z = z + x
}
st_numscalar("z", z)
st_numscalar("x", x)
end
"#;
    let passes_with_999 = 51.0;
    let z = 549.0 + passes_with_999 * 999.0;
    assert_eq!(scalars_after(script, &["z", "x"]), [z, 999.0]);
}

#[test]
fn a_function_that_is_defined_within_the_loop_runs_from_then_on() {
    let script = r#"mata:
void define_on_pass_6(real scalar i) {
    if (i == 6) stata("mata: real scalar abs(real scalar u) return(-u)")
}
z = j = 0
for (i = 1; i <= 7; i++) {
    define_on_pass_6(i)
    for (j = 1; j <= 200; j++) z = abs(j)
}
st_numscalar("z", z)
end
"#;
    assert_eq!(scalars_after(script, &["z"]), [-200.0]);
}
