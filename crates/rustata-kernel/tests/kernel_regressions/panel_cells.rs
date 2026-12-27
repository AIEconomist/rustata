//! Panel estimators with state-by-year cells against another way to the same numbers.
//!
//! The covariances come from products that are taken in blocks, with a shortcut for the constant.
//! A wrong place of a column, of the constant or of a cluster shows here.

use rustata_kernel::session::{StataScalar, StataSession};

const DATA: &str = "clear
set seed 11
quietly set obs 1200
gen id = ceil(_n / 6)
quietly bysort id: gen year = _n
gen st = mod(id, 12)
gen reg = mod(id, 50)
gen double x1 = rnormal()
gen double x2 = x1 / 3 + rnormal()
gen double w = 1 + mod(id, 4) / 3
gen double y = x1 - x2 / 2 + id / 40 + st * year / 9 + rnormal()
quietly xtset id year
";

/// Runs `script` behind the data and asserts that the scalars `gaps` are tiny.
fn assert_small(name: &str, script: &str, gaps: &[&str]) {
    let mut session = StataSession::new(std::env::temp_dir());
    session
        .run_script(&format!("{DATA}{script}"))
        .unwrap_or_else(|err| panic!("{name}: {err}"));
    for gap in gaps {
        match session.scalar(gap) {
            Some(StataScalar::Float(v)) if *v < 1e-9 => {}
            other => panic!("{name}: {gap} is {other:?}"),
        }
    }
}

/// `areg` takes the firms out in another solver. Its clustered covariance differs by one factor.
#[test]
fn fixed_effects_are_absorbed_effects() {
    for (cluster, last) in [("id", "colsof(A)"), ("reg", "2")] {
        for weight in ["", "[aw=w]", "[pw=w]"] {
            let fit = |command: &str, option: &str, b: &str, v: &str| {
                format!(
                    "quietly {command} y x1 x2 i.st#i.year {weight}, {option} vce(cluster {cluster})
matrix {b} = e(b)
matrix {v} = e(V)
"
                )
            };
            let script = format!(
                "quietly drop if st == 3 & year == 2
{}{}scalar last = {last}
matrix A = A[1, 1..last]
matrix B = B[1, 1..last]
matrix V = V[1..last, 1..last] / V[1, 1]
matrix W = W[1..last, 1..last] / W[1, 1]
scalar gap_b = mreldif(A, B)
scalar gap_v = mreldif(V, W)
",
                fit("xtreg", "fe", "A", "V"),
                fit("areg", "absorb(id)", "B", "W"),
            );
            assert_small(&format!("{cluster} {weight}"), &script, &["gap_b", "gap_v"]);
        }
    }
}

/// With an effect as large as `y` itself and one dummy per firm, `re` omits every column.
#[test]
fn random_effects_without_any_column_left() {
    let script = "quietly replace y = id
quietly xtreg y i.id, re nonest vce(cluster year)
matrix V = e(V)
scalar gap_v = trace(V)
scalar gap_rank = e(rank) + e(df_m)
";
    assert_small("no column", script, &["gap_v", "gap_rank"]);
}

/// `xtreg, re` is `regress` on the data less a share of their panel means.
#[test]
fn random_effects_are_a_regression_on_quasi_demeaned_data() {
    let script = "quietly xtreg y x1 x2 i.st#i.year, re vce(cluster id)
matrix A = e(b)
matrix V = e(V)
scalar share = e(theta)
foreach v in y x1 x2 {
    quietly bysort id: egen double mean = mean(`v')
    gen double s_`v' = `v' - share * mean
    drop mean
}
gen double one = 1 - share
local cells
forvalues s = 0/11 {
    forvalues t = 1/6 {
        if `s' > 0 | `t' > 1 {
            gen double q_`s'_`t' = (st == `s') * ((year == `t') - share / 6)
            local cells `cells' q_`s'_`t'
        }
    }
}
quietly regress s_y s_x1 s_x2 `cells' one, noconstant vce(cluster id)
matrix B = e(b)
matrix W = e(V)
* The base cell is the third column of xtreg.
scalar columns = colsof(A)
matrix A = A[1, 1..2], A[1, 4..columns]
matrix V = V[1..columns, 1..2], V[1..columns, 4..columns]
matrix V = V[1..2, 1..columns - 1] \\ V[4..columns, 1..columns - 1]
scalar gap_b = mreldif(A, B)
scalar gap_v = mreldif(V, W)
";
    assert_small("re", script, &["gap_b", "gap_v"]);
}
