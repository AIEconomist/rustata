//! Black-box StataNow/SE 19.5 differential regression probes for
//! pre-existing `Ast`/`Fast` divergences:
//! 1. Submatrix range mutation (`A[|1, shrink(A)|]`, `A[|1, 1 \ 1, shrink(A)|]`,
//!    `A[|1, 1 \ 1, shrink_dot(A)|]`, `A[|1, 1 \ 1, mutate(A)|]`, 1x2 vs 2x1 range shapes,
//!    and base-before-range call ordering).
//! 2. Lvalue read-modify-write (`arr[i++].n++`, `++arr[i++].n`), plain indexed assignment
//!    ordering (`A[i++] = (i * 100)`), and Stata 19.5's `r(3000)` rejection of `+=` in
//!    standard Mata (while `ParseOptions::extended()` compound-assign parity across all 5
//!    `vm.rs`/`vm_bc.rs` sites is locked in `rustata-mata`'s unit tests).
//!
//! Every test asserts BOTH `Ast` and `Fast` engines match the live/golden StataNow/SE 19.5
//! contract AND are strictly bit-identical (`to_bits()`) to each other.

use std::sync::{Mutex, MutexGuard};

use rustata_stata_test::{
    CapturedObservation, DiffCase, DifferentialEngine, GoldenStore, NumericCell, RustataEngine,
    ScalarValue, live_engine_lock, run_case_from_env, scalar_key,
};

static ENGINE_LOCK: Mutex<()> = Mutex::new(());

fn engine_lock() -> Option<MutexGuard<'static, ()>> {
    live_engine_lock(&ENGINE_LOCK)
}

fn scalars(names: &[&str]) -> Vec<String> {
    names.iter().map(|n| scalar_key::scalar(n)).collect()
}

fn matrices(names: &[&str]) -> Vec<String> {
    names.iter().map(|n| (*n).to_string()).collect()
}

fn assert_obs_bit_identical(case_id: &str, a: &CapturedObservation, b: &CapturedObservation) {
    assert_eq!(a.observed_rc, b.observed_rc, "{case_id}: rc mismatch");
    assert_eq!(a.completed, b.completed, "{case_id}: completed mismatch");
    assert_eq!(
        a.scalars.len(),
        b.scalars.len(),
        "{case_id}: scalar key count mismatch"
    );
    for (k, av) in &a.scalars {
        let bv = b
            .scalars
            .get(k)
            .unwrap_or_else(|| panic!("{case_id}: missing scalar {k} in Fast"));
        match (av, bv) {
            (ScalarValue::Float(x), ScalarValue::Float(y)) => {
                assert_eq!(
                    x.to_bits(),
                    y.to_bits(),
                    "{case_id}: scalar {k} bit mismatch: {x} vs {y}"
                );
            }
            _ => assert_eq!(av, bv, "{case_id}: scalar {k} mismatch"),
        }
    }
    assert_eq!(
        a.matrices.len(),
        b.matrices.len(),
        "{case_id}: matrix key count mismatch"
    );
    for (k, am) in &a.matrices {
        let bm = b
            .matrices
            .get(k)
            .unwrap_or_else(|| panic!("{case_id}: missing matrix {k} in Fast"));
        assert_eq!(
            (am.rows, am.cols),
            (bm.rows, bm.cols),
            "{case_id}: matrix {k} shape mismatch"
        );
        assert_eq!(
            am.values.len(),
            bm.values.len(),
            "{case_id}: matrix {k} len mismatch"
        );
        for (idx, (ac, bc)) in am.values.iter().zip(&bm.values).enumerate() {
            match (ac, bc) {
                (NumericCell::Finite(x), NumericCell::Finite(y)) => {
                    assert_eq!(
                        x.to_bits(),
                        y.to_bits(),
                        "{case_id}: matrix {k}[{idx}] bit mismatch: {x} vs {y}"
                    );
                }
                _ => assert_eq!(ac, bc, "{case_id}: matrix {k}[{idx}] mismatch"),
            }
        }
    }
}

fn run_with_ast_and_fast(case: &DiffCase) {
    // 1. Standard differential parity check (live StataNow/SE 19.5 or golden snapshot).
    run_case_from_env(case, &GoldenStore::workspace_default())
        .unwrap_or_else(|e| panic!("parity failed for {}: {e:?}", case.case_id));

    // 2. Explicit 2-mode `(ast, bytecode)` bit-identity check via confined
    // `rustata-cli __diff-capture`.
    let runs: Vec<(&str, _)> = [("ast", "ast"), ("bytecode", "bytecode")]
        .into_iter()
        .map(|(label, engine)| {
            let run = RustataEngine::new()
                .with_env("RUSTATA_MATA_ENGINE", engine)
                .execute_run(case)
                .unwrap_or_else(|e| panic!("{label} run failed for {}: {e:?}", case.case_id));
            (label, run)
        })
        .collect();
    let (base_label, base_run) = &runs[0];
    for (label, run) in &runs[1..] {
        assert_eq!(
            base_run.checkpoints.len(),
            run.checkpoints.len(),
            "{}: checkpoint count mismatch ({base_label} vs {label})",
            case.case_id
        );
        for (a, b) in base_run.checkpoints.iter().zip(&run.checkpoints) {
            assert_obs_bit_identical(&format!("{} ({base_label} vs {label})", case.case_id), a, b);
        }
    }
}

#[test]
fn mata_t00a_submatrix_mutation_and_range_shapes() {
    let _guard = engine_lock();
    let script = r##"
clear all
mata:
real scalar sm_shrink_to2(real rowvector X)
{
    X = (99, 98)
    return(2)
}

real scalar sm_shrink_to1_ret3(real rowvector X)
{
    X = (99)
    return(3)
}

real scalar sm_shrink_to2_retdot(real rowvector X)
{
    X = (99, 98)
    return(.)
}

real scalar sm_mutate_vals(real rowvector X)
{
    X[1, 2] = 777
    return(2)
}

real scalar sm_shrink2d(real matrix M)
{
    M = (91, 92 \ 93, 94)
    return(2)
}

real scalar sm_shrink2d_retdot(real matrix M)
{
    M = (91, 92 \ 93, 94)
    return(.)
}

real rowvector sm_base_call(real scalar log)
{
    log = log * 10 + 1
    return((10, 20, 30, 40))
}

real matrix sm_range_call(real scalar log)
{
    log = log * 10 + 2
    return((1, 1 \ 1, 2))
}

void sm_run_ok()
{
    real rowvector A, R1, R12, R3, R4, I1, I4, I_dot
    real colvector C
    real matrix M, M1, M2
    real scalar log

    A = (10, 20, 30, 40)
    R1 = A[|1, 1 \ 1, sm_shrink_to2(A)|]
    st_matrix("sm_r1_22", R1)
    st_matrix("sm_a1", A)

    A = (10, 20, 30, 40)
    R12 = A[|1, sm_shrink_to2(A)|]
    st_matrix("sm_r1_12", R12)

    A = (10, 20, 30, 40)
    R3 = A[|1, 1 \ 1, sm_shrink_to2_retdot(A)|]
    st_matrix("sm_r3_22", R3)

    A = (10, 20, 30, 40)
    R4 = A[|1, 1 \ 1, sm_mutate_vals(A)|]
    st_matrix("sm_r4_22", R4)

    M = (1, 2, 3, 4 \ 5, 6, 7, 8)
    M1 = M[|1, 1 \ 2, sm_shrink2d(M)|]
    st_matrix("sm_m1", M1)

    M = (1, 2, 3, 4 \ 5, 6, 7, 8)
    M2 = M[|1, 1 \ 2, sm_shrink2d_retdot(M)|]
    st_matrix("sm_m2", M2)

    A = (10, 20, 30, 40)
    I1 = A[1, sm_shrink_to2(A)]
    st_matrix("sm_i1", I1)

    A = (10, 20, 30, 40)
    I4 = A[1, sm_mutate_vals(A)]
    st_matrix("sm_i4", I4)

    A = (10, 20, 30, 40)
    I_dot = A[1, sm_shrink_to2_retdot(A)]
    st_matrix("sm_idot", I_dot)

    // 1x2 vs 2x1 submatrix shapes
    M = (1, 2, 3 \ 4, 5, 6)
    A = (10, 20, 30, 40)
    C = (10 \ 20 \ 30 \ 40)
    st_matrix("sm_mat_12", M[|2, 3|])
    st_matrix("sm_mat_1dot", M[|2, .|])
    st_matrix("sm_mat_dot2", M[|., 2|])
    st_matrix("sm_row_21", A[|2 \ 4|])
    st_matrix("sm_col_21", C[|2 \ 4|])

    // Non-lvalue base evaluates before range
    log = 0
    R1 = sm_base_call(log)[|sm_range_call(log)|]
    st_numscalar("sm_call_order", log)
    st_matrix("sm_call_res", R1)
}

void sm_run_oob()
{
    real rowvector A, R2
    A = (10, 20, 30, 40)
    R2 = A[|1, 1 \ 1, sm_shrink_to1_ret3(A)|]
    st_matrix("sm_r2", R2)
}

void sm_run_oob_12()
{
    real rowvector A, R2
    A = (10, 20, 30, 40)
    R2 = A[|1, sm_shrink_to1_ret3(A)|]
    st_matrix("sm_r2_12", R2)
}

void sm_run_idx_oob()
{
    real rowvector A, I2
    A = (10, 20, 30, 40)
    I2 = A[1, sm_shrink_to1_ret3(A)]
    st_matrix("sm_i2", I2)
}

void sm_run_mat21_oob()
{
    real matrix M, R
    M = (1, 2, 3 \ 4, 5, 6)
    R = M[|1 \ 2|]
    st_matrix("sm_m21", R)
}

sm_run_ok()
end
capture mata: sm_run_oob()
scalar sm_rc_oob = _rc
capture mata: sm_run_oob_12()
scalar sm_rc_oob_12 = _rc
capture mata: sm_run_idx_oob()
scalar sm_rc_idx_oob = _rc
capture mata: sm_run_mat21_oob()
scalar sm_rc_mat21 = _rc
* @OBSERVE
"##;
    let case = DiffCase::new("mata_t00a_submatrix_mutation", script)
        .require_scalars(scalars(&[
            "sm_call_order",
            "sm_rc_oob",
            "sm_rc_oob_12",
            "sm_rc_idx_oob",
            "sm_rc_mat21",
        ]))
        .require_matrices(matrices(&[
            "sm_r1_22",
            "sm_a1",
            "sm_r1_12",
            "sm_r3_22",
            "sm_r4_22",
            "sm_m1",
            "sm_m2",
            "sm_i1",
            "sm_i4",
            "sm_idot",
            "sm_mat_12",
            "sm_mat_1dot",
            "sm_mat_dot2",
            "sm_row_21",
            "sm_col_21",
            "sm_call_res",
        ]));
    run_with_ast_and_fast(&case);
}

