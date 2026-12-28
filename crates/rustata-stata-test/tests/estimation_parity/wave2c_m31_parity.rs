//! Clean-room synthetic parity tests for `mi impute`: the same seed gives the imputations
//! of Stata, and leaves the generator of random numbers in the same state.

use rustata_stata_test::{DiffCase, GoldenStore, run_case_from_env};

#[test]
fn wave2c_m31_impute() {
    let case = DiffCase::new("wave2c_m31_mi_impute", IMPUTE)
        .require_matrices(["LONG", "WIDE", "FIT"])
        .tolerances(1e-7, 1e-6);
    run_case_from_env(&case, &GoldenStore::workspace_default())
        .unwrap_or_else(|e| panic!("mi impute parity failed: {e:?}"));
}

/// Per command: the code, the next random number after a success, a checksum of the types, the order
/// and the results, and the weighted sums of the imputed values.
const IMPUTE: &str = r#"
clear all
set seed 2031
set obs 120
generate int id = _n
generate byte g = 1 + mod(_n, 3)
generate double z = rnormal()
generate float x = 1 + .5 * z + rnormal()
generate double w = 2 - .4 * z + .3 * x + rnormal()
generate int inc = round(50 + 10 * x + 5 * rnormal())
generate byte d = runiform() < invlogit(.5 * x - .3 * w)
generate byte o = 1 + (z + rnormal() > 0) + (x + rnormal() > 1)
generate byte r = 1 + floor(3 * runiform())
generate long wage = round(60000 + 9000 * x + 5000 * rnormal())
generate double year = 1980 + mod(_n, 30)
generate double part = z + rnormal() if id != 30
foreach rule in "float full = x + z" "long whole = _n" "long big = 100000000 + _n if mod(_n, 12) != 7" "double dd = 2 * d if mod(_n, 11) != 5" "byte k = cond(inlist(_n, 30, 40), 2, 2 * r - 1) if mod(_n, 10) != 3" "double i = x + rnormal() if !inrange(_n, 11, 18)" "double rough = cond(_n < 10, .a, x - z) if _n < 90" "double low = z * _n + rnormal() if id > 10" "double deep = z * _n + rnormal() if id > 30" "double depth = z * _n + rnormal() if id > 50" "double huge = 1e10 * x if mod(id, 7) != 1" "double tiny = (x - w) / 3000 if mod(id, 3)" "double small = x / 2000 if mod(id, 4)" "double near = x + w / 50000 if mod(id, 5)" {
    generate `rule'
}
foreach rule in "x = . if mod(id, 7) == 1" "w = . if mod(id, 9) == 2 | id == 8" "inc = . if mod(id, 6) == 3" "d = . if mod(id, 11) == 4" "o = . if mod(id, 13) == 5" "r = . if mod(id, 10) == 6" "wage = . if mod(id, 8) == 6" "part = .a if id == 40" "i = .a if _n < 5" {
    replace `rule'
}
tempfile base
save `base'
mata:
real scalar digest(string scalar s) return(sum(ascii(s) :* (1..strlen(s))))
real rowvector sums(string scalar names)
{
    real matrix X
    X = editvalue(editvalue(st_data(., names), ., -3), .a, -5)
    return(colsum(X :* (1::rows(X))))
}
end
program impute
    gettoken into 0 : 0
    gettoken row 0 : 0
    set seed 77
    capture mi impute`0'
    local code = _rc
    local text "`r(method)'|`r(ivars)'|`r(ivarsorder)'|`r(title)'"
    local text "`text'|`=r(M)'|`=r(M_add)'|`=r(M_update)'|`=r(k_ivars)'|`=r(burnin)'|`=r(burnbetween)'|`=c(changed) & `code''"
    matrix `into'[`row', 1] = (`code', cond(`code', 0, runiform()))
    capture mi convert flong, clear
    foreach v of varlist _all {
        if substr("`v'", 1, 4) != "_mi_" local text "`text' `: type `v'' `v'"
    }
    mata: st_matrix("all", (digest(st_local("text")), sums("x w inc wage part i big"), rowsum(sums("d o r dd k")), rowsum(sums("low deep depth")) + 1e6 * sums("tiny")))
    matrix `into'[`row', 3] = all
