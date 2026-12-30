//! Regressions on many dummies: the shared products, the indexed cells and the pinned rows.

use rustata_kernel::StataSession;

/// A fit on one dummy per cell must give the cell means, for data in any order.
#[test]
fn a_regression_on_many_cells_gives_the_cell_means() {
    for order in ["sort a b", "sort u", "gsort -b a u"] {
        let script = format!(
            r#"
set seed 71
set obs 6000
generate int a = floor(24 * runiform())
generate byte b = 1 + floor(15 * runiform())
generate double u = runiform()
drop if a == 3 & b < 5
generate double y = 100 + a - b / 7 + rnormal()
{order}

regress y ibn.a#ibn.b, noconstant
assert e(df_m) == 24 * 15 - 4
scalar rmse = e(rmse)
matrix V = e(V)
assert colsof(V) == 24 * 15
bysort a b: egen double cell_mean = mean(y)
bysort a b: generate long cell_n = _N
predict double fit, xb
assert reldif(fit, cell_mean) < 1e-11
predict double se, stdp
assert reldif(se, rmse / sqrt(cell_n)) < 1e-9
assert reldif(_b[7.a#4.b], cell_mean) < 1e-11 if a == 7 & b == 4

* The same fit with a constant omits one level of each factor and keeps the empty cells as empty.
{order}
regress y i.a##i.b, vce(robust)
assert e(df_m) == 24 * 15 - 4 - 1
assert _b[0.a] == 0 & _b[1.b] == 0 & _se[1.b] == 0
assert _b[3.a#4.b] == 0 & _se[3.a#4.b] == 0
predict double fit2, xb
assert reldif(fit2, cell_mean) < 1e-9

* A continuous variable inside the interaction, and a level that the fit has not seen.
regress y i.a i.a#c.u
matrix b = e(b)
predict double fit3, xb
assert reldif(fit3, _b[_cons] + _b[5.a] + _b[5.a#c.u] * u) < 1e-12 if a == 5
replace a = 77 if a == 5
replace u = . in 1
predict double fit4, xb
assert fit4 == . in 1
assert reldif(fit4, _b[_cons]) < 1e-12 if a == 77 & u < .
assert fit4 == fit3 if a != 77 & u < .
"#
        );
        StataSession::new(".")
            .run_script(&script)
            .unwrap_or_else(|e| panic!("{order}: {e}"));
    }
}

/// `i.k` and `i.k#c.x` must give the fit of the same columns made by hand, for every kind of
/// variance and also where a command needs the columns written out.
#[test]
fn factor_terms_on_many_rows_give_the_fit_of_columns_made_by_hand() {
    let script = r#"
set seed 72
set obs 12000
generate int k = 1990 + floor(12 * runiform())
generate byte g = ceil(40 * runiform())
generate double x = rnormal()
generate double w = cond(runiform() < .1, 0, runiform())
generate double y = x / 3 + (k - 1990) / 8 + rnormal()
forvalues j = 1990/2001 {
    generate double d`j' = k == `j'
}
forvalues j = 1990/2001 {
    generate double s`j' = d`j' * x
}
local i = 0
foreach opts in "" "[aw=w]" "[pw=w]" "if g != 7, vce(robust)" ", vce(hc3)" ", vce(cluster g)" ///
    "[aw=w], vce(cluster k)" ", noconstant" "[aw=w], noconstant vce(robust)" ", vce(jackknife, cluster(g))" {
    regress y x i.k `opts'
    matrix b = e(b)
    matrix b = b[1, 1], b[1, 3...]
    matrix V = e(V)
    scalar se_last = sqrt(V[13, 13])
    scalar rss = e(rss)
    predict double fit, xb
    regress y x d1991-d2001 `opts'
    assert mreldif(b, e(b)) < 1e-10
    assert reldif(se_last, _se[d2001]) < 1e-9
    assert reldif(rss, e(rss)) < 1e-10
    predict double fit2, xb
    assert reldif(fit, fit2) < 1e-10
    drop fit fit2
    local ++i
}
assert `i' == 10

regress y ibn.k#c.x i.k, vce(robust)
scalar b5 = _b[1995.k#c.x]
scalar se5 = _se[1995.k#c.x]
regress y s1990-s2001 d1991-d2001, vce(robust)
assert reldif(b5, _b[s1995]) < 1e-9 & reldif(se5, _se[s1995]) < 1e-9

regress y x ibn.k, hascons
scalar rss = e(rss)
matrix b = e(b)
matrix b = b[1, 1..13]
regress y x d1990-d2001, noconstant
assert reldif(rss, e(rss)) < 1e-10 & mreldif(b, e(b)) < 1e-10
"#;
    StataSession::new(".")
        .run_script(script)
        .unwrap_or_else(|e| panic!("{e}"));
}

/// With about 160 columns and 40,000 rows, robust variances are computed from groups of rows with
/// the same dummies. Dummies that are variables do not make such groups, and must give the same.
#[test]
fn robust_variances_from_groups_of_rows_are_those_of_all_rows() {
    let script = r#"
set seed 1207
set obs 43000
generate int k = 1 + floor(150 * runiform())
generate byte t = 1 + floor(9 * runiform())
generate double z = rnormal()
generate double x = rnormal() + k / 50
generate double w = cond(runiform() < .1, 0, runiform())
generate int f = 1 + floor(4 * runiform())
generate double y = x / 3 + k / 8 + t * z / 5 + rnormal() * (1 + (k > 100))
replace x = . in 5000/5100
quietly tabulate k, generate(d)
quietly tabulate t, generate(s)
forvalues j = 1/9 {
    generate double u`j' = s`j' * z
}
local fits = 0
foreach opts in ", vce(robust)" "[aw=w], vce(robust)" "[fw=f] if t != 3 | z > 0, vce(hc2)" ///
    "[pw=w], noconstant" ", vce(hc3)" {
    regress y x i.k i.t i.t#c.z `opts'
    matrix V = e(V)
    regress y x d2-d150 s2-s9 u1-u9 `opts'
    matrix D = e(V)
    local names "x x"
    forvalues j = 2/150 {
        local names "`names' `j'.k d`j'"
    }
    forvalues j = 2/9 {
        local names "`names' `j'.t s`j' `j'.t#c.z u`j'"
    }
    local terms = 0
    while "`names'" != "" {
        gettoken a names : names
        gettoken b names : names
        local r = colnumb(V, "`a'")
        local c = colnumb(D, "`b'")
        assert abs(V[`r', `r'] / D[`c', `c'] - 1) < 1e-10
        * The covariance with the slope of the last period.
        local size = sqrt(D[`c', `c'] * D[167, 167])
        assert abs(V[`r', colnumb(V, "9.t#c.z")] - D[`c', 167]) < 1e-10 * `size'
        local ++terms
    }
    assert `terms' == 166 & colnumb(D, "u9") == 167
    local ++fits
}
assert `fits' == 5
"#;
    StataSession::new(".")
        .run_script(script)
        .unwrap_or_else(|e| panic!("{e}"));
}

/// Rows with next to no weight and huge values must not take the digits of the other rows of their
/// group, wherever they are in it. If they lead to infinite sums, all rows are added as without groups.
#[test]
fn robust_variances_hold_with_huge_values_of_almost_no_weight() {
    let script = r#"
set seed 2007
set obs 45000
generate int k = 1 + mod(_n - 1, 150)
generate byte t = 1 + floor(10 * runiform())
generate double x = rnormal() + k / 50
generate double y = 2 + k / 20 + rnormal()
replace k = 2 in 1/4
replace t = 3 in 3/4
quietly tabulate k, generate(d)
quietly tabulate t, generate(s)
generate byte first = _n <= 2
* One more such row among the others, on one side only.
generate byte lone = _n == 31007

local fits = 0
foreach case in "1e35 1e-74 [pw=w]" "1e28 1e-60 [aw=w],vce(hc2)" "1e28 1e-60 [aw=w],vce(hc3)" {
    gettoken value case : case
    gettoken weight opts : case
    generate double w = cond(first | lone, `weight', 1)
    generate double v = cond(first, cond(_n == 1, `value', -`value'), cond(lone, `value' / 7, x))
    regress y v i.k i.t `opts'
    matrix V = e(V)
    local se_v = _se[v]
    local se_2 = _se[2.k]
    local se_3 = _se[3.k]
    local se_t = _se[3.t]
    regress y v d2-d150 s2-s10 `opts'
    assert reldif(`se_v', _se[v]) < 1e-9
    assert reldif(`se_2', _se[d2]) < 1e-9 & reldif(`se_3', _se[d3]) < 1e-9
    assert reldif(`se_t', _se[s3]) < 1e-9
    drop w v
    local ++fits
}
assert `fits' == 3

* The weighted squares of the values are in range, but not every sum on the way.
generate double w = cond(first, 1e-266, 1)
generate double v = cond(_n > 4, x, cond(_n == 1, 1e188, cond(_n == 2, -1e188, 0)))
replace y = cond(_n == 3, 1.59e60, cond(_n == 4, -1.59e60, 0)) in 1/4
regress y v i.k i.t [pw=w]
assert !matmissing(e(V))
local se_2 = _se[2.k]
local se_t = _se[3.t]
regress y v d2-d150 s2-s10 [pw=w]
assert reldif(`se_2', _se[d2]) < 1e-6 & reldif(`se_t', _se[s3]) < 1e-6
"#;
    StataSession::new(".")
        .run_script(script)
        .unwrap_or_else(|e| panic!("{e}"));
}