#[test]
fn mata_t00a_lvalue_rmw_and_compound_rejection() {
    let _guard = engine_lock();
    let script = r##"
clear all
mata:
struct rmw_S {
    real scalar n
}

void rmw_probe()
{
    struct rmw_S rowvector arr
    real rowvector A
    real scalar i, v_post, v_pre

    // 1. Struct array member post-increment with side-effecting index resolves place once
    arr = rmw_S(3)
    arr[1].n = 10
    arr[2].n = 20
    arr[3].n = 30
    i = 1
    v_post = arr[i++].n++
    st_numscalar("rmw_post_i", i)
    st_numscalar("rmw_post_v", v_post)
    st_numscalar("rmw_post_1", arr[1].n)
    st_numscalar("rmw_post_2", arr[2].n)

    // 2. Struct array member pre-increment with side-effecting index resolves place once
    v_pre = ++arr[i++].n
    st_numscalar("rmw_pre_i", i)
    st_numscalar("rmw_pre_v", v_pre)
    st_numscalar("rmw_pre_2", arr[2].n)
    st_numscalar("rmw_pre_3", arr[3].n)

    // 3. Plain indexed assignment order (RHS evaluated before LHS index increment)
    A = (10, 20, 30, 40)
    i = 1
    A[i++] = (i * 100)
    st_matrix("rmw_plain_a", A)
    st_numscalar("rmw_plain_i", i)
}
rmw_probe()
end
// 4. Standard Mata rejects C-style `+=` with r(3000)
capture mata:
void rmw_bad_compound()
{
    real rowvector A
    real scalar i
    A = (10, 20, 30)
    i = 1
    A[i++] += 5
}
end
scalar rmw_rc_compound = _rc
* @OBSERVE
"##;
    let case = DiffCase::new("mata_t00a_lvalue_rmw", script)
        .require_scalars(scalars(&[
            "rmw_post_i",
            "rmw_post_v",
            "rmw_post_1",
            "rmw_post_2",
            "rmw_pre_i",
            "rmw_pre_v",
            "rmw_pre_2",
            "rmw_pre_3",
            "rmw_plain_i",
            "rmw_rc_compound",
        ]))
        .require_matrices(matrices(&["rmw_plain_a"]));
    run_with_ast_and_fast(&case);
}

#[test]
fn mata_t00a_seeded_bit_identical_equivalence_matrix() {
    use rustata_mata::MataEngineMode;
    use rustata_stata_test::mata_fuzz::{
        DEFAULT_MATA_FUZZ_SEED, GeneratorOptions, MataFuzzCategory, generate_mata_cases,
        run_in_process_matrix, verify_expected_counters,
    };

    let cases = generate_mata_cases(
        DEFAULT_MATA_FUZZ_SEED,
        MataFuzzCategory::ALL.len() * 10,
        GeneratorOptions::default(),
    );
    let engines = [MataEngineMode::Ast, MataEngineMode::Bytecode];
    let report = run_in_process_matrix(DEFAULT_MATA_FUZZ_SEED, &cases, &engines);
    assert!(report.is_ok(), "{report}");
    verify_expected_counters(&report, &engines).unwrap_or_else(|e| panic!("{e}\n{report}"));
    for cat in MataFuzzCategory::ALL {
        let stats = report
            .category_histogram
            .get(cat.as_str())
            .unwrap_or_else(|| panic!("missing category {} in histogram", cat.as_str()));
        assert!(
            stats.passed == stats.total && stats.passed >= 10,
            "category {} incomplete: {stats:?}",
            cat.as_str()
        );
    }
}

#[test]
fn mata_m1_reentrant_class_redefinition_never_poisons_layout_cache() {
    use rustata_kernel::{StataScalar, StataSession};
    use rustata_mata::MataEngineMode;

    // Case 1 (equal-length, differently ordered replacement schema):
    // `Inner::new()` redefines `Outer` mid-construction; subsequent `Outer()` instances MUST use
    // the new `Replacement` layout (`x` real, `i` string), never the stale cached layout.
    let script_equal_len = r#"
mata:
class Replacement {
    public:
        real scalar x
        string scalar i
}
class Inner {
    public:
        void new()
}
void Inner::new() {
    stata("mata: class Outer extends Replacement {}")
}
class Outer {
    public:
        class Inner scalar i
        real scalar x
}
a = Outer()
b = Outer()
st_strscalar("b_x_ty", eltype(b.x))
st_strscalar("b_i_ty", eltype(b.i))
end
"#;

    // Case 2 (mismatched field count 2 -> 4):
    // Must neither panic in debug nor return malformed instances in release.
    let script_diff_len = r#"
mata:
class GrowReplacement {
    public:
        real scalar p, q, r, s
}
class GrowInner {
    public:
        real scalar tag
        void new()
}
void GrowInner::new() {
    this.tag = 7
    stata("mata: class GrowOuter extends GrowReplacement {}")
}
class GrowOuter {
    public:
        class GrowInner scalar b
        real scalar a
}
g1 = GrowOuter()
g2 = GrowOuter()
g2.p = 11
g2.q = 22
g2.r = 33
g2.s = 44
st_numscalar("g1_tag", g1.b.tag)
st_numscalar("g2_sum", g2.p + g2.q + g2.r + g2.s)
end
"#;

    for engine in [MataEngineMode::Ast, MataEngineMode::Bytecode] {
        let mut s1 = StataSession::new(std::env::temp_dir());
        s1.mata_vm_mut().set_engine_mode(engine);
        s1.run_script(script_equal_len)
            .unwrap_or_else(|e| panic!("equal-len redef failed ({engine:?}): {e}"));
        assert_eq!(s1.last_rc(), 0, "{engine:?}");
        assert_eq!(
            s1.scalar("b_x_ty"),
            Some(&StataScalar::String("real".into())),
            "{engine:?}"
        );
        assert_eq!(
            s1.scalar("b_i_ty"),
            Some(&StataScalar::String("string".into())),
            "{engine:?}"
        );

        let mut s2 = StataSession::new(std::env::temp_dir());
        s2.mata_vm_mut().set_engine_mode(engine);
        s2.run_script(script_diff_len)
            .unwrap_or_else(|e| panic!("diff-len redef failed ({engine:?}): {e}"));
        assert_eq!(s2.last_rc(), 0, "{engine:?}");
        assert_eq!(
            s2.scalar("g1_tag"),
            Some(&StataScalar::Float(7.0)),
            "{engine:?}"
        );
        assert_eq!(
            s2.scalar("g2_sum"),
            Some(&StataScalar::Float(110.0)),
            "{engine:?}"
        );
    }
}

#[test]
fn mata_m1_member_arg_aliasing_and_replacement_parity() {
    // Live/golden differential parity:
    // - `f(b.x, b.x)` aliases to one slot (`w_in == 99`, `b.x == 99`).
    // - Container replacement/reshaping (`a = m1B(2,3)`, `a = m1B(1,1)`, `a = 5`, `s = m1B()`)
    //   detaches active member arguments cleanly (`rc = 0`, replacement is not overwritten).
    // - Unrelated field/element mutation keeps member arguments attached (`y = 77` lands).
    // - Nested assignment lvalues `(s = b).x = 99` and `(s = m1B()).x = 42` match Stata 19.5.
    let script = r##"
clear all
mata:
struct m1B {
    real scalar x, z
}
real scalar m1_alias_pair(real scalar v, real scalar w) {
    v = 99
    return(w)
}
void m1_replace_2x3(struct m1B matrix a, real scalar y) {
    a = m1B(2, 3)
    a[1, 3].x = 13
    a[2, 1].x = 21
    y = 77
}
void m1_replace_1x1(struct m1B matrix a, real scalar y) {
    a = m1B(1, 1)
    a[1, 1].x = 11
    y = 77
}
void m1_replace_real(transmorphic a, real scalar y) {
    a = 5
    y = 77
}
void m1_mutate_other(struct m1B matrix a, real scalar y) {
    a[1, 1].x = 5
    y = 77
}
void m1_scalar_replace(struct m1B scalar s, real scalar y) {
    s = m1B()
    s.x = 5
    y = 77
}
void m1_scalar_mutate_other(struct m1B scalar s, real scalar y) {
    s.z = 5
    y = 77
}
real scalar m1_as_real(transmorphic v) {
    return(v)
}
void m1_run() {
    struct m1B scalar b, s
    struct m1B matrix a
    real scalar w_in

    b = m1B()
    b.x = 7
    w_in = m1_alias_pair(b.x, b.x)
    st_numscalar("m1_w_in", w_in)
    st_numscalar("m1_bx", b.x)

    a = m1B(2, 2)
    m1_replace_2x3(a, a[2, 1].x)
    st_numscalar("m1_r23_13", a[1, 3].x)
    st_numscalar("m1_r23_21", a[2, 1].x)

    a = m1B(2, 2)
    m1_replace_1x1(a, a[2, 1].x)
    st_numscalar("m1_r11_11", a[1, 1].x)

    a = m1B(2, 2)
    m1_replace_real(a, a[2, 1].x)
    st_numscalar("m1_re_val", m1_as_real(a))

    a = m1B(2, 2)
    m1_mutate_other(a, a[2, 1].x)
    st_numscalar("m1_mo_11", a[1, 1].x)
    st_numscalar("m1_mo_21", a[2, 1].x)

    b = m1B()
    b.x = 7
    m1_scalar_replace(b, b.x)
    st_numscalar("m1_sr_x", b.x)

    b = m1B()
    b.x = 7
    b.z = 1
    m1_scalar_mutate_other(b, b.x)
    st_numscalar("m1_sm_x", b.x)
    st_numscalar("m1_sm_z", b.z)

    b = m1B()
    b.x = 11
    (s = b).x = 99
    st_numscalar("m1_ns_s", s.x)
    st_numscalar("m1_ns_b", b.x)

    (s = m1B()).x = 42
    st_numscalar("m1_nc_s", s.x)
}
m1_run()
end
* @OBSERVE
"##;
    let case = DiffCase::new("mata_m1_member_arg_aliasing_and_replacement", script)
        .require_scalars(scalars(&[
            "m1_w_in",
            "m1_bx",
            "m1_r23_13",
            "m1_r23_21",
            "m1_r11_11",
            "m1_re_val",
            "m1_mo_11",
            "m1_mo_21",
            "m1_sr_x",
            "m1_sm_x",
            "m1_sm_z",
            "m1_ns_s",
            "m1_ns_b",
            "m1_nc_s",
        ]));
    run_with_ast_and_fast(&case);
}

