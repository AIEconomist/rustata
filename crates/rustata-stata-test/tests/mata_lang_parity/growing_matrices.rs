//! `x = x \ y` and `x = x , y` for variables, members, arguments and `*p` that share their old value
//! with others, and errors in the middle of it.

use rustata_stata_test::{DiffCase, GoldenStore, run_case_from_env};

const DEFINITIONS: &str = r#"
clear all
set obs 200
generate double v = _n
generate str200 result = ""
mata:
struct box {
    real matrix M
    string matrix T
    pointer matrix P
}
string scalar about(transmorphic matrix x) {
    string scalar s
    s = strofreal(rows(x)) + "x" + strofreal(cols(x)) + eltype(x)
    if (isreal(x)) return(s + strofreal(sum(x)))
    if (isstring(x)) return(s + strofreal(sum(strlen(x))))
    if (iscomplex(x)) return(s + strofreal(Re(sum(x)) + 1000*Im(sum(x))))
    return(s)
}
void show(string scalar what, transmorphic matrix x, transmorphic matrix y, transmorphic matrix z) {
    external real scalar row
    row = row + 1
    st_sstore(row, "result", what + ": " + about(x) + " | " + about(y) + " | " + about(z))
}
row = 0
void add(transmorphic matrix x, transmorphic matrix y) x = x \ y
void add_many(transmorphic matrix x, transmorphic matrix y, real scalar n) {
    real scalar i
    for (i=1; i<=n; i++) x = x \ y
}
void add_and_fail(transmorphic matrix x) {
    x = x \ x[1, .]
    x = x \ (x[1, .], x[1, .])
}
void add_deep(transmorphic matrix x, transmorphic matrix y, real scalar n) {
    transmorphic matrix before
    before = x
    if (n == 0) return
    x = x \ y
    add_deep(x, y, n - 1)
    show("depth " + strofreal(n), before, x, y)
}
void add_to_member(struct box scalar b, real matrix y, real scalar n) {
    real scalar i
    for (i=1; i<=n; i++) b.M = b.M \ y*i
}
void add_to_pointer(pointer(transmorphic matrix) scalar p, transmorphic matrix y) *p = *p \ y
transmorphic matrix added(transmorphic matrix x, transmorphic matrix y) {
    x = x \ y
    return(y)
}
end
"#;

fn check(name: &'static str, body: &str) {
    let script = format!("{DEFINITIONS}{body}\n* @OBSERVE\n");
    let case = DiffCase::new(name, script).compare_dataset(true);
    run_case_from_env(&case, &GoldenStore::workspace_default())
        .unwrap_or_else(|err| panic!("{name}: {err}"));
}

#[test]
fn growing_matrices_outside_functions() {
    let mut body = String::new();
    for (kind, value, one) in [
        ("numbers", "1::100", "7"),
        ("strings", "J(100, 1, \"abc\")", "\"é\""),
        ("complex numbers", "J(100, 1, 1i)", "2"),
        ("short", "J(3, 1, 5)", "7"),
        ("one", "5", "7"),
        ("none", "J(0, 1, 5)", "7"),
    ] {
        for step in [
            "x = x \\ ONE",
            "x = ONE \\ x",
            "x = x \\ x",
            "x = x' , ONE",
            "y = x \\ ONE",
            "*p = *p \\ ONE",
            "x = *p \\ ONE",
            "add(x, ONE)",
            "add(x, x)",
            "add(x, y)",
            "add(*p, ONE)",
            "add_many(x, ONE, 3)",
            "add_deep(x, ONE, 3)",
            "add_to_pointer(p, ONE)",
            "x = added(x, ONE) \\ x",
            "z = x = x \\ ONE",
            "x = x \\ (ONE, ONE)",
            "x = x \\ NULL",
            "add_and_fail(x)",
        ] {
            let step = step.replace("ONE", one);
            body += &format!(
                "mata: x = {value}\nmata: y = x\nmata: z = 0\nmata: p = &x\n\
                 capture mata: {step}\nlocal rc = _rc\n\
                 mata: show(`\"{kind} {step} `rc'\"', x, y, z)\n"
            );
        }
    }
    check("growing_matrices_outside_functions", &body);
}

#[test]
fn growing_members_of_structs() {
    let body = r#"
mata:
void members() {
    struct box scalar a, b
    struct box rowvector v
    pointer(struct box scalar) scalar p
    real scalar i
    a.M = 1::100
    a.T = J(100, 1, "abc")
    a.P = J(70, 1, &i)
    b = a
    v = box(1, 3)
    v[1] = a
    v[2] = b
    p = &a
    for (i=1; i<=5; i++) {
        a.M = a.M \ i
        a.T = a.T \ "x"
        a.P = a.P \ &i
    }
    show("a", a.M, a.T, a.P)
    show("b", b.M, b.T, b.P)
    v[2].M = v[2].M \ 3
    v[3].M = v[2].M \ v[1].M
    show("v", v[1].M, v[2].M, v[3].M)
    p->M = p->M \ p->M
    (*p).T = (*p).T \ "y"
    show("p", a.M, a.T, b.M)
    add_to_member(a, 2, 4)
    add_to_member(v[1], 2, 4)
    add(b.M, b.M)
    add(v[2].M, a.M)
    show("arguments", a.M, v[1].M, v[2].M)
    show("arguments", b.M, v[3].M, a.P)
    b = a
    b.M = added(b.M, 9) \ b.M
    a.M = a.M \ added(b.M, 9)
    show("order", a.M, b.M, v[1].M)
}
members()
end
"#;
    check("growing_members_of_structs", body);
}

#[test]
fn growing_matrices_after_errors_and_views() {
    let body = r#"
mata:
g = 1::90
text = "a"
b = box()
b.M = g
V = .
st_view(V, (1, 80), "v")
void fails(real matrix x, struct box scalar b) {
    b.M = b.M \ 5
    x = x \ 6
    b.M = b.M \ (1, 2)
}
void with_view(real matrix V) {
    real matrix x
    x = V \ 1
    x = x \ V
    show("view", x, V, 0)
    V = V \ 4
    show("view", x, V, 0)
}
end
foreach step in "fails(g, b)" "b.M = b.M \ (1, 2)" "b.M = b.M \ text" "g = g \ nothere" "g = g \ 1" {
    capture mata: `step'
    local rc = _rc
    mata: show("`rc'", g, b.M, 0)
}
mata: with_view(V)
mata: show("the view", V, 0, 0)
"#;
    check("growing_matrices_after_errors_and_views", body);
}
