//! Regressions on many dummies: the shared products, the indexed cells and the pinned rows.

use rustata_kernel::StataSession;

/// Stata 14.2 and 17 keep the numeric base in e(b) even for a single listed level.
#[test]
fn fvset_numeric_base_with_a_single_listed_level() {
    let script = r#"
set obs 36
generate byte g = 1 + mod(_n, 3)
generate double x = mod(11*_n, 23) + 0.1*_n
generate double y = 2 + 1.3*x + 3*(g == 2) + 0.2*mod(_n, 7)
replace g = .a in 4
fvset base 2 g
regress y x if !missing(g)
scalar slope = _b[x]
scalar se = _se[x]
regress y x 2.g
local names : colnames e(b)
assert "`names'" == "x 2b.g _cons"
assert e(N) == 35 & e(df_m) == 1 & _b[2.g] == 0 & _se[2.g] == 0
assert reldif(_b[x], slope) < 1e-12 & reldif(_se[x], se) < 1e-12

regress y x 3.g
local names : colnames e(b)
assert "`names'" == "x 2b.g 3.g _cons" & e(df_m) == 2
regress y x 2bn.g
local names : colnames e(b)
assert "`names'" == "x 2.g _cons" & e(df_m) == 2 & _se[2.g] > 0
capture regress y x 2bn.g 2b.g
assert _rc == 198
regress y x 2.g 2.g if g != 2
local names : colnames e(b)
assert "`names'" == "x 2b.g _cons" & e(df_m) == 1
fvset base first g
regress y x 1.g
assert e(df_m) == 2 & _se[1.g] > 0
fvset clear g
regress y x 2.g
assert e(df_m) == 2 & _se[2.g] > 0
"#;
    StataSession::new(".")
        .run_script(script)
        .unwrap_or_else(|e| panic!("{e}"));
}

