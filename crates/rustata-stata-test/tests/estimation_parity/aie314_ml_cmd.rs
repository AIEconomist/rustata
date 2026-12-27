//! `ml model` variance options, `mlsum` and `mlmatbysum`.

use rustata_stata_test::{DiffCase, GoldenStore, run_case_from_env};

const DATA: &str = "clear
set obs 96
gen id = ceil(_n / 8)
gen str4 sid = \"c\" + string(id)
gen w = 1 + mod(_n, 3)
gen double x = sin(_n * 1.3) + .3 * cos(id)
gen double y = 1 + x + .6 * sin(id * 1.7) + cos(_n * 2.3)
gen byte b = y > 1
replace id = . in 5
";

fn check(id: &str, body: &str) {
    let case = DiffCase::new(id, format!("{DATA}{body}* @OBSERVE\n"))
        .require_matrices(["fits"])
        .tolerances(1e-8, 1e-6);
    run_case_from_env(&case, &GoldenStore::workspace_default())
        .unwrap_or_else(|e| panic!("parity failed for {id}: {e:?}"));
}

/// `robust` beside `cluster()` keeps the clusters in either order.
#[test]
fn ml_model_variance_options_in_any_order() {
    check(
        "aie314_ml_vce_order",
        "capture program drop mylf
program define mylf
    args lnf mu ls
    quietly replace `lnf' = ln(normalden($ML_y1, `mu', exp(`ls')))
end
capture program drop fit
program define fit
    ereturn clear
    capture ml model lf mylf `0' maximize
    local rc = _rc
    matrix fit = `rc', ., ., ., .
    if `rc' == 0 matrix fit = 0, _se[x], e(N), e(N_clust), (\"`e(vce)'\" == \"robust\") + 2 * (\"`e(vce)'\" == \"cluster\") + 4 * (\"`e(vce)'\" == \"oim\") + 8 * (\"`e(vce)'\" == \"opg\")
    matrix fits = nullmat(fits) \\ fit
end
fit (mu: y = x) /ls, cluster(id) robust
fit (mu: y = x) /ls, robust cluster(id)
fit (mu: y = x) /ls, vce(cluster id)
fit (mu: y = x) /ls, robust
fit (mu: y = x) /ls if x > -.5 [pw = w], cluster(sid) r
fit (mu: y = x) /ls in 10/80 [fw = w], cl(id) rob
fit (mu: y = x) /ls [aw = w], cluster(id) robust technique(bhhh)
fit (mu: y = x) /ls, vce(cluster id) robust
fit (mu: y = x) /ls, robust vce(cluster id)
fit (mu: y = x) /ls, vce(robust) cluster(id)
fit (mu: y = x) /ls, cluster(id) vce(robust)
fit (mu: y = x) /ls, vce(cluster id) cluster(id)
fit (mu: y = x) /ls, vce(oim) robust
fit (mu: y = x) /ls, vce(opg) cluster(id)
fit (mu: y = x) /ls, cluster(id) cluster(id)
fit (mu: y = x) /ls, cluster(id) cluster(w)
fit (mu: y = x) /ls, vce(oim) vce(robust)
fit (mu: y = x) /ls, vce() robust
fit (mu: y = x) /ls, vce(cluster id) cluster(w)
fit (mu: y = x) /ls, cluster(w) vce(cluster id)
fit (mu: y = x) /ls, cluster(i) vce(cluster id)
fit (mu: y = x) /ls, vce(oim) cluster(id)
fit (mu: y = x) /ls [pw = w], vce(oim)
fit (mu: y = x) /ls [pw = w], vce(opg)
fit (mu: y = x) /ls, cluster() robust
fit (mu: y = x) /ls, cluster(nope) robust
",
    );
}

/// With `noweight` the evaluator applies `$ML_w` itself.
#[test]
fn mlsum_noweight_leaves_the_weights_to_the_evaluator() {
    check(
        "aie314_mlsum_noweight",
        "capture program drop ev
program define ev
    args todo b lnf
    tempvar xb l
    mleval `xb' = `b'
    quietly gen double `l' = cond($ML_y1, -ln(1 + exp(-`xb')), -ln(1 + exp(`xb')))
    if \"$sum\" == \"plain\" mlsum `lnf' = `l'
    if \"$sum\" == \"own\" mlsum `lnf' = $ML_w * `l', noweight
    if \"$sum\" == \"ignored\" mlsum `lnf' = `l', noweight
    if \"$sum\" == \"abbrev\" mlsum `lnf' = $ML_w * `l', $abbrev
    if \"$sum\" == \"if\" mlsum `lnf' = $ML_w * `l' if $ML_samp & x < .8, noweight
    if \"$sum\" == \"missing\" mlsum `lnf' = $ML_w * `l' / (x < .8), noweight