#[test]
fn mata_m1_mean_quadmean_error_precedence_and_nested_lvalue_four_mode() {
    use rustata_kernel::{StataScalar, StataSession};
    use rustata_mata::MataEngineMode;

    // P1.2 (`mean`/`quadmean` weight-before-data validation order matching `variance()`
    // and frozen baseline), P0.2 (`v = (arr[i++] = b).x++` single evaluation), and P1.3
    // (`A[1,1] = (A = rows(A :+ 1))` -> `r(3499)` in both AST and Fast).
    let script = r#"
clear all
set obs 3
gen double x = _n
mata: st_view(V = ., ., "x")
drop x
capture mata: Z = mean(V, "bad")
scalar rc_mean_vb = _rc
capture mata: Z = mean("bad", V)
scalar rc_mean_bv = _rc
capture mata: Z = quadmean(V, "bad")
scalar rc_qmean_vb = _rc
capture mata: Z = quadmean("bad", V)
scalar rc_qmean_bv = _rc
capture mata: Z = variance(V, "bad")
scalar rc_var_vb = _rc
capture mata: Z = variance("bad", V)
scalar rc_var_bv = _rc

mata:
struct m1NL {
    real scalar x
}
void m1_nested_lvalue() {
    struct m1NL rowvector arr
    struct m1NL scalar b
    real scalar i, v
    arr = m1NL(1, 2)
    arr[1].x = 10
    arr[2].x = 20
    b = m1NL()
    b.x = 11
    i = 1
    v = (arr[i++] = b).x++
    st_numscalar("nl_v", v)
    st_numscalar("nl_i", i)
    st_numscalar("nl_a1", arr[1].x)
    st_numscalar("nl_a2", arr[2].x)
    st_numscalar("nl_b", b.x)
}
real scalar m1_unset_idx() {
    A[1, 1] = (A = rows(A :+ 1))
    return(A)
}
m1_nested_lvalue()
end
capture mata: st_numscalar("unset_val", m1_unset_idx())
scalar rc_unset_idx = _rc
"#;
    for engine in [MataEngineMode::Ast, MataEngineMode::Bytecode] {
        let mut s = StataSession::new(std::env::temp_dir());
        s.mata_vm_mut().set_engine_mode(engine);
        s.run_script(script)
            .unwrap_or_else(|e| panic!("script failed ({engine:?}): {e}"));
        assert_eq!(s.scalar("rc_mean_vb"), Some(&StataScalar::Float(3253.0)));
        assert_eq!(s.scalar("rc_mean_bv"), Some(&StataScalar::Float(3212.0)));
        assert_eq!(s.scalar("rc_qmean_vb"), Some(&StataScalar::Float(3253.0)));
        assert_eq!(s.scalar("rc_qmean_bv"), Some(&StataScalar::Float(3212.0)));
        assert_eq!(s.scalar("rc_var_vb"), Some(&StataScalar::Float(3253.0)));
        assert_eq!(s.scalar("rc_var_bv"), Some(&StataScalar::Float(3212.0)));
        assert_eq!(s.scalar("nl_v"), Some(&StataScalar::Float(11.0)));
        assert_eq!(s.scalar("nl_i"), Some(&StataScalar::Float(2.0)));
        assert_eq!(s.scalar("nl_a1"), Some(&StataScalar::Float(12.0)));
        assert_eq!(s.scalar("nl_a2"), Some(&StataScalar::Float(20.0)));
        assert_eq!(s.scalar("nl_b"), Some(&StataScalar::Float(11.0)));
        // Black-box StataNow/SE 19.5: inside a function, `A` starts as `0 x 0` real, so
        // `A[1,1] = (A = rows(A :+ 1))` evaluates RHS first (`A = 0`) and returns `0` (`rc = 0`).
        assert_eq!(s.scalar("rc_unset_idx"), Some(&StataScalar::Float(0.0)));
        assert_eq!(s.scalar("unset_val"), Some(&StataScalar::Float(0.0)));
    }
}

#[test]
fn mata_m1_member_arg_nested_and_overlapping_parity() {
    // M1 Round 4: live/golden black-box StataNow/SE 19.5 parity
    // covering nested container helper calls, class methods, global roots, overlapping sibling args
    // in both orders, equivalent `b.x` vs `b[1,1].x` spellings, container replacement vs in-place
    // field/element mutation, 3-level recursion, pointer alias & rebind, and triple aliasing.
    let script = r##"
clear all
mata:
struct r4Opts {
    real scalar tol, iter
}
struct r4State {
    struct r4Opts scalar opts
    real scalar n
}
struct r4Box {
    real scalar x, z
}
struct r4Outer {
    struct r4Box scalar b
    struct r4Box matrix arr
}
class r4Solver {
    public:
        struct r4Opts scalar opts
        void setup()
        void step()
        void step_inner()
}
void r4Solver::setup() {
    opts.tol = 8
    opts.iter = 0
}
void r4Solver::step_inner(real scalar t) {
    r4_bump_iter(opts)
    t = t / 2
}
void r4Solver::step() {
    step_inner(opts.tol)
}

void r4_bump_iter(struct r4Opts scalar o) {
    o.iter = o.iter + 1
}
void r4_s_step(struct r4State scalar S, real scalar t) {
    r4_bump_iter(S.opts)
    t = t / 2
}
void r4_g_step(real scalar t) {
    external struct r4State scalar r4_GS
    r4_bump_iter(r4_GS.opts)
    t = t / 2
}
void r4_mutate(struct r4Box scalar s, real scalar y) {
    s.z = 5
    y = 77
}
void r4_mutate_rev(real scalar y, struct r4Box scalar s) {
    s.z = 5
    y = 77
}
real scalar r4_mutate_read(struct r4Box scalar s, real scalar y) {
    s.x = 42
    return(y)
}
real scalar r4_mutate_read_rev(real scalar y, struct r4Box scalar s) {
    y = 42
    return(s.x)
}
void r4_mutate_replace(struct r4Box scalar s, real scalar y) {
    s = r4Box()
    s.x = 5
    y = 77
}
void r4_outer_rebind(struct r4Outer scalar o, struct r4Box scalar s) {
    o.b = r4Box()
    o.b.x = 5
    s.x = 77
}
void r4_outer_rebind_leaf(struct r4Outer scalar o, real scalar y) {
    o.b = r4Box()
    o.b.x = 5
    y = 77
}
void r4_arr_other(struct r4Box matrix a, real scalar y) {
    a[1, 1].x = 5
    y = 77
}
void r4_arr_other_rev(real scalar y, struct r4Box matrix a) {
    a[1, 1].x = 5
    y = 77
}
void r4_arr_replace_same(struct r4Box matrix a, real scalar y) {
    a[2, 1] = r4Box()
    a[2, 1].x = 5
    y = 77
}
void r4_arr_replace_other(struct r4Box matrix a, real scalar y) {
    a[1, 1] = r4Box()
    a[1, 1].x = 5
    y = 77
}
real scalar r4_pair(real scalar v, real scalar w) {
    v = 99
    return(w)
}
void r4_rec(real scalar t, real scalar depth) {
    if (depth <= 0) {
        t = 1
        return
    }
    r4_rec(t, depth - 1)
}
real scalar r4_ptr_alias(real scalar y) {
    pointer(real scalar) scalar p
    p = &y
    y = 9
    *p = 5
    return(y)
}
void r4_ptr_rebind(struct r4Box scalar b, real scalar y) {
    pointer(struct r4Box scalar) scalar p
    p = &b
    *p = r4Box()
    b.x = 5
    y = 77
}
real scalar r4_triple_detach(struct r4Outer scalar o, struct r4Box scalar s, real scalar y) {
    o = r4Outer()
    s.x = 5
    y = 77
    return(s.x)
}

void r4_run() {
    external struct r4State scalar r4_GS
    struct r4State scalar S
    class r4Solver scalar solv
    struct r4Outer scalar o
    struct r4Box scalar b
    real scalar rv

    // 1. Nested helper on S.opts while S.opts.tol is passed by ref
    S = r4State()
    S.opts.tol = 8
    S.opts.iter = 0
    r4_s_step(S, S.opts.tol)
    st_numscalar("r4_s_tol", S.opts.tol)
    st_numscalar("r4_s_iter", S.opts.iter)

    // 2. Class method calling helper on opts while opts.tol is passed by ref
    solv = r4Solver()
    solv.setup()
    solv.step()
    st_numscalar("r4_c_tol", solv.opts.tol)
    st_numscalar("r4_c_iter", solv.opts.iter)

    // 3. Global root
    r4_GS = r4State()
    r4_GS.opts.tol = 8
    r4_GS.opts.iter = 0
    r4_g_step(r4_GS.opts.tol)
    st_numscalar("r4_g_tol", r4_GS.opts.tol)
    st_numscalar("r4_g_iter", r4_GS.opts.iter)

    // 4. Overlapping siblings in both orders
    o = r4Outer()
    o.b.x = 7
    o.b.z = 2
    r4_mutate(o.b, o.b.x)
    st_numscalar("r4_m_x", o.b.x)
    st_numscalar("r4_m_z", o.b.z)

    o = r4Outer()
    o.b.x = 7
    o.b.z = 2
    r4_mutate_rev(o.b.x, o.b)
    st_numscalar("r4_mr_x", o.b.x)
    st_numscalar("r4_mr_z", o.b.z)

    // 5. Live visibility between overlapping parent and child args
    o = r4Outer()
    o.b.x = 7
    rv = r4_mutate_read(o.b, o.b.x)
    st_numscalar("r4_rd1", rv)

    o = r4Outer()
    o.b.x = 7
    rv = r4_mutate_read_rev(o.b.x, o.b)
    st_numscalar("r4_rd2", rv)

    // 6. Wholesale replace of parent arg detaches child arg
    o = r4Outer()
    o.b.x = 7
    r4_mutate_replace(o.b, o.b.x)
    st_numscalar("r4_mrep_x", o.b.x)

    o = r4Outer()
    o.b.x = 7
    r4_outer_rebind(o, o.b)
    st_numscalar("r4_oreb_x", o.b.x)

    o = r4Outer()
    o.b.x = 7
    r4_outer_rebind_leaf(o, o.b.x)
    st_numscalar("r4_oleaf_x", o.b.x)

    // 7. Struct matrix element args: sibling mutate, both orders, same/other element replace
    o = r4Outer()
    o.arr = r4Box(2, 2)
    o.arr[2, 1].x = 1
    r4_arr_other(o.arr, o.arr[2, 1].x)
    st_numscalar("r4_ao_11", o.arr[1, 1].x)
    st_numscalar("r4_ao_21", o.arr[2, 1].x)

    o = r4Outer()
    o.arr = r4Box(2, 2)
    o.arr[2, 1].x = 1
    r4_arr_other_rev(o.arr[2, 1].x, o.arr)
    st_numscalar("r4_aor_11", o.arr[1, 1].x)
    st_numscalar("r4_aor_21", o.arr[2, 1].x)

    o = r4Outer()
    o.arr = r4Box(2, 2)
    o.arr[2, 1].x = 1
    r4_arr_replace_same(o.arr, o.arr[2, 1].x)
    st_numscalar("r4_ars_21", o.arr[2, 1].x)

    o = r4Outer()
    o.arr = r4Box(2, 2)
    o.arr[2, 1].x = 1
    r4_arr_replace_other(o.arr, o.arr[2, 1].x)
    st_numscalar("r4_aro_11", o.arr[1, 1].x)
    st_numscalar("r4_aro_21", o.arr[2, 1].x)

    // 8. Equivalent spellings b.x vs b[1,1].x
    b = r4Box()
    b.x = 7
    rv = r4_pair(b.x, b[1, 1].x)
    st_numscalar("r4_eq_rv", rv)
    st_numscalar("r4_eq_bx", b.x)

    // 9. 3-level recursion on member arg
    S = r4State()
    S.opts.tol = 4
    r4_rec(S.opts.tol, 3)
    st_numscalar("r4_rec_tol", S.opts.tol)

    // 10. Pointer alias to member arg (`p = &y; y = 9; *p = 5`) and pointer rebind
    b = r4Box()
    b.x = 7
    rv = r4_ptr_alias(b.x)
    st_numscalar("r4_pa_rv", rv)
    st_numscalar("r4_pa_bx", b.x)

    b = r4Box()
    b.x = 7
    r4_ptr_rebind(b, b.x)
    st_numscalar("r4_preb_bx", b.x)

    // 11. Triple overlapping detach (`f(o, o.b, o.b.x)` with `o = r4Outer()`)
    o = r4Outer()
    o.b.x = 7
    rv = r4_triple_detach(o, o.b, o.b.x)
    st_numscalar("r4_tri_rv", rv)
    st_numscalar("r4_tri_ox", o.b.x)
}
r4_run()
end
* @OBSERVE
"##;
    let case = DiffCase::new("mata_m1_member_arg_nested_and_overlapping", script).require_scalars(
        scalars(&[
            "r4_s_tol",
            "r4_s_iter",
            "r4_c_tol",
            "r4_c_iter",
            "r4_g_tol",
            "r4_g_iter",
            "r4_m_x",
            "r4_m_z",
            "r4_mr_x",
            "r4_mr_z",
            "r4_rd1",
            "r4_rd2",
            "r4_mrep_x",
            "r4_oreb_x",
            "r4_oleaf_x",
            "r4_ao_11",
            "r4_ao_21",
            "r4_aor_11",
            "r4_aor_21",
            "r4_ars_21",
            "r4_aro_11",
            "r4_aro_21",
            "r4_eq_rv",
            "r4_eq_bx",
            "r4_rec_tol",
            "r4_pa_rv",
            "r4_pa_bx",
            "r4_preb_bx",
            "r4_tri_rv",
            "r4_tri_ox",
        ]),
    );
    run_with_ast_and_fast(&case);
}

