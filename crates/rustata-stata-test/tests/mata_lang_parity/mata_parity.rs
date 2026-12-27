//! Differential coverage of the Rustata Mata VM against StataNow/SE 19.5:
//!
//! 1. control flow (`if`/`else if`, `for`, `while`, `do ... while`, `goto`, `break`,
//!    `continue`, recursion), subscripts (list, range, permutation, assignment), operators
//!    (colon, Kronecker, ranges, logical, ternary, increments, strings, missing ordering);
//! 2. pass-by-reference aliasing, temporaries, output arguments, structs, pointers, function
//!    pointers, externals, optional arguments, and re-entrant `stata()` / nested `mata`;
//! 3. dataset views (`st_view` write-through, copy, rebind, string views, subviews);
//! 4. linear algebra, statistics, distributions, `asarray`, empty matrices, missing values;
//! 5. unresolved functions (`r(3499)`) and the other Mata return codes; Rustata-only: a
//!    positively identified compiled library is `r(199)` and interrupt polling ends a running
//!    loop with `r(1)`;
//! 6. `.ado`-embedded Mata (private to the file, a `MataFn` trace entry with the file's exact
//!    SHA-256 on every call) and a `.mata` file run with `do`;
//! 7. session behaviour: per-statement macro expansion in `mata` blocks, prefixed blocks,
//!    atomic `.ado` loads, `clear mata` versus cached `.ado` helpers, and `.mata` files run
//!    from an `.ado` program;
//! 8. the `recast` command (also through Mata `_stata()`);
//! 9. regressions for W3-A Review #1 (P1 #1-#19 and the interrupt poll of #13), each script a
//!    black-box probe of Stata 19.5 that observes only scalars, matrices, and return codes.
//!
//! Clean-room: every `.ado` / `.mata` fixture is synthetic Mata authored inline in this file
//! (never StataCorp source) and admitted via `with_pinned_source` with its SHA-256; the
//! comparison reads only scalars, matrices, and return codes.

use std::cell::Cell;
use std::fs;
use std::path::PathBuf;
use std::sync::{Mutex, MutexGuard};

use rustata_kernel::session::{AdoSysdirs, StataSession};
use rustata_mata::host::{
    AddVarType, ExecStataOptions, MatrixStripe, ObsSpec, SelectVar, VarRef, VarSpec,
};
use rustata_mata::vm::{MataVm, RunOptions};
use rustata_mata::{
    MataError, MataHost, MataReal, MataResult, MataValue, RealMatrix, StringMatrix, ViewHandle,
};
use rustata_stata_test::{
    DiffCase, DifferentialEngine, ExecutionTraceEntry, GoldenStore, RustataEngine, TraceKind,
    live_engine_lock, run_case_from_env, scalar_key, sha256_hex,
};

const PROVENANCE: &str = "synthetic AIE-72 Mata fixture authored inline in crates/rustata-stata-test/tests/mata_parity.rs (no StataCorp source)";

/// Serializes the runs of a live Stata in this module.
static ENGINE_LOCK: Mutex<()> = Mutex::new(());

fn engine_lock() -> Option<MutexGuard<'static, ()>> {
    live_engine_lock(&ENGINE_LOCK)
}

fn run(case: &DiffCase) {
    run_case_from_env(case, &GoldenStore::workspace_default())
        .unwrap_or_else(|e| panic!("parity failed for {}: {e:?}", case.case_id));
}

fn scalars(names: &[&str]) -> Vec<String> {
    names.iter().map(|n| scalar_key::scalar(n)).collect()
}

fn matrices(names: &[&str]) -> Vec<String> {
    names.iter().map(|n| (*n).to_string()).collect()
}

/// Admit a synthetic `.ado` / `.mata` fixture as a pinned input file of `case`.
fn pin(case: DiffCase, rel: &str, body: &str) -> DiffCase {
    let bytes = body.as_bytes().to_vec();
    let sha = sha256_hex(&bytes);
    case.with_input_file(rel, bytes)
        .with_pinned_source(rel, sha, PROVENANCE)
}

fn mata_fn_entries<'a>(
    trace: &'a [ExecutionTraceEntry],
    name: &str,
) -> Vec<&'a ExecutionTraceEntry> {
    trace
        .iter()
        .filter(|e| matches!(e.kind, TraceKind::MataFn) && e.name == name)
        .collect()
}

// =============================================================================================
// 1. Control flow, subscripts, operators
// =============================================================================================

#[test]
fn mata_parity_control_flow() {
    let _guard = engine_lock();
    let script = r#"
clear all
mata:
real scalar fib(real scalar n)
{
    if (n <= 1) return(n)
    return(fib(n - 1) + fib(n - 2))
}
real scalar sumto(real scalar n)
{
    real scalar i, s
    s = 0
    for (i = 1; i <= n; i++) {
        if (mod(i, 3) == 0) continue
        if (i > 50) break
        s = s + i
    }
    return(s)
}
real scalar collatz(real scalar n)
{
    real scalar k
    k = 0
    while (n > 1) {
        if (mod(n, 2) == 0) n = n / 2
        else n = 3 * n + 1
        k++
    }
    return(k)
}
real scalar dowhile(real scalar n)
{
    real scalar k
    k = 0
    do {
        k = k + n
        n--
    } while (n > 0)
    return(k)
}
real scalar gotos(real scalar n)
{
    real scalar k
    k = 0
top:
    k = k + 1
    if (k < n) goto top
    return(k)
}
real scalar classify(real scalar x)
{
    if (x < 0) return(-1)
    else if (x == 0) return(0)
    else if (x < 10) return(1)
    else return(2)
}
real scalar nested(real scalar n)
{
    real scalar i, j, c
    c = 0
    for (i = 1; i <= n; i++) {
        for (j = 1; j <= n; j++) {
            if (j > i) break
            c = c + i * j
        }
    }
    return(c)
}
string scalar cond_str(real scalar x)
{
    return(x > 0 ? "pos" : "nonpos")
}
st_numscalar("fib15", fib(15))
st_numscalar("sumto", sumto(100))
st_numscalar("collatz27", collatz(27))
st_numscalar("dowhile", dowhile(4))
st_numscalar("gotos", gotos(7))
st_numscalar("cls_neg", classify(-3))
st_numscalar("cls_zero", classify(0))
st_numscalar("cls_small", classify(5))
st_numscalar("cls_big", classify(50))
st_numscalar("nested", nested(5))
st_strscalar("cond_pos", cond_str(2))
st_strscalar("cond_neg", cond_str(-2))
total = 0
for (i = 1; i <= 10; i++) total = total + i
st_numscalar("top_for", total)
k = 0
while (k < 5) k = k + 2
st_numscalar("top_while", k)
if (total > 50) st_numscalar("top_if", 1)
else st_numscalar("top_if", 0)
end
* @OBSERVE
"#;
    let case = DiffCase::new("mata_parity_control_flow", script).require_scalars(scalars(&[
        "fib15",
        "sumto",
        "collatz27",
        "dowhile",
        "gotos",
        "cls_neg",
        "cls_zero",
        "cls_small",
        "cls_big",
        "nested",
        "cond_pos",
        "cond_neg",
        "top_for",
        "top_while",
        "top_if",
    ]));
    run(&case);
}