end
foreach s in LONG WIDE {
    use `base', clear
    mi set `=cond("`s'" == "LONG", "mlong", "wide")'
    mi register imputed x w inc d o r wage part low deep depth dd k i big full whole rough huge tiny small near
    tempfile `s'
    save ``s''
    matrix `s' = J(cond("`s'" == "LONG", 72, 51), 12, .)
}
local row 0
foreach c in " regress x z i.g, add(2)" " regress x z, add(1) double" " regress wage = z, add(1)" " pmm inc z i.g, add(2) knn(4)" " logit d z i.g, add(2)" " ologit o z i.g, add(2)" " mlogit r z i.g, add(2)" " mvn x = z, add(2)" " mvn x w inc wage = z i.g year, add(2) burnin(30) burnbetween(20)" " mvn x w, add(1)" " mvn whole x w = c.z##i.g, add(1) burnin(40)" " mvn x part = z, add(1) burnin(40)" " mvn x w = z if g < 3, add(1)" " chained (regress) x w = z, add(2)" " chained (regress) x (logit) d (ologit) o (mlogit) r (pmm, knn(5)) inc = z i.g, add(2) burnin(3)" " chained (regress) full x (pmm, knn(3)) wage inc = year, add(1)" " chained (regress) x = z, add(1)" " chained (regress) x part = z, add(1) force" " logit d z x, add(1) force" " regress x z if id < 6, add(1)" " mvn x w = z ibn.g, add(1) burnin(5)" " chained (regress) deep low (pmm, knn(2)) depth = z, add(1)" " chained (pmm, knn(1)) inc (regress) x = year, add(1) burnin(4)" " mvn big x = z, add(1) burnin(5)" " ologit k part, add(1) force" " mlogit k part, add(1) force" " chained (logit) dd (regress) x = z, add(1) burnin(2)" " regress i c.z##i.g, add(1)" " mvn i low = z, add(1) burnin(5)" " chained (regress) i low = z, add(1) burnin(2) force" " chained (pmm, knn(5)) inc (ologit) o (regress) rough = z, add(1) burnin(2) force" " mvn tiny small = z, add(1) burnin(1)" {
    local ++row
    use `LONG', clear
    impute LONG `row' `c'
    use `WIDE', clear
    impute WIDE `row' `c'
}
foreach c in " mvn x w = z" " mvn x w = z, replace" " mvn x w = z, add(1) burnin(0)" " mvn id x = z, add(1)" " mvn x w = z x, add(1)" " mvn x w = z [fw = g], add(1)" " mvn x w = z in 1/50, add(1)" " pmm x z, add(1)" " pmm x z if id < 9, add(1) knn(8)" " logit d z x if id < 8 & id != 4, add(1)" " logit k z, add(1)" " regress x full-whole, add(1)" " regress x full z, add(1)" " chained x w = z, add(1)" " mvn w = z i.g if id < 9, add(1)" " logit d x, add(1)" " logit x z, add(1)" " regress x z if id < 4, add(1)" " mvn x = z if id < 6, add(1)" " mvn huge w = z, add(1)" " mvn near x w = z, add(1)" {
    local ++row
    use `LONG', clear
    impute LONG `row' `c'
}
foreach s in WIDE LONG {
    local row = cond("`s'" == "LONG", 53, 32)
    foreach c in " mvn x w = z if g == 2, replace" " mvn x i = z, replace" " pmm inc z x, replace knn(4)" " ologit o x w, replace" " mlogit r x w, replace" " logit d x, replace" " chained (regress) inc (logit) d = x w, replace burnin(2)" " regress wage z x, add(2) replace force" " mvn wage inc = z x i.o, replace force burnin(5) burnbetween(3)" " regress wage z x, replace" " mvn w inc = z if lev > 1, replace" " mvn w inc = z i.lev if lev < 3, replace" " mvn w inc = z x i.lev, replace force" " regress w z if x > 1, replace" " regress w z if lev < 3, replace" " regress x z if g == 2, replace" " regress x z, add(1)" " mvn x inc = z if mod(id, 7) != 1, replace burnin(5)" " mvn part w = z i.rare, replace burnin(5)" {
        use ``s'', clear
        quietly mi impute chained (regress) x w = z, add(3) rseed(5) double
        quietly mi passive: generate byte lev = 1 + (x > 1) + (x >= .)
        quietly mi passive: generate byte rare = 1 + (id == 40 | id == 43 & x < .)
        quietly replace x = 3 in 12
        quietly mi update
        impute `s' `++row' `c'
    }
}
mi estimate: regress wage x z
matrix FIT = (e(b_mi) \ vecdiag(e(V_mi)))
"#;