#[test]
fn mata_m1_large_range_subscript_parity() {
    use rustata_kernel::{StataScalar, StataSession};
    use rustata_mata::MataEngineMode;

    // Live/golden black-box StataNow/SE 19.5 parity on empty-matrix
    // range subscripts, `"" * 1e18` / `"" * 1e30`, `polyderiv((1,2,3), 1e300)` / `5e9`, and
    // fractional `0.15..1.15`.
    let script = r##"
clear all
capture mata: st_numscalar("r4_empty_rep", strlen("" * 1e18))
scalar rc_empty_rep = _rc
capture mata: st_numscalar("r4_empty_rep2", strlen("" * 1e30))
scalar rc_empty_rep2 = _rc
capture mata: st_numscalar("r4_pderiv_big", polyderiv((1, 2, 3), 1e300))
scalar rc_pderiv_big = _rc
capture mata: st_numscalar("r4_pderiv_5e9", polyderiv((1, 2, 3), 5e9))
scalar rc_pderiv_5e9 = _rc
capture mata: A = J(0, 1000000, 1); st_numscalar("r4_c_1m", cols(A[., 1000000..1000000]))
scalar rc_c_1m = _rc
capture mata: A = J(0, 1000000, 1); A[., 1..1000000] = A; st_numscalar("r4_a_1m", cols(A))
scalar rc_a_1m = _rc
mata: st_numscalar("r4_frac_len", cols(0.15..1.15)); st_numscalar("r4_frac_half", cols(0.5..2.5))
* @OBSERVE
"##;
    let case = DiffCase::new("mata_m1_large_range_subscript", script).require_scalars(scalars(&[
        "rc_empty_rep",
        "rc_empty_rep2",
        "rc_pderiv_big",
        "rc_pderiv_5e9",
        "rc_c_1m",
        "rc_a_1m",
        "r4_empty_rep",
        "r4_empty_rep2",
        "r4_pderiv_big",
        "r4_pderiv_5e9",
        "r4_c_1m",
        "r4_a_1m",
        "r4_frac_len",
        "r4_frac_half",
    ]));
    run_with_ast_and_fast(&case);

    // 4-mode parity on 64-bit large empty dimensions (`2^53`, `1e18`) where AST and Fast must
    // both share the zero-alloc checked range shortcut and bounded range_values.
    let huge_script = r#"
clear all
mata:
void r4_huge_ranges() {
    real scalar n1, n2
    real matrix A
    n1 = 9007199254740992
    A = J(0, n1, 1)
    st_numscalar("h_c1", cols(A[., n1..n1]))
    st_numscalar("h_c2", cols(A[., 1..n1]))
    A[., 1..n1] = A
    st_numscalar("h_a1", cols(A))
    st_numscalar("h_r1", cols(n1..n1))

    n2 = 1e18
    A = J(0, n2, 1)
    st_numscalar("h_c3", cols(A[., n2..n2]))
    st_numscalar("h_c4", cols(A[., 1..n2]))
    A[., 1..n2] = A
    st_numscalar("h_a2", cols(A))
    st_numscalar("h_r2", cols(n2..n2))
}
r4_huge_ranges()
end
"#;
    for engine in [MataEngineMode::Ast, MataEngineMode::Bytecode] {
        let mut s = StataSession::new(std::env::temp_dir());
        s.mata_vm_mut().set_engine_mode(engine);
        s.run_script(huge_script)
            .unwrap_or_else(|e| panic!("huge_ranges failed ({engine:?}): {e}"));
        assert_eq!(s.scalar("h_c1"), Some(&StataScalar::Float(1.0)));
        assert_eq!(
            s.scalar("h_c2"),
            Some(&StataScalar::Float(9_007_199_254_740_992.0))
        );
        assert_eq!(
            s.scalar("h_a1"),
            Some(&StataScalar::Float(9_007_199_254_740_992.0))
        );
        assert_eq!(s.scalar("h_r1"), Some(&StataScalar::Float(1.0)));
        assert_eq!(s.scalar("h_c3"), Some(&StataScalar::Float(1.0)));
        assert_eq!(s.scalar("h_c4"), Some(&StataScalar::Float(1e18)));
        assert_eq!(s.scalar("h_a2"), Some(&StataScalar::Float(1e18)));
        assert_eq!(s.scalar("h_r2"), Some(&StataScalar::Float(1.0)));
    }
}

#[test]
fn mata_m1_round4_detach_pending_pointer_view_parity() {
    // Pin against live StataNow/SE 19.5
    // across AST/Fast × Ref/Opt.
    let script = r##"
clear all
set obs 1
generate double v = 42
mata:
struct R4LBox {
    real scalar x
}
struct R4LOuter {
    struct R4LBox scalar b
    struct R4LBox rowvector arr
}
real scalar r4l_reset(struct R4LBox scalar b) {
    b = R4LBox()
    b.x = 5
    return(1)
}
real scalar r4l_idx(struct R4LBox scalar b, real scalar y) {
    y[r4l_reset(b)] = 77
    return(y)
}
real scalar r4l_subm(struct R4LBox scalar b, real scalar y) {
    y[|1, r4l_reset(b)|] = 77
    return(y)
}
real scalar r4l_comp(struct R4LBox scalar b, real scalar y) {
    y = y + r4l_reset(b)
    return(y)
}
real scalar r4l_fwd(struct R4LBox scalar b, real scalar y) {
    return(r4l_idx(b, y))
}
void r4l_put(real scalar v, real scalar i, real scalar w) {
    v = 77
    w = w + 1
}
void r4l_put2(real scalar v, real scalar w, real scalar i) {
    v = 77
    w = w + 1
}
real scalar r4l_pend_param(struct R4LBox scalar b, real scalar y) {
    r4l_put(y, r4l_reset(b), y)
    return(y)
}
real scalar r4l_pend_member(struct R4LBox scalar b) {
    r4l_put(b.x, r4l_reset(b), b.x)
    return(b.x)
}
real scalar r4l_pend_pair(struct R4LBox scalar b) {
    r4l_put2(b.x, b.x, r4l_reset(b))
    return(b.x)
}
void r4l_ptr_eq(struct R4LBox scalar b, real scalar a, pointer scalar q) {
    pointer scalar p, pb, pb11
    transmorphic aa
    p = &a
    pb = &(b.x)
    pb11 = &(b[1, 1].x)
    st_numscalar("r4_peq_q", p == q)
    st_numscalar("r4_peq_bx", p == pb)
    st_numscalar("r4_peq_b11x", p == pb11)
    st_numscalar("r4_pne_q", p != q)
    aa = asarray_create("pointer", 1)
    asarray(aa, pb, 123)
    st_numscalar("r4_paa_has", asarray_contains(aa, p))
    st_numscalar("r4_paa_val", asarray(aa, p))
}
void r4l_ptr_nested(real scalar a, pointer scalar q) {
    pointer scalar p
    p = &a
    st_numscalar("r4_peq_nested", p == q)
}
real scalar r4l_rebind(real matrix X) {
    st_view(X=., ., "v")
    return(.)
}
struct R4LViewBox {
    real matrix X
}
void r4l_view_probe(real matrix A) {
    real matrix Z
    A = J(10, 0, 0)
    Z = A[1..10, r4l_rebind(A)]
}
void r4l_run() {
    struct R4LBox scalar b
    struct R4LOuter scalar o
    pointer scalar q, pa1, pa2
    real rowvector pd

    b = R4LBox()
    b.x = 7
    st_numscalar("r4_idx_ret", r4l_idx(b, b.x))
    st_numscalar("r4_idx_bx", b.x)

    b = R4LBox()
    b.x = 7
    st_numscalar("r4_subm_ret", r4l_subm(b, b.x))
    st_numscalar("r4_subm_bx", b.x)

    b = R4LBox()
    b.x = 7
    st_numscalar("r4_comp_ret", r4l_comp(b, b.x))
    st_numscalar("r4_comp_bx", b.x)

    b = R4LBox()
    b.x = 7
    st_numscalar("r4_fwd_ret", r4l_fwd(b, b.x))
    st_numscalar("r4_fwd_bx", b.x)

    b = R4LBox()
    b.x = 7
    st_numscalar("r4_pp_ret", r4l_pend_param(b, b.x))
    st_numscalar("r4_pp_bx", b.x)

    b = R4LBox()
    b.x = 7
    st_numscalar("r4_pm_bx", r4l_pend_member(b))

    b = R4LBox()
    b.x = 7
    st_numscalar("r4_ppair_bx", r4l_pend_pair(b))

    b = R4LBox()
    b.x = 7
    q = &(b.x)
    r4l_ptr_eq(b, b.x, q)

    o = R4LOuter()
    o.b.x = 3
    o.arr = R4LBox(1, 2)
    o.arr[2].x = 4
    q = &(o.b.x)
    r4l_ptr_nested(o.b.x, q)
    pa1 = &(o.arr[2].x)
    pa2 = &(o.arr[1, 2].x)
    st_numscalar("r4_peq_arr", pa1 == pa2)

    pd = polyderiv((1, 2, 3), -5)
    st_numscalar("r4_pd_cols", cols(pd))
    st_numscalar("r4_pd_sum", sum(pd))
}
r4l_run()
r4l_vb = R4LViewBox()
end
capture mata: r4l_view_probe(r4l_vb.X)
scalar r4_view_rc = _rc
* @OBSERVE
"##;
    let case = DiffCase::new("mata_m1_round4_detach_pending_pointer_view", script).require_scalars(
        scalars(&[
            "r4_idx_ret",
            "r4_idx_bx",
            "r4_subm_ret",
            "r4_subm_bx",
            "r4_comp_ret",
            "r4_comp_bx",
            "r4_fwd_ret",
            "r4_fwd_bx",
            "r4_pp_ret",
            "r4_pp_bx",
            "r4_pm_bx",
            "r4_ppair_bx",
            "r4_peq_q",
            "r4_peq_bx",
            "r4_peq_b11x",
            "r4_pne_q",
            "r4_paa_has",
            "r4_paa_val",
            "r4_peq_nested",
            "r4_peq_arr",
            "r4_pd_cols",
            "r4_pd_sum",
            "r4_view_rc",
        ]),
    );
    run_with_ast_and_fast(&case);
}

