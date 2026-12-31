//! Rows of views with factor variables, `swap()` next to many pointers, and names in wide matrices,
//! against StataNow/SE 19.5.

use rustata_stata_test::{DiffCase, GoldenStore, run_case_from_env};

fn check(name: &'static str, script: &str) {
    let case = DiffCase::new(name, format!("{script}\n* @OBSERVE\n")).compare_dataset(true);
    run_case_from_env(&case, &GoldenStore::workspace_default())
        .unwrap_or_else(|err| panic!("{name}: {err}"));
}

/// Single rows, some rows and single cells of columns that are computed from the data.
#[test]
fn rows_of_views_with_factor_variables() {
    check(
        "rows_of_views_with_factor_variables",
        r#"
clear all
set obs 60
generate id = ceil(_n / 6)
generate t = _n - 6 * (id - 1)
generate byte g = mod(_n, 4)
generate float x = _n / 7
generate double z = 3 - _n^2 / 50
replace x = . in 7
replace x = .b in 9
replace g = . in 30
xtset id t
forvalues j = 1/12 {
    generate double r`j' = .
}
mata:
st_view(R = ., ., "r*")
st_view(V = ., ., "i.g c.x#i.g x z L.x c.x#c.z")
c = min((cols(V), 12))
for (i = 1; i <= 30; i++) R[i, (1..c)] = V[i, (1..c)]
R[(31..36)', (1..c)] = V[(9, 7, 30, 1, 60, 9)', (1..c)]
R[|37, 1 \ 41, 3|] = V[|28, 2 \ 32, 4|]
for (i = 42; i <= 50; i++) R[i, 5] = V[i - 34, cols(V)]
st_view(W = ., (4 \ 8 \ 7 \ 9 \ 31), "i.g x c.x#c.z", "z")
for (i = 1; i <= rows(W); i++) R[50 + i, (1..cols(W))] = W[i, .]
R[(56 \ 57), (1, 2)] = W[(3 \ 2), (5, cols(W))]
R[., 1] = rowsum(editmissing(R, -7) :* (1..12))
end
keep r1 r5 r7
"#,
    );
}

/// Pointers follow the elements that are swapped, and only these.
#[test]
fn swaps_next_to_many_pointers() {
    check(
        "swaps_next_to_many_pointers",
        r#"
clear all
set obs 40
generate double a = .
generate double b = .
generate double c = .
mata:
struct place {
    real scalar x
    real rowvector v
}
void fill(real scalar row, struct place vector s, pointer vector p, pointer vector q) {
    real scalar i
    for (i = 1; i <= length(s); i++) {
        st_store(row + i, ("a", "b", "c"), (s[i].x, *p[i], (*q[i])[2]))
    }
}
void swaps() {
    struct place vector s, other
    pointer vector p, q, many
    real scalar i
    real rowvector u, w
    s = place(6)
    other = place(200)
    p = q = J(1, 6, NULL)
    many = J(1, 200, NULL)
    for (i = 1; i <= 200; i++) {
        other[i].x = i
        many[i] = &(other[i].x)
    }
    for (i = 1; i <= 6; i++) {
        s[i].x = i
        s[i].v = (i, i * i)
        p[i] = &(s[i].x)
        q[i] = &(s[i].v)
    }
    swap(s[1], s[2])
    swap(s[2], s[5])
    fill(0, s, p, q)
    swap(s[6].v, s[3].v)
    swap(s[3], s[3])
    swap(s[4].x, other[9].x)
    fill(6, s, p, q)
    *p[1] = 77
    *many[9] = 88
    u = (1, 2)
    w = (3, 4, 5)
    q[1] = &u
    for (i = 1; i <= 101; i++) swap(u, w)
    fill(12, s, p, q)
    p[2] = NULL
    p[2] = &(s[6].x)
    swap(s[6], s[1])
    fill(18, s, p, q)
    for (i = 1; i <= 9; i++) st_store(30 + i, "a", *many[i])
}
swaps()
end
"#,
    );
}

/// `colnumb()` of names with and without marks, abbreviations and equations.
#[test]
fn names_looked_up_in_a_loop() {
    check(
        "names_looked_up_in_a_loop",
        r#"
clear all
set obs 58
generate str20 name = ""
generate a = .
generate b = .
matrix A = J(1, 12, 1)
matrix colnames A = treatment y 1b.g 2.g 3o.g o.z L.x cL.x#1.g 1.g#c.x L2.y 1.g#2.h _cons
matrix B = A
matrix coleq B = e1 e1 e1 e1 e2 e2 e2 e2 _ _ e1 e2
local row 0
foreach abbreviations in on off {
    set varabbrev `abbreviations'
    foreach name in treatment treat y g 1.g 1b.g 2b.g 2.g 3.g 3o.g o.z z L.x l.x l1.x cL.x#1.g 1.g#cL.x 1.g#c.x c.x#1.g L2.y 2.h#1.g 1.g#2.h 1.g#2b.h _cons _con e1:y e2:3.g e1:x o.y {
        local ++row
        quietly replace name = "`name'" in `row'
        quietly replace a = colnumb(A, "`name'") in `row'
        quietly replace b = colnumb(B, "`name'") in `row'
    }
}
set varabbrev on
"#,
    );
}