#[test]
fn mata_parity_subscripts_and_operators() {
    let _guard = engine_lock();
    let script = r#"
clear all
local k = 7
mata:
A = (1, 2, 3 \ 4, 5, 6 \ 7, 8, 9)
st_matrix("sub_rows", A[(3 \ 1), .])
st_matrix("sub_cols", A[., (2, 3)])
st_matrix("sub_range", A[|2, 2 \ 3, 3|])
st_numscalar("sub_el", A[2, 3])
st_matrix("sub_perm", A[(3, 1, 2), (3, 2, 1)])
A[2, .] = (10, 11, 12)
st_matrix("asg_row", A)
B = A
B[|1, 1 \ 2, 2|] = J(2, 2, 0)
st_matrix("asg_range", B)
st_matrix("asg_orig", A)
st_matrix("op_kron", (1, 2) # (1 \ 1))
st_matrix("op_colmul", (1, 2, 3) :* (4, 5, 6 \ 1, 1, 1))
st_matrix("op_colvec", (1 \ 2) :+ (1, 2 \ 3, 4))
st_matrix("op_coldiv", (2, 4) :/ (2, 0))
st_matrix("op_colpow", (2, 3) :^ 2)
st_matrix("op_mul", A * A')
st_matrix("op_cmp", (1, 2, 3) :>= 2)
st_matrix("op_logic", (((1, 0, 1) :& (1, 1, 0)), ((1, 0, 0) :| (0, 0, 1))))
st_numscalar("op_and", (1 & 0) + 2 * (1 | 0) + 4 * !0)
st_numscalar("op_ternary", 3 > 2 ? 10 : 20)
st_matrix("op_range", (1..4) \ (4..1))
st_matrix("op_colrange", (1::3)')
st_matrix("op_neg", -(1, -2))
st_matrix("op_div", (2, 4) / 4)
st_numscalar("op_pow", 2 ^ 10)
st_numscalar("op_eq", ((1, 2) == (1, 2)) + 2 * ((1, 2) != (1, 3)) + 4 * ("a" == 1))
x = 5
x++
x--
++x
st_numscalar("incdec", x)
y = 2
y = y * 3 + 1
st_numscalar("assign", y)
st_numscalar("str_ops", strlen("ab" + "cd") + 10 * ("ab" < "b"))
st_strscalar("str_mul", "ab" * 3)
st_strscalar("str_colmul", ("x" :* 2) + "|")
st_numscalar("miss_cmp", (. > 1e300) + 2 * (.a > .) + 4 * (.z > .a))
st_numscalar("miss_arith", missing(1 + .) + 2 * missing(0 / 0))
st_numscalar("macro", `k' * 2)
st_numscalar("trans", sum((1, 2 \ 3, 4)' :* (1, 0 \ 0, 1)))
end
* @OBSERVE
"#;
    let case = DiffCase::new("mata_parity_subscripts_operators", script)
        .require_scalars(scalars(&[
            "sub_el",
            "op_and",
            "op_ternary",
            "op_pow",
            "op_eq",
            "incdec",
            "assign",
            "str_ops",
            "str_mul",
            "str_colmul",
            "miss_cmp",
            "miss_arith",
            "macro",
            "trans",
        ]))
        .require_matrices(matrices(&[
            "sub_rows",
            "sub_cols",
            "sub_range",
            "sub_perm",
            "asg_row",
            "asg_range",
            "asg_orig",
            "op_kron",
            "op_colmul",
            "op_colvec",
            "op_coldiv",
            "op_colpow",
            "op_mul",
            "op_cmp",
            "op_logic",
            "op_range",
            "op_colrange",
            "op_neg",
            "op_div",
        ]));
    run(&case);
}

// =============================================================================================
// 2. Aliasing, temporaries, output arguments, structs, pointers, re-entrancy
// =============================================================================================

#[test]
fn mata_parity_aliasing_structs_pointers_reentrancy() {
    let _guard = engine_lock();
    let script = r#"
clear all
mata:
void setto(real matrix x, real scalar v)
{
    x = J(rows(x), cols(x), v)
}
void swap2(transmorphic a, transmorphic b)
{
    transmorphic t
    t = a
    a = b
    b = t
}
real scalar addone(real scalar x)
{
    x = x + 1
    return(x)
}
void same(real matrix a, real matrix b)
{
    a[1, 1] = 99
    b[1, 1] = b[1, 1] + 1
}
real scalar optargs(real scalar a, | real scalar b)
{
    if (args() == 1) b = 100
    return(a + b)
}
struct point {
    real scalar x, y
    string scalar label
}
struct point scalar mkpoint(real scalar x, real scalar y)
{
    struct point scalar p
    p.x = x
    p.y = y
    p.label = "P"
    return(p)
}
real scalar norm2(struct point scalar p) return(p.x^2 + p.y^2)
void movept(struct point scalar p, real scalar dx)
{
    p.x = p.x + dx
}
void structdemo()
{
    struct point scalar p, q
    p = mkpoint(3, 4)
    st_numscalar("st_norm", norm2(p))
    movept(p, 10)
    st_numscalar("st_moved", p.x)
    st_strscalar("st_label", p.label)
    q = p
    q.x = 0
    st_numscalar("st_copy", p.x)
    st_numscalar("st_q", q.x)
}
real scalar sq(real scalar v) return(v * v)
real scalar apply(pointer(real scalar function) scalar f, real scalar v) return((*f)(v))
void reent()
{
    external real scalar ext_v
    ext_v = 1
    stata("mata: ext_v = ext_v + 10")
    st_numscalar("reent", ext_v)
}
M = J(2, 3, 1)
setto(M, 7)
st_matrix("out_setto", M)
a = 1
b = "two"
swap2(a, b)
st_strscalar("swap_a", a)
st_numscalar("swap_b", b)
v = 5
r = addone(v)
st_numscalar("ref_v", v)
st_numscalar("ref_r", r)
r2 = addone(v + 0)
st_numscalar("temp_v", v)
st_numscalar("temp_r", r2)
Q = (1, 2 \ 3, 4)
same(Q, Q)
st_matrix("alias_same", Q)
C = Q
C[1, 2] = -1
st_matrix("copy_orig", Q)
st_matrix("copy_new", C)
st_numscalar("opt1", optargs(1))
st_numscalar("opt2", optargs(1, 2))
structdemo()
z = 41
pz = &z
*pz = *pz + 1
st_numscalar("ptr_deref", z)
pz2 = &z
st_numscalar("ptr_null", (pz == NULL) + 2 * (pz == pz2))
pp = &pz
st_numscalar("ptr_ptr", **pp)
st_numscalar("ptr_fn", apply(&sq(), 9))
reent()
stata("scalar from_stata = 5")
nest = 3
stata("mata: nest = nest * 2")
st_numscalar("nested_mata", nest)
st_numscalar("rc_stata", _stata("confirm number abc", 1))
end
* @OBSERVE
"#;
    let case = DiffCase::new("mata_parity_aliasing_structs_pointers", script)
        .require_scalars(scalars(&[
            "swap_a",
            "swap_b",
            "ref_v",
            "ref_r",
            "temp_v",
            "temp_r",
            "opt1",
            "opt2",
            "st_norm",
            "st_moved",
            "st_label",
            "st_copy",
            "st_q",
            "ptr_deref",
            "ptr_null",
            "ptr_ptr",
            "ptr_fn",
            "reent",
            "from_stata",
            "nested_mata",
            "rc_stata",
        ]))
        .require_matrices(matrices(&[
            "out_setto",
            "alias_same",
            "copy_orig",
            "copy_new",
        ]));
    run(&case);
}

// =============================================================================================
// 3. Views
// =============================================================================================

#[test]
fn mata_parity_views_write_through_copy_rebind() {
    let _guard = engine_lock();
    let script = r#"
clear all
set obs 5
gen double x = _n
gen double y = _n * 10
gen str3 s = "a" + string(_n)
mata:
V = .
st_view(V, ., ("x", "y"))
st_numscalar("v_rows", rows(V))
st_numscalar("v_cols", cols(V))
st_numscalar("v_sum", sum(V))
V[2, 1] = 200
V[., 2] = V[., 2] :+ 1
W = V
W[1, 1] = -1
st_numscalar("w_copy", W[1, 1])
st_numscalar("v_after_copy", V[1, 1])
Vsub = .
st_view(Vsub, (1 \ 3), "x")
Vsub[2, 1] = 33
st_numscalar("vsub_rows", rows(Vsub))
V = J(2, 2, 0)
st_numscalar("rebind_rows", rows(V))
S = .
st_sview(S, ., "s")
S[1, 1] = "zz"
st_strscalar("s_view", S[2, 1])
X = st_data(., ("x", "y"))
st_matrix("data_xy", X)
st_store(5, "y", 500)
end
summarize x, meanonly
scalar x_sum = r(sum)
summarize y, meanonly
scalar y_sum = r(sum)
scalar s1 = s[1]
* @OBSERVE
"#;
    let case = DiffCase::new("mata_parity_views", script)
        .require_scalars(scalars(&[
            "v_rows",
            "v_cols",
            "v_sum",
            "w_copy",
            "v_after_copy",
            "vsub_rows",
            "rebind_rows",
            "s_view",
            "x_sum",
            "y_sum",
            "s1",
        ]))
        .require_matrices(matrices(&["data_xy"]));
    run(&case);
}

// =============================================================================================
// 4. Linear algebra, statistics, asarray, empty and missing values
// =============================================================================================

#[test]
fn mata_parity_linear_algebra() {
    let _guard = engine_lock();
    let script = r#"
clear all
mata:
A = (4, 2, 0.6 \ 2, 2, 0.4 \ 0.6, 0.4, 3)
b = (1 \ 2 \ 3)
st_matrix("la_invsym", invsym(A))
st_matrix("la_chol", cholesky(A))
st_matrix("la_luinv", luinv(A))
st_matrix("la_cholinv", cholinv(A))
st_matrix("la_qrinv", qrinv(A))
st_numscalar("la_det", det(A))
st_numscalar("la_rank", rank(A))
st_matrix("la_lusolve", lusolve(A, b))
st_matrix("la_cholsolve", cholsolve(A, b))
st_matrix("la_qrsolve", qrsolve(A, b))
st_matrix("la_svsolve", svsolve(A, b))
st_matrix("la_symevals", symeigenvalues(A))
st_matrix("la_svals", svdsv(A))
S = (1, 1 \ 1, 1)
st_matrix("la_invsym_sing", invsym(S))
st_numscalar("la_diag0", diag0cnt(invsym(S)))
st_matrix("la_invsym_drop", invsym((2, 1, 1 \ 1, 1, 0 \ 1, 0, 1)))
st_matrix("la_luinv_sing", luinv(S))
st_matrix("la_pinv", pinv((1, 2 \ 2, 4 \ 3, 6)))
st_numscalar("la_rank_def", rank((1, 2 \ 2, 4 \ 3, 6)))
st_numscalar("la_cond", cond((2, 0 \ 0, 1)))
st_matrix("la_chol_notpd", cholesky((1, 2 \ 2, 1)))
st_numscalar("la_trace", trace(A))
st_matrix("la_vech", vech(A)')
st_matrix("la_invvech", invvech((1 \ 2 \ 3)))
st_matrix("la_makesym", makesymmetric((1, 0 \ 5, 2)))
st_matrix("la_blockdiag", blockdiag((1, 2), 3))
st_matrix("la_lower", lowertriangle(A))
st_matrix("la_I", I(2) + e(2, 3)[(1 \ 1), (1, 2)])
end
* @OBSERVE
"#;
    let case = DiffCase::new("mata_parity_linear_algebra", script)
        .require_scalars(scalars(&[
            "la_det",
            "la_rank",
            "la_diag0",
            "la_rank_def",
            "la_cond",
            "la_trace",
        ]))
        .require_matrices(matrices(&[
            "la_invsym",
            "la_chol",
            "la_luinv",
            "la_cholinv",
            "la_qrinv",
            "la_lusolve",
            "la_cholsolve",
            "la_qrsolve",
            "la_svsolve",
            "la_symevals",
            "la_svals",
            "la_invsym_sing",
            "la_invsym_drop",
            "la_luinv_sing",
            "la_pinv",
            "la_chol_notpd",
            "la_vech",
            "la_invvech",
            "la_makesym",
            "la_blockdiag",
            "la_lower",
            "la_I",
        ]));
    run(&case);
}

#[test]
fn mata_parity_statistics_and_distributions() {
    let _guard = engine_lock();
    let script = r#"
clear all
mata:
X = (1, 2 \ 3, 5 \ 4, 4 \ 6, 1)
w = (1 \ 2 \ 1 \ 1)
st_matrix("st_cross", cross(X, X))
st_matrix("st_crossw", cross(X, w, X))
st_matrix("st_crossdev", crossdev(X, mean(X), X, mean(X)))
st_matrix("st_quadcross", quadcross(X, X))
st_matrix("st_mean", mean(X))
st_matrix("st_wmean", mean(X, w))
st_matrix("st_var", variance(X))
st_matrix("st_corr", correlation(X))
st_matrix("st_colsum", colsum(X))
st_matrix("st_rowsum", rowsum(X))
st_numscalar("st_sum", sum(X))
st_matrix("st_runsum", runningsum((1 \ 2 \ 3))')
st_matrix("st_sort", sort(X, -2))
st_matrix("st_order", order(X, 2)')
st_matrix("st_uniq", uniqrows((3 \ 1 \ 3 \ 2 \ 1)))
st_matrix("st_minmax", minmax(X))
st_matrix("st_colmax", colmax(X))
st_matrix("st_rowmin", rowmin(X))
st_matrix("st_select", select(X, X[., 1] :> 2))
st_matrix("st_selidx", selectindex((0, 1, 1, 0, 1)))
st_numscalar("ds_normal", normal(1.96))
st_numscalar("ds_invnormal", invnormal(0.975))
st_numscalar("ds_normalden", normalden(0.5))
st_numscalar("ds_ttail", ttail(10, 2.228))
st_numscalar("ds_invttail", invttail(10, 0.025))
st_numscalar("ds_chi2", chi2(3, 7.81))
st_numscalar("ds_chi2tail", chi2tail(3, 7.81))
st_numscalar("ds_Ftail", Ftail(2, 20, 3.49))
st_numscalar("ds_invF", invF(2, 20, 0.95))
st_numscalar("ds_ibeta", ibeta(2, 3, 0.4))
st_numscalar("ds_gammap", gammap(2, 1.5))
st_numscalar("ds_binomial", binomial(10, 3, 0.4))
st_numscalar("ds_poisson", poisson(3, 2))
st_numscalar("mf_lngamma", lngamma(5.5))
st_numscalar("mf_round", round(2.567, .01))
st_numscalar("mf_mod", mod(-7, 3))
st_numscalar("mf_comb", comb(10, 3))
st_numscalar("mf_logit", invlogit(logit(0.3)))
st_numscalar("mf_floor", floor(-2.5) + 10 * ceil(2.1) + 100 * trunc(-3.7))
end
* @OBSERVE
"#;
    let case = DiffCase::new("mata_parity_statistics", script)
        .require_scalars(scalars(&[
            "st_sum",
            "ds_normal",
            "ds_invnormal",
            "ds_normalden",
            "ds_ttail",
            "ds_invttail",
            "ds_chi2",
            "ds_chi2tail",
            "ds_Ftail",
            "ds_invF",
            "ds_ibeta",
            "ds_gammap",
            "ds_binomial",
            "ds_poisson",
            "mf_lngamma",
            "mf_round",
            "mf_mod",
            "mf_comb",
            "mf_logit",
            "mf_floor",
        ]))
        .require_matrices(matrices(&[
            "st_cross",
            "st_crossw",
            "st_crossdev",
            "st_quadcross",
            "st_mean",
            "st_wmean",
            "st_var",
            "st_corr",
            "st_colsum",
            "st_rowsum",
            "st_runsum",
            "st_sort",
            "st_order",
            "st_uniq",
            "st_minmax",
            "st_colmax",
            "st_rowmin",
            "st_select",
            "st_selidx",
        ]));
    run(&case);
}

#[test]
fn mata_parity_asarray_strings_empty_missing() {
    let _guard = engine_lock();
    let script = r#"
clear all
mata:
h = asarray_create()
asarray(h, "alpha", 1)
asarray(h, "beta", (2, 3))
asarray(h, "alpha", 10)
st_numscalar("aa_n", asarray_elements(h))
st_numscalar("aa_alpha", asarray(h, "alpha"))
st_matrix("aa_beta", asarray(h, "beta"))
st_numscalar("aa_has", asarray_contains(h, "beta") + 2 * asarray_contains(h, "gamma"))
asarray_remove(h, "beta")
st_numscalar("aa_n2", asarray_elements(h))
st_numscalar("aa_notfound", rows(asarray(h, "gamma")))
h2 = asarray_create("real", 2)
asarray(h2, (1, 2), "one-two")
st_strscalar("aa_realkey", asarray(h2, (1, 2)))
st_strscalar("s_upper", strupper("abc") + strlower("DEF"))
st_strscalar("s_substr", substr("abcdef", 2, 3))
st_numscalar("s_strpos", strpos("abcabc", "ca"))
st_strscalar("s_subinstr", subinstr("a-b-c", "-", "+"))
st_strscalar("s_trim", strtrim("  x y  ") + "|")
st_numscalar("s_strtoreal", strtoreal("1.5e2") + missing(strtoreal("abc")))
st_strscalar("s_strofreal", strofreal(1234.5))
st_numscalar("s_ntokens", cols(tokens("a bb  ccc")))
st_strscalar("s_sprintf", sprintf("%5.2f|%g|%s", 3.14159, 0.5, "ok"))
st_strscalar("s_invtokens", invtokens(("x", "y", "z"), ","))
st_strscalar("s_reverse", strreverse("abc"))
E = J(0, 3, .)
st_numscalar("em_rows", rows(E))
st_numscalar("em_cols", cols(E))
st_numscalar("em_sum", sum(E))
st_matrix("em_colsum", colsum(E))
st_matrix("em_join", (E \ (1, 2, 3)))
st_numscalar("em_max", max(E))
st_numscalar("em_str", rows(J(0, 1, "")))
st_numscalar("mi_count", missing((1, ., .a, .z, 2)))
st_numscalar("mi_sum", sum((1, ., 3)))
st_numscalar("mi_mean", mean((1 \ . \ 3)))
st_matrix("mi_edit", editmissing((1, ., .b), 0))
st_numscalar("mi_hasmiss", hasmissing((1, 2, .c)))
st_matrix("mi_rowmissing", rowmissing((1, . \ ., .)))
st_numscalar("mi_ext", (.b > .a) + 2 * missing(.c))
end
* @OBSERVE
"#;
    let case = DiffCase::new("mata_parity_asarray_strings_empty_missing", script)
        .require_scalars(scalars(&[
            "aa_n",
            "aa_alpha",
            "aa_has",
            "aa_n2",
            "aa_notfound",
            "aa_realkey",
            "s_upper",
            "s_substr",
            "s_strpos",
            "s_subinstr",
            "s_trim",
            "s_strtoreal",
            "s_strofreal",
            "s_ntokens",
            "s_sprintf",
            "s_invtokens",
            "s_reverse",
            "em_rows",
            "em_cols",
            "em_sum",
            "em_max",
            "em_str",
            "mi_count",
            "mi_sum",
            "mi_mean",
            "mi_hasmiss",
            "mi_ext",
        ]))
        .require_matrices(matrices(&[
            "aa_beta",
            "em_colsum",
            "em_join",
            "mi_edit",
            "mi_rowmissing",
        ]));
    run(&case);
}

#[test]
fn mata_parity_st_interface_c_and_rng() {
    let _guard = engine_lock();
    let script = r#"
clear all
set obs 3
gen double v = _n * 1.5
local loc1 "hello"
global glob1 "world"
mata:
st_local("loc2", st_local("loc1") + "!")
st_global("glob2", st_global("glob1") + "?")
st_numscalar("nobs", st_nobs())
st_numscalar("nvar", st_nvar())
st_numscalar("varidx", st_varindex("v"))
st_numscalar("varidx_missing", missing(_st_varindex("nosuchvar")))
st_strscalar("varname", st_varname(1))
st_numscalar("isnum", st_isnumvar("v") + 2 * st_isstrvar("v"))
st_strscalar("vartype", st_vartype("v"))
st_matrix("M1", (1, 2 \ 3, 4))
st_matrixcolstripe("M1", ("", "a" \ "", "b"))
st_matrixrowstripe("M1", ("", "r1" \ "", "r2"))
st_numscalar("stripe_rows", rows(st_matrixcolstripe("M1")))
st_numscalar("absent_rows", rows(st_matrix("nosuchmatrix")))
st_numscalar("cN", c("N"))
st_numscalar("cmax", c("maxdouble") == maxdouble())
st_numscalar("fexists", fileexists("nosuch_aie72.file"))
st_numscalar("strsc", strlen(st_strscalar("varname")))
st_numscalar("numsc", st_numscalar("nobs") * 2)
rseed(12345)
st_matrix("rng_u", runiform(1, 3))
st_matrix("rng_n", rnormal(1, 3, 0, 1))
st_numscalar("tmpname_ok", strlen(st_tempname()) > 0)
idx = st_addvar("double", "newv")
st_numscalar("newidx", idx)
st_store(., "newv", (10 \ 20 \ 30))
st_store(2, "v", 99)
end
scalar loc2 = "`loc2'"
scalar glob2 = "$glob2"
summarize newv, meanonly
scalar newv_sum = r(sum)
scalar v2 = v[2]
* @OBSERVE
"#;
    let case = DiffCase::new("mata_parity_st_interface_rng", script)
        .require_scalars(scalars(&[
            "nobs",
            "nvar",
            "varidx",
            "varidx_missing",
            "varname",
            "isnum",
            "vartype",
            "stripe_rows",
            "absent_rows",
            "cN",
            "cmax",
            "fexists",
            "strsc",
            "numsc",
            "tmpname_ok",
            "newidx",
            "loc2",
            "glob2",
            "newv_sum",
            "v2",
        ]))
        .require_matrices(matrices(&["M1", "rng_u", "rng_n"]));
    run(&case);
}

// =============================================================================================
// 5. Unresolved functions and Mata return codes
// =============================================================================================

#[test]
fn mata_parity_unresolved_function_and_return_codes() {
    let _guard = engine_lock();
    let script = r#"
clear all
mata:
real scalar callsmissing()
{
    return(not_defined_anywhere_aie72(3))
}
end
capture mata: undefined_fn_aie72()
scalar u1 = _rc
capture mata: x = undefined_fn_aie72(1, 2)
scalar u2 = _rc
capture mata: callsmissing()
scalar u3 = _rc
capture mata: st_numscalar("u4v", undefined_var_aie72 + 1)
scalar u4 = _rc
capture mata undefined_fn_aie72()
scalar u5 = _rc
capture mata: mata drop not_there_aie72()
scalar u6 = _rc
capture mata: stata("error 459")
scalar u7 = _rc
mata: st_numscalar("u8", _stata("error 459", 1))
capture mata: _error(3300)
scalar u9 = _rc
capture mata: exit(459)
scalar u10 = _rc
capture mata: assert(1 == 2)
scalar u11 = _rc
capture mata: z = J(2, 2, 1); z[3, 1]
scalar u12 = _rc
capture mata: x = (1, 2) + (1, 2, 3)
scalar u13 = _rc
capture mata: x = 1 + "a"
scalar u14 = _rc
capture mata: s = "a"; x = sqrt(s)
scalar u15 = _rc
capture mata: s = "a"; x = round(s)
scalar u16 = _rc
capture mata: r = 1; x = strlen(r)
scalar u17 = _rc
capture mata: p0 = NULL; x = *p0
scalar u18 = _rc
capture mata: r = 1; x = *r
scalar u19 = _rc
capture mata describe
scalar u20 = _rc
capture mata: mata describe
scalar u21 = _rc
capture mata drop f()
scalar u22 = _rc
capture mata: x = (1,
scalar u23 = _rc
capture mata: s = "a"; r = 1; x = s + r
scalar u24 = _rc
capture mata: s = "a"; r = 1; x = s :+ r
scalar u25 = _rc
capture mata: s = "a"; x = -s
scalar u26 = _rc
capture mata: s = "a"; x = !s
scalar u27 = _rc
capture mata: x = J(2, 2, 1) * J(3, 3, 1)
scalar u28 = _rc
capture mata: x = st_numscalar(1)
scalar u29 = _rc
capture mata: exit(0)
scalar u30 = _rc
capture mata: y = 1; undefined_fn_aie72(); st_numscalar("u31v", y)
scalar u31 = _rc
mata
st_numscalar("blk1", 1)
undefined_fn_aie72()
st_numscalar("blk2", 2)
end
scalar after_block = 1
* @OBSERVE
"#;
    let names: Vec<String> = (1..=31).map(|k| format!("u{k}")).collect();
    let mut keys: Vec<&str> = names.iter().map(String::as_str).collect();
    keys.extend(["u8", "blk1", "blk2", "after_block"]);
    keys.dedup();
    // `u31v` is never written: the statement fails at the unresolved call before it.
    let case = DiffCase::new("mata_parity_return_codes", script)
        .require_scalars(scalars(&keys))
        .absent_scalars(scalars(&["u31v"]));
    run(&case);
}

/// Rustata-only: a compiled Mata library that positively provides the function (an `.mlib`
/// beside the calling `.ado` file whose bytes name it as a whole identifier, or `<name>.mo` on
/// the ado path) is `r(199)` with its own diagnostic, never confused with an unresolved
/// function (`r(3499)`). `mata mlib index` succeeds without ever indexing a compiled library,
/// and `mata mlib add` to one is `r(199)`. An unrelated or empty `.mlib` beside the
/// `.ado` is no evidence: the function stays unresolved (`r(3499)`). The synthetic `.mlib`
/// fixtures are placeholder bytes (only the presence of the symbol name matters).
#[test]
fn mata_parity_compiled_mlib_is_rc_199_rustata_only() {
    let _guard = engine_lock();
    let root = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("mata_parity_mlib");
    if root.exists() {
        fs::remove_dir_all(&root).expect("reset mlib root");
    }
    fs::create_dir_all(root.join("l")).expect("mkdir");
    fs::write(
        root.join("usesmlib.ado"),
        "*! usesmlib: synthetic AIE-72 fixture\nprogram define usesmlib\n    mata: aie72_lib_fn()\nend\n",
    )
    .expect("write usesmlib.ado");
    fs::write(
        root.join("wthreetypo.ado"),
        "*! wthreetypo: synthetic AIE-72 fixture\nprogram define wthreetypo\n    mata: undeclared_wthree_typo()\nend\n",
    )
    .expect("write wthreetypo.ado");
    // Placeholder library bytes: `laie72.mlib` names `aie72_lib_fn` (and only a longer
    // identifier containing the typo's name); `lunrelated_wthree.mlib` is empty.
    fs::write(
        root.join("l").join("laie72.mlib"),
        b"placeholder\0aie72_lib_fn\0xundeclared_wthree_typo2\0",
    )
    .expect("write mlib");
    fs::write(root.join("l").join("lunrelated_wthree.mlib"), b"").expect("write empty mlib");
    fs::write(root.join("aie72_mo_fn.mo"), b"placeholder").expect("write mo");

    let mut session = StataSession::new(&root);
    session.set_ado_sysdirs(AdoSysdirs::from_home(None));
    let err = session
        .eval("usesmlib")
        .expect_err("an .mlib-provided function is not executed");
    assert_eq!(err.rc(), 199, "{err}");
    assert!(err.to_string().contains("compiled Mata library"), "{err}");
    assert!(err.to_string().contains("laie72.mlib"), "{err}");

    // Libraries that do not name the function are no evidence: still unresolved.
    let err = session
        .eval("wthreetypo")
        .expect_err("an unresolved function beside unrelated libraries");
    assert_eq!(err.rc(), 3499, "{err}");
    assert!(!err.to_string().contains(".mlib"), "{err}");

    let err = session
        .eval("mata: aie72_mo_fn()")
        .expect_err(".mo is not executed");
    assert_eq!(err.rc(), 199, "{err}");
    assert!(err.to_string().contains("aie72_mo_fn.mo"), "{err}");

    session
        .eval("mata: mata mlib index")
        .expect("mata mlib index skips compiled libraries");
    session
        .eval("mata: real scalar aie72_new_fn() return(1)")
        .expect("define");
    let err = session
        .eval("mata: mata mlib add laie72 aie72_new_fn(), dir(l)")
        .expect_err("a compiled library is never extended");
    assert_eq!(err.rc(), 199, "{err}");
    assert!(err.to_string().contains("laie72.mlib"), "{err}");

    // Without a library the same kind of call stays an unresolved function.
    let err = session
        .eval("mata: aie72_nowhere_fn()")
        .expect_err("unresolved");
    assert_eq!(err.rc(), 3499, "{err}");
}

/// Minimal Mata host whose interrupt flag trips after a fixed number of polls.
struct InterruptHost {
    polls: Cell<usize>,
    trip_after: usize,
    output: String,
}

impl InterruptHost {
    fn new(trip_after: usize) -> Self {
        Self {
            polls: Cell::new(0),
            trip_after,
            output: String::new(),
        }
    }

    fn unused<T>(what: &str) -> MataResult<T> {
        Err(MataError::NotImplemented(what.to_string()))
    }
}

impl MataHost for InterruptHost {
    fn dataset_revision(&self) -> u64 {
        0
    }
    fn structural_revision(&self) -> u64 {
        0
    }
    fn st_nobs(&self) -> usize {
        0
    }
    fn st_nvar(&self) -> usize {
        0
    }
    fn st_data(&self, _: &ObsSpec, _: &VarSpec, _: Option<&SelectVar>) -> MataResult<RealMatrix> {
        Self::unused("st_data")
    }
    fn st_sdata(
        &self,
        _: &ObsSpec,
        _: &VarSpec,
        _: Option<&SelectVar>,
    ) -> MataResult<StringMatrix> {
        Self::unused("st_sdata")
    }
    fn st_store(
        &mut self,
        _: &ObsSpec,
        _: &VarSpec,
        _: Option<&SelectVar>,
        _: &RealMatrix,
    ) -> MataResult<()> {
        Self::unused("st_store")
    }
    fn st_sstore(
        &mut self,
        _: &ObsSpec,
        _: &VarSpec,
        _: Option<&SelectVar>,
        _: &StringMatrix,
    ) -> MataResult<()> {
        Self::unused("st_sstore")
    }
    fn st_view(&self, _: &ObsSpec, _: &VarSpec, _: Option<&SelectVar>) -> MataResult<ViewHandle> {
        Self::unused("st_view")
    }
    fn st_sview(&self, _: &ObsSpec, _: &VarSpec, _: Option<&SelectVar>) -> MataResult<ViewHandle> {
        Self::unused("st_sview")
    }
    fn view_read(
        &self,
        _: &ViewHandle,
        _: Option<&[usize]>,
        _: Option<&[usize]>,
    ) -> MataResult<MataValue> {
        Self::unused("view_read")
    }
    fn view_write(
        &mut self,
        _: &ViewHandle,
        _: Option<&[usize]>,
        _: Option<&[usize]>,
        _: &MataValue,
    ) -> MataResult<()> {
        Self::unused("view_write")
    }
    fn st_addvar(&mut self, _: &[AddVarType], _: &[String], _: bool) -> MataResult<Vec<usize>> {
        Self::unused("st_addvar")
    }
    fn st_addobs(&mut self, _: usize, _: bool) -> MataResult<()> {
        Self::unused("st_addobs")
    }
    fn st_varindex(&self, _: &str, _: bool) -> MataResult<Option<usize>> {
        Ok(None)
    }
    fn st_varname(&self, _: usize) -> MataResult<String> {
        Self::unused("st_varname")
    }
    fn st_isnumvar(&self, _: &VarRef) -> MataResult<bool> {
        Self::unused("st_isnumvar")
    }
    fn st_isstrvar(&self, _: &VarRef) -> MataResult<bool> {
        Self::unused("st_isstrvar")
    }
    fn st_matrix(&self, _: &str) -> MataResult<Option<RealMatrix>> {
        Ok(None)
    }
    fn st_matrix_set(&mut self, _: &str, _: Option<&RealMatrix>) -> MataResult<()> {
        Self::unused("st_matrix")
    }
    fn st_replacematrix(&mut self, _: &str, _: &RealMatrix) -> MataResult<()> {
        Self::unused("st_replacematrix")
    }
    fn st_matrixrowstripe(&self, _: &str) -> MataResult<Option<MatrixStripe>> {
        Ok(None)
    }
    fn st_matrixcolstripe(&self, _: &str) -> MataResult<Option<MatrixStripe>> {
        Ok(None)
    }
    fn st_matrixrowstripe_set(
        &mut self,
        _: &str,
        _: Option<&[(String, String)]>,
    ) -> MataResult<()> {
        Self::unused("st_matrixrowstripe")
    }
    fn st_matrixcolstripe_set(
        &mut self,
        _: &str,
        _: Option<&[(String, String)]>,
    ) -> MataResult<()> {
        Self::unused("st_matrixcolstripe")
    }
    fn st_numscalar(&self, _: &str) -> MataResult<Option<MataReal>> {
        Ok(None)
    }
    fn st_numscalar_set(&mut self, _: &str, _: Option<MataReal>) -> MataResult<()> {
        Self::unused("st_numscalar")
    }
    fn st_strscalar(&self, _: &str) -> MataResult<Option<Vec<u8>>> {
        Ok(None)
    }
    fn st_strscalar_set(&mut self, _: &str, _: Option<&[u8]>) -> MataResult<()> {
        Self::unused("st_strscalar")
    }
    fn st_local(&self, _: &str) -> MataResult<Vec<u8>> {
        Ok(Vec::new())
    }
    fn st_local_set(&mut self, _: &str, _: &[u8]) -> MataResult<()> {
        Self::unused("st_local")
    }
    fn st_global(&self, _: &str) -> MataResult<Vec<u8>> {
        Ok(Vec::new())
    }
    fn st_global_set(&mut self, _: &str, _: &[u8]) -> MataResult<()> {
        Self::unused("st_global")
    }
    fn exec_stata(&mut self, _: &str, _: ExecStataOptions) -> MataResult<i32> {
        Ok(0)
    }
    fn write_output(&mut self, text: &str) {
        self.output.push_str(text);
    }
    fn record_mata_fn_trace(&mut self, _: &str, _: &str) {}
    fn is_interrupted(&self) -> bool {
        self.polls.set(self.polls.get() + 1);
        self.polls.get() > self.trip_after
    }
    fn resolve_path(&self, path: &str) -> MataResult<PathBuf> {
        Ok(PathBuf::from(path))
    }
    fn rng_uniform(&mut self) -> f64 {
        0.5
    }
    fn rng_normal(&mut self) -> f64 {
        0.0
    }
    fn rng_set_seed(&mut self, _: u64) -> MataResult<()> {
        Ok(())
    }
}

/// Rustata-only: the VM polls the host's interrupt flag on every loop back-edge and function
/// entry, so a runaway loop or recursion ends with `r(1)` ("--Break--") while statements before
/// it have already run.
#[test]
fn mata_parity_interrupt_polling_ends_running_mata_with_rc_1() {
    for src in [
        "printf(\"before\\n\")\nwhile (1) {\n}",
        "for (i = 1; i > 0; i++) {\n}",
        "do {\n} while (1)",
        "real scalar spin(real scalar n) return(spin(n + 1))\nspin(1)",
    ] {
        let mut vm = MataVm::new();
        let mut host = InterruptHost::new(100);
        let err = vm
            .run(&mut host, src, &RunOptions::abort())
            .expect_err("interrupted");
        assert_eq!(err.stata_rc(), 1, "{src}: {err}");
        assert!(
            host.polls.get() > 100,
            "{src}: polled {} times",
            host.polls.get()
        );
        if src.starts_with("printf") {
            assert_eq!(host.output, "before\n");
        }
    }
}

/// Rustata-only: the interrupt flag is also polled before every
/// builtin runs, so a pending break stops `printf()` before it writes anything and stops
/// `stata()` before it re-enters the session.
#[test]
fn mata_parity_interrupt_is_polled_before_builtins() {
    for src in [
        "printf(\"entered\\n\")",
        "x = strlen(\"abc\")\nprintf(\"entered %f\\n\", x)",
        "stata(\"display 1\")",
    ] {
        let mut vm = MataVm::new();
        let mut host = InterruptHost::new(0);
        let err = vm
            .run(&mut host, src, &RunOptions::abort())
            .expect_err("interrupted");
        assert_eq!(err.stata_rc(), 1, "{src}: {err}");
        assert!(host.polls.get() >= 1, "{src}: never polled");
        assert_eq!(host.output, "", "{src}: wrote output after the break");
    }
}

// =============================================================================================
// 6. `.ado`-embedded Mata and `.mata` files
// =============================================================================================

const MATAADO_ADO: &str = r#"*! mataado: synthetic AIE-72 fixture (ado-embedded Mata)
program define mataado, rclass
    version 19
    syntax , n(integer)
    mata: st_numscalar("ado_tri", _mataado_tri(`n'))
    mata: st_local("sq", strofreal(_mataado_sq(`n')))
    return scalar sq = `sq'
end

version 19
local RS real scalar
mata:
`RS' _mataado_tri(`RS' n)
{
    `RS' i, s
    s = 0
    for (i = 1; i <= n; i++) s = s + i
    return(s)
}
`RS' _mataado_sq(`RS' n) return(n * n)
end
"#;

const HELPERS_MATA: &str = r#"// helpers.mata: synthetic AIE-72 fixture run with `do`
mata:
real scalar fromfile(real scalar x) return(x + 0.5)
end
"#;

#[test]
fn mata_parity_embedded_in_ado_and_mata_files() {
    let _guard = engine_lock();
    let script = r#"
clear all
mataado, n(10)
scalar tri = ado_tri
scalar sq = r(sq)
mataado, n(4)
scalar tri2 = ado_tri
scalar sq2 = r(sq)
capture mata: _mataado_tri(3)
scalar private_rc = _rc
do helpers.mata
mata: st_numscalar("ff", fromfile(2))
mata: st_numscalar("ff2", fromfile(-1))
* @OBSERVE
"#;
    let mut case = DiffCase::new("mata_parity_ado_embedded", script).require_scalars(scalars(&[
        "tri",
        "sq",
        "tri2",
        "sq2",
        "private_rc",
        "ff",
        "ff2",
    ]));
    case = pin(case, "mataado.ado", MATAADO_ADO);
    case = pin(case, "helpers.mata", HELPERS_MATA);
    run(&case);

    // Every call of an `.ado`-embedded (or `.mata`-file) Mata function records a `MataFn`
    // trace entry carrying the exact SHA-256 of the defining file.
    let captured = RustataEngine::new()
        .execute_run(&case)
        .expect("RustataEngine run");
    let trace = &captured.execution_trace;
    let ado_sha = sha256_hex(MATAADO_ADO.as_bytes());
    let mata_sha = sha256_hex(HELPERS_MATA.as_bytes());
    for (name, sha, calls) in [
        ("_mataado_tri", &ado_sha, 2),
        ("_mataado_sq", &ado_sha, 2),
        ("fromfile", &mata_sha, 2),
    ] {
        let hits = mata_fn_entries(trace, name);
        assert_eq!(hits.len(), calls, "{name}: {trace:#?}");
        assert!(
            hits.iter().all(|e| &e.source_sha256 == sha),
            "{name} must carry sha {sha}: {trace:#?}"
        );
    }
    assert!(
        trace.iter().any(|e| matches!(e.kind, TraceKind::DiskAdo)
            && e.name == "mataado"
            && e.source_sha256 == ado_sha),
        "missing DiskAdo trace for mataado: {trace:#?}"
    );
}

// =============================================================================================
// 7. Session: incremental expansion, prefixed blocks, ado lifecycle
// =============================================================================================

const INCX_ADO: &str = r#"*! incx: synthetic AIE-72 fixture (incremental expansion in a load-time block)
program define incx
    mata: st_numscalar("ix", _incx_h())
end
mata:
st_local("v", "9")
real scalar _incx_h() return(`v')
end
"#;

/// A `mata` block runs one complete statement at a time and each line is macro-expanded only
/// when read, after the earlier statements ran: `st_local()` is seen by later lines, inside a
/// multi-line function body, on the continuation line of an unfinished statement, in a `mata`
/// block without a colon (which reports an error and carries on), and in an `.ado` file's
/// load-time block. `if` / `else` pairs, multi-line comments, and loops stay single units.
#[test]
fn mata_parity_block_macros_expand_per_statement() {
    let _guard = engine_lock();
    let script = r#"
clear all
local z before
mata:
st_local("z", "after")
st_local("copied", "`z'")
st_local("bar", "3")
real scalar fexp()
{
    return(`bar')
}
st_numscalar("m2", fexp())
end
scalar copied_after = ("`copied'" == "after")
local w 1
mata:
st_local("w", "2")
x = (`w',
`w')
st_numscalar("m3", x[1] + 10 * x[2])
x = 1
if (x == 1) st_numscalar("ie1", 1)
else st_numscalar("ie1", 2)
if (x == 2) {
    st_numscalar("ie2", 1)
}
else {
    st_numscalar("ie2", 2)
}
/* a comment
   spanning { lines */
s = "{"
st_numscalar("sb", strlen(s))
for (i = 1; i <= 3; i++) {
    st_local("lp", strofreal(i))
}
end
scalar lp = `lp'
local q 1
mata
st_local("q", "5")
st_numscalar("m4", `q')
undefined_fn_aie72()
st_local("q", "6")
st_numscalar("m5", `q')
end
incx
* @OBSERVE
"#;
    let mut case = DiffCase::new("mata_parity_block_macros_per_statement", script).require_scalars(
        scalars(&[
            "copied_after",
            "m2",
            "m3",
            "ie1",
            "ie2",
            "sb",
            "lp",
            "m4",
            "m5",
            "ix",
        ]),
    );
    case = pin(case, "incx.ado", INCX_ADO);
    run(&case);
}

/// `capture` / `quietly` / `noisily` prefixes on a block opener apply to the whole block:
/// `capture mata:` stops at the error, sets `_rc`, and the do-file continues; `capture mata`
/// (no colon) reports the error and runs the rest (`_rc = 0`); `quietly` / `noisily` alone
/// leave `_rc` alone.
#[test]
fn mata_parity_prefixed_mata_blocks() {
    let _guard = engine_lock();
    let script = r#"
clear all
capture mata:
st_numscalar("c1", 1)
undefined_fn_aie72()
st_numscalar("c2", 2)
end
scalar crc = _rc
scalar after1 = 1
quietly mata:
st_numscalar("q1", 1)
end
scalar qrc = _rc
noisily mata:
st_numscalar("n1", 1)
end
cap mata:
st_numscalar("c3", 3)
end
scalar crc2 = _rc
capture mata
st_numscalar("d1", 1)
undefined_fn_aie72()
st_numscalar("d2", 2)
end
scalar drc = _rc
capture quietly mata:
st_numscalar("e1", 1)
undefined_fn_aie72()
end
scalar erc = _rc
qui mata:
st_numscalar("f1", 1)
end
scalar frc = _rc
* @OBSERVE
"#;
    let case = DiffCase::new("mata_parity_prefixed_blocks", script)
        .require_scalars(scalars(&[
            "c1", "crc", "after1", "q1", "qrc", "n1", "c3", "crc2", "d1", "d2", "drc", "e1", "erc",
            "f1", "frc",
        ]))
        .optional_scalars(scalars(&["c2"]));
    run(&case);
}

const ATOMX_ADO: &str = r#"*! atomx: synthetic AIE-72 fixture (load-time Mata fails)
program define atomx
    scalar atomran = 1
end
mata:
st_numscalar("atomcnt", st_numscalar("atomcnt") + 1)
real scalar _atomx_ok() return(1)
_atomx_undefined_aie72()
end
"#;

/// Loading an `.ado` file is atomic: when its load-time `mata` block fails, the call fails
/// with the block's error, the program body never runs, and nothing stays cached, so a retry
/// runs the block again (counter 2) and fails the same way.
#[test]
fn mata_parity_failed_ado_load_is_atomic() {
    let _guard = engine_lock();
    let script = r#"
clear all
scalar atomcnt = 0
capture atomx
scalar r1 = _rc
capture atomx
scalar r2 = _rc
capture mata: st_numscalar("okv", _atomx_ok())
scalar r3 = _rc
* @OBSERVE
"#;
    let mut case = DiffCase::new("mata_parity_failed_ado_load", script)
        .require_scalars(scalars(&["r1", "r2", "r3", "atomcnt"]))
        .optional_scalars(scalars(&["atomran", "okv"]));
    case = pin(case, "atomx.ado", ATOMX_ADO);
    run(&case);
}

const CMX_ADO: &str = r#"*! cmx: synthetic AIE-72 fixture (load-time counter + private Mata helper)
program define cmx
    mata: st_numscalar("cmv", _cmx_h())
end
mata:
st_numscalar("cmcnt", st_numscalar("cmcnt") + 1)
real scalar _cmx_h() return(42)
end
"#;

/// `clear mata` and `mata clear` keep a cached `.ado` file's private Mata helpers (the file
/// is not reloaded: the load-time counter stays 1); `program drop` and `discard` drop the
/// program, so the next call reloads the file and re-runs its load-time block.
#[test]
fn mata_parity_clear_mata_keeps_cached_ado_helpers() {
    let _guard = engine_lock();
    let script = r#"
clear all
scalar cmcnt = 0
cmx
scalar v1 = cmv
scalar cnt1 = cmcnt
scalar drop cmv
clear mata
capture cmx
scalar r2 = _rc
scalar v2 = cmv
scalar cnt2 = cmcnt
scalar drop cmv
mata: mata clear
capture cmx
scalar r3 = _rc
scalar v3 = cmv
scalar cnt3 = cmcnt
scalar drop cmv
program drop cmx
capture cmx
scalar r4 = _rc
scalar v4 = cmv
scalar cnt4 = cmcnt
discard
capture cmx
scalar r5 = _rc
scalar cnt5 = cmcnt
* @OBSERVE
"#;
    let mut case =
        DiffCase::new("mata_parity_clear_mata_ado_helpers", script).require_scalars(scalars(&[
            "v1", "cnt1", "r2", "v2", "cnt2", "r3", "v3", "cnt3", "r4", "v4", "cnt4", "r5", "cnt5",
        ]));
    case = pin(case, "cmx.ado", CMX_ADO);
    run(&case);
}

const W3WRAP_ADO: &str = r#"*! w3wrap: synthetic AIE-72 fixture (runs a .mata file with do)
program define w3wrap
    quietly do w3define.mata
    mata: st_numscalar("w3in", w3define_fn(9))
end
"#;

const W3DEFINE_MATA: &str = r#"// w3define.mata: synthetic AIE-72 fixture run with do from w3wrap.ado
mata:
real scalar w3define_fn(real scalar x) return(x + 10)
end
"#;

const W3WRAP2_ADO: &str = r#"*! w3wrap2: synthetic AIE-72 fixture (runs a .mata file with run)
program define w3wrap2
    quietly run w3run.mata
end
"#;

const W3RUN_MATA: &str = r#"// w3run.mata: synthetic AIE-72 fixture run with run from w3wrap2.ado
mata:
real scalar w3run_fn(real scalar x) return(x + 20)
end
"#;

const W3PRIV_ADO: &str = r#"*! w3priv: synthetic AIE-72 fixture (a do-file run from an .ado program)
program define w3priv
    quietly do w3priv_do.do
    scalar pr2 = 1
end
program define _w3sub
    scalar subran = 1
end
"#;

const W3PRIV_DO: &str = r#"// w3priv_do.do: synthetic AIE-72 fixture run with do from w3priv.ado
capture _w3sub
scalar pr1 = _rc
"#;

/// A `.mata` file run with `do` / `run` from inside an `.ado` program is not code of that
/// file: the functions it defines are global (callable inside and outside the program), and a
/// do-file run from the program does not see the `.ado` file's private subprograms
/// (`r(199)`). Every call carries the `.mata` file's own SHA-256 in its `MataFn` trace entry.
#[test]
fn mata_parity_mata_file_run_from_ado_is_global() {
    let _guard = engine_lock();
    let script = r#"
clear all
w3wrap
scalar w1 = w3in
capture mata: st_numscalar("w2", w3define_fn(9))
scalar r2 = _rc
w3wrap2
capture mata: st_numscalar("w3", w3run_fn(9))
scalar r3 = _rc
w3priv
* @OBSERVE
"#;
    let mut case = DiffCase::new("mata_parity_mata_file_from_ado", script)
        .require_scalars(scalars(&["w1", "r2", "w2", "r3", "w3", "pr1", "pr2"]))
        .optional_scalars(scalars(&["subran"]));
    case = pin(case, "w3wrap.ado", W3WRAP_ADO);
    case = pin(case, "w3define.mata", W3DEFINE_MATA);
    case = pin(case, "w3wrap2.ado", W3WRAP2_ADO);
    case = pin(case, "w3run.mata", W3RUN_MATA);
    case = pin(case, "w3priv.ado", W3PRIV_ADO);
    case = pin(case, "w3priv_do.do", W3PRIV_DO);
    run(&case);

    let captured = RustataEngine::new()
        .execute_run(&case)
        .expect("RustataEngine run");
    let trace = &captured.execution_trace;
    for (name, body, calls) in [
        ("w3define_fn", W3DEFINE_MATA, 2),
        ("w3run_fn", W3RUN_MATA, 1),
    ] {
        let sha = sha256_hex(body.as_bytes());
        let hits = mata_fn_entries(trace, name);
        assert_eq!(hits.len(), calls, "{name}: {trace:#?}");
        assert!(
            hits.iter().all(|e| e.source_sha256 == sha),
            "{name} must carry the .mata file's sha {sha}: {trace:#?}"
        );
    }
}

// =============================================================================================
// 8. recast
// =============================================================================================

/// `recast type varlist [, force]`, also reached from Mata through `_stata()`: exact-fit
/// conversions retype; value-changing ones (truncation toward zero, out-of-range to `.`,
/// `float` rounding, `str#` byte truncation) are skipped with `_rc = 0` unless `force`;
/// variables are retyped one at a time (numeric <-> string is `_rc = 109` after the others);
/// extended missing values, numeric formats, and the declared sort order survive.
#[test]
fn mata_parity_recast_command() {
    let _guard = engine_lock();
    let script = r#"
clear all
set obs 3
gen double x = _n + 0.5
gen double y = _n
gen double n1 = -1.7 in 1
replace n1 = 1.7 in 2
replace n1 = -2.2 in 3
gen double big = 200 * _n
gen double bnd = 100 in 1
replace bnd = -127 in 2
replace bnd = 0 in 3
gen double ob = 101
gen double i1 = 32740
gen double i2 = 32741
gen double l1 = 2147483620
gen double l2 = 2147483621
gen double em = .a
gen long lf = 16777217
gen double f1 = 0.1
gen double f2 = 1e39
gen byte z = 4
capture recast int y
scalar r_int = _rc
scalar t_int = ("`: type y'" == "int")
capture recast long x
scalar r_long = _rc
scalar t_long = ("`: type x'" == "double")
capture recast long x, force
scalar r_longf = _rc
scalar t_longf = ("`: type x'" == "long")
summarize x, meanonly
scalar s_longf = r(sum)
recast long n1, force
scalar n1a = n1[1]
scalar n1b = n1[2]
scalar n1c = n1[3]
recast byte big
scalar t_big = ("`: type big'" == "double")
recast byte big, force
scalar t_bigf = ("`: type big'" == "byte")
count if missing(big)
scalar c_big = r(N)
recast byte bnd
scalar t_bnd = ("`: type bnd'" == "byte")
summarize bnd, meanonly
scalar s_bnd = r(sum)
recast byte ob
scalar t_ob = ("`: type ob'" == "double")
recast int i1
recast int i2
scalar t_i = ("`: type i1'" == "int") + 10 * ("`: type i2'" == "double")
recast long l1
recast long l2
scalar t_l = ("`: type l1'" == "long") + 10 * ("`: type l2'" == "double")
recast byte em
scalar t_em = ("`: type em'" == "byte") + 10 * (em[1] == .a)
recast float lf
scalar t_lf = ("`: type lf'" == "long")
recast float lf, force
scalar t_lff = ("`: type lf'" == "float")
scalar v_lff = lf[1]
recast float f1
scalar t_f1 = ("`: type f1'" == "double")
recast float f1, force
scalar t_f1f = ("`: type f1'" == "float")
scalar d_f1f = (f1[1] != 0.1) & (abs(f1[1] - 0.1) < 1e-8)
recast float f2, force
scalar t_f2 = ("`: type f2'" == "float") + 10 * missing(f2[1])
recast double z
scalar t_z = ("`: type z'" == "double") + 10 * ("`: format z'" == "%8.0g")
gen str5 s5 = "hello"
gen strL sl = "abcdefgh"
gen strL sm = "ab"
gen str3 s3 = "abc"
recast str3 s5
scalar t_s5 = ("`: type s5'" == "str5")
recast str3 s5, force
scalar t_s5f = ("`: type s5'" == "str3") + 10 * (s5[1] == "hel")
recast str3 sl
scalar t_sl = ("`: type sl'" == "strL")
recast str3 sl, force
scalar t_slf = ("`: type sl'" == "str3") + 10 * (sl[1] == "abc")
recast str2 sm
scalar t_sm = ("`: type sm'" == "str2")
recast str20 s3
scalar t_s3 = ("`: type s3'" == "str20") + 10 * ("`: format s3'" == "%20s")
recast str3 s3
scalar t_s3b = ("`: type s3'" == "str3") + 10 * ("`: format s3'" == "%9s")
recast strL s3
scalar t_s3l = ("`: type s3'" == "strL") + 10 * (s3[1] == "abc")
recast str1 s3
scalar t_s3n = ("`: type s3'" == "strL")
gen double pa = 1
gen double pb = 200
gen double pc = 2
capture recast byte pa pb pc
scalar r_part = _rc
scalar t_part = ("`: type pa'" == "byte") + 10 * ("`: type pb'" == "double") + 100 * ("`: type pc'" == "byte")
gen double qa = 3
gen str3 qs = "x"
gen double qb = 4
capture recast byte qs qa qb
scalar r_mix = _rc
scalar t_mix = ("`: type qa'" == "byte") + 10 * ("`: type qb'" == "byte")
gen double qd = 1
capture recast str5 qd
scalar r_n2s = _rc
capture recast double qs
scalar r_s2n = _rc
capture recast foo qd
scalar r_foo = _rc
capture recast BYTE qd
scalar r_upper = _rc
capture recast strl qs
scalar r_strl = _rc
capture recast str0 qs
scalar r_str0 = _rc
capture recast str2046 qs
scalar r_str2046 = _rc
capture recast float nosuch
scalar r_nosuch = _rc
capture recast byte qd nosuch
scalar r_nosuch2 = _rc
capture recast byte
scalar r_novar = _rc
capture recast
scalar r_empty = _rc
capture recast byte qd in 1
scalar r_in = _rc
capture recast byte qd if qd == 1
scalar r_if = _rc
capture recast byte qd, f
scalar r_optf = _rc
capture recast byte qd, force force
scalar r_opt2 = _rc
scalar t_qd = ("`: type qd'" == "double")
capture recas byte qd
scalar r_abbrev = _rc
gen double w1 = 1
gen double w2 = 2
recast byte w*
scalar t_wild = ("`: type w1'" == "byte") + 10 * ("`: type w2'" == "byte")
gen double so = _n
sort so
recast float so
capture by so: gen byte k1 = _n
scalar r_sort1 = _rc
gen double sp = _n + 0.5
sort sp
recast long sp, force
capture by sp: gen byte k2 = _n
scalar r_sort2 = _rc
gen double mx = 1
mata: st_numscalar("r_stata", _stata("recast int mx", 1))
scalar t_mx = ("`: type mx'" == "int")
* @OBSERVE
"#;
    let keys = [
        "r_int",
        "t_int",
        "r_long",
        "t_long",
        "r_longf",
        "t_longf",
        "s_longf",
        "n1a",
        "n1b",
        "n1c",
        "t_big",
        "t_bigf",
        "c_big",
        "t_bnd",
        "s_bnd",
        "t_ob",
        "t_i",
        "t_l",
        "t_em",
        "t_lf",
        "t_lff",
        "v_lff",
        "t_f1",
        "t_f1f",
        "d_f1f",
        "t_f2",
        "t_z",
        "t_s5",
        "t_s5f",
        "t_sl",
        "t_slf",
        "t_sm",
        "t_s3",
        "t_s3b",
        "t_s3l",
        "t_s3n",
        "r_part",
        "t_part",
        "r_mix",
        "t_mix",
        "r_n2s",
        "r_s2n",
        "r_foo",
        "r_upper",
        "r_strl",
        "r_str0",
        "r_str2046",
        "r_nosuch",
        "r_nosuch2",
        "r_novar",
        "r_empty",
        "r_in",
        "r_if",
        "r_optf",
        "r_opt2",
        "t_qd",
        "r_abbrev",
        "t_wild",
        "r_sort1",
        "r_sort2",
        "r_stata",
        "t_mx",
    ];
    let case = DiffCase::new("mata_parity_recast_command", script).require_scalars(scalars(&keys));
    run(&case);
}

// =============================================================================================
// 9. Regressions (black-box behaviour of Stata 19.5)
// =============================================================================================

/// A parity case for one regression script: the `present` scalars / matrices must exist and
/// agree in both engines, the `absent` ones must be absent in both.
fn review_case(
    id: &str,
    script: &str,
    (present_scalars, absent_scalars): (&[&str], &[&str]),
    (present_matrices, absent_matrices): (&[&str], &[&str]),
) -> DiffCase {
    DiffCase::new(id, format!("{script}\n* @OBSERVE\n"))
        .require_scalars(scalars(present_scalars))
        .absent_scalars(scalars(absent_scalars))
        .require_matrices(matrices(present_matrices))
        .absent_matrices(matrices(absent_matrices))
}

/// #1 `invsym()`: Stata's sweep (strict `>` pivot test, lowest-index ties, drop and continue) picks
/// the same omitted columns on collinear designs and leaves the same values.
#[test]
fn mata_parity_review1_invsym_sweeps_like_stata() {
    let _guard = engine_lock();
    run(&review_case(
        "mata_parity_review1_p_invsym1",
        r#"
clear all
mata:
X = (-3,-4,-4,3 \ 3,-1,5,3 \ 4,-4,5,5)
st_matrix("i1", invsym(cross(X,X)))
st_matrix("i2", invsym((1,1 \ 1, 1+7e-10)))
st_matrix("i3", invsym((1,2,3 \ 2,4,6 \ 3,6,10)))
Z = (1,2,1 \ 2,1,0 \ 3,5,2 \ 1,1,1)
L = (2*Z[.,1], Z)
st_matrix("i4", invsym(cross(L,L)))
T = (Z, Z[.,1]+Z[.,2])
st_matrix("i5", invsym(cross(T,T)))
M = (Z[.,1], Z[.,1]-Z[.,3], Z[.,2], Z[.,3])
st_matrix("i6", invsym(cross(M,M)))
S = (Z[.,1], 100*Z[.,1], Z[.,2])
st_matrix("i7", invsym(cross(S,S)))
S2 = (100*Z[.,1], Z[.,1], Z[.,2])
st_matrix("i8", invsym(cross(S2,S2)))
Q = (Z[.,1], J(4,1,0), Z[.,2])
st_matrix("i9", invsym(cross(Q,Q)))
st_matrix("i10", invsym((1,1 \ 1, 1+1e-9)))
st_matrix("i11", invsym((4,2 \ 2,1)))
st_matrix("i12", invsym((1,2 \ 2,4)))
end
"#,
        (&[], &[]),
        (
            &[
                "i1", "i2", "i3", "i4", "i5", "i6", "i7", "i8", "i9", "i10", "i11", "i12",
            ],
            &[],
        ),
    ));
    run(&review_case(
        "mata_parity_review1_p_invsym2",
        r#"
clear all
mata:
st_matrix("j1", invsym((1,0,1 \ 0,1,1 \ 1,1,2)))
st_matrix("j2", invsym((2,0,1 \ 0,1,1 \ 1,1,1)))
st_matrix("j3", invsym((1, 1+1e-12 \ 1+1e-12, 1)))
st_matrix("j4", invsym((1,0 \ 0,1e-17)))
st_matrix("j5", invsym((1,0 \ 0,5e-20)))
st_matrix("j6", invsym((2,1 \ 1,-3)))
st_matrix("j7", invsym((-1,0 \ 0,2)))
st_matrix("j8", invsym((1e-10,0 \ 0,1)))
end
"#,
        (&[], &[]),
        (&["j1", "j2", "j3", "j4", "j5", "j6", "j7", "j8"], &[]),
    ));
    run(&review_case(
        "mata_parity_review1_p_invgrid",
        r#"
clear all
mata:
G = J(60,5,-1)
X = (-19,5,-5,-4 \ 16,-4,0,4 \ -14,3,-2,-5 \ -7,1,1,-4 \ 13,-4,3,1)
G[1,1..4] = (diagonal(invsym(cross(X,X))) :!= 0)'
X = (4,-5,4,4,-1 \ -5,-2,-5,3,1 \ -1,1,-3,3,4 \ 4,-1,3,5,4 \ -4,4,4,5,9 \ 0,-4,3,-4,-8 \ -5,4,-2,2,6)
G[2,1..5] = (diagonal(invsym(cross(X,X))) :!= 0)'
X = (0,-1,-5,-3,-2 \ -4,4,5,3,2 \ 0,2,0,4,-4 \ -4,3,-3,-3,0 \ -3,2,0,-5,5 \ -4,3,0,0,0)
G[3,1..5] = (diagonal(invsym(cross(X,X))) :!= 0)'
X = (-1,9,5 \ -4,-6,-1 \ 5,15,5 \ 2,4,1 \ 5,-5,-5)
G[4,1..3] = (diagonal(invsym(cross(X,X))) :!= 0)'
X = (-2,-1,-3,-7 \ 1,1,2,4 \ -3,2,1,-5 \ -1,-3,1,-1 \ -1,1,0,-2)
G[5,1..4] = (diagonal(invsym(cross(X,X))) :!= 0)'
X = (-2,5,3 \ -5,2,-3 \ -3,-1,-4 \ -5,-3,-8 \ 3,0,3)
G[6,1..3] = (diagonal(invsym(cross(X,X))) :!= 0)'
X = (0,1,1,1 \ -6,-4,2,5 \ -3,-5,-2,-4 \ 5,2,-3,-4 \ 9,4,-5,-4 \ 7,4,-3,3 \ -4,0,4,-5)
G[7,1..4] = (diagonal(invsym(cross(X,X))) :!= 0)'
X = (0,4,2,2,-4 \ -4,2,-6,2,2 \ -1,-4,-6,-4,0 \ -1,2,1,3,-5 \ -2,3,-7,-3,3 \ -5,3,-5,5,-4)
G[8,1..5] = (diagonal(invsym(cross(X,X))) :!= 0)'
X = (3,6,0 \ 5,14,4 \ -2,-3,1 \ -2,-1,3 \ 2,-1,-5 \ -5,-8,2 \ -1,2,4)
G[9,1..3] = (diagonal(invsym(cross(X,X))) :!= 0)'
X = (-4,-2,2 \ -2,0,-2 \ 2,4,-10 \ -5,2,-11 \ 0,5,-15)
G[10,1..3] = (diagonal(invsym(cross(X,X))) :!= 0)'
X = (1,5,-3,-4 \ 1,2,-3,-4 \ -3,-3,-8,-5 \ -3,4,2,5 \ -3,4,-1,2)
G[11,1..4] = (diagonal(invsym(cross(X,X))) :!= 0)'
X = (5,-2,3 \ -3,1,-2 \ -2,1,-1 \ -2,5,3 \ -2,2,0 \ -1,2,1 \ -3,3,0)
G[12,1..3] = (diagonal(invsym(cross(X,X))) :!= 0)'
X = (-5,2,-3,4,0 \ -3,-3,-3,2,-15 \ -4,3,-5,0,-1 \ 3,3,3,2,15 \ 3,-5,-2,-2,-19 \ -5,-4,3,2,-6 \ -5,-4,2,0,-8)
G[13,1..5] = (diagonal(invsym(cross(X,X))) :!= 0)'
X = (3,6,3,-2 \ 3,6,3,-2 \ 2,3,1,-4 \ 1,1,0,-4 \ 5,6,1,-4 \ -2,-3,-1,-4 \ -3,2,5,0)
G[14,1..4] = (diagonal(invsym(cross(X,X))) :!= 0)'
X = (-4,0,2 \ -3,-7,-2 \ -3,3,3 \ 1,3,1 \ -2,-2,0 \ -4,-14,-5 \ 0,4,2)
G[15,1..3] = (diagonal(invsym(cross(X,X))) :!= 0)'
X = (-1,3,-4,-4,7 \ -4,-4,-1,-1,-20 \ -3,-1,-3,1,-9 \ -1,1,-3,3,1 \ 4,2,0,-4,14 \ -5,-3,1,-4,-19 \ -5,5,-4,-1,5)
G[16,1..5] = (diagonal(invsym(cross(X,X))) :!= 0)'
X = (-5,-2,3 \ 1,5,4 \ -3,0,3 \ -2,-5,-3 \ -1,-4,-3 \ -2,3,5)
G[17,1..3] = (diagonal(invsym(cross(X,X))) :!= 0)'
X = (-13,-1,0,-5,-1 \ -9,-5,-5,3,3 \ 5,3,2,-2,2 \ 17,5,5,1,5 \ 15,3,1,3,-1 \ -10,-2,0,-2,5 \ -7,1,0,-5,-3)
G[18,1..5] = (diagonal(invsym(cross(X,X))) :!= 0)'
X = (-5,-4,-13,1 \ 3,5,17,4 \ -2,-1,-2,2 \ -3,-3,-5,2 \ -5,-1,-15,0)
G[19,1..4] = (diagonal(invsym(cross(X,X))) :!= 0)'
X = (-3,-5,-8 \ 1,-4,-3 \ -1,3,2 \ -2,-2,-4 \ -5,-4,-9 \ -4,-3,-7)
G[20,1..3] = (diagonal(invsym(cross(X,X))) :!= 0)'
X = (6,-2,-4,4 \ 5,-3,5,4 \ -6,0,2,-3 \ -2,4,5,-3 \ 5,3,5,1 \ 3,-3,3,3)
G[21,1..4] = (diagonal(invsym(cross(X,X))) :!= 0)'
X = (-3,-6,0 \ -4,-6,2 \ 3,11,5 \ -5,-7,3 \ 5,12,2)
G[22,1..3] = (diagonal(invsym(cross(X,X))) :!= 0)'
X = (-8,-4,5,3,-4 \ -3,-1,-4,-1,-2 \ 0,-2,5,2,2 \ -5,-4,2,5,-1 \ 2,4,5,5,-2 \ 3,4,-3,0,-1 \ -4,-1,4,4,-3)
G[23,1..5] = (diagonal(invsym(cross(X,X))) :!= 0)'
X = (8,-2,5,2 \ 1,3,-1,2 \ -6,2,-4,3 \ -9,-1,-4,2 \ 3,-1,2,-4 \ 0,2,-1,1 \ -10,-2,-4,4)
G[24,1..4] = (diagonal(invsym(cross(X,X))) :!= 0)'
X = (5,4,-1 \ -4,-6,-2 \ 2,3,1 \ -5,-10,-5 \ 2,4,2 \ 1,-2,-3 \ 1,2,1)
G[25,1..3] = (diagonal(invsym(cross(X,X))) :!= 0)'
X = (1,-4,11,-5 \ -1,-1,11,-4 \ 1,1,13,-4 \ 0,1,16,-5 \ -1,-4,-19,5 \ -1,5,11,-2)
G[26,1..4] = (diagonal(invsym(cross(X,X))) :!= 0)'
X = (-5,5,-1,3 \ 3,-2,8,-5 \ 1,2,8,-3 \ 5,-1,9,-5 \ 3,-3,-7,2 \ 1,0,2,-1)
G[27,1..4] = (diagonal(invsym(cross(X,X))) :!= 0)'
X = (-1,2,-7,5,1 \ -4,-3,5,-3,-4 \ -2,3,-11,3,-2 \ 2,0,2,1,-3 \ 3,-2,9,-4,-3)
G[28,1..5] = (diagonal(invsym(cross(X,X))) :!= 0)'
X = (4,-4,-5,1 \ 1,1,3,-2 \ 1,-5,0,-5 \ 2,4,4,0 \ -3,6,3,3 \ 5,-5,-4,-1)
G[29,1..4] = (diagonal(invsym(cross(X,X))) :!= 0)'
X = (-6,-3,-5,1 \ 19,4,2,-5 \ -5,1,3,2 \ 4,-2,-4,-2 \ -18,-3,3,5 \ 17,5,2,-4)
G[30,1..4] = (diagonal(invsym(cross(X,X))) :!= 0)'
X = (5,-1,2,5,-1 \ 3,5,17,-4,-4 \ -4,-1,5,4,-2 \ 1,-1,14,4,-5 \ -5,3,6,2,-1)
G[31,1..5] = (diagonal(invsym(cross(X,X))) :!= 0)'
X = (-5,-5,5,-1,-5 \ -5,-8,2,5,5 \ 1,1,-1,-2,5 \ 1,0,-2,2,-5 \ 0,0,0,5,1)
G[32,1..5] = (diagonal(invsym(cross(X,X))) :!= 0)'
X = (-2,-1,-3 \ -2,2,0 \ -1,-1,-2 \ 4,2,6 \ -3,-2,-5 \ 1,5,6)
G[33,1..3] = (diagonal(invsym(cross(X,X))) :!= 0)'
X = (4,-3,-1 \ -5,-5,-25 \ 1,2,8 \ -4,-4,-20 \ 0,-2,-6)
G[34,1..3] = (diagonal(invsym(cross(X,X))) :!= 0)'
X = (1,0,0,1,-3 \ -4,-5,-4,-9,-4 \ 0,1,-4,1,-2 \ 1,0,-1,1,-4 \ -5,2,-2,-3,3 \ 2,-2,0,0,2 \ -5,5,1,0,5)
G[35,1..5] = (diagonal(invsym(cross(X,X))) :!= 0)'
X = (-5,-7,-2,-4 \ 4,4,0,-1 \ 0,-5,-5,-1 \ 0,-1,-1,-5 \ 4,0,-4,-5)
G[36,1..4] = (diagonal(invsym(cross(X,X))) :!= 0)'
X = (-5,2,-3,2 \ 2,-5,-1,-3 \ 0,-2,0,0 \ 8,0,4,-4 \ 4,-2,1,-3 \ -9,1,-4,5)
G[37,1..4] = (diagonal(invsym(cross(X,X))) :!= 0)'
X = (-4,-1,-11,-4 \ -2,-4,-8,2 \ 2,-3,-15,-3 \ 1,2,16,5 \ -2,3,1,-4)
G[38,1..4] = (diagonal(invsym(cross(X,X))) :!= 0)'
X = (-8,-2,2,-2 \ 4,-2,-2,-3 \ 10,4,-2,0 \ 4,1,-1,-2 \ 9,3,-2,5 \ -1,5,2,-5)
G[39,1..4] = (diagonal(invsym(cross(X,X))) :!= 0)'
X = (2,-1,-2,-4 \ 0,-2,4,4 \ -3,-4,0,3 \ 5,2,4,-1 \ -9,-5,-4,5 \ 2,4,0,-2)
G[40,1..4] = (diagonal(invsym(cross(X,X))) :!= 0)'
X = (3,-5,4 \ -12,-2,-5 \ 11,1,5 \ 5,-3,4 \ -8,-4,-2)
G[41,1..3] = (diagonal(invsym(cross(X,X))) :!= 0)'
X = (1,5,3,7 \ 5,3,-4,13 \ -3,1,-1,-5 \ -1,5,-1,3 \ -5,-1,4,-11)
G[42,1..4] = (diagonal(invsym(cross(X,X))) :!= 0)'
X = (1,1,-2,-5,3 \ -3,1,-4,-4,-5 \ 4,0,2,-3,8 \ -5,-5,3,-3,-15 \ 1,-4,4,4,-2)
G[43,1..5] = (diagonal(invsym(cross(X,X))) :!= 0)'
X = (3,8,-4,-4 \ 1,5,-2,-1 \ -3,-6,2,0 \ -5,-14,5,1 \ -4,14,-3,5)
G[44,1..4] = (diagonal(invsym(cross(X,X))) :!= 0)'
X = (4,-2,-5,8 \ 3,-3,1,-5 \ -4,-3,-2,1 \ -5,3,5,-7 \ 5,0,-4,8)
G[45,1..4] = (diagonal(invsym(cross(X,X))) :!= 0)'
X = (-2,1,1,-1 \ 0,2,3,3 \ -3,-5,-5,-8 \ 2,2,-2,0 \ 4,2,-3,1 \ 1,-4,-4,-3 \ 0,1,0,0)
G[46,1..4] = (diagonal(invsym(cross(X,X))) :!= 0)'
X = (-4,0,-4,-4,-5 \ 3,1,-4,-3,-5 \ -4,4,-6,-2,-3 \ 2,-1,6,5,-2 \ -4,0,-1,-1,-3)
G[47,1..5] = (diagonal(invsym(cross(X,X))) :!= 0)'
X = (2,-2,4,-1 \ -2,3,-2,0 \ -8,-5,-2,-3 \ 3,-3,5,-1 \ -5,0,1,-3 \ -7,-4,3,-5 \ 8,0,2,3)
G[48,1..4] = (diagonal(invsym(cross(X,X))) :!= 0)'
X = (0,4,-3,1 \ 0,-4,2,-2 \ -3,4,-5,-1 \ 3,-1,-1,-2 \ 4,5,0,5 \ -5,-2,-3,-5)
G[49,1..4] = (diagonal(invsym(cross(X,X))) :!= 0)'
X = (-2,4,6 \ -5,-5,-15 \ -5,4,3 \ -1,-4,-9 \ 0,3,6 \ 1,4,9)
G[50,1..3] = (diagonal(invsym(cross(X,X))) :!= 0)'
X = (2,-3,-5,-2,-3 \ 0,-4,-4,5,-3 \ -2,-1,1,-1,-5 \ 2,5,3,0,4 \ 2,4,2,4,3 \ 1,-2,-3,-5,-5)
G[51,1..5] = (diagonal(invsym(cross(X,X))) :!= 0)'
X = (-5,-4,-22 \ 4,3,17 \ -2,-3,-13 \ -2,3,5 \ 5,3,19)
G[52,1..3] = (diagonal(invsym(cross(X,X))) :!= 0)'
X = (-3,-5,2 \ -4,-5,1 \ -2,2,-4 \ -1,2,-3 \ -5,-4,-1 \ 0,5,-5)
G[53,1..3] = (diagonal(invsym(cross(X,X))) :!= 0)'
X = (3,5,1,4 \ 3,-1,-1,2 \ -2,-4,3,1 \ -3,-1,-2,-5 \ -3,0,-2,-5 \ 0,4,-2,-2 \ 5,5,3,8)
G[54,1..4] = (diagonal(invsym(cross(X,X))) :!= 0)'
X = (1,4,-1,-2 \ -16,4,4,-4 \ 4,-3,-3,-5 \ 16,-4,-4,4 \ 4,0,-3,-5 \ 14,-5,-3,5 \ 7,-5,-4,-5)
G[55,1..4] = (diagonal(invsym(cross(X,X))) :!= 0)'
X = (-4,1,-3,-2,-2 \ -2,-4,-6,-5,5 \ -4,5,1,-1,2 \ -4,-3,-7,5,-2 \ -1,0,-1,1,-1 \ -5,0,-5,-1,-5 \ 0,0,0,3,2)
G[56,1..5] = (diagonal(invsym(cross(X,X))) :!= 0)'
X = (-4,14,2,-5 \ 3,-11,-2,-4 \ 4,-15,-3,1 \ -5,13,-2,-1 \ -5,15,0,2 \ -4,9,-3,2 \ 4,-9,3,-1)
G[57,1..4] = (diagonal(invsym(cross(X,X))) :!= 0)'
X = (-4,5,-4,4 \ 3,-4,5,-7 \ 0,-4,1,-2 \ -4,1,5,-14 \ 0,-2,-1,2)
G[58,1..4] = (diagonal(invsym(cross(X,X))) :!= 0)'
X = (2,17,3,4,4 \ 5,0,0,4,0 \ 3,12,2,5,3 \ 0,4,2,2,-1 \ 4,-5,-3,0,2)
G[59,1..5] = (diagonal(invsym(cross(X,X))) :!= 0)'
X = (-3,-3,-2,-13,4 \ 3,0,-3,-6,0 \ -2,-1,-4,-11,5 \ -4,-2,1,-4,-3 \ -1,-1,1,-1,-2 \ -4,5,-4,7,-2 \ 1,2,-5,-4,1)
G[60,1..5] = (diagonal(invsym(cross(X,X))) :!= 0)'
st_matrix("G", G)
end
"#,
        (&[], &[]),
        (&["G"], &[]),
    ));
    run(&review_case(
        "mata_parity_review1_inv_brk",
        r#"
clear all
mata: A = (1e6, 1e6, 0 \ 1e6, 1e6 + 5e-4, 0 \ 0, 0, 1e-4)
mata: S = invsym(A)
mata: st_numscalar("d1", S[1,1] != 0); st_numscalar("d2", S[2,2] != 0); st_numscalar("d3", S[3,3] != 0)
mata: B = (1e6, 1e6, 0 \ 1e6, 1e6 + 5e-4, 0 \ 0, 0, -1)
mata: T = invsym(B)
mata: st_numscalar("e1", T[1,1] != 0); st_numscalar("e2", T[2,2] != 0); st_numscalar("e3", T[3,3] != 0)
"#,
        (&["d1", "d2", "d3", "e1", "e2", "e3"], &[]),
        (&[], &[]),
    ));
}

/// #2 `qrsolve()` / `qrinv()` / `_qrsolve()` / `_qrinv()` / `qrd()`: column-pivoted Householder QR
/// (LAPACK `dgeqp3` tie-breaking), the rank output argument, and the `tol` argument.
#[test]
fn mata_parity_review1_pivoted_qr_and_rank() {
    let _guard = engine_lock();
    run(&review_case(
        "mata_parity_review1_p_qr1",
        r#"
clear all
mata: A = (1,2 \ 2,4)
capture mata: r = 99; st_matrix("qs1", qrsolve(A, (2 \ 4), r)); st_numscalar("r1", r)
scalar rc1 = _rc
capture mata: st_matrix("qi1", qrinv(A))
scalar rc2 = _rc
capture mata: st_matrix("qs2", qrsolve((1,2,3 \ 2,4,6 \ 1,0,1 \ 0,1,1), (1 \ 2 \ 3 \ 4)))
scalar rc3 = _rc
capture mata: r = 99; st_matrix("qs3", qrsolve((1,1,2 \ 1,2,3 \ 1,3,4 \ 1,4,5), (1 \ 3 \ 2 \ 5), r)); st_numscalar("r2", r)
scalar rc4 = _rc
capture mata: st_matrix("qs_full", qrsolve((3,1 \ 1,2 \ 0,1), (1 \ 2 \ 3)))
scalar rc5 = _rc
capture mata: st_matrix("qi_full", qrinv((3,1 \ 1,2 \ 0,1)))
scalar rc6 = _rc
capture mata: st_matrix("qsw", qrsolve((1,2,3 \ 4,5,6), (1 \ 2)))
scalar rc7 = _rc
capture mata: st_matrix("qiw", qrinv((1,2,3 \ 4,5,6)))
scalar rc8 = _rc
capture mata: Q = .; R = .; qrd((1,2 \ 3,4 \ 5,6), Q, R); st_matrix("Q2", Q); st_matrix("R2", R)
scalar rc9 = _rc
capture mata: rq = 99; st_matrix("qie", qrinv(J(0,0,.), rq)); st_numscalar("rqi", rq)
scalar rc10 = _rc
capture mata: r4 = 99; st_matrix("qs4", qrsolve((1,2 \ 2,4), (2 \ 4), r4, 0)); st_numscalar("r_qs4", r4)
scalar rc_qs4 = _rc
capture mata: st_matrix("qs5", qrsolve((1,2 \ 2,4), (2 \ 4), 1, 2, 3))
scalar rc_qs5 = _rc
capture mata: rq = 99; st_matrix("qi2", qrinv((1,2 \ 2,4), rq)); st_numscalar("r_qi2", rq)
scalar rc_qi2 = _rc
capture mata: rq = 99; st_matrix("qi3", qrinv((1,2 \ 2,4), rq, 0))
scalar rc_qi3 = _rc
capture mata: st_matrix("qi4", qrinv((1,2 \ 2,4), rq, 0, 1))
scalar rc_qi4 = _rc
capture mata: U = (1,2 \ 2,4); B = (2 \ 4); rr = _qrsolve(U, B); st_matrix("uqs", B); st_numscalar("uqs_rank", rr)
scalar rc_uqs = _rc
capture mata: U = (1,2 \ 2,4); rr = _qrinv(U); st_matrix("uqs2", U); st_numscalar("uqs2_rank", rr)
scalar rc_uqs2 = _rc
capture mata: Q = .; R = .; qrd((3,1 \ 4,2), Q, R); st_matrix("Q1", Q); st_matrix("R1", R)
scalar rc_qrd = _rc
capture mata: Q = .; R = .; qrd((3,1 \ 4,2), Q, R, 1)
scalar rc_qrd4 = _rc
capture mata: rt = 99; st_matrix("qs_tol", qrsolve(diag((1,.1)), (2 \ 3), rt, -.5)); st_numscalar("r_qs_tol", rt)
scalar rc_qs_tol = _rc
"#,
        (
            &[
                "r1",
                "rc1",
                "rc2",
                "rc3",
                "rc4",
                "rc5",
                "rc6",
                "rc7",
                "rc8",
                "rc9",
                "rc10",
                "rc_qs4",
                "r_qs4",
                "rc_qs5",
                "rc_qi2",
                "r_qi2",
                "rc_qi3",
                "rc_qi4",
                "rc_uqs",
                "rc_uqs2",
                "uqs_rank",
                "uqs2_rank",
                "rc_qrd",
                "rc_qrd4",
                "rc_qs_tol",
                "r_qs_tol",
                "r2",
                "rqi",
            ],
            &[],
        ),
        (
            &[
                "qs1", "qi1", "qi2", "qs4", "Q1", "R1", "qs2", "qs3", "qs_tol", "qi3", "uqs",
                "uqs2", "qs_full", "qi_full", "Q2", "R2",
            ],
            &["qsw", "qiw", "qie"],
        ),
    ));
}

/// #3 signed `tol` in `rank()`, `pinv()`, `svsolve()`, `qrsolve()`, `qrinv()`, `lusolve()`,
/// `luinv()`, `cholsolve()`, `cholinv()`: `tol > 0` scales the default, `tol < 0` is absolute, `tol
/// = 0` is zero, `.` is the default, and a value equal to `eta` counts as zero.
#[test]
fn mata_parity_review1_signed_tolerances() {
    let _guard = engine_lock();
    run(&review_case(
        "mata_parity_review1_p_tolgrid0",
        r#"
clear all
mata:
real scalar ind(string scalar f, real matrix A, real scalar T)
{
    real scalar rr
    real matrix b, junk
    b = J(rows(A),1,1)
    if (f=="rank") return(rank(A,T))
    if (f=="pinv") {
        junk = pinv(A, rr, T)
        return(rr)
    }
    if (f=="svsolve") {
        junk = svsolve(A, b, rr, T)
        return(rr)
    }
    if (f=="qrsolve") {
        junk = qrsolve(A, b, rr, T)
        return(rr)
    }
    if (f=="qrinv") {
        junk = qrinv(A, rr, T)
        return(rr)
    }
    if (f=="lusolve") return(!missing(lusolve(A, b, T)[1,1]))
    if (f=="luinv") return(!missing(luinv(A, T)[1,1]))
    if (f=="cholsolve") return(!missing(cholsolve(A, b, T)[1,1]))
    if (f=="cholinv") return(!missing(cholinv(A, T)[1,1]))
    return(-9)
}
G = J(20, 101, -1)
for (j=1; j<=101; j++) {
    x = 10^(-4 + 0.05*(j-1))
    G[1, j] = ind("rank", diag((10,x)), 1e12)
}
for (j=1; j<=101; j++) {
    x = 10^(-4 + 0.05*(j-1))
    G[2, j] = ind("rank", diag((10,x)), 1e14)
}
for (j=1; j<=101; j++) {
    x = 10^(-4 + 0.05*(j-1))
    G[3, j] = ind("rank", diag((100,x)), 1e12)
}
for (j=1; j<=101; j++) {
    x = 10^(-4 + 0.05*(j-1))
    G[4, j] = ind("rank", diag((100,x)), 1e14)
}
for (j=1; j<=101; j++) {
    x = 10^(-4 + 0.05*(j-1))
    G[5, j] = ind("rank", diag((10,10,x)), 1e12)
}
for (j=1; j<=101; j++) {
    x = 10^(-4 + 0.05*(j-1))
    G[6, j] = ind("rank", diag((10,10,x)), 1e14)
}
for (j=1; j<=101; j++) {
    x = 10^(-4 + 0.05*(j-1))
    G[7, j] = ind("rank", (diag((10,x)) \ (0,0) \ (0,0)), 1e12)
}
for (j=1; j<=101; j++) {
    x = 10^(-4 + 0.05*(j-1))
    G[8, j] = ind("rank", (diag((10,x)) \ (0,0) \ (0,0)), 1e14)
}
for (j=1; j<=101; j++) {
    x = 10^(-4 + 0.05*(j-1))
    G[9, j] = ind("pinv", diag((10,x)), 1e12)
}
for (j=1; j<=101; j++) {
    x = 10^(-4 + 0.05*(j-1))
    G[10, j] = ind("pinv", diag((10,x)), 1e14)
}
for (j=1; j<=101; j++) {
    x = 10^(-4 + 0.05*(j-1))
    G[11, j] = ind("pinv", diag((100,x)), 1e12)
}
for (j=1; j<=101; j++) {
    x = 10^(-4 + 0.05*(j-1))
    G[12, j] = ind("pinv", diag((100,x)), 1e14)
}
for (j=1; j<=101; j++) {
    x = 10^(-4 + 0.05*(j-1))
    G[13, j] = ind("pinv", diag((10,10,x)), 1e12)
}
for (j=1; j<=101; j++) {
    x = 10^(-4 + 0.05*(j-1))
    G[14, j] = ind("pinv", diag((10,10,x)), 1e14)
}
for (j=1; j<=101; j++) {
    x = 10^(-4 + 0.05*(j-1))
    G[15, j] = ind("pinv", (diag((10,x)) \ (0,0) \ (0,0)), 1e12)
}
for (j=1; j<=101; j++) {
    x = 10^(-4 + 0.05*(j-1))
    G[16, j] = ind("pinv", (diag((10,x)) \ (0,0) \ (0,0)), 1e14)
}
for (j=1; j<=101; j++) {
    x = 10^(-4 + 0.05*(j-1))
    G[17, j] = ind("svsolve", diag((10,x)), 1e12)
}
for (j=1; j<=101; j++) {
    x = 10^(-4 + 0.05*(j-1))
    G[18, j] = ind("svsolve", diag((10,x)), 1e14)
}
for (j=1; j<=101; j++) {
    x = 10^(-4 + 0.05*(j-1))
    G[19, j] = ind("svsolve", diag((100,x)), 1e12)
}
for (j=1; j<=101; j++) {
    x = 10^(-4 + 0.05*(j-1))
    G[20, j] = ind("svsolve", diag((100,x)), 1e14)
}
st_matrix("G", G)
end
"#,
        (&[], &[]),
        (&["G"], &[]),
    ));
    run(&review_case(
        "mata_parity_review1_p_tolgrid20",
        r#"
clear all
mata:
real scalar ind(string scalar f, real matrix A, real scalar T)
{
    real scalar rr
    real matrix b, junk
    b = J(rows(A),1,1)
    if (f=="rank") return(rank(A,T))
    if (f=="pinv") {
        junk = pinv(A, rr, T)
        return(rr)
    }
    if (f=="svsolve") {
        junk = svsolve(A, b, rr, T)
        return(rr)
    }
    if (f=="qrsolve") {
        junk = qrsolve(A, b, rr, T)
        return(rr)
    }
    if (f=="qrinv") {
        junk = qrinv(A, rr, T)
        return(rr)
    }
    if (f=="lusolve") return(!missing(lusolve(A, b, T)[1,1]))
    if (f=="luinv") return(!missing(luinv(A, T)[1,1]))
    if (f=="cholsolve") return(!missing(cholsolve(A, b, T)[1,1]))
    if (f=="cholinv") return(!missing(cholinv(A, T)[1,1]))
    return(-9)
}
G = J(20, 101, -1)
for (j=1; j<=101; j++) {
    x = 10^(-4 + 0.05*(j-1))
    G[1, j] = ind("svsolve", diag((10,10,x)), 1e12)
}
for (j=1; j<=101; j++) {
    x = 10^(-4 + 0.05*(j-1))
    G[2, j] = ind("svsolve", diag((10,10,x)), 1e14)
}
for (j=1; j<=101; j++) {
    x = 10^(-4 + 0.05*(j-1))
    G[3, j] = ind("svsolve", (diag((10,x)) \ (0,0) \ (0,0)), 1e12)
}
for (j=1; j<=101; j++) {
    x = 10^(-4 + 0.05*(j-1))
    G[4, j] = ind("svsolve", (diag((10,x)) \ (0,0) \ (0,0)), 1e14)
}
for (j=1; j<=101; j++) {
    x = 10^(-4 + 0.05*(j-1))
    G[5, j] = ind("qrsolve", diag((10,x)), 1e12)
}
for (j=1; j<=101; j++) {
    x = 10^(-4 + 0.05*(j-1))
    G[6, j] = ind("qrsolve", diag((10,x)), 1e14)
}
for (j=1; j<=101; j++) {
    x = 10^(-4 + 0.05*(j-1))
    G[7, j] = ind("qrsolve", diag((100,x)), 1e12)
}
for (j=1; j<=101; j++) {
    x = 10^(-4 + 0.05*(j-1))
    G[8, j] = ind("qrsolve", diag((100,x)), 1e14)
}
for (j=1; j<=101; j++) {
    x = 10^(-4 + 0.05*(j-1))
    G[9, j] = ind("qrsolve", diag((10,10,x)), 1e12)
}
for (j=1; j<=101; j++) {
    x = 10^(-4 + 0.05*(j-1))
    G[10, j] = ind("qrsolve", diag((10,10,x)), 1e14)
}
for (j=1; j<=101; j++) {
    x = 10^(-4 + 0.05*(j-1))
    G[11, j] = ind("qrsolve", (diag((10,x)) \ (0,0) \ (0,0)), 1e12)
}
for (j=1; j<=101; j++) {
    x = 10^(-4 + 0.05*(j-1))
    G[12, j] = ind("qrsolve", (diag((10,x)) \ (0,0) \ (0,0)), 1e14)
}
for (j=1; j<=101; j++) {
    x = 10^(-4 + 0.05*(j-1))
    G[13, j] = ind("qrinv", diag((10,x)), 1e12)
}
for (j=1; j<=101; j++) {
    x = 10^(-4 + 0.05*(j-1))
    G[14, j] = ind("qrinv", diag((10,x)), 1e14)
}
for (j=1; j<=101; j++) {
    x = 10^(-4 + 0.05*(j-1))
    G[15, j] = ind("qrinv", diag((100,x)), 1e12)
}
for (j=1; j<=101; j++) {
    x = 10^(-4 + 0.05*(j-1))
    G[16, j] = ind("qrinv", diag((100,x)), 1e14)
}
for (j=1; j<=101; j++) {
    x = 10^(-4 + 0.05*(j-1))
    G[17, j] = ind("qrinv", diag((10,10,x)), 1e12)
}
for (j=1; j<=101; j++) {
    x = 10^(-4 + 0.05*(j-1))
    G[18, j] = ind("qrinv", diag((10,10,x)), 1e14)
}
for (j=1; j<=101; j++) {
    x = 10^(-4 + 0.05*(j-1))
    G[19, j] = ind("qrinv", (diag((10,x)) \ (0,0) \ (0,0)), 1e12)
}
for (j=1; j<=101; j++) {
    x = 10^(-4 + 0.05*(j-1))
    G[20, j] = ind("qrinv", (diag((10,x)) \ (0,0) \ (0,0)), 1e14)
}
st_matrix("G", G)
end
"#,
        (&[], &[]),
        (&["G"], &[]),
    ));
    run(&review_case(
        "mata_parity_review1_p_tolgrid40",
        r#"
clear all
mata:
real scalar ind(string scalar f, real matrix A, real scalar T)
{
    real scalar rr
    real matrix b, junk
    b = J(rows(A),1,1)
    if (f=="rank") return(rank(A,T))
    if (f=="pinv") {
        junk = pinv(A, rr, T)
        return(rr)
    }
    if (f=="svsolve") {
        junk = svsolve(A, b, rr, T)
        return(rr)
    }
    if (f=="qrsolve") {
        junk = qrsolve(A, b, rr, T)
        return(rr)
    }
    if (f=="qrinv") {
        junk = qrinv(A, rr, T)
        return(rr)
    }
    if (f=="lusolve") return(!missing(lusolve(A, b, T)[1,1]))
    if (f=="luinv") return(!missing(luinv(A, T)[1,1]))
    if (f=="cholsolve") return(!missing(cholsolve(A, b, T)[1,1]))
    if (f=="cholinv") return(!missing(cholinv(A, T)[1,1]))
    return(-9)
}
G = J(20, 101, -1)
for (j=1; j<=101; j++) {
    x = 10^(-4 + 0.05*(j-1))
    G[1, j] = ind("lusolve", diag((10,x)), 1e12)
}
for (j=1; j<=101; j++) {
    x = 10^(-4 + 0.05*(j-1))
    G[2, j] = ind("lusolve", diag((10,x)), 1e14)
}
for (j=1; j<=101; j++) {
    x = 10^(-4 + 0.05*(j-1))
    G[3, j] = ind("lusolve", diag((100,x)), 1e12)
}
for (j=1; j<=101; j++) {
    x = 10^(-4 + 0.05*(j-1))
    G[4, j] = ind("lusolve", diag((100,x)), 1e14)
}
for (j=1; j<=101; j++) {
    x = 10^(-4 + 0.05*(j-1))
    G[5, j] = ind("lusolve", diag((10,10,x)), 1e12)
}
for (j=1; j<=101; j++) {
    x = 10^(-4 + 0.05*(j-1))
    G[6, j] = ind("lusolve", diag((10,10,x)), 1e14)
}
for (j=1; j<=101; j++) {
    x = 10^(-4 + 0.05*(j-1))
    G[7, j] = ind("luinv", diag((10,x)), 1e12)
}
for (j=1; j<=101; j++) {
    x = 10^(-4 + 0.05*(j-1))
    G[8, j] = ind("luinv", diag((10,x)), 1e14)
}
for (j=1; j<=101; j++) {
    x = 10^(-4 + 0.05*(j-1))
    G[9, j] = ind("luinv", diag((100,x)), 1e12)
}
for (j=1; j<=101; j++) {
    x = 10^(-4 + 0.05*(j-1))
    G[10, j] = ind("luinv", diag((100,x)), 1e14)
}
for (j=1; j<=101; j++) {
    x = 10^(-4 + 0.05*(j-1))
    G[11, j] = ind("luinv", diag((10,10,x)), 1e12)
}
for (j=1; j<=101; j++) {
    x = 10^(-4 + 0.05*(j-1))
    G[12, j] = ind("luinv", diag((10,10,x)), 1e14)
}
for (j=1; j<=101; j++) {
    x = 10^(-4 + 0.05*(j-1))
    G[13, j] = ind("cholsolve", diag((10,x)), 1e12)
}
for (j=1; j<=101; j++) {
    x = 10^(-4 + 0.05*(j-1))
    G[14, j] = ind("cholsolve", diag((10,x)), 1e14)
}
for (j=1; j<=101; j++) {
    x = 10^(-4 + 0.05*(j-1))
    G[15, j] = ind("cholsolve", diag((100,x)), 1e12)
}
for (j=1; j<=101; j++) {
    x = 10^(-4 + 0.05*(j-1))
    G[16, j] = ind("cholsolve", diag((100,x)), 1e14)
}
for (j=1; j<=101; j++) {
    x = 10^(-4 + 0.05*(j-1))
    G[17, j] = ind("cholsolve", diag((10,10,x)), 1e12)
}
for (j=1; j<=101; j++) {
    x = 10^(-4 + 0.05*(j-1))
    G[18, j] = ind("cholsolve", diag((10,10,x)), 1e14)
}
for (j=1; j<=101; j++) {
    x = 10^(-4 + 0.05*(j-1))
    G[19, j] = ind("cholinv", diag((10,x)), 1e12)
}
for (j=1; j<=101; j++) {
    x = 10^(-4 + 0.05*(j-1))
    G[20, j] = ind("cholinv", diag((10,x)), 1e14)
}
st_matrix("G", G)
end
"#,
        (&[], &[]),
        (&["G"], &[]),
    ));
    run(&review_case(
        "mata_parity_review1_p_tolgrid60",
        r#"
clear all
mata:
real scalar ind(string scalar f, real matrix A, real scalar T)
{
    real scalar rr
    real matrix b, junk
    b = J(rows(A),1,1)
    if (f=="rank") return(rank(A,T))
    if (f=="pinv") {
        junk = pinv(A, rr, T)
        return(rr)
    }
    if (f=="svsolve") {
        junk = svsolve(A, b, rr, T)
        return(rr)
    }
    if (f=="qrsolve") {
        junk = qrsolve(A, b, rr, T)
        return(rr)
    }
    if (f=="qrinv") {
        junk = qrinv(A, rr, T)
        return(rr)
    }
    if (f=="lusolve") return(!missing(lusolve(A, b, T)[1,1]))
    if (f=="luinv") return(!missing(luinv(A, T)[1,1]))
    if (f=="cholsolve") return(!missing(cholsolve(A, b, T)[1,1]))
    if (f=="cholinv") return(!missing(cholinv(A, T)[1,1]))
    return(-9)
}
G = J(4, 101, -1)
for (j=1; j<=101; j++) {
    x = 10^(-4 + 0.05*(j-1))
    G[1, j] = ind("cholinv", diag((100,x)), 1e12)
}
for (j=1; j<=101; j++) {
    x = 10^(-4 + 0.05*(j-1))
    G[2, j] = ind("cholinv", diag((100,x)), 1e14)
}
for (j=1; j<=101; j++) {
    x = 10^(-4 + 0.05*(j-1))
    G[3, j] = ind("cholinv", diag((10,10,x)), 1e12)
}
for (j=1; j<=101; j++) {
    x = 10^(-4 + 0.05*(j-1))
    G[4, j] = ind("cholinv", diag((10,10,x)), 1e14)
}
st_matrix("G", G)
end
"#,
        (&[], &[]),
        (&["G"], &[]),
    ));
    run(&review_case(
        "mata_parity_review1_p_toleq",
        r#"
clear all
mata:
b = (1 \ 1)
rr = .
st_numscalar("e_rank", rank(diag((10,.1)), -.1))
junk = pinv(diag((10,.1)), rr, -.1)
st_numscalar("e_pinv", rr)
junk = svsolve(diag((10,.1)), b, rr, -.1)
st_numscalar("e_sv", rr)
junk = qrsolve(diag((10,.1)), b, rr, -.1)
st_numscalar("e_qr", rr)
junk = qrinv(diag((10,.1)), rr, -.1)
st_numscalar("e_qi", rr)
st_numscalar("e_lu", !missing(lusolve(diag((10,.1)), b, -.1)[1,1]))
st_numscalar("e_li", !missing(luinv(diag((10,.1)), -.1)[1,1]))
st_numscalar("e_cs", !missing(cholsolve(diag((4,.25)), b, -.5)[1,1]))
st_numscalar("e_ci", !missing(cholinv(diag((4,.25)), -.5)[1,1]))
st_numscalar("z_lu", !missing(lusolve((1,2 \ 2,4.0000000000000001), b, 0)[1,1]))
st_numscalar("z_cs", !missing(cholsolve(diag((1, 1e-300)), b, 0)[1,1]))
junk = qrsolve((1,2 \ 2,4), b, rr, 0)
st_numscalar("z_qr", rr)
st_numscalar("m_rank", rank(diag((10,.1)), .))
st_numscalar("m_lu", !missing(lusolve(diag((1, 1e-14)), b, .)[1,1]))
junk = qrsolve(diag((1, 1e-14)), b, rr, .)
st_numscalar("m_qr", rr)
W = (diag((10, 0.005)), J(2,2,0))
st_numscalar("w_rank", rank(W, 1e12))
st_numscalar("w_rank1", rank((diag((10, 0.008)), J(2,2,0)), 1e12))
junk = pinv(W, rr, 1e12)
st_numscalar("w_pinv", rr)
junk = pinv((diag((10, 0.008)), J(2,2,0)), rr, 1e12)
st_numscalar("w_pinv1", rr)
junk = qrsolve(J(2,2,0), b, rr)
st_numscalar("qr0", rr)
st_matrix("q0", junk)
end
capture mata: junk = svsolve(W, b, rr, 1e12); st_numscalar("w_sv", rr)
scalar rc_wsv = _rc
capture mata: junk = svsolve((diag((10, 0.008)), J(2,2,0)), b, rr, 1e12); st_numscalar("w_sv1", rr)
capture mata: st_matrix("sw", svsolve((1,2,3 \ 4,5,6), (1 \ 2)))
scalar rc_svw = _rc
"#,
        (
            &[
                "e_rank", "e_pinv", "e_sv", "e_qr", "e_qi", "e_lu", "e_li", "e_cs", "e_ci", "z_lu",
                "z_cs", "z_qr", "m_rank", "m_lu", "m_qr", "w_rank", "w_pinv", "w_sv", "rc_wsv",
                "w_rank1", "w_pinv1", "w_sv1", "qr0", "rc_svw",
            ],
            &["rc_wrank", "qr0x"],
        ),
        (&["q0", "sw"], &[]),
    ));
}

/// #4 decompositions of missing or empty input fill every output with Stata's shapes, `svd()` of a
/// wide matrix is r(3200), `_fullsvd()` / `_svd()` / `_symeigensystem()` clear or overwrite `A`, a
/// void result used as a value is `J(0, 0, .)`, and `st_matrix()` keeps an `r x 0` matrix but
/// removes a `0 x c` one (a view is r(3103)).
#[test]
fn mata_parity_review1_decomposition_outputs() {
    let _guard = engine_lock();
    run(&review_case(
        "mata_parity_review1_p_decomp2",
        r#"
clear all
mata: A = (1,2 \ ., 3)
capture mata: U = 99; s = 99; V = 99; fullsvd(A, U, s, V); st_matrix("f1u", U); st_matrix("f1s", s); st_matrix("f1v", V)
scalar rc1 = _rc
capture mata: Q = 99; R = 99; qrd(A, Q, R); st_matrix("q1", Q); st_matrix("r1", R)
scalar rc2 = _rc
capture mata: L = 99; U = 99; p = 99; lud(A, L, U, p); st_matrix("l1", L); st_matrix("u1", U); st_matrix("p1", p)
scalar rc3 = _rc
capture mata: L = 99; U = 99; p = 99; lud((1,2 \ 3,. \ 5,6), L, U, p); st_matrix("l2", L); st_matrix("u2", U); st_matrix("p2", p)
scalar rc4 = _rc
capture mata: Q = 99; R = 99; qrd((1,2 \ 3,. \ 5,6), Q, R); st_matrix("q2", Q); st_matrix("r2", R)
scalar rc5 = _rc
capture mata: L = 99; U = 99; p = 99; lud((4,3 \ 6,3), L, U, p); st_matrix("l3", L); st_matrix("u3", U); st_matrix("p3", p)
scalar rc6 = _rc
capture mata: U = 99; s = 99; V = 99; fullsvd((1,.,3), U, s, V); st_matrix("f3u", U); st_matrix("f3s", s); st_matrix("f3v", V)
scalar rc7 = _rc
capture mata: U = 99; s = 99; V = 99; svd((1,. \ 3,4 \ 5,6), U, s, V); st_matrix("s4u", U); st_matrix("s4s", s); st_matrix("s4v", V)
scalar rc8 = _rc
capture mata: X = 99; L = 99; symeigensystem(J(0,0,.), X, L); st_matrix("e5v", X); st_matrix("e5l", L)
scalar rc9 = _rc
capture mata: st_matrix("li1", luinv(A))
scalar rc10 = _rc
capture mata: st_matrix("ci1", cholinv(A))
scalar rc11 = _rc
capture mata: st_matrix("ch1", cholesky((1,. \ .,3)))
scalar rc12 = _rc
capture mata: st_matrix("lus1", lusolve(A, (1 \ 2)))
scalar rc13 = _rc
capture mata: st_numscalar("det1x", det(A))
scalar rc14 = _rc
capture mata: X = (1,. \ .,3); L = 99; V = 99; _symeigensystem(X, V, L)
scalar rc15 = _rc
capture mata: X = A; U = 99; s = 99; V = 99; fs_rc = _fullsvd(X, U, s, V); st_numscalar("fs_rc", fs_rc)
scalar rc16 = _rc
capture mata: X = A; s = 99; V = 99; us_rc = _svd(X, s, V); st_numscalar("us_rc", us_rc)
"#,
        (
            &[
                "rc1", "rc2", "rc3", "rc4", "rc5", "rc6", "rc7", "rc8", "rc9", "rc10", "rc11",
                "rc12", "rc13", "rc14", "rc15", "rc16",
            ],
            &["fs_rc", "us_rc"],
        ),
        (
            &[
                "f1u", "f1s", "f1v", "q1", "r1", "l1", "u1", "p1", "l2", "u2", "p2", "q2", "r2",
                "l3", "u3", "p3", "f3u", "f3s", "f3v", "s4u", "s4s", "s4v", "e5l", "li1", "ci1",
                "ch1", "lus1",
            ],
            &["e5v", "det1"],
        ),
    ));
    run(&review_case(
        "mata_parity_review1_p_void",
        r#"
clear all
mata:
void vf(real scalar a) a = 1
end
capture mata: x = 2; v = vf(x); st_numscalar("r1", rows(v)); st_numscalar("c1", cols(v))
scalar rc1 = _rc
capture mata: X = (2,1 \ 1,2); v = _invsym(X); st_numscalar("r2", rows(v)); st_numscalar("c2", cols(v))
scalar rc2 = _rc
capture mata: v = st_numscalar("t1", 1); st_numscalar("r3", rows(v)); st_numscalar("c3", cols(v))
scalar rc3 = _rc
capture mata: X = (2,1 \ 1,2); L = .; V = .; v = _symeigensystem(X, V, L); st_numscalar("r4", rows(v)); st_numscalar("c4", cols(v))
scalar rc4 = _rc
capture mata: X = (2,1 \ 1,2); L = 99; V = 99; _symeigensystem(X, V, L); st_matrix("m5", V); st_matrix("l5", L); st_numscalar("r5", rows(X)); st_numscalar("c5", cols(X))
scalar rc5 = _rc
capture mata: X = 99; L = 99; symeigensystem(J(0,0,.), X, L); st_matrix("l6", L); st_numscalar("r6", rows(L)); st_numscalar("c6", cols(L)); st_numscalar("r7", rows(X)); st_numscalar("c7", cols(X))
scalar rc6 = _rc
capture mata: v = vf(2) + 1; st_numscalar("r8", rows(v)); st_numscalar("c8", cols(v))
scalar rc7 = _rc
capture mata: X = (1,2 \ 3,4); v = _fullsvd(X, U=., s=., Vt=.); st_numscalar("t2", rows(v) + cols(v))
scalar rc8 = _rc
capture mata: v = printf(""); st_numscalar("t3", rows(v) + cols(v))
scalar rc9 = _rc
"#,
        (
            &[
                "rc1", "rc2", "rc3", "rc4", "rc5", "rc6", "rc7", "rc8", "rc9", "r1", "c1", "r2",
                "c2", "r3", "c3", "r4", "c4", "r5", "c5", "r6", "c6", "r7", "c7", "t1", "t2", "t3",
            ],
            &["r8", "c8", "t4"],
        ),
        (&["l5", "l6"], &["x6"]),
    ));
    run(&review_case(
        "mata_parity_review1_p_stmempty",
        r#"
clear all
set obs 2
gen double x = _n
matrix e6 = (1, 2)
matrix e7 = (1, 2)
capture mata: st_matrix("e1", J(1,0,.)); st_numscalar("k1", rows(st_matrix("e1")) * 10 + cols(st_matrix("e1")))
scalar rc1 = _rc
capture mata: st_matrix("e2", J(0,1,.)); st_numscalar("k2", rows(st_matrix("e2")) * 10 + cols(st_matrix("e2")))
scalar rc2 = _rc
capture mata: st_matrix("e3", J(0,3,.)); st_numscalar("k3", rows(st_matrix("e3")) * 10 + cols(st_matrix("e3")))
scalar rc3 = _rc
capture mata: st_matrix("e4", J(3,0,.)); st_numscalar("k4", rows(st_matrix("e4")) * 10 + cols(st_matrix("e4")))
scalar rc4 = _rc
capture mata: st_matrix("e5", J(0,0,.)); st_numscalar("k5", rows(st_matrix("e5")) * 10 + cols(st_matrix("e5")))
scalar rc5 = _rc
capture mata: st_matrix("e6", J(0,0,.)); st_numscalar("k6", rows(st_matrix("e6")) * 10 + cols(st_matrix("e6")))
scalar rc6 = _rc
capture mata: st_matrix("e7", J(2,0,.)); st_numscalar("k7", rows(st_matrix("e7")) * 10 + cols(st_matrix("e7")))
scalar rc7 = _rc
capture mata: V = .; st_view(V, ., "x"); st_matrix("e8", V)
scalar rc8 = _rc
"#,
        (
            &[
                "rc1", "rc2", "rc3", "rc4", "rc5", "rc6", "rc7", "rc8", "k1", "k2", "k3", "k4",
                "k5", "k6", "k7",
            ],
            &[],
        ),
        (&["e1", "e4", "e7"], &["e2", "e3", "e5", "e6"]),
    ));
}

/// #5 `crossdev()` / `quadcrossdev()` with a `k + 1` mean for the constant column; #6 weight shapes
/// (column vector of `rows(X)` or a scalar, else r(3203) / r(3200)), negative denominators, and the
/// zero-denominator rule of `variance()` / `mean()` / `meanvariance()` / `correlation()`.
#[test]
fn mata_parity_review1_crossdev_and_weights() {
    let _guard = engine_lock();
    run(&review_case(
        "mata_parity_review1_p_cross",
        r#"
clear all
capture mata: st_matrix("cd1", crossdev((1 \ 2),1,(0,1),(3 \ 4),1,(0,1)))
scalar rc1 = _rc
capture mata: st_matrix("cd2", crossdev((1 \ 2),1,0,(3 \ 4),1,0))
scalar rc2 = _rc
capture mata: st_matrix("cd3", crossdev((1,5 \ 2,7 \ 4,1),1,(1,2,3),(1,5 \ 2,7 \ 4,1),1,(1,2,3)))
scalar rc3 = _rc
capture mata: st_matrix("cd4", crossdev((1,5 \ 2,7 \ 4,1),0,(1,2),(1 \ 2 \ 3),1,(0,.5)))
scalar rc4 = _rc
capture mata: st_matrix("cd5", crossdev((1 \ 2),1,(0,1,2),(3 \ 4),1,(0,1)))
scalar rc5 = _rc
capture mata: st_matrix("qcd1", quadcrossdev((1 \ 2),1,(0,1),(3 \ 4),1,(0,1)))
scalar rc6 = _rc
capture mata: st_matrix("cd6", crossdev((1 \ 2),1,(0,1),(1 \ 2),(3 \ 4),1,(0,1)))
scalar rc7 = _rc
capture mata: st_matrix("cd7", crossdev((1 \ 2),0,(0,1),(3 \ 4),0,0))
scalar rc8 = _rc
capture mata: st_matrix("cd8", crossdev((1 \ 2),(0 \ 1),(3 \ 4),0))
scalar rc9 = _rc
capture mata: X = (1,2 \ 3,4); U = 99; s = 99; V = 99; v = _fullsvd(X, U, s, V); st_numscalar("fsv_r", rows(v)); st_numscalar("fsv_c", cols(v)); st_matrix("fsa", X); st_numscalar("fsa_r", rows(X)); st_numscalar("fsa_c", cols(X))
capture mata: X = (1,2 \ 3,4); s = 99; V = 99; v = _svd(X, s, V); st_numscalar("us_r", rows(v)); st_numscalar("us_c", cols(v))
"#,
        (
            &[
                "rc1", "rc2", "rc3", "rc4", "rc5", "rc6", "rc7", "rc8", "rc9", "fsv_r", "fsv_c",
                "fsa_r", "fsa_c", "us_r", "us_c",
            ],
            &[],
        ),
        (
            &["cd1", "cd2", "cd3", "cd4", "qcd1", "cd6"],
            &["cd5", "cd7", "cd8", "fsa"],
        ),
    ));
    run(&review_case(
        "mata_parity_review1_p_wstats",
        r#"
clear all
capture mata: st_matrix("v1", variance((1 \ 3),(.25 \ .25)))
scalar rc1 = _rc
capture mata: st_matrix("m1", mean((1 \ 4),(1,3)))
scalar rc2 = _rc
capture mata: st_matrix("v2", variance((1 \ 4),(1,3)))
scalar rc3 = _rc
capture mata: st_matrix("v3", variance((1 \ 3),(.5 \ .5)))
scalar rc4 = _rc
capture mata: st_matrix("v4", variance((1 \ 3),(0 \ 0)))
scalar rc5 = _rc
capture mata: st_matrix("v5", variance((1 \ 3 \ 4),(1 \ -1 \ 2)))
scalar rc6 = _rc
capture mata: st_matrix("m5", mean((1 \ 3 \ 4),(1 \ -1 \ 2)))
scalar rc7 = _rc
capture mata: st_matrix("v6", variance((1 \ 3 \ 4),2))
scalar rc8 = _rc
capture mata: st_matrix("m6", mean((1 \ 3 \ 4),2))
scalar rc9 = _rc
capture mata: st_matrix("v7", variance((1,2 \ 3,5 \ 4,1),(.2 \ .3 \ .1)))
scalar rc10 = _rc
capture mata: st_matrix("m7", mean((1 \ 3),(0 \ 0)))
scalar rc11 = _rc
capture mata: st_matrix("mv8", meanvariance((1 \ 3),(.25 \ .25)))
scalar rc12 = _rc
capture mata: st_matrix("mv9", meanvariance((1 \ 4),(1,3)))
scalar rc13 = _rc
capture mata: st_matrix("m10", mean((1 \ 4),(1 \ 3 \ 5)))
scalar rc14 = _rc
capture mata: st_matrix("v11", variance((1 \ 4),.5))
scalar rc15 = _rc
capture mata: st_matrix("v12", variance(5))
scalar rc16 = _rc
capture mata: st_matrix("m13", mean((1,2 \ 3,4),(1,1)))
scalar rc17 = _rc
capture mata: st_matrix("qv16", quadvariance((1 \ 3),(.25 \ .25)))
scalar rc18 = _rc
capture mata: st_matrix("mv17", quadmeanvariance((1 \ 3),(.25 \ .25)))
scalar rc19 = _rc
capture mata: st_matrix("v19", variance((1 \ 3), (1 \ .)))
scalar rc20 = _rc
"#,
        (
            &[
                "rc1", "rc2", "rc3", "rc4", "rc5", "rc6", "rc7", "rc8", "rc9", "rc10", "rc11",
                "rc12", "rc13", "rc14", "rc15", "rc16", "rc17", "rc18", "rc19", "rc20",
            ],
            &[],
        ),
        (
            &[
                "v1", "v3", "v4", "v5", "m5", "v6", "m6", "v7", "m7", "mv8", "v11", "v12", "qv16",
                "mv17", "v19",
            ],
            &[
                "m1", "v2", "v8", "v9", "mv9", "m10", "m13", "v14", "v15", "m18", "v20",
            ],
        ),
    ));
    run(&review_case(
        "mata_parity_review1_p_wstats2",
        r#"
clear all
capture mata: st_matrix("a1", mean((1 \ 4), 1))
scalar rc1 = _rc
capture mata: st_matrix("a2", mean((1 \ 4), 0))
scalar rc2 = _rc
capture mata: st_matrix("a3", variance((1 \ 4), 0))
scalar rc3 = _rc
capture mata: st_matrix("a4", variance((1 \ 3), (1 \ 0)))
scalar rc4 = _rc
capture mata: st_matrix("a5", variance((1 \ 3), (2 \ -1)))
scalar rc5 = _rc
capture mata: st_matrix("a6", variance((1 \ 3), (1.5 \ .5)))
scalar rc6 = _rc
capture mata: st_matrix("a7", mean(J(0,2,.), J(0,1,.)))
scalar rc7 = _rc
capture mata: st_matrix("a8", variance((1 \ 3), (.3 \ .2)))
scalar rc8 = _rc
capture mata: st_matrix("a9", correlation((1,2 \ 3,5 \ 4,1),(.2 \ .3 \ .1)))
scalar rc9 = _rc
capture mata: st_matrix("a10", mean((1 \ 4), (1 \ 3)'))
scalar rc10 = _rc
"#,
        (
            &[
                "rc1", "rc2", "rc3", "rc4", "rc5", "rc6", "rc7", "rc8", "rc9", "rc10",
            ],
            &[],
        ),
        (
            &["a1", "a2", "a3", "a4", "a5", "a6", "a7", "a8", "a9"],
            &["a10"],
        ),
    ));
}

/// #7 `panelsetup(V, idcol [, minobs [, maxobs]])`: minimum and maximum panel sizes, balanced
/// (`maxobs = 0`) and missing bounds; #8 `trace(A)`, `trace(A, B)`, `trace(A, B, t)`.
#[test]
fn mata_parity_review1_panelsetup_and_trace() {
    let _guard = engine_lock();
    run(&review_case(
        "mata_parity_review1_p_panel",
        r#"
clear all
mata: X = (1 \ 1 \ 1 \ 2 \ 2 \ 3 \ 3 \ 3 \ 3)
capture mata: st_matrix("p1", panelsetup((1 \ 1 \ 1 \ 2 \ 2),1,1,2))
scalar rc1 = _rc
capture mata: st_matrix("p2", panelsetup((1 \ 1 \ 1 \ 2 \ 2),1,0,0))
scalar rc2 = _rc
capture mata: st_matrix("p3", panelsetup(X,1))
scalar rc3 = _rc
capture mata: st_matrix("p4", panelsetup(X,1,3))
scalar rc4 = _rc
capture mata: st_matrix("p5", panelsetup(X,1,0,2))
scalar rc5 = _rc
capture mata: st_matrix("p6", panelsetup(X,1,2,3))
scalar rc6 = _rc
capture mata: st_matrix("p7", panelsetup(X,1,0,0))
scalar rc7 = _rc
capture mata: st_matrix("p8", panelsetup(X,1,3,0))
scalar rc8 = _rc
capture mata: st_matrix("p9", panelsetup(X,1,.,.))
scalar rc9 = _rc
capture mata: st_matrix("p10", panelsetup(X,1,2,.))
scalar rc10 = _rc
capture mata: st_matrix("p11", panelsetup((1 \ 2 \ 2 \ 3 \ 3 \ 3),1,0,0))
scalar rc11 = _rc
capture mata: st_matrix("p12", panelsetup(X,1,5))
scalar rc12 = _rc
capture mata: st_matrix("p13", panelsetup(X,1,1,1))
scalar rc13 = _rc
capture mata: st_matrix("p14", panelsetup(X,1,4,2))
scalar rc14 = _rc
capture mata: st_matrix("p15", panelsetup((1 \ 2 \ 1),1))
scalar rc15 = _rc
capture mata: st_matrix("p16", panelsetup((3,1 \ 3,1 \ 4,2),2,0,1))
scalar rc16 = _rc
"#,
        (
            &[
                "rc1", "rc2", "rc3", "rc4", "rc5", "rc6", "rc7", "rc8", "rc9", "rc10", "rc11",
                "rc12", "rc13", "rc14", "rc15", "rc16",
            ],
            &[],
        ),
        (
            &[
                "p1", "p2", "p3", "p4", "p5", "p6", "p7", "p8", "p10", "p11", "p13", "p14", "p15",
                "p16",
            ],
            &["p9", "p12"],
        ),
    ));
    run(&review_case(
        "mata_parity_review1_p_trace",
        r#"
clear all
mata: A = (1,2 \ 3,4)
mata: B = (5,6 \ 7,8)
capture mata: st_numscalar("t1", trace(A, A))
scalar rc1 = _rc
capture mata: st_numscalar("t2", trace(A, A, 1))
scalar rc2 = _rc
capture mata: st_numscalar("t3", trace((1,2,3 \ 2,3,4)))
scalar rc3 = _rc
capture mata: st_numscalar("t4", trace(A, B))
scalar rc4 = _rc
capture mata: st_numscalar("t5", trace(A, B, 1))
scalar rc5 = _rc
capture mata: st_numscalar("t6", trace(A, B, 0))
scalar rc6 = _rc
capture mata: st_numscalar("t7", trace((1,2,3 \ 4,5,6), (1,2 \ 3,4 \ 5,6)))
scalar rc7 = _rc
capture mata: st_numscalar("t8", trace((1,2,3 \ 4,5,6), (1,2,3 \ 4,5,6), 1))
scalar rc8 = _rc
capture mata: st_numscalar("t9", trace((1,2,3 \ 4,5,6), (1,2,3 \ 4,5,6)))
scalar rc9 = _rc
capture mata: st_numscalar("t10", trace(J(0,0,.)))
scalar rc10 = _rc
"#,
        (
            &[
                "t1", "t2", "t4", "t5", "t6", "t7", "t8", "t10", "rc1", "rc2", "rc3", "rc4", "rc5",
                "rc6", "rc7", "rc8", "rc9", "rc10",
            ],
            &["t3", "t9"],
        ),
        (&[], &[]),
    ));
}

/// #9 an assignment passed as an argument passes the assigned variable by reference; #10 `&` / `|`
/// evaluate both operands (`&&` / `||` short-circuit); #11 declared parameter orgtypes (`scalar`
/// r(3204), `rowvector` r(3202), `colvector` r(3203), `vector` r(3201)); #12 reversed
/// range-subscript corners are r(3301).
#[test]
fn mata_parity_review1_arguments_operators_corners() {
    let _guard = engine_lock();
    run(&review_case(
        "mata_parity_review1_p_vm1",
        r#"
clear all
set obs 3
gen double x = _n
mata:
void bump(real scalar n) n = n + 1
real scalar bumpr(real scalar n) {
    n = n + 1
    return(0)
}
end
capture mata: st_view(V=., ., "x"); st_numscalar("v_sum", sum(V))
scalar rc1 = _rc
capture mata: bump(n=1); st_numscalar("n_after", n)
scalar rc2 = _rc
capture mata: A = (2,0 \ 0,1); svd(A, U=., s=., Vt=.); st_numscalar("sv_rows", rows(s))
scalar rc3 = _rc
capture mata: symeigensystem((2,0 \ 0,1), X=., L=.); st_numscalar("ev_rows", cols(L))
scalar rc4 = _rc
capture mata: i = 0; z = 0 & bumpr(i); z = 1 | bumpr(i); st_numscalar("i_after", i)
scalar rc5 = _rc
capture mata: i = 0; if (0 & bumpr(i)) z = 1; st_numscalar("i2_after", i)
scalar rc6 = _rc
capture mata: bump((n=5)); st_numscalar("ch_n", n)
scalar rc7 = _rc
capture mata: bump(m = n = 7); st_numscalar("ch_m", m); st_numscalar("pn", n)
scalar rc8 = _rc
capture mata: n = 3; bump(n + 1); st_numscalar("tmp_n", n)
scalar rc10 = _rc
capture mata: i = 0; z = (1 & 0) & bumpr(i); st_numscalar("i3", i)
scalar rc11 = _rc
capture mata: i = 0; z = (0 | 1) | bumpr(i); st_numscalar("i4", i)
scalar rc12 = _rc
capture mata: z = 0 & undefined_aie72f()
scalar rc13 = _rc
capture mata: z = 0 & (1, 2)
scalar rc14 = _rc
capture mata: z = 1 | "a"
scalar rc15 = _rc
capture mata: z = 0 & J(0,0,.)
scalar rc16 = _rc
capture mata: z = (1,2) & 1
scalar rc17 = _rc
capture mata: i = 0; z = (0 && bumpr(i)); st_numscalar("aa", i); z = (1 || bumpr(i)); st_numscalar("bb", i)
scalar rc18 = _rc
"#,
        (
            &[
                "v_sum", "rc1", "n_after", "rc2", "sv_rows", "rc3", "ev_rows", "rc4", "i_after",
                "rc5", "i2_after", "rc6", "ch_n", "rc7", "ch_m", "rc8", "pn", "tmp_n", "rc10",
                "rc11", "i3", "rc12", "i4", "rc13", "rc14", "rc15", "rc16", "rc17", "rc18", "aa",
                "bb",
            ],
            &["rc9"],
        ),
        (&[], &[]),
    ));
    run(&review_case(
        "mata_parity_review1_p_vm2",
        r#"
clear all
mata:
real matrix takecol(real colvector c) return(c)
real matrix takerow(real rowvector c) return(c)
real matrix takevec(real vector c) return(c)
real matrix takesc(real scalar c) return(c)
real matrix takemat(real matrix c) return(c)
real matrix takestr(string scalar c) return(1)
real matrix takestrv(string colvector c) return(1)
real matrix taketm(transmorphic colvector c) return(1)
real matrix takenum(numeric rowvector c) return(1)
end
capture mata: takecol((1,2))
scalar rc1 = _rc
capture mata: takecol((1 \ 2))
scalar rc2 = _rc
capture mata: takecol(1)
scalar rc3 = _rc
capture mata: takecol(J(0,1,.))
scalar rc4 = _rc
capture mata: takecol(J(1,0,.))
scalar rc5 = _rc
capture mata: takecol(J(0,0,.))
scalar rc6 = _rc
capture mata: takerow((1 \ 2))
scalar rc7 = _rc
capture mata: takerow(J(0,1,.))
scalar rc8 = _rc
capture mata: takerow(J(0,0,.))
scalar rc9 = _rc
capture mata: takevec((1,2 \ 3,4))
scalar rc10 = _rc
capture mata: takevec(J(0,0,.))
scalar rc11 = _rc
capture mata: takevec(J(0,3,.))
scalar rc12 = _rc
capture mata: takesc((1,2))
scalar rc13 = _rc
capture mata: takesc(J(0,0,.))
scalar rc14 = _rc
capture mata: takemat(J(0,0,.))
scalar rc15 = _rc
capture mata: takestr(1)
scalar rc16 = _rc
capture mata: takestr(("a","b"))
scalar rc17 = _rc
capture mata: takestrv(("a","b"))
scalar rc18 = _rc
capture mata: taketm(("a","b"))
scalar rc19 = _rc
capture mata: takenum((1 \ 2))
scalar rc20 = _rc
capture mata: takecol("a")
scalar rc21 = _rc
capture mata: takecol(("a" \ "b"))
scalar rc22 = _rc
capture mata: takerow(J(2,0,.))
scalar rc23 = _rc
capture mata: takecol(J(0,2,.))
scalar rc24 = _rc
"#,
        (
            &[
                "rc1", "rc2", "rc3", "rc4", "rc5", "rc6", "rc7", "rc8", "rc9", "rc10", "rc11",
                "rc12", "rc13", "rc14", "rc15", "rc16", "rc17", "rc18", "rc19", "rc20", "rc21",
                "rc22", "rc23", "rc24",
            ],
            &[],
        ),
        (&[], &[]),
    ));
    run(&review_case(
        "mata_parity_review1_p_vm3",
        r#"
clear all
mata: A = (1,2 \ 3,4)
capture mata: x = A[|2,2 \ 1,1|]
scalar rc1 = _rc
capture mata: B = A; B[|2,2 \ 1,1|] = J(0,0,.)
scalar rc2 = _rc
capture mata: x = A[|1,1 \ 0,0|]
scalar rc3 = _rc
capture mata: x = A[|2,1 \ 1,2|]
scalar rc4 = _rc
capture mata: x = A[|1,2 \ 2,1|]; st_numscalar("r5", rows(x)); st_numscalar("c5", cols(x))
scalar rc5 = _rc
capture mata: x = A[|1,1 \ .,.|]; st_numscalar("r6", rows(x)); st_numscalar("c6", cols(x))
scalar rc6 = _rc
capture mata: x = A[|.,. \ 1,1|]; st_numscalar("r7", rows(x)); st_numscalar("c7", cols(x))
scalar rc7 = _rc
capture mata: x = A[|3,1 \ 3,1|]
scalar rc8 = _rc
capture mata: E = J(0,0,.); x = E[|1,1 \ .,.|]; st_numscalar("r9", rows(x)); st_numscalar("c9", cols(x))
scalar rc9 = _rc
capture mata: E = J(0,3,.); x = E[|1,1 \ 0,3|]; st_numscalar("r10", rows(x)); st_numscalar("c10", cols(x))
scalar rc10 = _rc
capture mata: x = A[|0,1 \ 1,1|]
scalar rc11 = _rc
capture mata: v = (1,2,3); x = v[|3 \ 2|]; st_numscalar("r12", rows(x)); st_numscalar("c12", cols(x))
scalar rc12 = _rc
capture mata: B = A; B[|1,2 \ 1,1|] = J(1,0,.)
scalar rc13 = _rc
capture mata: x = A[|2,2 \ 2,3|]
scalar rc14 = _rc
"#,
        (
            &[
                "rc1", "rc2", "rc3", "rc4", "rc5", "rc6", "rc7", "rc8", "rc9", "rc10", "rc11",
                "rc12", "rc13", "rc14", "r6", "c6", "r7", "c7",
            ],
            &["r5", "c5", "r9", "c9", "r10", "c10", "r12", "c12"],
        ),
        (&[], &[]),
    ));
}

/// #14 an invalid `selectvar` (negative, past the last variable, `0` for a store) is r(3300) before
/// any cell is written; #15 observation arguments: `.`, a scalar, a column vector whose missing
/// element means `1..N`, `k x 2` ranges with missing ends meaning `N`, reversed ranges selecting
/// nothing, other shapes r(3203), and out-of-range numbers r(3300).
#[test]
fn mata_parity_review1_selectvar_and_observation_specs() {
    let _guard = engine_lock();
    run(&review_case(
        "mata_parity_review1_p_sel",
        r#"
clear all
set obs 3
gen double x = _n
gen str3 s = "a"
gen double f = mod(_n, 2)
capture mata: st_store(., "x", -1, (11 \ 12 \ 13))
scalar rc1 = _rc
summarize x, meanonly
scalar xs1 = r(sum)
capture mata: st_store(., "x", 0, (11 \ 12 \ 13))
scalar rc2 = _rc
summarize x, meanonly
scalar xs2 = r(sum)
capture mata: st_store(., "x", 1.5, (11 \ 12 \ 13))
scalar rc3 = _rc
summarize x, meanonly
scalar xs3 = r(sum)
capture mata: st_store(., "x", ., (11 \ 12 \ 13))
scalar rc4 = _rc
summarize x, meanonly
scalar xs4 = r(sum)
capture mata: st_store(., "x", 9, (11 \ 12 \ 13))
scalar rc5 = _rc
summarize x, meanonly
scalar xs5 = r(sum)
capture mata: st_numscalar("n6", rows(st_data(., "x", -1)))
scalar rc6 = _rc
capture mata: st_numscalar("n7", rows(st_data(., "x", 0)))
scalar rc7 = _rc
capture mata: st_numscalar("n8", rows(st_data(., "x", .)))
scalar rc8 = _rc
capture mata: st_numscalar("n9", rows(st_data(., "x", 3)))
scalar rc9 = _rc
capture mata: st_numscalar("n10", rows(st_data(., "x", 1.5)))
scalar rc10 = _rc
capture mata: V = .; st_view(V, ., "x", -1); st_numscalar("n11", rows(V))
scalar rc11 = _rc
capture mata: V = .; st_view(V, ., "x", .); st_numscalar("n12", rows(V))
scalar rc12 = _rc
capture mata: st_numscalar("n13", rows(st_sdata(., "s", -1)))
scalar rc13 = _rc
capture mata: st_sstore(., "s", -1, ("p" \ "q" \ "r"))
scalar rc14 = _rc
capture mata: st_sstore(., "s", 0, ("p" \ "q" \ "r"))
scalar rc15 = _rc
capture mata: V = .; st_sview(V, ., "s", -1)
scalar rc16 = _rc
capture mata: st_numscalar("n14", rows(st_data(., "x", 4)))
scalar rc17 = _rc
capture mata: st_store(., "x", 3, (21 \ 23))
scalar rc18 = _rc
capture mata: st_store(., "x", "f", (21 \ 23))
scalar rc19 = _rc
capture mata: V = .; st_view(V, ., "x", 0)
scalar rc20 = _rc
"#,
        (
            &[
                "rc1", "rc2", "rc3", "rc4", "rc5", "rc6", "rc7", "rc8", "rc9", "rc10", "rc11",
                "rc12", "rc13", "rc14", "rc15", "rc16", "rc17", "rc18", "rc19", "rc20", "xs1",
                "xs2", "xs3", "xs4", "xs5", "n7", "n8", "n9", "n10", "n12",
            ],
            &["n6", "n11", "n13", "n14"],
        ),
        (&[], &[]),
    ));
    run(&review_case(
        "mata_parity_review1_sel_iso",
        r#"
clear all
set obs 3
gen double x = _n
gen double y = _n
gen str3 s = "a"
capture mata: st_store(., "x", 0, (11 \ 12 \ 13))
scalar rc1 = _rc
summarize x, meanonly
scalar xs1 = r(sum)
capture mata: st_store(., ("x", "y"), -2, (11, 1 \ 12, 1 \ 13, 1))
scalar rc2 = _rc
summarize x, meanonly
scalar xs2 = r(sum)
capture mata: st_sstore(., "s", 0, ("p" \ "q" \ "r"))
scalar rc3 = _rc
scalar ss = (s[1] == "a")
capture mata: st_store(., "x", -0.5, (11 \ 12 \ 13))
scalar rc4 = _rc
summarize x, meanonly
scalar xs3 = r(sum)
"#,
        (
            &["rc1", "rc2", "rc3", "rc4", "xs1", "xs2", "xs3", "ss"],
            &[],
        ),
        (&[], &[]),
    ));
    run(&review_case(
        "mata_parity_review1_p_obs",
        r#"
clear all
set obs 4
gen double x = _n
capture mata: st_matrix("d1", st_data((2,.), "x"))
scalar rc1 = _rc
capture mata: st_matrix("d2", st_data((1,2,3), "x"))
scalar rc2 = _rc
capture mata: st_matrix("d3", st_data((.,3), "x"))
scalar rc3 = _rc
capture mata: st_matrix("d4", st_data((.,.), "x"))
scalar rc4 = _rc
capture mata: st_matrix("d5", st_data((1,2 \ 4,.), "x"))
scalar rc5 = _rc
capture mata: st_matrix("d6", st_data((1 \ 3), "x"))
scalar rc6 = _rc
capture mata: st_matrix("d7", st_data(3, "x"))
scalar rc7 = _rc
capture mata: st_matrix("d8", st_data((3,2), "x"))
scalar rc8 = _rc
capture mata: st_numscalar("n9", rows(st_data(J(0,0,.), "x")))
scalar rc9 = _rc
capture mata: st_numscalar("n10", rows(st_data(J(0,1,.), "x")))
scalar rc10 = _rc
capture mata: st_numscalar("n11", rows(st_data(J(0,2,.), "x")))
scalar rc11 = _rc
capture mata: st_numscalar("n12", rows(st_data(J(1,0,.), "x")))
scalar rc12 = _rc
capture mata: st_store((2,.), "x", (20 \ 30 \ 40))
scalar rc13 = _rc
summarize x, meanonly
scalar xs13 = r(sum)
capture mata: V = .; st_view(V, (2,.), "x"); st_matrix("d14", V)
scalar rc14 = _rc
capture mata: V = .; st_view(V, (1,2,3), "x")
scalar rc15 = _rc
capture mata: st_matrix("d15", st_data((1,2,3,4 \ 1,1,1,1), "x"))
scalar rc16 = _rc
capture mata: st_matrix("d16", st_data((1,5), "x"))
scalar rc17 = _rc
capture mata: st_store((1,2,3), "x", (1,2,3))
scalar rc18 = _rc
capture mata: st_data((0,2), "x")
scalar rc19 = _rc
capture mata: st_data((1.5 \ 2), "x")
scalar rc20 = _rc
"#,
        (
            &[
                "rc1", "rc2", "rc3", "rc4", "rc5", "rc6", "rc7", "rc8", "rc9", "rc10", "rc11",
                "rc12", "rc13", "rc14", "rc15", "rc16", "rc17", "rc18", "rc19", "rc20", "n10",
                "n11", "xs13",
            ],
            &["n9", "n12"],
        ),
        (
            &["d1", "d4", "d5", "d6", "d7"],
            &["d2", "d3", "d8", "d14", "d15", "d16"],
        ),
    ));
    run(&review_case(
        "mata_parity_review1_o_rng",
        r#"
clear all
set obs 4
gen double x = _n
capture mata: st_numscalar("n1", rows(st_data((3,2), "x")))
scalar rc1 = _rc
capture mata: st_numscalar("n2", rows(st_data((.,3), "x")))
scalar rc2 = _rc
capture mata: st_numscalar("n3", rows(st_data((1,4 \ 3,2), "x")))
scalar rc3 = _rc
capture mata: st_matrix("m4", st_data((1 \ .), "x"))
scalar rc4 = _rc
capture mata: st_numscalar("n5", rows(st_data(J(0,2,.), "x")))
scalar rc5 = _rc
capture mata: st_matrix("m6", st_data((1, .), "x"))
scalar rc6 = _rc
capture mata: st_matrix("m7", st_data((4,4 \ 1,2), "x"))
scalar rc7 = _rc
capture mata: st_matrix("m8", st_data((2.7, 3.2), "x"))
scalar rc8 = _rc
"#,
        (
            &[
                "n1", "n2", "n3", "n5", "rc1", "rc2", "rc3", "rc4", "rc5", "rc6", "rc7", "rc8",
            ],
            &["n4"],
        ),
        (&["m4", "m6", "m7", "m8"], &[]),
    ));
}

/// #16 `st_viewobs()` reports a `1 x 2` range for `.`, a scalar, or one range without a selectvar
/// (also through `st_subview()`), and a column vector of observation numbers otherwise.
#[test]
fn mata_parity_review1_viewobs_forms() {
    let _guard = engine_lock();
    run(&review_case(
        "mata_parity_review1_p_viewobs",
        r#"
clear all
set obs 6
gen double x = _n
gen double f = (_n != 3)
capture mata: V = .; st_view(V, ., "x"); st_matrix("o1", st_viewobs(V))
scalar rc1 = _rc
capture mata: V = .; st_view(V, (2,4), "x"); st_matrix("o2", st_viewobs(V))
scalar rc2 = _rc
capture mata: V = .; st_view(V, (1,2 \ 4,5), "x"); st_matrix("o3", st_viewobs(V))
scalar rc3 = _rc
capture mata: V = .; st_view(V, (1 \ 3 \ 1), "x"); st_matrix("o4", st_viewobs(V))
scalar rc4 = _rc
capture mata: V = .; st_view(V, ., "x", "f"); st_matrix("o5", st_viewobs(V))
scalar rc5 = _rc
capture mata: V = .; st_view(V, (2,.), "x"); st_matrix("o6", st_viewobs(V))
scalar rc6 = _rc
capture mata: V = .; st_view(V, 4, "x"); st_matrix("o7", st_viewobs(V))
scalar rc7 = _rc
capture mata: V = .; st_view(V, (2,5), "x", "f"); st_matrix("o8", st_viewobs(V))
scalar rc8 = _rc
"#,
        (
            &["rc1", "rc2", "rc3", "rc4", "rc5", "rc6", "rc7", "rc8"],
            &[],
        ),
        (&["o1", "o2", "o3", "o4", "o5", "o6", "o7", "o8"], &[]),
    ));
    run(&review_case(
        "mata_parity_review1_v_repr",
        r#"
clear all
set obs 6
gen double x = _n
gen double f = 1
gen double g = x
replace g = . in 3
mata: V = .
capture noisily mata: st_view(V, (1 \ 2 \ 3), "x"); st_matrix("o1", st_viewobs(V))
capture noisily mata: st_view(V, (1,2 \ 3,4), "x"); st_matrix("o2", st_viewobs(V))
capture noisily mata: st_view(V, ., "x", 0); st_matrix("o3", st_viewobs(V))
capture noisily mata: st_view(V, ., "x", "f"); st_matrix("o4", st_viewobs(V))
capture noisily mata: st_view(V, ., "g", 0); st_matrix("o5", st_viewobs(V))
capture noisily mata: st_view(V, ., "x"); W = .; st_subview(W, V, ., .); st_matrix("o6", st_viewobs(W))
capture noisily mata: st_view(V, ., "x"); W = .; st_subview(W, V, (2,4), .); st_matrix("o7", st_viewobs(W))
capture noisily mata: st_view(V, ., "x"); W = .; st_subview(W, V, (2 \ 4), .); st_matrix("o8", st_viewobs(W))
capture noisily mata: st_view(V, (2,5), "x"); W = .; st_subview(W, V, (2,3), .); st_matrix("o9", st_viewobs(W))
capture noisily mata: st_view(V, (3,3), "x"); st_matrix("o10", st_viewobs(V))
scalar rc1 = _rc
"#,
        (&["rc1"], &[]),
        (
            &["o1", "o2", "o3", "o4", "o5", "o6", "o7", "o8", "o9", "o10"],
            &[],
        ),
    ));
}

/// #17 / #19: Stata 19.5 index-based view survival & out-of-bounds contract across structural
/// dataset changes (`st_addvar`, `st_addobs`, `set obs`, `sort`, `recast`, `drop`, `keep`,
/// `clear`): metadata/slicing (`st_viewvars`, `st_viewobs`, `st_subview`, `panelsubview`) always
/// succeed (`rc = 0`), in-range views stay live, and out-of-bounds reads/writes report exact
/// `r(3212)` / `r(3213)` / `r(3214)`.
#[test]
fn mata_parity_review1_structural_view_survival_and_bounds() {
    let dir = tempfile::tempdir().unwrap();
    // (label, mutation, expected V read/write rc, expected S read rc)
    // Dataset starts with 3 vars (a=1, b=2, s=3) and 3 obs. V maps col 2, obs 1..=3; S maps col 3, obs 1..=3.
    let cases: [(&str, &str, f64, f64); 10] = [
        ("drop_var", "drop a", 0.0, 3213.0),
        ("drop_obs", "drop in 3", 3214.0, 3214.0),
        ("keep_obs", "keep if b <= 12", 3214.0, 3214.0),
        ("sort", "sort b", 0.0, 0.0),
        ("set_obs", "set obs 5", 0.0, 0.0),
        ("clear", "clear", 3212.0, 3212.0),
        (
            "st_addvar",
            "mata: added = st_addvar(\"double\", \"extra\")",
            0.0,
            0.0,
        ),
        ("st_addobs", "mata: st_addobs(2)", 0.0, 0.0),
        ("recast_num", "recast int b", 0.0, 0.0),
        ("recast_str", "recast str5 s", 0.0, 0.0),
    ];
    for (label, mutate, exp_v_rc, exp_s_rc) in cases {
        let mut session = StataSession::new(dir.path());
        let script = format!(
            r#"
clear all
set obs 3
gen double a = 1
gen double b = 4 - _n
gen str3 s = "abc"
mata: V = .; st_view(V, ., "b")
mata: S = .; st_sview(S, ., "s")
mata: info = panelsetup(J(3, 1, 1), 1)
replace b = b + 10
mata: st_numscalar("before_sum", sum(V))
{mutate}
capture mata: x = sum(V)
scalar rc_read = _rc
capture mata: V[1, 1] = 99
scalar rc_write = _rc
capture mata: x = st_viewvars(V)
scalar rc_vars = _rc
capture mata: x = st_viewobs(V)
scalar rc_obs = _rc
capture mata: W = .; st_subview(W, V, ., .)
scalar rc_sub = _rc
capture mata: P = .; panelsubview(P, V, 1, info)
scalar rc_panel = _rc
capture mata: t = S[1, 1]
scalar rc_sread = _rc
capture mata: x = st_viewvars(S)
scalar rc_svars = _rc
"#
        );
        session
            .run_script(&script)
            .unwrap_or_else(|e| panic!("{label}: script failed: {e}"));
        let get = |name: &str| match session.scalar(name) {
            Some(rustata_kernel::StataScalar::Float(v)) => *v,
            other => panic!("{label}: scalar {name} = {other:?}"),
        };
        assert_eq!(
            get("before_sum"),
            36.0,
            "{label}: in-place replace refreshes V"
        );
        assert_eq!(get("rc_read"), exp_v_rc, "{label}: rc_read");
        assert_eq!(get("rc_write"), exp_v_rc, "{label}: rc_write");
        assert_eq!(get("rc_sread"), exp_s_rc, "{label}: rc_sread");
        for sc in ["rc_vars", "rc_obs", "rc_sub", "rc_panel", "rc_svars"] {
            assert_eq!(get(sc), 0.0, "{label}: {sc} must stay rc 0");
        }
    }
}

/// #18 strings are byte strings: a `str1` holding the first byte of a two-byte character, `char()`
/// of raw bytes, `substr()` / `subinstr()` on bytes, and `st_sstore()` of non-UTF-8 bytes keep
/// every byte.
#[test]
fn mata_parity_review1_byte_faithful_strings() {
    let _guard = engine_lock();
    run(&review_case(
        "mata_parity_review1_str_bytes",
        r#"
clear all
set obs 1
gen str1 s = ""
gen strL t = ""
gen str4 u = ""
capture mata: st_sstore(1, "s", "é")
scalar rc1 = _rc
mata: st_numscalar("l1", strlen(st_sdata(1, "s")))
mata: st_numscalar("a1", ascii(st_sdata(1, "s")))
capture mata: st_sstore(1, "t", st_sdata(1, "s"))
scalar rc2 = _rc
mata: st_numscalar("l2", strlen(st_sdata(1, "t")))
mata: st_numscalar("a2", ascii(st_sdata(1, "t")))
replace u = s
mata: st_numscalar("l3", strlen(st_sdata(1, "u")))
mata: st_numscalar("a3", ascii(st_sdata(1, "u")))
mata: st_numscalar("l4", strlen(st_sdata(1, "s") + "x"))
mata: st_numscalar("l5", strlen(char(195)))
mata: st_numscalar("a5", ascii(char(195)))
mata: st_numscalar("l6", strlen(char((195, 169))))
mata: st_numscalar("l7", ustrlen(char((195, 169))))
capture mata: st_sstore(1, "u", char((65, 233, 66)))
scalar rc3 = _rc
mata: st_numscalar("l8", strlen(st_sdata(1, "u")))
mata: st_numscalar("a8", ascii(substr(st_sdata(1, "u"), 2, 1)))
mata: st_numscalar("l9", strlen(substr("é", 1, 1)))
scalar len10 = strlen(s[1])
mata: st_numscalar("l11", strlen(subinstr(char((195,195)), char(195), "ab")))
"#,
        (
            &[
                "rc1", "rc2", "rc3", "l1", "a1", "l2", "a2", "l3", "a3", "l4", "l5", "a5", "l6",
                "l7", "l8", "a8", "l9", "len10", "l11",
            ],
            &[],
        ),
        (&[], &[]),
    ));
}

// =============================================================================================
// 10. Regressions (black-box behaviour of Stata 19.5)
// =============================================================================================

/// Deterministic 64-bit LCG for the generated Review #2 sweeps (Knuth's MMIX constants).
struct Lcg(u64);

impl Lcg {
    /// Uniform integer in `lo..=hi`.
    fn range(&mut self, lo: usize, hi: usize) -> usize {
        self.0 = self
            .0
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        let span = u64::try_from(hi - lo + 1).expect("small span");
        lo + usize::try_from((self.0 >> 33) % span).expect("small span")
    }

    /// Uniform integer in `-5..=5`.
    fn small(&mut self) -> i64 {
        i64::try_from(self.range(0, 10)).expect("small") - 5
    }

    fn pick<T: Copy>(&mut self, from: &[T]) -> T {
        from[self.range(0, from.len() - 1)]
    }
}

/// `(a, b \ c, d)` Mata literal of a row-major integer matrix.
fn mata_matrix(rows: &[Vec<i64>]) -> String {
    let body: Vec<String> = rows
        .iter()
        .map(|r| r.iter().map(i64::to_string).collect::<Vec<_>>().join(","))
        .collect();
    format!("({})", body.join(" \\ "))
}

/// Exactly collinear small integer designs `(X rows, y)`: random base columns, then scaled
/// copies or integer combinations of several earlier columns, all columns shuffled (so tied
/// and dependent columns land anywhere in the pivot order).
fn collinear_designs(count: usize, seed: u64) -> Vec<(Vec<Vec<i64>>, Vec<i64>)> {
    collinear_designs_sized(count, seed, (4, 8), (3, 6))
}

/// [`collinear_designs`] with `rows` and `cols` drawn from the given inclusive ranges (`cols`
/// capped at `rows`, at least 3).
fn collinear_designs_sized(
    count: usize,
    seed: u64,
    (m_lo, m_hi): (usize, usize),
    (n_lo, n_hi): (usize, usize),
) -> Vec<(Vec<Vec<i64>>, Vec<i64>)> {
    let mut rng = Lcg(seed);
    (0..count)
        .map(|_| {
            let m = rng.range(m_lo, m_hi);
            let n = rng.range(n_lo, n_hi).min(m);
            let base = rng.range(2, n - 1);
            let mut cols: Vec<Vec<i64>> = (0..base)
                .map(|_| (0..m).map(|_| rng.small()).collect())
                .collect();
            while cols.len() < n {
                let col = if rng.range(0, 99) < 15 {
                    let src = rng.range(0, cols.len() - 1);
                    let c = rng.pick(&[1, 1, -1, 2]);
                    cols[src].iter().map(|v| c * v).collect()
                } else {
                    // `k` distinct earlier columns (partial Fisher-Yates) with small coefficients.
                    let k = rng.range(2, cols.len());
                    let mut idx: Vec<usize> = (0..cols.len()).collect();
                    for i in 0..k {
                        let j = rng.range(i, idx.len() - 1);
                        idx.swap(i, j);
                    }
                    let coefs: Vec<i64> = (0..k).map(|_| rng.pick(&[1, 1, 1, -1, 2])).collect();
                    (0..m)
                        .map(|i| (0..k).map(|t| coefs[t] * cols[idx[t]][i]).sum())
                        .collect()
                };
                cols.push(col);
            }
            for i in (1..cols.len()).rev() {
                let j = rng.range(0, i);
                cols.swap(i, j);
            }
            let rows = (0..m)
                .map(|i| cols.iter().map(|c| c[i]).collect())
                .collect();
            let y = (0..m).map(|_| rng.small()).collect();
            (rows, y)
        })
        .collect()
}

/// #1 `qrsolve()` / `qrinv()` on exactly collinear designs keep the same basis columns as
/// Stata's pivoted Householder QR, so rank, the zeroed (non-basis) coefficients and the basis
/// coefficients agree: the reviewer's design (`b = (0, -32/63, -1/7)'`, rank 2) plus 120
/// generated designs. Rows of `QB` hold `(rank, b', (qrinv(X) * y)')`.
#[test]
fn mata_parity_review2_pivoted_qr_on_collinear_designs() {
    let _guard = engine_lock();
    const NMAX: usize = 6;
    let mut designs = vec![(
        vec![
            vec![1, 3, 4],
            vec![2, -1, 1],
            vec![-3, -2, -5],
            vec![-1, -2, -3],
        ],
        vec![1, 2, 3, 4],
    )];
    designs.extend(collinear_designs(120, 0x00A1_E72B));
    let mut script = String::from(
        "clear all\nmata:\nX = (1,3,4 \\ 2,-1,1 \\ -3,-2,-5 \\ -1,-2,-3)\ny = (1 \\ 2 \\ 3 \\ 4)\n\
         rk = .\nb = qrsolve(X, y, rk)\nst_numscalar(\"rev_rank\", rk)\nst_matrix(\"rev_b\", b)\n\
         st_numscalar(\"rev_exact\", rk == 2 & max(abs(b - (0 \\ -32/63 \\ -1/7))) < 1e-12)\n",
    );
    script.push_str(&format!("QB = J({}, {}, .)\n", designs.len(), 1 + 2 * NMAX));
    for (i, (rows, y)) in designs.iter().enumerate() {
        let (r, n) = (i + 1, rows[0].len());
        let yv: Vec<Vec<i64>> = y.iter().map(|v| vec![*v]).collect();
        script.push_str(&format!(
            "X = {}\ny = {}\nrk = .\nb = qrsolve(X, y, rk)\n\
             QB[{r},1] = rk\nQB[{r},2..{}] = b'\nQB[{r},{}..{}] = (qrinv(X) * y)'\n",
            mata_matrix(rows),
            mata_matrix(&yv),
            1 + n,
            2 + NMAX,
            1 + NMAX + n
        ));
    }
    script.push_str("st_matrix(\"QB\", QB)\nend\n");
    run(&review_case(
        "mata_parity_review2_qr_collinear",
        &script,
        (&["rev_rank", "rev_exact"], &[]),
        (&["rev_b", "QB"], &[]),
    )
    .tolerances(1e-10, 1e-10));
}

/// #2 a missing value in `B` keeps the solver's rank (taken from `A`): `qrsolve()` turns the
/// whole solution missing (zeros off the basis), `svsolve()` / `cholsolve()` only the affected
/// column, `lusolve()` everything; a missing `A` gives rank `.` (`svsolve()`: 0). #3 the
/// underscore solvers write the solution into `B` and destroy `A` (`_qrsolve()`, `_lusolve()`,
/// `_cholsolve()`: `0 x 0`; `_svsolve()` leaves the `rank x cols(B)` projection `U'B`, missing
/// where `B` is, compared up to the singular vectors' signs); `_qrinv()` / `_luinv()` /
/// `_cholinv()` / `_pinv()` overwrite `A` with the inverse.
#[test]
fn mata_parity_review2_solver_missing_values_and_underscore_slots() {
    let _guard = engine_lock();
    run(&review_case(
        "mata_parity_review2_solvers_missing",
        r#"
clear all
mata:
A = I(2)
B = (1,. \ 2,7)
r = 99; X = qrsolve(A, B, r); st_matrix("qs", X); st_numscalar("qs_r", r)
r = 99; X = svsolve(A, B, r); st_matrix("sv", X); st_numscalar("sv_r", r)
X = lusolve(A, B); st_matrix("lu", X)
X = cholsolve(A, B); st_matrix("ch", X)
A2 = (2,1 \ 1,3)
X = lusolve(A2, B); st_matrix("lu2", X)
X = cholsolve(A2, B); st_matrix("ch2", X)
r = 99; X = qrsolve(A2, B, r); st_matrix("qs2", X); st_numscalar("qs2_r", r)
r = 99; X = svsolve(A2, B, r); st_matrix("sv2", X); st_numscalar("sv2_r", r)
AM = (1,. \ 0,1)
b = (1 \ 2)
r = 99; X = qrsolve(AM, b, r); st_matrix("qsm", X); st_numscalar("qsm_r", r)
r = 99; X = svsolve(AM, b, r); st_matrix("svm", X); st_numscalar("svm_r", r)
X = lusolve(AM, b); st_matrix("lum", X)
X = cholsolve(AM, b); st_matrix("chm", X)
U = I(2); BB = B; r = 99; r = _qrsolve(U, BB); st_matrix("uqs_B", BB); st_matrix("uqs_A", U); st_numscalar("uqs_r", r); st_numscalar("uqs_ra", rows(U)); st_numscalar("uqs_ca", cols(U))
U = I(2); BB = B; r = 99; r = _svsolve(U, BB); st_matrix("usv_B", BB); st_matrix("usv_A", abs(U)); st_numscalar("usv_r", r)
U = I(2); BB = B; _lusolve(U, BB); st_matrix("ulu_B", BB); st_matrix("ulu_A", U); st_numscalar("ulu_ra", rows(U)); st_numscalar("ulu_ca", cols(U))
U = I(2); BB = B; _cholsolve(U, BB); st_matrix("uch_B", BB); st_matrix("uch_A", U); st_numscalar("uch_ra", rows(U)); st_numscalar("uch_ca", cols(U))
B3 = (1 \ .)
r = 99; X = qrsolve(I(2), B3, r); st_matrix("qs3", X); st_numscalar("qs3_r", r)
r = 99; X = svsolve(I(2), B3, r); st_matrix("sv3", X); st_numscalar("sv3_r", r)
B4 = (1,. \ 2,7 \ 3,4)
A4 = (3,1 \ 1,2 \ 0,1)
r = 99; X = qrsolve(A4, B4, r); st_matrix("qs4", X); st_numscalar("qs4_r", r)
r = 99; X = svsolve(A4, B4, r); st_matrix("sv4", X); st_numscalar("sv4_r", r)
A5 = (1,2 \ 2,4)
B5 = (1,. \ 2,7)
r = 99; X = svsolve(A5, B5, r); st_matrix("sv5", X); st_numscalar("sv5_r", r)
r = 99; X = qrsolve(A5, B5, r); st_matrix("qs5", X); st_numscalar("qs5_r", r)
end
mata: A = (3,1 \ 1,2 \ 0,1); b = (1\2\3)
capture noisily mata: r = _qrsolve(A, b); st_numscalar("a_r", r); st_numscalar("a_ra", rows(A)); st_numscalar("a_ca", cols(A)); st_matrix("a_b", b)
scalar rc_a = _rc
mata: A = (3,1 \ 1,2 \ 0,1); b = (1\2\3)
capture noisily mata: r = _qrsolve(A, b, 1); st_numscalar("b_r", r); st_numscalar("b_ra", rows(A)); st_numscalar("b_ca", cols(A)); st_matrix("b_b", b)
scalar rc_b = _rc
mata: A = (3,1 \ 1,2 \ 0,1)
capture noisily mata: r = _qrinv(A); st_numscalar("c_r", r); st_matrix("c_A", A)
scalar rc_c = _rc
mata: A = (2,1 \ 1,3); b = (1\2)
capture noisily mata: r = _svsolve(A, b); st_numscalar("d_r", r); st_matrix("d_A", abs(A)); st_numscalar("d_ra", rows(A)); st_matrix("d_b", b)
scalar rc_d = _rc
mata: A = (2,1 \ 1,3); b = (1\2)
capture noisily mata: _lusolve(A, b); st_matrix("e_A", A); st_numscalar("e_ra", rows(A)); st_matrix("e_b", b)
scalar rc_e = _rc
mata: A = (2,1 \ 1,3); b = (1\2)
capture noisily mata: _cholsolve(A, b); st_matrix("f_A", A); st_numscalar("f_ra", rows(A)); st_matrix("f_b", b)
scalar rc_f = _rc
mata: A = (1,2 \ 2,4); b = (1\2)
capture noisily mata: r = _qrsolve(A, b); st_numscalar("g_r", r); st_numscalar("g_ra", rows(A)); st_matrix("g_b", b)
scalar rc_g = _rc
mata: A = (2,1 \ 1,3)
capture noisily mata: _luinv(A); st_matrix("h_A", A)
scalar rc_h = _rc
mata: A = (2,1 \ 1,3)
capture noisily mata: _cholinv(A); st_matrix("i_A", A)
scalar rc_i = _rc
mata: A = (1,2 \ 2,4); b = (1\2)
capture noisily mata: r = _svsolve(A, b); st_numscalar("j_r", r); st_matrix("j_A", abs(A)); st_numscalar("j_ra", rows(A)); st_matrix("j_b", b)
scalar rc_j = _rc
mata: A = (2,1 \ 1,3)
capture noisily mata: r = _pinv(A); st_numscalar("k_r", r); st_matrix("k_A", A)
scalar rc_k = _rc
mata: A = (3,1 \ 1,2 \ 0,1); b = (1\.\3)
capture noisily mata: r = _qrsolve(A, b); st_numscalar("l_r", r); st_numscalar("l_ra", rows(A)); st_matrix("l_b", b)
scalar rc_l = _rc
mata: A = (2,1 \ 1,.); b = (1\2)
capture noisily mata: r = _qrsolve(A, b); st_numscalar("m_r", r); st_numscalar("m_ra", rows(A)); st_matrix("m_b", b)
scalar rc_m = _rc
"#,
        (
            &[
                "qs_r", "sv_r", "qs2_r", "sv2_r", "qsm_r", "svm_r", "uqs_r", "uqs_ra", "uqs_ca",
                "usv_r", "ulu_ra", "ulu_ca", "uch_ra", "uch_ca", "qs3_r", "sv3_r", "qs4_r",
                "sv4_r", "sv5_r", "qs5_r", "a_r", "a_ra", "a_ca", "b_r", "b_ra", "b_ca", "c_r",
                "d_r", "d_ra", "e_ra", "f_ra", "g_r", "g_ra", "j_r", "j_ra", "k_r", "l_r", "l_ra",
                "m_r", "m_ra", "rc_a", "rc_b", "rc_c", "rc_d", "rc_e", "rc_f", "rc_g", "rc_h",
                "rc_i", "rc_j", "rc_k", "rc_l", "rc_m",
            ],
            &[],
        ),
        (
            &[
                "qs", "sv", "lu", "ch", "lu2", "ch2", "qs2", "sv2", "qsm", "svm", "lum", "chm",
                "uqs_B", "usv_B", "usv_A", "ulu_B", "uch_B", "qs3", "sv3", "qs4", "sv4", "sv5",
                "qs5", "a_b", "b_b", "c_A", "d_A", "d_b", "e_b", "f_b", "g_b", "h_A", "i_A", "j_A",
                "j_b", "k_A", "l_b", "m_b",
            ],
            &["uqs_A", "ulu_A", "uch_A", "e_A", "f_A"],
        ),
    ));
}

/// #4 impossible allocations (`J()`, `I()`, string `J()`) are a recoverable `r(3900)`, and
/// `qrinv()` of a tall single column uses the thin QR (`1 x 35000`, every element `1/35000`).
#[test]
fn mata_parity_review2_allocation_failures_and_thin_qrinv() {
    let _guard = engine_lock();
    run(&review_case(
        "mata_parity_review2_alloc_qrinv",
        r#"
clear all
capture mata: X = J(100000000, 100000000, 1)
scalar rc_j = _rc
capture mata: X = I(100000000)
scalar rc_i = _rc
capture mata: X = J(100000000, 100000000, "a")
scalar rc_js = _rc
capture mata: P = qrinv(J(35000, 1, 1)); st_numscalar("qi_r", rows(P)); st_numscalar("qi_c", cols(P)); st_numscalar("qi_dev", max(abs(P :- 1/35000)))
scalar rc_qi = _rc
capture mata: P = qrinv(J(35000, 1, 1), rk); st_numscalar("qi_rank", rk)
scalar rc_qi2 = _rc
mata: st_numscalar("after", rows(J(2, 3, 0)))
"#,
        (
            &[
                "rc_j", "rc_i", "rc_js", "rc_qi", "qi_r", "qi_c", "qi_dev", "rc_qi2", "after",
            ],
            &["qi_rank"],
        ),
        (&[], &[]),
    ));
}

/// The `crossdev()` conformability sweep: rows hold `(rc, rows, cols, sum)` per combination of
/// `cols(X)`, `cols(Z)`, both constant flags and both mean-vector lengths. A shorter `z`
/// accepted because `cols(x) == cols(Z) + zc` makes Stata read past `z` (unrelated memory), so
/// those sums are not recorded.
fn crossdev_sweep_script(func: &str) -> String {
    let mats = ["(1 \\ 3)", "(1,2 \\ 3,4)", "(1,2,5 \\ 3,4,6)"];
    let mut combos = Vec::new();
    for kx in 1..=3usize {
        for kz in 1..=3usize {
            for xc in 0..=1usize {
                for zc in 0..=1usize {
                    for lx in kx.saturating_sub(1).max(1)..kx + 3 {
                        for lz in kz.saturating_sub(1).max(1)..kz + 3 {
                            combos.push((kx, kz, xc, zc, lx, lz));
                        }
                    }
                }
            }
        }
    }
    let mut script = format!("clear all\nmata: RC = J({}, 4, .)\n", combos.len());
    for (i, &(kx, kz, xc, zc, lx, lz)) in combos.iter().enumerate() {
        let r = i + 1;
        let x: Vec<String> = (0..lx).map(|t| (t % 3).to_string()).collect();
        let z: Vec<String> = (0..lz).map(|t| ((t + 1) % 2).to_string()).collect();
        let sum = if lz < kz && lx == kz + zc {
            String::new()
        } else {
            format!("; RC[{r},4] = sum(R)")
        };
        script.push_str(&format!(
            "capture mata: R = {func}({}, {xc}, ({}), {}, {zc}, ({})); RC[{r},2] = rows(R); RC[{r},3] = cols(R){sum}\nlocal rc = _rc\nmata: RC[{r},1] = `rc'\n",
            mats[kx - 1],
            x.join(","),
            mats[kz - 1],
            z.join(",")
        ));
    }
    script.push_str("mata: st_matrix(\"RC\", RC)\n");
    script
}

/// #5 `crossdev()` / `quadcrossdev()` check the two mean vectors jointly (`cols(x)` is
/// `cols(X)` or `cols(X) + xc`; `z` must have `cols(Z)` elements unless `cols(x) == cols(Z) +
/// zc`; extra trailing means are ignored): 484 combinations each, plus weighted and named cases.
#[test]
fn mata_parity_review2_crossdev_conformability() {
    let _guard = engine_lock();
    for (id, func) in [
        ("mata_parity_review2_crossdev_sweep", "crossdev"),
        ("mata_parity_review2_quadcrossdev_sweep", "quadcrossdev"),
    ] {
        run(&review_case(
            id,
            &crossdev_sweep_script(func),
            (&[], &[]),
            (&["RC"], &[]),
        ));
    }
    run(&review_case(
        "mata_parity_review2_crossdev_cases",
        r#"
clear all
mata: X = (1,2 \ 3,4); y = (1\2)
capture mata: st_matrix("cd1", crossdev(X, 1, (0,1,0), y, 1, (0,1)))
scalar rc_cd1 = _rc
capture mata: st_matrix("cd2", crossdev(X, 1, (0,1,0), y, 1, (0)))
scalar rc_cd2 = _rc
capture mata: st_matrix("cd3", crossdev(X, 1, (0,1), y, 1, (0,1)))
scalar rc_cd3 = _rc
capture mata: st_matrix("cd4", crossdev(X, 1, (0,1), y, 1, (0)))
scalar rc_cd4 = _rc
capture mata: st_matrix("cd5", crossdev(X, 0, (0,1), y, 0, (0)))
scalar rc_cd5 = _rc
capture mata: st_matrix("cd6", crossdev(X, 0, (0,1,0), y, 0, (0)))
scalar rc_cd6 = _rc
capture mata: st_matrix("cd7", crossdev(X, 0, (0,1), y, 0, (0,1)))
scalar rc_cd7 = _rc
capture mata: st_matrix("cd8", crossdev(X, 1, (0,1,0), y, 0, (0)))
scalar rc_cd8 = _rc
capture mata: st_matrix("cd9", crossdev(X, 0, (0,1), y, 1, (0,1)))
scalar rc_cd9 = _rc
capture mata: st_matrix("cd10", crossdev(X, 1, (0,1,0), y, 0, (0,1)))
scalar rc_cd10 = _rc
capture mata: st_matrix("cd11", crossdev(X, 0, (0,1), y, 1, (0)))
scalar rc_cd11 = _rc
capture mata: st_matrix("cd12", crossdev(X, 1, (0,1,0), X, 1, (0,1,0)))
scalar rc_cd12 = _rc
capture mata: st_matrix("cd13", crossdev(X, 1, (0,1,0), X, 1, (0,1)))
scalar rc_cd13 = _rc
capture mata: st_matrix("cd14", crossdev(X, 1, (0,1), X, 1, (0,1,0)))
scalar rc_cd14 = _rc
capture mata: st_matrix("cd15", crossdev(X, 1, (0,1), X, 0, (0,1)))
scalar rc_cd15 = _rc
capture mata: st_matrix("cd16", crossdev(X, 0, (0,1), X, 1, (0,1,0)))
scalar rc_cd16 = _rc
capture mata: st_matrix("cd18", crossdev(X, 0, (0,1), y, 1, (0)))
scalar rc_cd18 = _rc
capture mata: st_matrix("qd1", quadcrossdev(X, 1, (0,1,0), y, 1, (0,1)))
scalar rc_qd1 = _rc
capture mata: st_matrix("qd2", quadcrossdev(X, 1, (0,1), y, 1, (0)))
scalar rc_qd2 = _rc
capture mata: st_matrix("qd3", quadcrossdev(X, 1, (0,1,0), y, 1, (0)))
scalar rc_qd3 = _rc
capture mata: st_matrix("cdw1", crossdev(X, 1, (0,1,0), (1\2), y, 1, (0,1)))
scalar rc_cdw1 = _rc
capture mata: st_matrix("cdw2", crossdev(X, 1, (0,1,0), (1\2), y, 1, (0)))
scalar rc_cdw2 = _rc
capture mata: st_matrix("cdx1", crossdev(X, 1, (0,1,0), y, 1, (0,1,2)))
scalar rc_cdx1 = _rc
capture mata: st_matrix("cdx2", crossdev(X, 1, (0,1,0,4), y, 1, (0)))
scalar rc_cdx2 = _rc
capture mata: st_matrix("cdx3", crossdev(X, 0, (0,1,0), X, 0, (0,1,0)))
scalar rc_cdx3 = _rc
capture mata: st_matrix("cdx4", crossdev(X, 1, (0,1,0), X, 1, (0,1,0,0)))
scalar rc_cdx4 = _rc
capture mata: st_matrix("cdx5", crossdev(X, 0, (0,1)', y, 0, 0))
scalar rc_cdx5 = _rc
mata:
X2 = (1,2 \ 3,4 \ 5,7)
X3 = (1,2,5 \ 3,4,6 \ 2,9,8)
y = (1 \ 2 \ 4)
st_matrix("u2", crossdev(X2, 0, (0,1), X2, 0, (10,20,30)))
st_matrix("u3", crossdev(X2, 0, (0,1), X2, 0, (10,20,30,40)))
st_matrix("u4", crossdev(X2, 0, (0,1), y, 1, (10,20,30)))
st_matrix("u5", crossdev(X2, 0, (0,1), y, 1, (10,20)))
st_matrix("u7", crossdev(X3, 0, (0,1,2), X2, 1, (10,20,30)))
st_matrix("u8", crossdev(X3, 0, (0,1,2), X2, 1, (10,20,30,40)))
st_matrix("u9", crossdev(X2, 1, (0,1,5), X2, 1, (10,20,30)))
st_matrix("u11", quadcrossdev(X2, 0, (0,1), X2, 0, (10,20,30)))
st_matrix("u12", crossdev(X2, 1, (0,1), X2, 0, (10,20)))
st_matrix("u13", crossdev(X2, 1, (0,1,5), X2, 0, (10,20)))
st_matrix("u14", crossdev(X2, 0, (0,1), (1\2\3), X2, 0, (10,20,30)))
end
"#,
        (
            &[
                "rc_cd1", "rc_cd2", "rc_cd3", "rc_cd4", "rc_cd5", "rc_cd6", "rc_cd7", "rc_cd8",
                "rc_cd9", "rc_cd10", "rc_cd11", "rc_cd12", "rc_cd13", "rc_cd14", "rc_cd15",
                "rc_cd16", "rc_cd18", "rc_qd1", "rc_qd2", "rc_qd3", "rc_cdw1", "rc_cdw2",
                "rc_cdx1", "rc_cdx2", "rc_cdx3", "rc_cdx4", "rc_cdx5",
            ],
            &[],
        ),
        (
            &[
                "cd2", "cd3", "cd4", "cd5", "cd8", "cd9", "cd11", "cd12", "cd13", "cd15", "cd18",
                "qd2", "qd3", "cdw2", "cdx4", "u2", "u3", "u4", "u5", "u7", "u8", "u9", "u11",
                "u12", "u13", "u14",
            ],
            &[
                "cd1", "cd6", "cd7", "cd10", "cd14", "cd16", "qd1", "cdw1", "cdx1", "cdx2", "cdx3",
                "cdx5",
            ],
        ),
    ));
}

/// #6 `panelsetup()` bounds: a negative `maxobs` is `r(3300)`; a positive one (fractional
/// included) ends a longer panel at `(first + maxobs) - 1`; `maxobs = 0` balances to the
/// smallest eligible panel; `minobs` compares the panel size as given; the column `.` means 1
/// and a non-integer or out-of-range column is `r(3301)`. Rows hold `(rc, rows, the first
/// three panels' ranges)`.
#[test]
fn mata_parity_review2_panelsetup_bounds() {
    let _guard = engine_lock();
    let mins = ["-1", "0", "0.5", "1", "1.5", "2", "2.4", "3", "5", "."];
    let maxs = ["-1", "0", "0.5", "1", "1.9", "2", "2.5", "3", "10", "."];
    let mut calls: Vec<String> = Vec::new();
    for a in mins {
        for b in maxs {
            calls.push(format!("X, 1, {a}, {b}"));
        }
        calls.push(format!("X, 1, {a}"));
    }
    for extra in [
        "X, 0",
        "X, 2",
        "X, 1.5",
        "X, 1.9",
        "X, .",
        "X, -1",
        "X, 1, -0.5, .",
        "X, 1, ., 2",
        "X, 1, 1, -0.5",
        "X, 1, 1, 0.2",
    ] {
        calls.push(extra.to_string());
    }
    let mut script = format!(
        "clear all\nmata: X = (1\\1\\1\\2\\2\\3\\3\\3\\3); PS = J({}, 8, .)\n",
        calls.len()
    );
    for (i, call) in calls.iter().enumerate() {
        let r = i + 1;
        script.push_str(&format!(
            "capture mata: P = panelsetup({call}); PS[{r},2] = rows(P); PS[{r},3..2+min((6,length(P)))] = vec(P')'[1..min((6,length(P)))]\nlocal rc = _rc\nmata: PS[{r},1] = `rc'\n"
        ));
    }
    script.push_str("mata: st_matrix(\"PS\", PS)\n");
    run(&review_case(
        "mata_parity_review2_panelsetup",
        &script,
        (&[], &[]),
        (&["PS"], &[]),
    ));
}

/// #7 `trace()` of complex matrices (and mixed real/complex pairs) in all three forms; the
/// transposed form conjugates `A`; a trace over no elements is the real 0; a complex flag is
/// `r(3253)`. Rows hold `(Re, Im, isreal, form id)`.
#[test]
fn mata_parity_review2_complex_trace() {
    let _guard = engine_lock();
    run(&review_case(
        "mata_parity_review2_trace",
        r#"
clear all
mata:
A = (1+2i, 2 \ 3, 4+5i)
B = (2, 1i \ 3-1i, 1)
R = (1, 2 \ 3, 4)
T = J(0, 4, .)
t = trace(A);            T = T \ (Re(t), Im(t), isreal(t), 1)
t = trace(A, I(2));      T = T \ (Re(t), Im(t), isreal(t), 2)
t = trace(A, I(2), 1);   T = T \ (Re(t), Im(t), isreal(t), 3)
t = trace(R, B);         T = T \ (Re(t), Im(t), isreal(t), 4)
t = trace(R, B, 1);      T = T \ (Re(t), Im(t), isreal(t), 5)
t = trace(A, B);         T = T \ (Re(t), Im(t), isreal(t), 6)
t = trace(A, B, 1);      T = T \ (Re(t), Im(t), isreal(t), 7)
t = trace(B, A, 1);      T = T \ (Re(t), Im(t), isreal(t), 8)
t = trace(A, R);         T = T \ (Re(t), Im(t), isreal(t), 9)
t = trace(A, R, 1);      T = T \ (Re(t), Im(t), isreal(t), 10)
t = trace(C(R));         T = T \ (Re(t), Im(t), isreal(t), 11)
t = trace(R, C(R));      T = T \ (Re(t), Im(t), isreal(t), 12)
t = trace(R, R, 0);      T = T \ (Re(t), Im(t), isreal(t), 13)
t = trace((1+1i, . \ 2, 3));    T = T \ (Re(t), Im(t), isreal(t), 15)
t = trace(J(0,0,1i));    T = T \ (Re(t), Im(t), isreal(t), 16)
st_matrix("T", T)
end
capture mata: t = trace(A, (1,2,3)')
scalar rc1 = _rc
capture mata: t = trace((1i, 2))
scalar rc2 = _rc
capture mata: t = trace(A, B, 1i)
scalar rc3 = _rc
capture mata: t = trace(A, (1,2,3\4,5,6), 1)
scalar rc4 = _rc
"#,
        (&["rc1", "rc2", "rc3", "rc4"], &[]),
        (&["T"], &[]),
    ));
}

/// #8 an observation range spans `last - first + 1` rows: `(a, a - 1)` selects nothing and a
/// more reversed range is `r(3300)` in `st_data()`, `st_sdata()`, `st_view()`, `st_sview()`, and
/// `st_store()` alike (also as one row of a `k x 2` range matrix). Rows hold `(rc, rows)`.
#[test]
fn mata_parity_review2_reversed_observation_ranges() {
    let _guard = engine_lock();
    let ranges = [
        "(3,2)",
        "(4,3)",
        "(5,4)",
        "(2,1)",
        "(4,2)",
        "(5,3)",
        "(5,1)",
        "(.,4)",
        "(.,3)",
        "(1,2 \\ 4,3)",
        "(1,2 \\ 4,2)",
        "(3,2 \\ 1,1)",
    ];
    let mut calls = Vec::new();
    for r in ranges {
        calls.push(format!("X = st_data({r}, \"x\"); n = rows(X)"));
        calls.push(format!("X = st_sdata({r}, \"s\"); n = rows(X)"));
        calls.push(format!("st_view(V=., {r}, \"x\"); n = rows(V)"));
        calls.push(format!("st_sview(V=., {r}, \"s\"); n = rows(V)"));
        calls.push(format!("st_store({r}, \"x\", J(0,1,.)); n = 0"));
    }
    let mut script = format!(
        "clear all\nset obs 5\ngen double x = _n\ngen str3 s = \"a\"\nmata: R = J({}, 2, .)\n",
        calls.len()
    );
    for (i, call) in calls.iter().enumerate() {
        let r = i + 1;
        script.push_str(&format!(
            "capture mata: {call}; R[{r},2] = n\nlocal rc = _rc\nmata: R[{r},1] = `rc'\n"
        ));
    }
    script.push_str("mata: st_matrix(\"R\", R)\n");
    run(&review_case(
        "mata_parity_review2_reversed_ranges",
        &script,
        (&[], &[]),
        (&["R"], &[]),
    ));
}

/// #9 `panelsubview()` of a contiguous view stays a range view: `st_viewobs()` reports the
/// `(first, last)` row; a list view keeps its observation column; panels of a matrix are copies.
#[test]
fn mata_parity_review2_panelsubview_keeps_ranges() {
    let _guard = engine_lock();
    run(&review_case(
        "mata_parity_review2_panelsubview",
        r#"
clear all
set obs 6
gen double id = ceil(_n/3)
gen double x = _n
mata: st_view(V=., ., ("id", "x"))
mata: info = panelsetup(V, 1)
capture mata: panelsubview(S1=., V, 1, info)
scalar c1 = _rc
capture mata: st_matrix("o1", st_viewobs(S1))
scalar c2 = _rc
capture mata: panelsubview(S2=., V, 2, info)
scalar c3 = _rc
capture mata: st_matrix("o2", st_viewobs(S2))
scalar c4 = _rc
capture mata: st_matrix("s2", S2[., .])
scalar c5 = _rc
capture mata: st_view(W=., (1,2,3,5,6)', ("id", "x"))
scalar c6 = _rc
capture mata: infw = panelsetup(W, 1)
scalar c7 = _rc
capture mata: panelsubview(T=., W, 2, infw)
scalar c8 = _rc
capture mata: st_matrix("o3", st_viewobs(T))
scalar c9 = _rc
capture mata: st_matrix("t3", T[., .])
scalar c10 = _rc
capture mata: st_view(R=., (2,6), ("id", "x"))
scalar c11 = _rc
capture mata: infr = panelsetup(R, 1)
scalar c12 = _rc
capture mata: panelsubview(U=., R, 1, infr)
scalar c13 = _rc
capture mata: st_matrix("o4", st_viewobs(U))
scalar c14 = _rc
capture mata: panelsubview(U2=., R, 2, infr)
scalar c15 = _rc
capture mata: st_matrix("o5", st_viewobs(U2))
scalar c16 = _rc
capture mata: X = st_data(., ("id", "x"))
scalar c17 = _rc
capture mata: panelsubview(M=., X, 2, info)
scalar c18 = _rc
capture mata: st_matrix("m6", M)
scalar c19 = _rc
"#,
        (
            &[
                "c1", "c2", "c3", "c4", "c5", "c6", "c7", "c8", "c9", "c10", "c11", "c12", "c13",
                "c14", "c15", "c16", "c17", "c18", "c19",
            ],
            &[],
        ),
        (&["o1", "o2", "s2", "o3", "t3", "o4", "o5", "m6"], &[]),
    ));
}

/// #10 string scalars, local and global macros, and characteristics are byte strings: the
/// lone lead byte of `"é"` (195) from a `str1`, raw `char()` bytes (NUL included) and `0xFF`
/// round-trip through `st_strscalar()`, `st_local()`, and `st_global()`, and the Stata side sees
/// the same bytes (`strlen`, `ustrlen`, equality).
#[test]
fn mata_parity_review2_byte_preserving_scalars_and_macros() {
    let _guard = engine_lock();
    run(&review_case(
        "mata_parity_review2_scalar_macro_bytes",
        r#"
clear all
set obs 1
gen str1 s = "é"
mata: x = st_sdata(1, "s"); st_numscalar("n0", strlen(x)); st_numscalar("a0", ascii(x))
mata: st_strscalar("sc", x); st_local("lc", x); st_global("gc", x)
mata: a = st_strscalar("sc"); st_numscalar("n1", strlen(a)); st_numscalar("a1", ascii(a))
mata: a = st_local("lc"); st_numscalar("n2", strlen(a)); st_numscalar("a2", ascii(a))
mata: a = st_global("gc"); st_numscalar("n3", strlen(a)); st_numscalar("a3", ascii(a))
scalar n4 = strlen(sc)
scalar n5 = strlen("`lc'")
scalar n6 = strlen("$gc")
scalar s7 = char(195)
mata: a = st_strscalar("s7"); st_numscalar("n7", strlen(a)); st_numscalar("a7", ascii(a))
local l8 = char(195) + char(169) + char(255)
mata: a = st_local("l8"); st_numscalar("n8", strlen(a)); st_matrix("a8", ascii(a))
mata: st_strscalar("s9", char((65, 200, 0, 66))); a = st_strscalar("s9"); st_numscalar("n9", strlen(a)); st_matrix("a9", ascii(a))
scalar n10 = strlen(s9)
mata: st_global("g11", char((255, 254))); a = st_global("g11"); st_matrix("a11", ascii(a))
scalar n12 = ustrlen(sc)
scalar e13 = (sc == char(195))
mata: st_global("s[note2]", char(200))
mata: a = st_global("s[note2]"); st_matrix("a14", ascii(a))
"#,
        (
            &[
                "n0", "a0", "n1", "a1", "n2", "a2", "n3", "a3", "n4", "n5", "n6", "n7", "a7", "n8",
                "n9", "n10", "n12", "e13",
            ],
            &[],
        ),
        (&["a8", "a9", "a11", "a14"], &[]),
    ));
}

/// #11 the block reader joins `///` continuations (dropping the rest of the line), continues
/// a statement ending in a binary operator, finds `else` across blank and comment-only lines,
/// and ends a top-level `do` statement with the line that closes its body (a `while` on a later
/// line is `r(3000)`). Rows hold `(rc, a)` per block.
#[test]
fn mata_parity_review2_multiline_statements() {
    let _guard = engine_lock();
    let blocks = [
        "a = 1 + ///\n    2",
        "a = 10 +\n    5",
        "a = (1 \\\n     2)\na = rows(a)",
        "x = 1\nif (x == 0) a = 1\n// a comment between if and else\nelse a = 2",
        "x = 1\nif (x == 0) a = 1\n\nelse a = 3",
        "x = 1\nif (x == 0) a = 1\n/* block comment */\nelse a = 4",
        "a = 0\ndo {\n    a++\n}\nwhile (a < 3)",
        "a = 0\ndo {\n    a++\n}\n// comment before while\nwhile (a < 5)",
        "a = 0\ndo {\n    a++\n}\n\nwhile (a < 2)",
        "a = 2 *\n    3 -\n    1",
        "a = 7 ///\n    + 1",
        "x = 1\na = (x == 1 &\n     x != 2)",
        "x = 1\na = x == 1 ? 11 :\n    12",
        "x = 1\nif (x == 1) {\n    a = 1\n}\n// comment\nelse {\n    a = 2\n}",
        "a = 5 /* trailing block */ +\n    1",
        "a = 3 // plain comment\n+ 1",
        "a = 1\na = a\n+ 4",
        "a = 2 ///  comment text\n    * 4",
        "x = 1\nif (x == 0) a = 1\n// c1\n\n// c2\nelse a = 6",
        "a = 0\ndo a++\nwhile (a < 4)",
        "a = 0\ndo {\n a++\n} while (a < 7)",
        "a = 0\nwhile (a < 3) {\n a++\n}\n// c\nb = 1",
        "a = 0\nif (a == 0) {\n a = 8\n}\n\n// trailing comment only",
    ];
    let mut script = format!("clear all\nmata: R = J({}, 2, .)\n", blocks.len());
    for (i, body) in blocks.iter().enumerate() {
        let r = i + 1;
        script.push_str(&format!(
            "capture mata:\n{body}\nR[{r},2] = a\nend\nlocal rc = _rc\nmata: R[{r},1] = `rc'\n"
        ));
    }
    script.push_str("mata: st_matrix(\"R\", R)\n");
    run(&review_case(
        "mata_parity_review2_multiline",
        &script,
        (&[], &[]),
        (&["R"], &[]),
    ));
}

const CMS_ADO: &str = r#"*! cms: synthetic AIE-72 fixture (ado-defined struct used by a private helper)
program define cms
    mata: st_numscalar("cmsv", _cms_h())
end
mata:
st_numscalar("cmscnt", st_numscalar("cmscnt") + 1)
struct cms_s {
    real scalar v
}
real scalar _cms_h()
{
    struct cms_s scalar s
    s.v = 42
    return(s.v)
}
end
"#;

const RSX_ADO: &str = r#"*! rsx: synthetic AIE-72 fixture (redefines a struct and a function, then fails at load time)
program define rsx
    scalar rsxran = 1
end
mata:
st_numscalar("rsxcnt", st_numscalar("rsxcnt") + 1)
struct rs_s {
    string scalar b
}
real scalar rs_f() return(2)
_rsx_undefined_aie72()
end
"#;

/// #12 a failed `.ado` load leaves every earlier struct and function exactly as it was (its
/// redefinitions are private to the file and unwound), so a function built on the original
/// struct still runs, and a retry loads (and fails) again. #13 structs defined by an `.ado` file
/// live with its private helpers: after `clear mata` the cached helper still builds its struct
/// (42) without reloading the file (counter 1); neither is visible to interactive Mata.
#[test]
fn mata_parity_review2_ado_struct_scope_and_failed_load_rollback() {
    let _guard = engine_lock();
    let script = r#"
clear all
scalar cmscnt = 0
cms
scalar v1 = cmsv
scalar cnt1 = cmscnt
capture mata: st_numscalar("hv", _cms_h())
scalar rh = _rc
scalar drop cmsv
clear mata
capture cms
scalar r2 = _rc
capture scalar v2 = cmsv
scalar cnt2 = cmscnt
capture mata:
struct rs_s {
    real scalar a
}
real scalar rs_f() return(1)
real scalar rs_use()
{
    struct rs_s scalar z
    z.a = 5
    return(z.a + rs_f())
}
end
scalar rdef2 = _rc
scalar rsxcnt = 0
capture rsx
scalar r3 = _rc
capture mata: st_numscalar("fv", rs_f())
scalar r4 = _rc
capture mata: st_numscalar("zv", rs_use())
scalar r5 = _rc
capture rsx
scalar r6 = _rc
scalar cnt3 = rsxcnt
* @OBSERVE
"#;
    let mut case = DiffCase::new("mata_parity_review2_ado_structs", script)
        .require_scalars(scalars(&[
            "v1", "cnt1", "rh", "r2", "v2", "cnt2", "rdef2", "r3", "fv", "r4", "zv", "r5", "r6",
            "cnt3",
        ]))
        .absent_scalars(scalars(&["hv", "rsxran"]));
    case = pin(case, "cms.ado", CMS_ADO);
    case = pin(case, "rsx.ado", RSX_ADO);
    run(&case);
}

/// A `str#` whose width changes (`replace` widening, `recast`, `compress`) gets the
/// display format `%{w}s` for the new width `w` (at least 9), keeping left alignment, even over
/// an explicit wider format.
#[test]
fn mata_parity_review2_string_widening_formats() {
    let _guard = engine_lock();
    let script = r#"
clear all
set obs 1
gen str3 j = "x"
gen str3 k = "x"
format k %-3s
gen str3 l = "x"
format l %-12s
gen str3 m = "x"
gen str3 n = "x"
format n %-3s
gen str10 o = "x"
format o %-10s
gen str3 p = "x"
format p %5s
gen str20 q = "x"
format q %-20s
gen str3 r = "x"
format r %-4s
replace j = "yyyyy"
replace k = "yyyyy"
replace l = "yyyyy"
replace m = "yyyyyyyyyyyy"
replace n = "yyyyyyyyyyyy"
replace o = "yyyyyyyyyyyy"
replace p = "yyyyyyy"
compress q
recast str8 r
foreach v in j k l m n o p q r {
    local f : format `v'
    local t : type `v'
    scalar f_`v' = "`f'"
    scalar t_`v' = "`t'"
}
gen str15 a = "x"
format a %-15s
gen str15 c = "x"
format c %-25s
gen str15 d = "x"
format d %25s
gen str15 h = "x"
format h %-15s
replace a = "yyyyyyyyyyyyyyyyyyyy"
replace c = "yyyyyyyyyyyyyyyyyyyy"
replace d = "yyyyyyyyyyyyyyyyyyyy"
recast str20 h
foreach v in a c d h {
    local f : format `v'
    local t : type `v'
    scalar f_`v' = "`f'"
    scalar t_`v' = "`t'"
}
"#;
    let names: Vec<String> = [
        "j", "k", "l", "m", "n", "o", "p", "q", "r", "a", "c", "d", "h",
    ]
    .iter()
    .flat_map(|v| [format!("f_{v}"), format!("t_{v}")])
    .collect();
    let names: Vec<&str> = names.iter().map(String::as_str).collect();
    run(&review_case(
        "mata_parity_review2_str_formats",
        script,
        (&names, &[]),
        (&[], &[]),
    ));
}

// =============================================================================================
// 11. Regressions (black-box behaviour of Stata 19.5)
// =============================================================================================

/// Collinear designs built inside Mata from integer patterns of `t = off+1 :: off+m`
/// (`m` up to 160): base columns `mod(p t + q, k) - s`, dependent columns scaled copies or small
/// integer combinations of earlier ones, all columns shuffled; `y` is `t` or another pattern.
/// Each entry is the Mata code leaving `X` and `y`, and `cols(X)`.
fn modular_designs(count: usize, seed: u64) -> Vec<(String, usize)> {
    let mut rng = Lcg(seed);
    (0..count)
        .map(|_| {
            let m = rng.range(9, 160);
            let n = rng.range(3, 8);
            let off = rng.range(0, 3);
            let base = rng.range(2, n - 1);
            let mut code = format!("t = {}::{}\n", off + 1, off + m);
            for c in 1..=base {
                let (p, q, k) = (rng.range(1, 7), rng.range(0, 9), rng.range(2, 12));
                let s = rng.range(0, k / 2);
                code.push_str(&format!("c{c} = mod({p} * t :+ {q}, {k}) :- {s}\n"));
            }
            for c in base + 1..=n {
                let k = rng.range(1, (c - 1).min(3));
                let mut idx: Vec<usize> = (1..c).collect();
                for i in 0..k {
                    let j = rng.range(i, idx.len() - 1);
                    idx.swap(i, j);
                }
                let terms: Vec<String> = idx[..k]
                    .iter()
                    .map(|i| format!("{} * c{i}", rng.pick(&[1, 1, -1, 2])))
                    .collect();
                code.push_str(&format!("c{c} = {}\n", terms.join(" + ")));
            }
            let mut order: Vec<usize> = (1..=n).collect();
            for i in 0..n {
                let j = rng.range(i, n - 1);
                order.swap(i, j);
            }
            let cols: Vec<String> = order.iter().map(|c| format!("c{c}")).collect();
            code.push_str(&format!("X = ({})\n", cols.join(", ")));
            code.push_str(if rng.range(0, 1) == 0 {
                "y = t\n"
            } else {
                "y = mod(3 * t :+ 1, 11) :- 5\n"
            });
            (code, n)
        })
        .collect()
}

/// #1 pivoted Householder QR keeps Stata's basis on exactly collinear designs: the reviewer's
/// design (`t = 1::9`, `X = (mod(t,5), mod(t,7), mod(t,5) + mod(t,7))`, basis columns 1 and 3),
/// 100 modular designs with up to 160 rows, and 60 random integer designs with 9-30 rows (161
/// designs). Rows of `QB` hold `(rank, qrsolve(X, y)', (qrinv(X) * y)')`: a different basis
/// zeroes different coefficients.
#[test]
fn mata_parity_review3_pivoted_qr_basis_sweep() {
    let _guard = engine_lock();
    const NMAX: usize = 8;
    let mut designs = vec![(
        "t = 1::9\na = mod(t, 5)\nb = mod(t, 7)\nX = (a, b, a + b)\ny = t\n".to_string(),
        3,
    )];
    designs.extend(modular_designs(100, 0x00A1_E72C));
    for (rows, y) in collinear_designs_sized(60, 0x00A1_E72D, (9, 30), (3, NMAX)) {
        let mut code = format!("X = J({}, {}, .)\n", rows.len(), rows[0].len());
        for (i, row) in rows.iter().enumerate() {
            let cells: Vec<String> = row.iter().map(i64::to_string).collect();
            code.push_str(&format!("X[{}, .] = ({})\n", i + 1, cells.join(",")));
        }
        let yv: Vec<Vec<i64>> = y.iter().map(|v| vec![*v]).collect();
        code.push_str(&format!("y = {}\n", mata_matrix(&yv)));
        designs.push((code, rows[0].len()));
    }
    assert!(designs.len() >= 150);
    let mut script = format!(
        "clear all\nmata:\nQB = J({}, {}, .)\n",
        designs.len(),
        1 + 2 * NMAX
    );
    for (i, (code, n)) in designs.iter().enumerate() {
        let (r, n) = (i + 1, *n);
        if i > 0 && i % 20 == 0 {
            script.push_str("end\nmata:\n");
        }
        script.push_str(code);
        script.push_str(&format!(
            "rk = .\nb = qrsolve(X, y, rk)\nQB[{r},1] = rk\nQB[{r},2..{}] = b'\n\
             QB[{r},{}..{}] = (qrinv(X) * y)'\n",
            1 + n,
            2 + NMAX,
            1 + NMAX + n
        ));
    }
    script.push_str("st_matrix(\"QB\", QB)\nend\n");
    run(&review_case(
        "mata_parity_review3_qr_basis_sweep",
        &script,
        (&[], &[]),
        (&["QB"], &[]),
    )
    .tolerances(1e-10, 1e-10));
}

/// #2 at rank 0 `svsolve()` returns `J(cols(A), cols(B), 0)` even where `B` holds missing values
/// (zero `A`, a tolerance above every singular value, empty `A`), and `_svsolve()` writes that
/// solution into `B`. Its workspace `A` is `0 x 0` for a wide `A`, the thin `U` (`rows(A) x
/// cols(A)`) at rank 0, and the `rank x cols(B)` projection `U'B` otherwise; workspaces are
/// compared up to the singular vectors' signs.
#[test]
fn mata_parity_review3_rank_zero_svsolve() {
    let _guard = engine_lock();
    let script = r#"
clear all
mata:
void put(string scalar nm, real matrix X)
{
    st_matrix(nm, X)
    st_numscalar(nm + "_r", rows(X))
    st_numscalar(nm + "_c", cols(X))
}
void probe(string scalar nm, real matrix A, real matrix B, real scalar tol)
{
    real matrix A2, B2, X
    real scalar r2, rk
    rk = -1
    if (tol == 0) X = svsolve(A, B, rk)
    else X = svsolve(A, B, rk, tol)
    put(nm, X)
    st_numscalar(nm + "_rk", rk)
    A2 = A
    B2 = B
    if (tol == 0) r2 = _svsolve(A2, B2)
    else r2 = _svsolve(A2, B2, tol)
    put(nm + "U", B2)
    put(nm + "W", abs(A2))
    st_numscalar(nm + "U_rk", r2)
}
probe("S1", J(3, 2, 0), (1, . \ 2, 3 \ 4, 5), 0)
probe("S2", (1, 0 \ 0, 2 \ 0, 0), (1, . \ 2, 3 \ 4, 5), -100)
probe("S3", (1, 0 \ 0, 2 \ 0, 0), (1, . \ 2, 3 \ 4, 5), 1e300)
probe("S4", J(3, 2, 0), (1, 2 \ 3, 4 \ 5, 6), 0)
probe("S5", J(3, 2, 0), (., . \ ., . \ ., .), 0)
probe("S6", J(3, 4, 0), (1, .a \ 2, 3 \ 4, 5), 0)
probe("S7", (1, 0 \ 0, 2 \ 0, 0), (1, . \ 2, 3 \ 4, 5), 0.6)
probe("S8", (1, 0 \ 0, 2 \ 0, 0), (1, . \ 2, 3 \ 4, 5), -1.5)
probe("T1", J(2, 2, 0), (1 \ 2), 0)
probe("T2", J(4, 1, 0), (1 \ 2 \ 3 \ 4), 0)
probe("T3", (3, 4), (5), -100)
probe("T4", (1, 2, 3 \ 4, 5, 6), (1 \ 2), 0)
probe("T5", J(2, 3, 0), (1 \ .), 0)
probe("T6", (2, 0 \ 0, 0 \ 0, 0), (1 \ 2 \ 3), 0)
probe("T7", J(1, 1, 0), (7), 0)
probe("T8", (1, 0 \ 0, 2 \ 0, 0), (1 \ . \ 3), -100)
probe("T10", (1, 2 \ 3, 4 \ 5, 6), (1 \ 2 \ 3), 1e300)
rk = .
X = svsolve(J(0, 2, .), J(0, 3, .), rk)
put("E1", X)
end
"#;
    let wide = ["S6W", "T3W", "T4W", "T5W"];
    let names = [
        "S1", "S2", "S3", "S4", "S5", "S6", "S7", "S8", "T1", "T2", "T3", "T4", "T5", "T6", "T7",
        "T8", "T10",
    ];
    let mut scalar_names = vec!["E1_r".to_string(), "E1_c".to_string()];
    let mut matrix_names = vec!["E1".to_string()];
    for nm in names {
        for suffix in ["", "U", "W"] {
            let key = format!("{nm}{suffix}");
            scalar_names.push(format!("{key}_r"));
            scalar_names.push(format!("{key}_c"));
            if !wide.contains(&key.as_str()) {
                matrix_names.push(key);
            }
        }
        scalar_names.push(format!("{nm}_rk"));
        scalar_names.push(format!("{nm}U_rk"));
    }
    let scalar_refs: Vec<&str> = scalar_names.iter().map(String::as_str).collect();
    let matrix_refs: Vec<&str> = matrix_names.iter().map(String::as_str).collect();
    run(&review_case(
        "mata_parity_review3_rank_zero_svsolve",
        script,
        (&scalar_refs, &[]),
        (&matrix_refs, &wide),
    )
    .tolerances(1e-12, 1e-12));
}

/// #4 `panelsetup()` on zero-row and zero-column data: zero rows give a `0 x 2` result for any
/// column (even `-1`, `0`, `2`); `r x 0` data with column `.` is one panel `(1, r)` (subject to
/// the `min`/`max` panel sizes), and an explicit column of `r x 0` data is `r(3301)`. Rows of
/// `P` hold `(rc, rows, cols, first panel)` (a failed call leaves its `0 x 2` placeholder).
#[test]
fn mata_parity_review3_panelsetup_zero_shapes() {
    let _guard = engine_lock();
    let cases = [
        ("J(0,0,.)", "."),
        ("J(0,0,.)", "0"),
        ("J(0,0,.)", "1"),
        ("J(0,0,.)", "-1"),
        ("J(0,0,.)", "2"),
        ("J(0,2,.)", "."),
        ("J(0,2,.)", "1"),
        ("J(0,2,.)", "3"),
        ("J(0,3,.)", "1, 2, 5"),
        ("J(0,2,.)", "1, 1, -1"),
        ("J(0,2,.)", "(1, 2)"),
        ("J(0,2,.)", "1, (1, 2)"),
        ("J(0,2,.)", "1, 1, (1, 2)"),
        ("J(2,0,.)", "."),
        ("J(2,0,.)", "0"),
        ("J(2,0,.)", "1"),
        ("J(2,0,.)", "-1"),
        ("J(5,0,.)", "."),
        ("J(5,0,.)", "., 6"),
        ("J(5,0,.)", "., 1, 2"),
        ("J(5,0,.)", "., 5, 5"),
        ("J(5,0,.)", "., 2"),
        ("J(1,0,.)", "."),
    ];
    let mut script = format!("clear all\nmata: P = J({}, 5, .)\n", cases.len());
    for (i, (data, args)) in cases.iter().enumerate() {
        let r = i + 1;
        script.push_str(&format!(
            "mata: Q = J(0, 2, .)\ncapture mata: Q = panelsetup({data}, {args})\nlocal rc = _rc\n\
             mata: P[{r}, 1..3] = (`rc', rows(Q), cols(Q))\n\
             mata: P[{r}, 4..5] = (Q \\ (., .))[1, .]\n"
        ));
    }
    script.push_str("mata: st_matrix(\"P\", P)\n");
    run(&review_case(
        "mata_parity_review3_panelsetup_zero_shapes",
        &script,
        (&[], &[]),
        (&["P"], &[]),
    ));
}

/// #5 a complex value never has just one missing part: `C(., 1)`, `C(1, .b)`, `1i + .`,
/// products and quotients with a missing operand, negation, and every `trace()` form (`trace(A)`,
/// `trace(A, B)`, `trace(A, B, 1)`) with a missing real or imaginary diagonal part read back
/// as `(tag, tag)` (the real part's tag first). Rows of `CX` hold `(Re, Im, iscomplex)`.
#[test]
fn mata_parity_review3_complex_missing_parts() {
    let _guard = engine_lock();
    let exprs = [
        "C(., 1)",
        "C(1, .)",
        "C(.a, 1)",
        "C(1, .b)",
        "C(.a, .b)",
        "1i + .",
        "C(1,1) + C(.,0)",
        "C(1,1) * C(.,0)",
        "C(0,1) * .",
        "A[2,2]",
        "A[1,1] + A[2,2]",
        "trace(A)",
        "trace(A, B)",
        "trace(A, B, 1)",
        "trace(A2)",
        "trace(A2, B)",
        "trace(A2, B, 1)",
        "A[1,1] - A[2,2]",
        "C(.,0) / C(1,1)",
        "-C(., 1)",
        "trace(A3)",
        "trace(A3, B)",
        "trace(A3, B, 1)",
        "trace(A4)",
        "C(.a,1) + C(.b,1)",
        "trace(A5)",
        "trace(B, A)",
        "trace(A6, B6)",
        "trace((1i, 2 \\ 3, 4i))",
        "trace((1i, 2 \\ 3, 4i), (1, 1i \\ 2, 3))",
        "trace((1i, 2 \\ 3, 4i), (1, 1i \\ 2, 3), 1)",
    ];
    let mut script = format!(
        "clear all\nmata:\nA = (1i, 0 \\ 0, .)\nB = I(2)\nA2 = (1i, 0 \\ 0, C(1, .))\n\
         A3 = (1i, 0 \\ 0, C(.a, 2))\nA4 = (C(., 3), 0 \\ 0, 1i)\nA5 = (C(.a, 1), 0 \\ 0, C(.b, 1))\n\
         A6 = (1i, 2)\nB6 = (3 \\ C(., 1))\nCX = J({}, 3, .)\n",
        exprs.len()
    );
    for (i, e) in exprs.iter().enumerate() {
        let r = i + 1;
        script.push_str(&format!(
            "z = {e}\nCX[{r}, .] = (Re(z), Im(z), iscomplex(z))\n"
        ));
    }
    script.push_str("st_matrix(\"CX\", CX)\nend\n");
    run(&review_case(
        "mata_parity_review3_complex_missing",
        &script,
        (&[], &[]),
        (&["CX"], &[]),
    ));
}

/// #6 macros hold bytes, and expanding one into a Mata string literal keeps them: the lone
/// lead byte of `"é"` from a `str1` read back through `st_local()` / `st_global()` and expanded
/// as `` "`lc'" ``, `"$gc"`, a compound string, or inside a block is one byte (195). A genuine
/// `U+10FF41` stays its own four bytes through scalars, macros, Mata, and a `stata()` literal,
/// and never equals `"A"` (which an escaped `0x41` would).
#[test]
fn mata_parity_review3_macro_bytes_in_mata_literals() {
    let _guard = engine_lock();
    let script = r#"
clear all
set obs 1
gen str1 s = "é"
mata: st_local("lc", st_sdata(1, "s")); st_global("gc", st_sdata(1, "s"))
mata: a = "`lc'"; st_numscalar("n1", strlen(a)); st_numscalar("a1", ascii(a))
mata: a = "$gc"; st_numscalar("n2", strlen(a)); st_numscalar("a2", ascii(a))
mata: a = `"`lc'"'; st_numscalar("n3", strlen(a))
mata: st_numscalar("e4", "`lc'" == char(195))
mata: a = "x`lc'y"; st_matrix("a6", ascii(a))
mata:
b = "`lc'"
st_numscalar("n16", strlen(b))
st_numscalar("a16", ascii(b))
end
local u "UU"
scalar s7 = "UU"
scalar n7 = strlen(s7)
scalar e7 = (s7 == "A")
scalar n8 = strlen("`u'")
scalar e8 = ("`u'" == "A")
global gu "UU"
scalar n9 = strlen("$gu")
mata: a = "UU"; st_numscalar("n10", strlen(a)); st_matrix("a10", ascii(a)); st_numscalar("e10", a == "A")
mata: a = st_local("u"); st_numscalar("n11", strlen(a)); st_matrix("a11", ascii(a))
mata: a = st_global("gu"); st_numscalar("n12", strlen(a))
mata: a = st_strscalar("s7"); st_numscalar("n13", strlen(a)); st_numscalar("e13", a == "A")
mata: st_strscalar("s14", "UU")
scalar n14 = strlen(s14)
scalar e14 = (s14 == "A")
mata: stata(`"scalar s15 = "UU""')
scalar n15 = strlen(s15)
scalar e15 = (s15 == "A")
scalar u16 = ustrlen(s7)
mata: a = "`u'"; st_numscalar("n18", strlen(a)); st_numscalar("e18", a == "A")
scalar e19 = ("`u'" == char(244) + char(143) + char(189) + char(129))
"#
    .replace("UU", "\u{10FF41}");
    run(&review_case(
        "mata_parity_review3_macro_bytes",
        &script,
        (
            &[
                "n1", "a1", "n2", "a2", "n3", "e4", "n16", "a16", "n7", "e7", "n8", "e8", "n9",
                "n10", "e10", "n11", "n12", "n13", "e13", "n14", "e14", "n15", "e15", "u16", "n18",
                "e18", "e19",
            ],
            &[],
        ),
        (&["a6", "a10", "a11"], &[]),
    ));
}

/// #7 `//` and `///` count only outside block comments and strings: a block comment holding
/// `///` between `}` and `else` (or `//`, or nested comments) is just a comment, quotes inside
/// a comment are not strings, and `///` inside plain, compound, or nested compound strings is
/// text, while a real continuation after a closed comment or a string holding `*/` / `/*`
/// still joins. Rows of `R` hold `(rc, a)` per block.
#[test]
fn mata_parity_review3_continuations_in_comments_and_strings() {
    let _guard = engine_lock();
    let blocks = [
        "x = 0\nif (x) {\n    a = 1\n}\n/* disabled: x = a /// comment */\nelse {\n    a = 2\n}",
        "x = 0\nif (x) a = 1\n/* off /// still comment */\nelse a = 3",
        "x = 0\nif (x) a = 1\n/* a // b */\nelse a = 4",
        "a = 1\n/* start\n   still /// inside\n*/\na = a + 4",
        "a = 1\n/* outer /* inner */ still /// comment */\na = a + 5",
        "s = \"/// not a continuation\"\na = strlen(s)",
        "s = `\"a /// b\"'\na = strlen(s)",
        "s = \"x // y\"\na = strlen(s)",
        "a = 2 /* note */ ///\n    + 7",
        "s = \"*/\" ///\n    + \"z\"\na = strlen(s)",
        "a = 3 /* open ///\n  more */ + 8",
        "a = 4 /* it\"s */ ///\n + 6",
        "s = `\"a `\"q ///\"' b\"'\na = strlen(s)",
        "s = \"/*\" ///\n + \"k\"\na = strlen(s)",
        "x = 1\nif (x) {\n    a = 10\n    a = a + 1\n}\n/* /// */\nelse {\n    a = 2\n}",
        "x = 0\nif (x) a = 1\n/* a /* b */ c /// */\nelse a = 16",
    ];
    let mut script = format!("clear all\nmata: R = J({}, 2, .)\n", blocks.len());
    for (i, body) in blocks.iter().enumerate() {
        let r = i + 1;
        script.push_str(&format!(
            "capture mata:\n{body}\nR[{r},2] = a\nend\nlocal rc = _rc\nmata: R[{r},1] = `rc'\n"
        ));
    }
    script.push_str("mata: st_matrix(\"R\", R)\n");
    run(&review_case(
        "mata_parity_review3_comment_continuations",
        &script,
        (&[], &[]),
        (&["R"], &[]),
    ));
}

/// #3 string `J()` replicates long strings without per-cell copies (the address-space-limit
/// regression itself is `rustata-kernel/tests/mata_host.rs`); here the replicated values, from
/// a repeated and a concatenated 20,000-byte string, match Stata.
#[test]
fn mata_parity_review3_string_j_replicates_long_strings() {
    let _guard = engine_lock();
    run(&review_case(
        "mata_parity_review3_string_j",
        r#"
clear all
mata:
s = "x" * 20000
t = ""
for (i = 1; i <= 2000; i++) t = t + "ab"
X = J(200, 10, s)
st_numscalar("j1", rows(X)); st_numscalar("j2", cols(X)); st_numscalar("j3", strlen(X[200, 10]))
Y = J(100, 5, (s, t))
st_numscalar("j4", cols(Y)); st_numscalar("j5", strlen(Y[100, 10])); st_numscalar("j6", sum(strlen(Y)))
st_numscalar("j7", Y[37, 4] == t & Y[99, 3] == s)
Z = J(2, 3, "")
st_numscalar("j8", sum(strlen(Z)))
end
"#,
        (&["j1", "j2", "j3", "j4", "j5", "j6", "j7", "j8"], &[]),
        (&[], &[]),
    ));
}