#[test]
fn mata_m1_round5_pending_ranges_swap_method_addrof_parity() {
    // P0-1, P2-1: pin against live StataNow/SE 19.5
    // across all 4 (ast, fast) × (ref, opt) modes.
    let script = r##"
clear all
mata:
struct R5Box {
    real scalar x
    real rowvector v
}
struct R5Parent {
    struct R5Box scalar b
}
struct R5Node {
    real scalar x
    struct R5Node matrix nxt
}
class R5Leaf {
    public:
        real scalar x
        real scalar step()
        real scalar step_replace()
}
class R5Wrap {
    public:
        class R5Leaf scalar b
}

// Pending ancestor (`o.b`) + active child (`o.b.x`)
real scalar r5_inner_p01(struct R5Parent scalar o, real scalar y) {
    o = R5Parent()
    o.b.x = 5
    y = 33
    return(y)
}
real scalar r5_outer_p01(struct R5Box scalar v, real scalar w) {
    return(100 * v.x + w)
}

// Outer frame child (`o.b.x`) + shallower pending ancestor (`o.b`)
real scalar r5_reset_p21(struct R5Parent scalar o) {
    o = R5Parent()
    o.b.x = 5
    return(1)
}
void r5_h_p21(struct R5Box scalar bb, real scalar dummy) {
    bb.x = 77
}
real scalar r5_f_p21(struct R5Parent scalar o, real scalar y) {
    r5_h_p21(o.b, r5_reset_p21(o))
    return(y)
}

// Pending exact match sharing callee placeholder
real scalar r5_g_p11(real scalar a, struct R5Box scalar b) {
    b = R5Box()
    b.x = 5
    a = 9
    return(1)
}
void r5_put_p11(real scalar v, real scalar dummy) {
    st_numscalar("r5_p11_seen", v)
    v = v + 100
}

// Overlapping `swap()` direct vs wrapper
void r5_myswap(transmorphic a, transmorphic b) {
    swap(a, b)
}

// Method dispatch with receiver replaced during argument evaluation and inside body
real scalar r5_clearit(class R5Wrap scalar w)
{
    class R5Wrap scalar nw
    nw.b.x = 5
    w = nw
    return(33)
}
real scalar R5Leaf::step(real scalar d)
{
    x = x + d
    return(x)
}
real scalar R5Leaf::step_replace(transmorphic w)
{
    (void) r5_clearit(w)
    x = x + 10
    return(x)
}

// Variants: 3-arg, wrapper, builtin swap with pending detach, callee storing &a
void r5_put3(real scalar v1, real scalar v2, real scalar dummy) {
    st_numscalar("r5_p11_3_v1", v1)
    st_numscalar("r5_p11_3_v2", v2)
    v1 = v1 + 10
    st_numscalar("r5_p11_3_alias", v2)
}
real scalar r5_g_ptr(real scalar a, struct R5Box scalar b, pointer scalar out_p) {
    b = R5Box()
    b.x = 5
    a = 9
    out_p = &a
    return(1)
}
real scalar r5_g_mat(real rowvector m, struct R5Box scalar b) {
    b = R5Box()
    b.v = (5, 5)
    m = (9, 9)
    return(2)
}

void r5_run() {
    struct R5Parent scalar o
    struct R5Box scalar b
    struct R5Box rowvector arr
    struct R5Node scalar n1, n2, n3, m1, m2, m3, tmp
    class R5Wrap scalar w, w2
    real rowvector rv
    pointer scalar p, gp
    real scalar i

    // P0.1
    o = R5Parent()
    o.b.x = 7
    st_numscalar("r5_p01_ret", r5_outer_p01(o.b, r5_inner_p01(o, o.b.x)))
    st_numscalar("r5_p01_obx", o.b.x)

    // P2-1
    o = R5Parent()
    o.b.x = 7
    st_numscalar("r5_p21_ret", r5_f_p21(o, o.b.x))
    st_numscalar("r5_p21_obx", o.b.x)

    // Pending exact match sharing callee placeholder + variants
    b = R5Box()
    b.x = 7
    r5_put_p11(b.x, r5_g_p11(b.x, b))
    st_numscalar("r5_p11_bx", b.x)

    b = R5Box()
    b.x = 7
    r5_put3(b.x, b.x, r5_g_p11(b.x, b))
    st_numscalar("r5_p11_3_bx", b.x)

    b = R5Box()
    b.x = 7
    gp = NULL
    r5_put_p11(b.x, r5_g_ptr(b.x, b, gp))
    st_numscalar("r5_p11_ptr_val", *gp)
    st_numscalar("r5_p11_ptr_bx", b.x)

    b = R5Box()
    b.v = (7, 7)
    swap(b.v, J(1, r5_g_mat(b.v, b), 3))
    st_numscalar("r5_p11_swap_sum", sum(b.v))

    // Fractional ranges (live Stata 19.5 uses floor(|y - x|) + 1)
    st_numscalar("r5_rng_04_14", cols(0.4 .. 1.4))
    st_numscalar("r5_rng_neg", rows((-0.4) :: (-1.4)))
    rv = (11, 22, 33)
    st_numscalar("r5_rng_idx", sum(rv[1, 1.3 .. 2.3]))
    st_numscalar("r5_rng_015", cols(0.15 .. 1.15))
    st_numscalar("r5_rng_01", cols(0.1 .. 1.1))
    st_numscalar("r5_rng_19", cols(1 .. 1.9))
    st_numscalar("r5_rng_big", cols(1e16 .. 1e16))
    st_numscalar("r5_rng_eps", cols((1e-17) .. 1.0))

    // Direct swap(b, b.nxt) vs myswap(b, b.nxt) and reverse order
    n3 = R5Node()
    n3.x = 12
    n2 = R5Node()
    n2.x = 9
    n2.nxt = n3
    n1 = R5Node()
    n1.x = 7
    n1.nxt = n2
    swap(n1, n1.nxt)
    st_numscalar("r5_swap_px", n1.x)
    tmp = n1.nxt
    st_numscalar("r5_swap_cx", tmp.x)

    m3 = R5Node()
    m3.x = 12
    m2 = R5Node()
    m2.x = 9
    m2.nxt = m3
    m1 = R5Node()
    m1.x = 7
    m1.nxt = m2
    r5_myswap(m1, m1.nxt)
    st_numscalar("r5_mswap_px", m1.x)
    tmp = m1.nxt
    st_numscalar("r5_mswap_cx", tmp.x)

    n3 = R5Node()
    n3.x = 12
    n2 = R5Node()
    n2.x = 9
    n2.nxt = n3
    n1 = R5Node()
    n1.x = 7
    n1.nxt = n2
    swap(n1.nxt, n1)
    st_numscalar("r5_rswap_px", n1.x)
    tmp = n1.nxt
    st_numscalar("r5_rswap_cx", tmp.x)

    // Method receiver replaced during argument evaluation and inside method body
    w.b.x = 7
    st_numscalar("r5_meth_ret", w.b.step(r5_clearit(w)))
    st_numscalar("r5_meth_wx", w.b.x)

    w2.b.x = 7
    st_numscalar("r5_methb_ret", w2.b.step_replace(w2))
    st_numscalar("r5_methb_wx", w2.b.x)

    // Single-evaluation address-of with effectful subscript on non-struct tail
    arr = R5Box(1, 2)
    arr[1].v = (10, 11)
    arr[2].v = (20, 21)
    i = 1
    p = &(arr[i++].v[1])
    st_numscalar("r5_addr_i", i)
    st_numscalar("r5_addr_val", *p)
}
r5_run()
// Interactive-level pending detach variant
r5_gb = R5Box()
r5_gb.x = 7
r5_put_p11(r5_gb.x, r5_g_p11(r5_gb.x, r5_gb))
st_numscalar("r5_p11_inter_bx", r5_gb.x)
end
* @OBSERVE
"##;
    let case = DiffCase::new("mata_m1_round5_pending_ranges_swap_method_addrof", script)
        .require_scalars(scalars(&[
            "r5_p01_ret",
            "r5_p01_obx",
            "r5_p21_ret",
            "r5_p21_obx",
            "r5_p11_seen",
            "r5_p11_bx",
            "r5_p11_3_v1",
            "r5_p11_3_v2",
            "r5_p11_3_alias",
            "r5_p11_3_bx",
            "r5_p11_ptr_val",
            "r5_p11_ptr_bx",
            "r5_p11_swap_sum",
            "r5_p11_inter_bx",
            "r5_rng_04_14",
            "r5_rng_neg",
            "r5_rng_idx",
            "r5_rng_015",
            "r5_rng_01",
            "r5_rng_19",
            "r5_rng_big",
            "r5_rng_eps",
            "r5_swap_px",
            "r5_swap_cx",
            "r5_mswap_px",
            "r5_mswap_cx",
            "r5_rswap_px",
            "r5_rswap_cx",
            "r5_meth_ret",
            "r5_meth_wx",
            "r5_methb_ret",
            "r5_methb_wx",
            "r5_addr_i",
            "r5_addr_val",
        ]));
    run_with_ast_and_fast(&case);
}

/// Live StataNow/SE 19.5 golden pinning M1 Round 6 fixes across all 4 `(Ast/Fast x Ref/Opt)` modes:
/// - Indexed method receiver descendant recanonicalization (`w.c.go` vs `w.c[1].go`),
/// - Dereferenced subscript & submatrix evaluation order (`(*p)[k(v)]`, `&((*p)[k(v)])`,
///   `(*p)[|1, 1 \ 1, k(v)|]`) plus `&(arr[i++..2])` single-evaluation address-of,
/// - opposite-sign fractional range parity (`(-0.7)..0.3`, `0.3..(-0.7)`, `(-0.7)::0.3`).
#[test]
fn mata_m1_round6_indexed_receiver_deref_range_addrof() {
    let script = r##"clear all
mata:
struct R6Box {
    real scalar x
}
class R6C {
    public:
        struct R6Box scalar b
        real scalar go()
}
class R6W {
    public:
        class R6C scalar c
}
void r6_reset_w(class R6W scalar w) {
    w = R6W()
    w.c.b.x = 5
}
real scalar R6C::go(transmorphic w, real scalar y) {
    r6_reset_w(w)
    b = R6Box()
    b.x = 11
    return(y)
}
real scalar r6_k1(real rowvector v) {
    v = (9, 10)
    return(1)
}
real scalar r6_k2(real rowvector v) {
    v = (9, 10)
    return(2)
}
void r6_run() {
    class R6W scalar w
    struct R6Box rowvector arr
    real rowvector v, subm, r_neg, r_rev
    real colvector r_col
    pointer scalar p, q
    real scalar i

    // Scalar vs indexed receiver
    w = R6W()
    w.c.b.x = 7
    st_numscalar("r6_p01_s", w.c.go(w, w.c.b.x))
    w.c.b.x = 7
    st_numscalar("r6_p01_i", w.c[1].go(w, w.c.b.x))

    // P0.2: (*p)[k(v)], &((*p)[k(v)]), (*p)[|...|], v[k(v)], &(v[k(v)])
    v = (3, 4); p = &v
    st_numscalar("r6_p02_val", (*p)[r6_k1(v)])
    v = (3, 4); p = &v; q = &((*p)[r6_k1(v)])
    st_numscalar("r6_p02_addr", *q)
    v = (3, 4)
    st_numscalar("r6_p02_vval", v[r6_k1(v)])
    v = (3, 4); q = &(v[r6_k1(v)])
    st_numscalar("r6_p02_vaddr", *q)
    v = (3, 4); p = &v
    subm = (*p)[|1, 1 \ 1, r6_k2(v)|]
    st_numscalar("r6_p02_subm1", subm[1])
    st_numscalar("r6_p02_subm2", subm[2])

    // Multi-element struct-slice address-of single evaluation
    arr = R6Box(1, 2)
    arr[1].x = 10
    arr[2].x = 20
    i = 1
    p = &(arr[i++..2])
    st_numscalar("r6_arr_i", i)
    st_numscalar("r6_arr_cols", cols(*p))

    // Opposite-sign fractional ranges
    r_neg = (-0.7)..0.3
    r_rev = 0.3..(-0.7)
    r_col = (-0.7)::0.3
    st_numscalar("r6_rng_cols", cols(r_neg))
    st_numscalar("r6_rng_rev_cols", cols(r_rev))
    st_numscalar("r6_rng_col_rows", rows(r_col))
    st_numscalar("r6_rng_el2", r_neg[2])
}
r6_run()
end
* @OBSERVE
"##;
    let case = DiffCase::new("mata_m1_round6_indexed_receiver_deref_range_addrof", script)
        .require_scalars(scalars(&[
            "r6_p01_s",
            "r6_p01_i",
            "r6_p02_val",
            "r6_p02_addr",
            "r6_p02_vval",
            "r6_p02_vaddr",
            "r6_p02_subm1",
            "r6_p02_subm2",
            "r6_arr_i",
            "r6_arr_cols",
            "r6_rng_cols",
            "r6_rng_rev_cols",
            "r6_rng_col_rows",
            "r6_rng_el2",
        ]));
    run_with_ast_and_fast(&case);
}