end
capture program drop fit
program define fit
    global sum `1'
    macro shift
    ereturn clear
    capture ml model d0 ev (y: b = x) `*'
    local rc = _rc
    matrix fit = `rc', ., ., ., .
    if `rc' == 0 matrix fit = 0, _b[x], _se[x], e(N), e(ll)
    matrix fits = nullmat(fits) \\ fit
end
foreach form in plain own ignored if missing {
    fit `form' [fw = w], maximize
    fit `form' [aw = w] if x > -1, maximize
    fit `form' [iw = w / 2] in 1/70, maximize
    fit `form' , maximize
}
foreach a in nowe nowei we wei bogus noweight(1) {
    global abbrev `a'
    fit abbrev [fw = w], maximize
}
",
    );
}

/// Kinds of `vce()` that `ml` does not have are refused.
#[test]
fn ml_model_refuses_other_variances() {
    check(
        "aie314_ml_vce_kinds",
        "capture program drop mylf
program define mylf
    args lnf mu ls
    quietly replace `lnf' = ln(normalden($ML_y1, `mu', exp(`ls')))
end
foreach v in \"hac nwest 2\" eim unadjusted opg {
    capture ml model lf mylf (mu: y = x) /ls, vce(`v') maximize
    matrix fits = nullmat(fits) \\ _rc
}
",
    );
}

/// The helper commands of an evaluator take one weight option and equation numbers without `#`.
#[test]
fn ml_helper_options() {
    check(
        "aie314_ml_helper_options",
        r##"capture program drop ev
program define ev
    args todo b lnf
    tempvar mu ls
    mleval `mu' = `b', eq(1)
    mleval `ls' = `b', eq(2)
    mlsum `lnf' = ln(normalden($ML_y1, `mu', exp(`ls')))
    capture drop E
    capture $command
    global rc = _rc
end
drop if missing(id)
sort id
gen double u = 1 / 8
gen double v = y / 10
foreach c in "mlsum S = u, weight" "mlsum S = u, noweight" "mlsum S = u, weight noweight" "mlsum S = u, noweight weight" "mlsum S = u, noweight noweight" "mlsum S = u, weight weight" ///
    "mlmatbysum S H u v v, by(id)" "mlmatbysum S H u v v, by(id) eq" "mlmatbysum S H u v v, by(id) eq()" "mlmatbysum S H u v v, by(id) eq(1, 2)" "mlmatbysum S H u v v, by(id) eq(#1)" "mlmatbysum S H u v v, by(id) eq(#1, #2)" ///
    "mlmatsum S H = u" "mlmatsum S H = u, eq" "mlmatsum S H = u, eq(2 1)" "mlmatsum S H = u, eq(#1, #2)" ///
    "mlvecsum S H = u" "mlvecsum S H = u, eq" "mlvecsum S H = u, eq(2)" "mlvecsum S H = u, eq(#2)" ///
    "mleval E = `b'" "mleval E = `b', eq" "mleval E = `b', eq(#1)" {
    scalar S = 0
    matrix H = J(1, 1, 0)
    global command `"`c'"'
    capture ml model d0 ev (mu: y = x) /ls [fw = w], maximize iterate(0) search(off)
    matrix fits = nullmat(fits) \ ($rc, S, rowsof(H), colsof(H), H[1, 1])
}
"##,
    );
}

/// An `eq()` that names no equation is refused.
#[test]
fn mlmatbysum_equations() {
    check(
        "aie314_mlmatbysum_eq",
        "capture program drop ev
program define ev
    args todo b lnf
    tempvar mu ls
    mleval `mu' = `b', eq(1)
    mleval `ls' = `b', eq(2)
    mlsum `lnf' = ln(normalden($ML_y1, `mu', exp(`ls')))
    global rc 0
    capture mlmatbysum `lnf' H u v w, by(id) $options
    global rc = _rc
end
drop if missing(id)
sort id
gen double u = 1 / 8
gen double v = y / 10
foreach o in \"eq(1)\" \"eq(2)\" \"eq(1,2)\" \"eq(2,1)\" \"eq(1,9)\" \"eq(9)\" \"eq(1,2,1)\" bogus {
    global options `o'
    matrix H = J(2, 2, 0)
    capture ml model d0 ev (mu: y = x) /ls, maximize iterate(0) search(off)
    matrix fits = nullmat(fits) \\ ($rc, rowsof(H), colsof(H), H[1,1], H[rowsof(H), colsof(H)])
}
",
    );
}