/// Stata 17 reproduces the Stata 14.2 slope under version control.
#[test]
fn regress_listed_level_interactions() {
    let script = r#"
set obs 36
gen byte g = 1 + mod(_n, 3)
gen double x = mod(11*_n, 23) + 0.1*_n
gen double y = 2 + 1.3*x + 3*(g==2) + 0.2*mod(_n,7)
gen byte h = 1 + mod(_n, 2)
fvset base 2 g
regress y x 2.g##i.h
local names : colnames e(b)
assert "`names'" == "x 2b.g 1b.h 2.h 2b.g#1b.h 2b.g#2o.h _cons"
assert e(df_m) == 2 & abs(_b[x] - 1.316834825983) < 1e-10
assert abs(_se[x] - 0.040643767620) < 1e-10
regress y x i.h##2.g, vce(robust)
assert e(df_m) == 2 & abs(_b[x] - 1.316834825983) < 1e-10
regress y x 2.g i.h 2.g#i.h
assert e(df_m) == 3
regress y x 2.g##i.h if h == 1
assert e(df_m) == 2
regress y x 2.g ib(first).g#c.x
local names : colnames e(b)
assert "`names'" == "x 2bn.g 1.g#c.x 2bn.g#c.x 3o.g#co.x _cons"
assert e(df_m) == 4 & abs(_b[x] - 1.303432780174) < 1e-10
assert abs(_se[x] - 0.013302513274) < 1e-10
version 14.2: regress y x 2.g ib(first).g#c.x
local names : colnames e(b)
assert "`names'" == "x 2.g 2.g#c.x _cons"
assert e(df_m) == 3 & abs(_b[x] - 1.313162415324) < 1e-10
assert abs(_se[x] - 0.012999240052) < 1e-10
regress y x c.g 2.g##i.h
assert e(df_m) == 3
scalar order_slope = _b[x]
regress y x 2.g##i.h c.g
assert e(df_m) == 3 & reldif(_b[x], order_slope) < 1e-12
regress y x 2.g##i(1 2).h
assert e(df_m) == 2
regress y x 2.g ib(first).g#c.x if g == 1
local names : colnames e(b)
assert "`names'" == "x 2bno.g 1o.g#co.x _cons"
capture regress y x 2.g ib(first).g#c.x 2bn.g
assert _rc == 198
regress y x 2.g 3.g ib(last).g#c.x if g != 3
local names : colnames e(b)
assert "`names'" == "x 2.g 3b.g 1.g#c.x 2o.g#co.x _cons"
version 14.2: regress y x 2.g ib(first)o2.g
local names : colnames e(b)
assert "`names'" == "x 2o.g _cons"
version 14.2: regress y x 2.g ib(first)o3.g#c.x
local names : colnames e(b)
assert "`names'" == "x 2b.g 3.g 2b.g#co.x 3.g#c.x _cons"
version 14.2: regress y x 2.g 3.g 2.g##i.h
assert e(df_m) == 4 & colsof(e(b)) == 10
version 14.2: regress y x 2.g##i.h 2.g#c.x
assert e(df_m) == 2 & abs(_b[x] - 1.316834825983) < 1e-10
"#;
    StataSession::new(".")
        .run_script(script)
        .unwrap_or_else(|e| panic!("{e}"));
}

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
/// With hundreds of levels the products are solved in blocks: groups of any size, a regressor that is
/// the same in all rows of a group, and a slope for each group.
#[test]
fn a_regression_on_hundreds_of_groups_is_the_one_within_groups() {
    let script = r#"
set seed 90
set obs 9000
generate int g = 1 + floor(420 * runiform()^2)
replace g = 1000 + _n in 1/3
generate byte t = 1 + floor(12 * runiform())
generate double x = rnormal() + g / 100
generate double z = mod(g, 7)
generate double w = floor(4 * runiform())
generate double y = 3 + x + z / 3 + mod(g, 5) + t / 9 + rnormal() * (1 + x^2 / 9)
bysort g: generate long n = _N
quietly levelsof g if w > 0
local levels = r(r)
quietly summarize g if w > 0
local last = r(max)

* `z` comes first, so a level goes for it: the last one.
foreach vce in ols robust "cluster g" {
    regress y x z i.g [aw = w], vce(`vce')
    assert e(N) < _N & _b[z] != 0
    assert _b[`last'.g] == 0 & _se[`last'.g] == 0
    if "`vce'" == "ols" {
        assert e(rank) == `levels' + 1 & e(df_m) == `levels'
    }
    scalar b = _b[x]
    scalar se = _se[x]
    scalar left = e(rss)
    predict double fit, xb
    areg y x [aw = w], absorb(g) vce(`vce')
    assert reldif(b, _b[x]) < 1e-11
    assert reldif(se, _se[x]) < 1e-9
    assert reldif(left, e(rss)) < 1e-11
    predict double fit2, xbd
    assert reldif(fit, fit2) < 1e-9 if w > 0
    drop fit fit2
}

* Behind the levels `z` itself is omitted.
regress y x i.g z
assert _b[z] == 0 & _se[z] == 0 & _se[1003.g] > 0

* The model test of a robust fit is the one of all its slopes.
regress y x i.g i.t if n > 5, vce(robust)
scalar F = e(F)
testparm x i.g i.t
assert reldif(F, r(F)) < 1e-8

* A slope for each group gives the regression of each group.
regress y i.g##c.x if n > 5
predict double fit, xb
foreach group of numlist 7 60 120 {
    regress y x if g == `group'
    predict double own, xb
    assert reldif(fit, own) < 1e-9 if g == `group'
    drop own
}
"#;
    StataSession::new(".")
        .run_script(script)
        .unwrap_or_else(|e| panic!("{e}"));
}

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

/// A row with next to no weight, or a dummy with nearly all of it: what the mean takes off is then
/// huge beside what is left.
#[test]
fn robust_variances_hold_where_the_mean_takes_off_nearly_all() {
    let script = r#"
set seed 7003
set obs 12000
generate int g = 1 + mod(_n - 1, 300)
generate double y = 1 + mod(g, 7) * .3 + rnormal()
* The first row has a regressor of its own, so its coefficient is a difference from the others of its
* group, and only these have residuals.
quietly summarize y if g == 1 & _n > 1
scalar b = y[1] - r(mean)
scalar se = sqrt(12000 / (12000 - 301) * r(Var) * (r(N) - 1)) / r(N)
generate double large = 1e15 + (_n == 1)
generate byte others = _n > 1
local fits = 0
foreach case in "1e-12 large" "1e-12 others" "1e-20 large" "1e-20 others" "1e-40 others" {
    gettoken weight x : case
    generate double w = cond(_n == 1, `weight', 1)
    regress y `x' i.g [pw=w]
    assert "`x'" == " large" | e(df_m) == 300 & !missing(e(F))
    assert reldif(abs(_b[`x']), abs(b)) < 1e-9 & reldif(_se[`x'], se) < 1e-9
    drop w
    local ++fits
}
* The sum of the dummies of fifteen groups. Without the last of these its coefficient is the
* difference between the last group and the first, whose weights are the same within each.
generate byte few = mod(_n, 20) == 0
generate double w = cond(few, 1, 1e-32)
quietly summarize y if g == 1
scalar squares = r(Var) * 39 / 40 ^ 2
quietly summarize y if g == 300
scalar squares = squares + r(Var) * 39 / 40 ^ 2
foreach x in few 1.few {
    regress y `x' i.g [pw=w]
    assert e(df_m) == 299
    assert reldif(_se[`x'], sqrt(12000 / (12000 - 300) * squares)) < 1e-9
}
assert `fits' == 5
"#;
    StataSession::new(".")
        .run_script(script)
        .unwrap_or_else(|e| panic!("{e}"));
}