/// Live StataNow/SE 19.5 golden pinning M1 Round 7 fixes across all 4 `(Ast/Fast x Ref/Opt)` modes:
/// - Exact element overwrite keeps element receiver attached (all 6 scenarios +
///   `arr[1] = C()` vs `*p = C()` and `w.c.go_w(w)` vs `w.c[1].go_w(w)`), while deeper member args
///   still detach,
/// - Unicode `Final_Sigma` lowercasing parity across all 8 `Case_Ignorable` strings,
/// - AST & Fast logical `&`/`|` Void operand `r(3204)` parity + eager side-effect evaluation,
/// - Mutually recursive struct scalar definition (`R7MutA -> R7MutB -> R7MutA`) returns `r(3304)`,
/// - Class-local-free Fast dereference subscript & submatrix driver.
#[test]
fn mata_m1_round7_receiver_unicode_logical_cycle_fast_deref() {
    let script = r##"clear all
mata:
struct R7Box {
    real scalar x
}
class R7C {
    public:
        real scalar x
        struct R7Box scalar b
        real scalar bump()
        real scalar bump_body()
        real scalar bump_nested()
        real scalar go_sub()
        real scalar go_subm()
        real scalar go_flag()
        real scalar go_w()
}
class R7W {
    public:
        class R7C scalar c
}
real scalar r7_reset(class R7C rowvector arr) {
    arr[2] = R7C()
    arr[2].x = 5
    return(100)
}
real scalar r7_reset_nested(class R7C rowvector arr) {
    arr[2] = R7C()
    arr[2].b.x = 5
    return(100)
}
real scalar R7C::bump(real scalar k) {
    x = x + k
    return(x)
}
real scalar R7C::bump_body(class R7C rowvector arr) {
    arr[2] = R7C()
    arr[2].x = 5
    x = x + 100
    return(x)
}
real scalar R7C::bump_nested(real scalar k) {
    b.x = b.x + k
    return(b.x)
}
real scalar R7C::go_sub(class R7C rowvector arr, real scalar y) {
    arr[2] = R7C()
    b.x = 11
    return(y)
}
real scalar R7C::go_subm(class R7C rowvector arr, real scalar y) {
    arr[|1, 1 \ 1, 2|] = R7C(1, 2)
    b.x = 11
    return(y)
}
real scalar R7C::go_flag(class R7C rowvector arr, real scalar flag) {
    pointer scalar p
    p = &(arr[1])
    if (flag) *p = R7C()
    else arr[1] = R7C()
    arr[1].x = 5
    x = x + 1
    return(x)
}
real scalar R7C::go_w(class R7W scalar w) {
    w.c = R7C()
    w.c.x = 5
    x = x + 1
    return(x)
}
void r7_p01_run() {
    class R7C rowvector arr
    class R7W scalar w
    pointer(class R7C scalar) scalar p

    arr = R7C(1, 2); arr[2].x = 7
    st_numscalar("r7_f1_r", arr[2].bump(r7_reset(arr)))
    st_numscalar("r7_f1_x", arr[2].x)

    arr = R7C(1, 2); arr[2].x = 7
    p = &(arr[2])
    st_numscalar("r7_f2_r", p->bump(r7_reset(arr)))
    st_numscalar("r7_f2_x", arr[2].x)

    arr = R7C(1, 2); arr[2].x = 7
    st_numscalar("r7_f3_r", arr[2].bump_body(arr))
    st_numscalar("r7_f3_x", arr[2].x)

    arr = R7C(1, 2); arr[2].b.x = 7
    st_numscalar("r7_f4_r", arr[2].bump_nested(r7_reset_nested(arr)))
    st_numscalar("r7_f4_x", arr[2].b.x)

    arr = R7C(1, 2); arr[2].b.x = 7
    st_numscalar("r7_f5_r", arr[2].go_sub(arr, arr[2].b.x))
    st_numscalar("r7_f5_x", arr[2].b.x)

    arr = R7C(1, 2); arr[2].b.x = 7
    st_numscalar("r7_f6_r", arr[2].go_subm(arr, arr[2].b.x))
    st_numscalar("r7_f6_x", arr[2].b.x)

    arr = R7C(1, 2); arr[1].x = 7
    st_numscalar("r7_a0_r", arr[1].go_flag(arr, 0))
    st_numscalar("r7_a0_x", arr[1].x)
    arr = R7C(1, 2); arr[1].x = 7
    st_numscalar("r7_a1_r", arr[1].go_flag(arr, 1))
    st_numscalar("r7_a1_x", arr[1].x)

    w = R7W(); w.c.x = 7
    st_numscalar("r7_ws_r", w.c.go_w(w))
    st_numscalar("r7_ws_x", w.c.x)
    w = R7W(); w.c.x = 7
    st_numscalar("r7_wi_r", w.c[1].go_w(w))
    st_numscalar("r7_wi_x", w.c.x)
}
real scalar r7_kd1(real rowvector v) {
    v = (9, 10)
    return(1)
}
real scalar r7_kd2(real rowvector v) {
    v = (9, 10)
    return(2)
}
void r7_deref_fast() {
    real rowvector v, subm
    struct R7Box rowvector arr
    pointer scalar p, q
    real scalar i
    v = (3, 4); p = &v
    st_numscalar("r7_d_val", (*p)[r7_kd1(v)])
    v = (3, 4); p = &v; q = &((*p)[r7_kd1(v)])
    st_numscalar("r7_d_addr", *q)
    v = (3, 4); p = &v
    subm = (*p)[|1, 1 \ 1, r7_kd2(v)|]
    st_numscalar("r7_d_s1", subm[1])
    st_numscalar("r7_d_s2", subm[2])
    arr = R7Box(1, 2); arr[1].x = 10; arr[2].x = 20
    i = 1; p = &(arr[i++..2])
    st_numscalar("r7_d_ai", i)
    st_numscalar("r7_d_ac", cols(*p))
}
void r7_nop() {
}
real scalar r7_bump(real scalar k) {
    k = k + 1
    return(1)
}
real scalar r7_eager() {
    real scalar k, a, b
    k = 0
    a = 0 & r7_bump(k)
    b = 1 | r7_bump(k)
    return(100 * k + 10 * a + b)
}
struct R7MutA {
    struct R7MutB scalar b
}
struct R7MutB {
    struct R7MutA scalar a
}
r7_p01_run()
r7_deref_fast()
st_numscalar("r7_eager_v", r7_eager())
st_numscalar("r7_u1", ustrlower("ΑΣ" + uchar(8217) + "Α") == ("ασ" + uchar(8217) + "α"))
st_numscalar("r7_u2", ustrlower("ΑΣ" + uchar(173) + "Α") == ("ασ" + uchar(173) + "α"))
st_numscalar("r7_u3", ustrlower("ΑΣ^Α") == "ασ^α")
st_numscalar("r7_u4", ustrlower("ΑΣ" + uchar(183) + "Α") == ("ασ" + uchar(183) + "α"))
st_numscalar("r7_u5", ustrlower("ΑΣ" + uchar(8205) + "Α") == ("ασ" + uchar(8205) + "α"))
st_numscalar("r7_u6", ustrlower("ΑΣ" + uchar(688)) == ("ας" + uchar(688)))
st_numscalar("r7_u7", ustrlower("Α" + uchar(8217) + "Σ") == ("α" + uchar(8217) + "ς"))
st_numscalar("r7_u8", ustrlower("Α" + uchar(173) + "Σ") == ("α" + uchar(173) + "ς"))
st_numscalar("r7_u9", ustrlower("Α" + uchar(183) + "Σ") == ("α" + uchar(183) + "ς"))
end
capture mata: (void)(r7_nop() & 1)
scalar r7_rc_and_l = _rc
capture mata: (void)(1 | r7_nop())
scalar r7_rc_or_r = _rc
capture mata: (void)(0 & r7_nop())
scalar r7_rc_and_r = _rc
capture mata: (void)(r7_nop() | 0)
scalar r7_rc_or_l = _rc
capture mata: _r7_cyc = R7MutA()
scalar r7_rc_cyc = _rc
* @OBSERVE
"##;
    let case = DiffCase::new(
        "mata_m1_round7_receiver_unicode_logical_cycle_fast_deref",
        script,
    )
    .require_scalars(scalars(&[
        "r7_f1_r",
        "r7_f1_x",
        "r7_f2_r",
        "r7_f2_x",
        "r7_f3_r",
        "r7_f3_x",
        "r7_f4_r",
        "r7_f4_x",
        "r7_f5_r",
        "r7_f5_x",
        "r7_f6_r",
        "r7_f6_x",
        "r7_a0_r",
        "r7_a0_x",
        "r7_a1_r",
        "r7_a1_x",
        "r7_ws_r",
        "r7_ws_x",
        "r7_wi_r",
        "r7_wi_x",
        "r7_d_val",
        "r7_d_addr",
        "r7_d_s1",
        "r7_d_s2",
        "r7_d_ai",
        "r7_d_ac",
        "r7_eager_v",
        "r7_u1",
        "r7_u2",
        "r7_u3",
        "r7_u4",
        "r7_u5",
        "r7_u6",
        "r7_u7",
        "r7_u8",
        "r7_u9",
        "r7_rc_and_l",
        "r7_rc_or_r",
        "r7_rc_and_r",
        "r7_rc_or_l",
        "r7_rc_cyc",
    ]));
    run_with_ast_and_fast(&case);
}

#[test]
fn mata_m1_round8_view_fread_struct_depth() {
    let mut struct_defs = String::from("struct R8G1 {\n    real scalar x\n}\n");
    for i in 2..=100 {
        struct_defs.push_str(&format!(
            "struct R8G{i} {{\n    struct R8G{} scalar nxt\n}}\n",
            i - 1
        ));
    }
    let script = format!(
        r#"clear all
set obs 3
gen double x = _n
tempfile r8f
mata:
fh = fopen(st_local("r8f"), "w")
fwrite(fh, "hello!")
fclose(fh)
fh = fopen(st_local("r8f"), "r")
s_read = fread(fh, 8388608)
fclose(fh)
st_numscalar("r8_fread_len", strlen(s_read))
st_numscalar("r8_fread_ok", s_read == "hello!")

struct R8GV {{
    real colvector v
}}
struct R8GV scalar r8g_make() {{
    struct R8GV scalar s
    st_view(s.v, ., "x")
    return(s)
}}
void r8g_view_run() {{
    struct R8GV scalar b
    real colvector a
    b = r8g_make()
    st_numscalar("r8_iv_bv", isview(b.v))
    a = b.v
    st_numscalar("r8_iv_abv", isview(a))
    a[1] = 77
    st_numscalar("r8_after_a", b.v[1])
    b.v[1] = 55
    st_numscalar("r8_after_bv", b.v[1])
    st_numscalar("r8_a_kept", a[1])
}}
{struct_defs}
void r8g_depth_run() {{
    struct R8G65 scalar s65
    struct R8G100 scalar s100
    s65 = R8G65()
    s100 = R8G100()
    st_numscalar("r8_s65_ok", eltype(s65) == "struct")
    st_numscalar("r8_s100_ok", eltype(s100) == "struct")
}}
r8g_view_run()
r8g_depth_run()
end
scalar r8_x1 = x[1]
* @OBSERVE
"#
    );
    let case = DiffCase::new("mata_m1_round8_view_fread_struct_depth", &script).require_scalars(
        scalars(&[
            "r8_fread_len",
            "r8_fread_ok",
            "r8_iv_bv",
            "r8_iv_abv",
            "r8_after_a",
            "r8_after_bv",
            "r8_a_kept",
            "r8_s65_ok",
            "r8_s100_ok",
            "r8_x1",
        ]),
    );
    run_with_ast_and_fast(&case);
}

#[test]
fn mata_m1_round10_var_ctor_stritrim_self_vec() {
    let script = r#"clear all
mata:
class R10GVary {
public:
    real rowvector big
    real scalar id
    void new()
}
void R10GVary::new() {
    external real scalar r10g_k
    r10g_k = r10g_k + 1
    id = r10g_k
    if (r10g_k == 1) big = J(1, 5000, 1)
}
struct R10GNode {
    struct R10GNode rowvector kids_r
    struct R10GNode colvector kids_c
}
void r10g_run() {
    external real scalar r10g_k
    class R10GVary rowvector v
    struct R10GNode scalar nd
    string scalar s
    string rowvector out
    r10g_k = 0
    v = R10GVary(1, 100)
    st_numscalar("r10_vcols", cols(v))
    st_numscalar("r10_v1", cols(v[1].big))
    st_numscalar("r10_v100", cols(v[100].big))

    s = "a" + " " * 10000 + "b"
    out = stritrim(J(1, 40, s))
    st_numscalar("r10_itrim_sum", sum(strlen(out)))
    st_numscalar("r10_itrim_pad", stritrim("  a    b   ") == "  a b   ")
    st_numscalar("r10_itrim_all", stritrim("    ") == "    ")
    st_numscalar("r10_itrim_empty", stritrim("") == "")

    nd = R10GNode()
    st_numscalar("r10_kr_r", rows(nd.kids_r))
    st_numscalar("r10_kr_c", cols(nd.kids_r))
    st_numscalar("r10_kc_r", rows(nd.kids_c))
    st_numscalar("r10_kc_c", cols(nd.kids_c))
}
r10g_run()
end
* @OBSERVE
"#;
    let case = DiffCase::new("mata_m1_round10_var_ctor_stritrim_self_vec", script).require_scalars(
        scalars(&[
            "r10_vcols",
            "r10_v1",
            "r10_v100",
            "r10_itrim_sum",
            "r10_itrim_pad",
            "r10_itrim_all",
            "r10_itrim_empty",
            "r10_kr_r",
            "r10_kr_c",
            "r10_kc_r",
            "r10_kc_c",
        ]),
    );
    run_with_ast_and_fast(&case);
}

#[test]
fn mata_m1_round11_ptr_detach_and_wide_colsum() {
    let mut fields = String::new();
    for i in 1..=52 {
        fields.push_str(&format!("    real scalar f{i}\n"));
    }
    let script = format!(
        r#"clear all
tempfile r11f
mata:
struct R11GBox {{
    real scalar x
}}
struct R11GOuter {{
    struct R11GBox scalar b
}}
struct R11GBig {{
{fields}}}
class R11GHolder {{
public:
    struct R11GBig scalar d
    void new()
}}
void R11GHolder::new() {{
    external struct R11GBig scalar r11g_shared
    d = r11g_shared
}}
void r11g_store(real scalar x, pointer scalar p) {{
    p = &x
}}
void r11g_forward(real scalar x, pointer scalar p) {{
    r11g_store(x, p)
}}
void r11g_store_nested(struct R11GBox scalar b, pointer scalar p) {{
    p = &(b.x)
}}
void r11g_run(string scalar fpath) {{
    external struct R11GBig scalar r11g_shared
    struct R11GBox scalar b
    struct R11GOuter scalar o
    struct R11GBox matrix a
    pointer scalar p, q, r, p2, r2, pf, rf
    pointer(struct R11GBox) scalar p1, r1
    class R11GHolder rowvector h
    real scalar fh
    string scalar s_get, s_read
    real matrix x
    real colvector w

    // C1: forwarded member pointer + direct member pointer
    b = R11GBox(); b.x = 7
    q = &(b.x)
    r11g_forward(b.x, p)
    st_numscalar("r11_c1_eq0", p == q)
    b = R11GBox(); b.x = 5
    r = &(b.x)
    st_numscalar("r11_c1_p", *p)
    st_numscalar("r11_c1_q", *q)
    st_numscalar("r11_c1_eq1", p == q)
    st_numscalar("r11_c1_eqnew", p == r)
    *p = 19
    st_numscalar("r11_c1_pw", *p)
    st_numscalar("r11_c1_qw", *q)
    st_numscalar("r11_c1_bx", b.x)

    // C2: nested member pointer through struct arg
    o = R11GOuter(); o.b.x = 7
    r11g_store_nested(o.b, p)
    o = R11GOuter(); o.b.x = 5
    r = &(o.b.x)
    st_numscalar("r11_c2_p", *p)
    st_numscalar("r11_c2_eqnew", p == r)
    *p = 23
    st_numscalar("r11_c2_pw", *p)
    st_numscalar("r11_c2_obx", o.b.x)

    // C3: replacing o.b keeps &(o.b) attached and detaches &(o.b.x)
    o = R11GOuter(); o.b.x = 7
    p1 = &(o.b); p2 = &(o.b.x)
    o.b = R11GBox(); o.b.x = 5
    r1 = &(o.b); r2 = &(o.b.x)
    st_numscalar("r11_c3_p1x", p1->x)
    st_numscalar("r11_c3_p2", *p2)
    st_numscalar("r11_c3_eq1", p1 == r1)
    st_numscalar("r11_c3_eq2", p2 == r2)

    // C4: replacing o detaches &(o.b) and re-roots &(o.b.x) onto it
    o = R11GOuter(); o.b.x = 7
    p1 = &(o.b); p2 = &(o.b.x)
    o = R11GOuter(); o.b.x = 5
    *p2 = 19
    r2 = &(p1->x)
    st_numscalar("r11_c4_p1x", p1->x)
    st_numscalar("r11_c4_p2", *p2)
    st_numscalar("r11_c4_eq", p2 == r2)
    st_numscalar("r11_c4_obx", o.b.x)

    // C5: overwriting a[2,1] detaches &(a[2,1].x), while overwriting sibling a[1,2] keeps
    //     &(a[2,1].x) attached.
    a = R11GBox(2, 2); a[2, 1].x = 21
    pf = &(a[2, 1].x)
    a[2, 1] = R11GBox(); a[2, 1].x = 55
    rf = &(a[2, 1].x)
    st_numscalar("r11_c5_pf", *pf)
    st_numscalar("r11_c5_eqf", pf == rf)
    *pf = 77
    st_numscalar("r11_c5_pfw", *pf)
    st_numscalar("r11_c5_a21x", a[2, 1].x)
    a[1, 2] = R11GBox(); a[1, 2].x = 44
    a[2, 1].x = 88
    st_numscalar("r11_c5_rf_kept", *rf)

    // C6: rowshape(a, 4) detaches saved element-member pointer
    a = R11GBox(2, 2)
    a[1, 1].x = 11; a[1, 2].x = 12; a[2, 1].x = 31; a[2, 2].x = 32
    pf = &(a[2, 1].x)
    a = rowshape(a, 4)
    *pf = 99
    st_numscalar("r11_c6_pf", *pf)
    st_numscalar("r11_c6_a31", a[3, 1].x)

    // Replaceable nested 52-field struct in constructor
    r11g_shared = R11GBig()
    r11g_shared.f1 = 9
    h = R11GHolder(1, 200)
    st_numscalar("r11_hcols", cols(h))
    st_numscalar("r11_hf1", h[200].d.f1)

    // Unterminated fget() and short fread()
    fh = fopen(fpath, "w")
    fwrite(fh, "x" * 16385)
    fclose(fh)
    fh = fopen(fpath, "r")
    s_get = fget(fh)
    fclose(fh)
    fh = fopen(fpath, "r")
    s_read = fread(fh, 65536)
    fclose(fh)
    st_numscalar("r11_fget_len", strlen(s_get))
    st_numscalar("r11_fread_len", strlen(s_read))

    // Wide reductions (> 256 cols)
    x = J(3, 600, 1.25)
    x[2, 300] = -0.5
    x[3, 600] = 2.75
    w = (1 \ 2 \ 3)
    st_numscalar("r11_cs", sum(colsum(x)))
    st_numscalar("r11_qcs", sum(quadcolsum(x)))
    st_numscalar("r11_m", sum(mean(x)))
    st_numscalar("r11_mw", sum(mean(x, w)))
    st_numscalar("r11_mn", sum(colmin(x)))
    st_numscalar("r11_mx", sum(colmax(x)))
}}
r11g_run(st_local("r11f"))
end
* @OBSERVE
"#
    );
    let case = DiffCase::new("mata_m1_round11_ptr_detach_and_wide_colsum", &script)
        .require_scalars(scalars(&[
            "r11_c1_eq0",
            "r11_c1_p",
            "r11_c1_q",
            "r11_c1_eq1",
            "r11_c1_eqnew",
            "r11_c1_pw",
            "r11_c1_qw",
            "r11_c1_bx",
            "r11_c2_p",
            "r11_c2_eqnew",
            "r11_c2_pw",
            "r11_c2_obx",
            "r11_c3_p1x",
            "r11_c3_p2",
            "r11_c3_eq1",
            "r11_c3_eq2",
            "r11_c4_p1x",
            "r11_c4_p2",
            "r11_c4_eq",
            "r11_c4_obx",
            "r11_c5_pf",
            "r11_c5_eqf",
            "r11_c5_pfw",
            "r11_c5_a21x",
            "r11_c5_rf_kept",
            "r11_c6_pf",
            "r11_c6_a31",
            "r11_hcols",
            "r11_hf1",
            "r11_fget_len",
            "r11_fread_len",
            "r11_cs",
            "r11_qcs",
            "r11_m",
            "r11_mw",
            "r11_mn",
            "r11_mx",
        ]));
    run_with_ast_and_fast(&case);
}

#[test]
fn mata_m1_round12_same_object_ptr_parity() {
    let script = r#"
clear all
mata:
struct R12G {
    real scalar x
    real scalar y
}
struct R12GO {
    struct R12G scalar b
}
struct R12G scalar r12g_idf(struct R12G scalar s) {
    return(s)
}
struct R12G scalar r12g_wrap_idf(struct R12G scalar s) {
    return(r12g_idf(s))
}
struct R12G scalar r12g_setf(struct R12G scalar s, real scalar v) {
    s.y = v
    return(s)
}
struct R12G scalar r12g_copyf(struct R12G scalar s) {
    struct R12G scalar t
    t = s
    return(t)
}
void r12g_self_assign(struct R12G scalar s) {
    s = s
}
struct R12G rowvector r12g_idv(struct R12G rowvector v) {
    return(v)
}
struct R12G rowvector r12g_copyv(struct R12G rowvector v) {
    struct R12G rowvector t
    t = v
    return(t)
}
void r12g_run() {
    struct R12G scalar b, c, other
    struct R12G rowvector a, ac
    struct R12GO scalar o, oc
    pointer scalar p, pb, p1, p2

    b = R12G(); b.x = 1; p = &(b.x); b = b; b.x = 90; st_numscalar("r12_01a", *p); *p = 91; st_numscalar("r12_01b", b.x)
    b = R12G(); b.x = 1; p = &(b.x); b = (b); b.x = 90; st_numscalar("r12_02a", *p); *p = 91; st_numscalar("r12_02b", b.x)
    b = R12G(); b.x = 1; pb = &b; p = &(b.x); b = *pb; b.x = 90; st_numscalar("r12_03a", *p); *p = 91; st_numscalar("r12_03b", b.x)
    b = R12G(); b.x = 1; p = &(b.x); swap(b, b); b.x = 90; st_numscalar("r12_04a", *p); *p = 91; st_numscalar("r12_04b", b.x)
    b = R12G(); b.x = 1; p = &(b.x); b = r12g_idf(b); b.x = 90; st_numscalar("r12_05a", *p); *p = 91; st_numscalar("r12_05b", b.x)
    b = R12G(); b.x = 1; p = &(b.x); b = r12g_setf(b, 5); b.x = 90; st_numscalar("r12_06a", *p); *p = 91; st_numscalar("r12_06b", b.x); st_numscalar("r12_06y", b.y)
    b = R12G(); b.x = 1; p = &(b.x); b = r12g_wrap_idf(b); b.x = 90; st_numscalar("r12_07a", *p); *p = 91; st_numscalar("r12_07b", b.x)
    b = R12G(); b.x = 1; p = &(b.x); r12g_self_assign(b); b.x = 90; st_numscalar("r12_08a", *p); *p = 91; st_numscalar("r12_08b", b.x)
    a = R12G(1, 3); a[2].x = 2; p = &(a[2].x); a = a; a[2].x = 90; st_numscalar("r12_09a", *p); *p = 91; st_numscalar("r12_09b", a[2].x)
    a = R12G(1, 3); a[2].x = 2; p = &(a[2].x); a = r12g_idv(a); a[2].x = 90; st_numscalar("r12_10a", *p); *p = 91; st_numscalar("r12_10b", a[2].x)
    a = R12G(1, 3); a[2].x = 2; p = &(a[2].x); a[1, (1,2)] = a[1, (1,2)]; a[2].x = 90; st_numscalar("r12_12a", *p); *p = 91; st_numscalar("r12_12b", a[2].x)
    a = R12G(1, 3); a[1].x = 1; a[2].x = 2; other = R12G(); other.x = 7; p1 = &(a[1].x); p2 = &(a[2].x); a[1, (1,2)] = (other, a[2]); a[1].x = 80; a[2].x = 90; st_numscalar("r12_13a", *p1); st_numscalar("r12_13b", *p2)
    o = R12GO(); o.b.x = 2; p = &(o.b.x); o.b = o.b; o.b.x = 90; st_numscalar("r12_14a", *p); *p = 91; st_numscalar("r12_14b", o.b.x)
    o = R12GO(); o.b.x = 2; p = &(o.b.x); o = o; o.b.x = 90; st_numscalar("r12_15a", *p); *p = 91; st_numscalar("r12_15b", o.b.x)
    o = R12GO(); o.b.x = 2; p = &(o.b.x); o.b = r12g_setf(o.b, 5); o.b.x = 90; st_numscalar("r12_16a", *p); *p = 91; st_numscalar("r12_16b", o.b.x)
    b = R12G(); b.x = 1; c = b; p = &(b.x); b = c; b.x = 90; st_numscalar("r12_17a", *p); *p = 91; st_numscalar("r12_17b", b.x)
    b = R12G(); b.x = 1; p = &(b.x); c = b; b = c; b.x = 90; st_numscalar("r12_18a", *p); *p = 91; st_numscalar("r12_18b", b.x)
    b = R12G(); b.x = 1; p = &(b.x); b = r12g_copyf(b); b.x = 90; st_numscalar("r12_19a", *p); *p = 91; st_numscalar("r12_19b", b.x)
    b = R12G(); b.x = 1; c = b; b.y = 9; p = &(b.x); b = c; b.x = 90; st_numscalar("r12_20a", *p); *p = 91; st_numscalar("r12_20b", b.x)
    b = R12G(); b.x = 1; c = b; p = &(b.x); b = r12g_idf(c); b.x = 90; st_numscalar("r12_21a", *p); *p = 91; st_numscalar("r12_21b", b.x)
    b = R12G(); b.x = 1; p = &(b.x); b = R12G(); b.x = 90; st_numscalar("r12_22a", *p); *p = 91; st_numscalar("r12_22b", b.x)
    b = R12G(); b.x = 1; p = &(b.x); b = J(1, 1, b); b.x = 90; st_numscalar("r12_23a", *p); *p = 91; st_numscalar("r12_23b", b.x)
    a = R12G(1, 2); a[2].x = 2; other = R12G(); p = &(a[2].x); a = (a, other); a[2].x = 90; st_numscalar("r12_24a", *p); *p = 91; st_numscalar("r12_24b", a[2].x)
    a = R12G(1, 3); a[2].x = 2; p = &(a[2].x); a = r12g_copyv(a); a[2].x = 90; st_numscalar("r12_25a", *p); *p = 91; st_numscalar("r12_25b", a[2].x)
    a = R12G(1, 3); a[2].x = 2; p = &(a[2].x); ac = a; a[2] = ac[2]; a[2].x = 90; st_numscalar("r12_26a", *p); *p = 91; st_numscalar("r12_26b", a[2].x)
    o = R12GO(); o.b.x = 2; p = &(o.b.x); oc = o; o = oc; o.b.x = 90; st_numscalar("r12_27a", *p); *p = 91; st_numscalar("r12_27b", o.b.x)
    o = R12GO(); o.b.x = 2; p = &(o.b.x); oc = o; o.b = oc.b; o.b.x = 90; st_numscalar("r12_28a", *p); *p = 91; st_numscalar("r12_28b", o.b.x)
    o = R12GO(); o.b.x = 2; oc = o; p = &(o.b.x); o.b = oc.b; o.b.x = 90; st_numscalar("r12_29a", *p); *p = 91; st_numscalar("r12_29b", o.b.x)
}
r12g_run()
end
* @OBSERVE
"#;
    let case = DiffCase::new("mata_m1_round12_same_object_ptr_parity", script).require_scalars(
        scalars(&[
            "r12_01a", "r12_01b", "r12_02a", "r12_02b", "r12_03a", "r12_03b", "r12_04a", "r12_04b",
            "r12_05a", "r12_05b", "r12_06a", "r12_06b", "r12_06y", "r12_07a", "r12_07b", "r12_08a",
            "r12_08b", "r12_09a", "r12_09b", "r12_10a", "r12_10b", "r12_12a", "r12_12b", "r12_13a",
            "r12_13b", "r12_14a", "r12_14b", "r12_15a", "r12_15b", "r12_16a", "r12_16b", "r12_17a",
            "r12_17b", "r12_18a", "r12_18b", "r12_19a", "r12_19b", "r12_20a", "r12_20b", "r12_21a",
            "r12_21b", "r12_22a", "r12_22b", "r12_23a", "r12_23b", "r12_24a", "r12_24b", "r12_25a",
            "r12_25b", "r12_26a", "r12_26b", "r12_27a", "r12_27b", "r12_28a", "r12_28b", "r12_29a",
            "r12_29b",
        ]),
    );
    run_with_ast_and_fast(&case);
}

#[test]
fn mata_m1_round13_detached_ptr_survival_parity() {
    // Live StataNow/SE 19.5 parity for detached empty-path member pointers surviving callee &
    // pending-argument slot teardown when zero other member references are live.
    let script = r#"
mata:
struct R13S {
    real scalar x
    real scalar y
}
struct R13O {
    struct R13S scalar b
}
void r13_rep(real scalar a, struct R13S scalar s) {
    s = R13S()
    a = 42
}
pointer scalar r13_rep_ret(real scalar a, struct R13S scalar s) {
    pointer scalar p
    p = &a
    s = R13S()
    a = 43
    return(p)
}
void r13_rep_out(real scalar a, struct R13S scalar s, pointer scalar p) {
    p = &a
    s = R13S()
    a = 44
}
void r13_rep_o(real scalar a, struct R13O scalar o) {
    o = R13O()
    a = 45
}
void r13_rep_ob(struct R13S scalar a, struct R13O scalar o) {
    o = R13O()
    a.x = 46
}
real scalar r13_reset_ret(struct R13S scalar s, real scalar k) {
    s = R13S()
    s.x = 99
    return(k)
}
void r13_put2(real scalar a, real scalar k) {
    a = a + k
}

void r13_c1() {
    struct R13S scalar b
    pointer scalar q
    b = R13S(); b.x = 1; q = &(b.x); r13_rep(b.x, b)
    st_numscalar("r13_1", *q); st_numscalar("r13_1b", b.x)
}
void r13_c2() {
    struct R13S scalar b
    pointer scalar q
    b = R13S(); b.x = 1; q = r13_rep_ret(b.x, b)
    st_numscalar("r13_2", *q); st_numscalar("r13_2b", b.x)
}
void r13_c3() {
    struct R13S scalar b
    pointer scalar q
    b = R13S(); b.x = 1; r13_rep_out(b.x, b, q)
    st_numscalar("r13_3", *q); st_numscalar("r13_3b", b.x)
}
void r13_c4() {
    struct R13O scalar o
    pointer scalar q
    o = R13O(); o.b.x = 1; q = &(o.b.x); r13_rep_o(o.b.x, o)
    st_numscalar("r13_4", *q); st_numscalar("r13_4b", o.b.x)
}
void r13_c5() {
    struct R13O scalar o
    pointer(struct R13S scalar) scalar q
    o = R13O(); o.b.x = 1; q = &(o.b); r13_rep_ob(o.b, o)
    st_numscalar("r13_5", q->x); st_numscalar("r13_5b", o.b.x)
}
void r13_c6() {
    struct R13S scalar b
    pointer scalar q
    b = R13S(); b.x = 30; q = &(b.x); r13_put2(b.x, r13_reset_ret(b, 17))
    st_numscalar("r13_6", *q); st_numscalar("r13_6b", b.x)
}
r13_c1()
r13_c2()
r13_c3()
r13_c4()
r13_c5()
r13_c6()
r13_gb = R13S(); r13_gb.x = 1; r13_gq = &(r13_gb.x); r13_rep(r13_gb.x, r13_gb)
st_numscalar("r13_7", *r13_gq); st_numscalar("r13_7b", r13_gb.x)
end
* @OBSERVE
"#;
    let case = DiffCase::new("mata_m1_round13_detached_ptr_survival_parity", script)
        .require_scalars(scalars(&[
            "r13_1", "r13_1b", "r13_2", "r13_2b", "r13_3", "r13_3b", "r13_4", "r13_4b", "r13_5",
            "r13_5b", "r13_6", "r13_6b", "r13_7", "r13_7b",
        ]));
    run_with_ast_and_fast(&case);
}
