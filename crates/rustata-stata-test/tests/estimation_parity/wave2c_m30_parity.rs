//! Clean-room synthetic parity tests for `mi`: the data commands in the styles wide (W),
//! mlong (L) and flong (F), and `mi estimate`. The imputations are made by hand.

use rustata_kernel::session::StataSession;
use rustata_stata_test::{DiffCase, GoldenStore, run_case_from_env};

fn compare(name: &str, commands: &str, matrices: &str) {
    compare_with(DATA, name, commands, matrices);
}

pub(super) fn compare_with(data: &str, name: &str, commands: &str, matrices: &str) {
    let case = DiffCase::new(name, format!("{data}{commands}"))
        .require_matrices(matrices.split(' '))
        .tolerances(1e-7, 1e-6);
    run_case_from_env(&case, &GoldenStore::workspace_default())
        .unwrap_or_else(|e| panic!("{name} parity failed: {e:?}"));
}

#[test]
fn wave2c_m30_data() {
    compare("wave2c_m30_mi_data", LAYOUTS, "SW SL SF SO");
}

#[test]
fn wave2c_m30_estimate() {
    compare("wave2c_m30_mi_estimate", MODELS, "FITS CODES SAMPLE");
}

/// The data of m = 0 reach the imputations before a command runs. `L.` needs no sorted data.
#[test]
fn wave2c_m30_updates() {
    compare("wave2c_m30_mi_updates", UPDATES, "UP FIT");
}

const UPDATES: &str = r#"
matrix UP = J(40, 6, .z)
local row 0
program fit
    capture mi estimate`0'
    matrix T = r(table)
    matrix FIT = nullmat(FIT) \ (_rc, rowsof(T), T[1, 1], T[2, 1], T[2, 2], e(rvi_avg_mi), e(N_mi), e(esampvary_mi), e(N_clust_mi), e(N_g_mi), c(changed))
end
foreach s in wide mlong flong {
    local base = cond("`s'" == "wide", "1", "_mi_m == 0")
    foreach c in "estimate: regress y x z" "estimate, noupdate: regress y x z" "xeq 1: generate q = x + y" "passive: generate p = y + x + z" "passive: replace z = 1" {
        if "`s'" == "wide" & strpos("`c'", "passive") continue
        ready `s' `flong'
        mi register regular y
        replace y = y * 10 if `base'
        replace z = z * 10 if `base'
        replace x = cond(id == 2, 9, .) if inlist(id, 2, 3) & `base'
        state UP `++row' mi `c'
        capture matrix UP[`row', 6] = e(b_mi)[1, 1]
    }
    foreach c in "stset cl, failure(b == 1)" "xtset cl x" "svyset cl [pw = x]" "stset cl" "stset cl if x > 0, failure(d) origin(time g)" "stset cl, failure(scal)" "stset cl, failure(d) scale(10)" "set M = 0" "xtset cl id" {
        ready `s' `flong'
        generate byte scale = 1
        mi register passive scale
        if "`s'" != "wide" & strpos("`c'", "id") drop if id == 2 & _mi_m == 0
        if "`s'" != "wide" sort cl id _mi_m
        state UP `++row' mi `c'
    }
    gsort -y
    fit : xtreg y x L.x D.z, fe
}
ready flong `flong'
mi passive: generate lnz = z
replace b = cond(inlist(id, 3, 12), _mi_m == ceil(id / 9), 1) if _mi_m > 0 & mod(id, 9) == 3
save `flong', replace
foreach c in ", esample(used): regress y lnz x" ": regress y x z b n d, vce(cluster g)" ": logit d x z b n, vce(cluster g)" ", esampvaryok: regress y z if b & x > -1, vce(cluster cl)" ", esampvaryok: xtreg y z if x > 0, fe i(cl)" ", esampvaryok imputations(1 2): regress y z if b" {
    fit `c'
}
"#;

/// `ready` makes data with three imputations, `state` stores the code and checksums of the layout.
pub(super) const DATA: &str = r#"
clear all
set seed 2030
set obs 60
generate int id = _n
generate byte g = 1 + mod(_n, 3)
generate int cl = ceil(_n / 6)
generate double z = rnormal()
generate double x = .5 * z + rnormal()
generate byte b = rnormal() + .4 * z > 0
generate double y = 1 + x - .5 * z + .3 * b + rnormal()
generate byte d = y + rnormal() > 1
generate byte o = 1 + (y > 0) + (y > 2)
generate int n = floor(4 * runiform() * exp(.3 * z))
expand 4
bysort id: generate m = _n - 1
sort m id
replace x = cond(m == 0, ., .5 * z + rnormal()) if mod(id, 7) == 2
replace b = cond(m == 0, ., rnormal() + .4 * z > 0) if mod(id, 9) == 3
replace b = .a if id == 50
tempfile flong
save `flong'
program ready
    args style file
    use `file', clear
    mi import flong, m(m) id(id) imputed(x b) clear
    drop m
    if "`style'" != "flong" mi convert `style', clear
end
mata:
real scalar digest(string scalar s) return(sum(ascii(s) :* (1..strlen(s))))
real scalar values()
{
    real matrix X
    X = editvalue(editvalue(st_data(., .), ., -3), .a, -5)
    return(sum(X :* (1::rows(X)) :* (1..cols(X))))
}
end
program state
    gettoken into 0 : 0
    gettoken row 0 : 0
    capture `0'
    matrix `into'[`row', 1] = (_rc, c(N), c(k))
    unab all : *
    capture local label : variable label _st
    local text "`all'|`label'|`: sortedby'|`: type x'|`: char _dta[_mi_style]'|`: char _dta[_mi_M]'|`: char _dta[_mi_ivars]'|`: char _dta[_mi_pvars]'|`: char _dta[_mi_rvars]'|`: char _dta[_mi_N]'"
    mata: st_matrix("two", (digest(st_local("text")), values()))
    matrix `into'[`row', 4] = two
end
"#;

const LAYOUTS: &str = r#"
foreach s in wide mlong flong {
    local S = cond("`s'" == "wide", "SW", cond("`s'" == "mlong", "SL", "SF"))
    matrix `S' = J(31, 5, .)
    local row 0
    ready `s' `flong'
    foreach c in "mi query" "mi passive: generate xz = x * z" "mi pas: replace xz = xz + 1" "mi passive: by g (id): egen tot = total(x)" "mi xeq: generate q = x * 2; replace q = q + 1" "mi xeq 1 2: replace x = x + 1 if id == 2" "mi xeq 0: generate p = 1" "mi xeq: drop p" "mi xeq 1: generate p = 1" "mi xeq: drop if id == 9" "mi reg regular y" "mi register passive y" "mi unreg y" "mi set M += 1" "mi set M -= 2" "mi set M = 3" "mi update" "mi tsset id" "mi xtset, clear" "mi set wide" "mi passive: generate x = 1" "mi passive: replace z = 1" "mi register foo z" "mi xeq 7: list" {
        state `S' `++row' `c'
    }
    foreach c in "wide" "mlong" "flong" "extract 2" "extract 0" {
        ready `s' `flong'
        state `S' `++row' mi `=cond(substr("`c'", 1, 2) == "ex", "`c'", "convert `c'")', clear
    }
    ready `s' `flong'
    drop b
    state `S' `++row' mi update
    keep if id > 5
    state `S' `++row' mi update
}
matrix SO = J(10, 5, .)
local row 0
use `flong', clear
keep if m == 0
drop m
foreach c in "mi register imputed x" "mi estimate: regress y x" "mi set mlong" "mi reg imp x b" "mi set M = 2" "mi register regular z" "mi unregister b" "mi set flong" "mi convert wide" "mi convert wide, clear" {
    state SO `++row' `c'
}
"#;

const MODELS: &str = r#"
program fit
    gettoken row 0 : 0
    ereturn clear
    capture mi estimate`0'
    matrix FITS[`row', 1] = _rc
    if _rc exit
    matrix T = r(table)
    mata: k = 1::cols(st_matrix("e(b_mi)"))
    mata: st_matrix("all", (st_matrix("e(b_mi)") * k, sqrt(k' * st_matrix("e(V_mi)") * k), st_matrix("e(fmi_mi)") * k, st_matrix("e(re_mi)") * k, st_matrix("e(pise_mi)") * k))
    matrix FITS[`row', 2] = (all, e(N_mi), e(M_mi), e(F_mi), e(df_r_mi), e(df_m_mi), e(p_mi), e(rvi_avg_mi), e(fmi_max_mi), e(df_min_mi), e(df_c_mi), rowsof(T))
    mata: st_matrix("two", (digest(st_global("e(cmd)") + "|" + st_global("e(cmd_mi)") + "|" + st_global("e(dfadjust_mi)") + "|" + st_global("e(m_mi)") + "|" + st_global("e(properties)")), quadsum(editmissing(st_matrix("T")[(1..5), .], 0))))
    matrix FITS[`row', 18] = two
end
matrix FITS = J(23, 19, .z)
matrix SAMPLE = J(3, 5, .z)
matrix CODES = J(12, 1, .z)
local code 0
ready flong `flong'
local row 0
foreach c in ": regress y x z i.b" ", post: regress y x z i.b, vce(cluster cl)" ", or: logit d x z" ", nosmall level(90): regress y x i.g" ", imputations(1 3): regress y x z" ", nimp(2): regress y x z i.b i.g" ": regress y x" ": regress y z i.g" ": ologit o x z" ", irr dots: poisson n x z" ": quietly xtreg y x z, fe i(cl)" ", esampvaryok: regress y z if x > 0" ": regress y x z if x > 0" ": mean x z" ": regress y x z in 1/6" ": regress y x z i.b i.g d in 1/10" ", cmdok: ivregress 2sls y z (x = b n)" ": ivregress 2sls y z (x = b n)" ": qreg y x z" ", noheader noci: areg y x z, absorb(g)" ": proportion b" ": regress y x i.g, vce(cluster g)" ": regress y z i.b i.g d, vce(cluster g)" {
    fit `++row' `c'
}
foreach c in "or irr: logit d x" "foo: regress y x" "nimputations(9): regress y x" "imputations(1 9): regress y x" "esample(x): regress y x" "esample(s t): regress y x" ": regress y nosuch" "level(5): regress y x" {
    capture mi estimate, `c'
    matrix CODES[`++code', 1] = _rc
}
state SAMPLE 1 mi estimate, esample(s): regress y x if z > 0
state SAMPLE 2 mi estimate, esample(u) imputations(1 3) esampvaryok: regress y z if x > 0
mi convert wide, clear
state SAMPLE 3 mi estimate, esample(v): regress y x
quietly mi estimate: regress y x z
capture mi estimate, level(90)
matrix T = r(table)
matrix CODES[9, 1] = (_rc \ T[5, 1] \ T[6, 2])
regress y z
capture mi estimate
matrix CODES[12, 1] = _rc
"#;

/// What is not implemented stops, and leaves the data and the results as they are.
#[test]
fn wave2c_m30_refusals() {
    let mut session = StataSession::new(std::env::temp_dir());
    session.run_script(SMALL).unwrap();
    for command in REFUSED.split('|') {
        let rc = session.run_script(command).unwrap_err().rc();
        let columns = session.dataset().variables().len();
        let fit = session.e_returns().get_macro("cmd");
        assert_eq!((rc, columns, fit), (199, 5, Some("regress")), "{command}");
    }
    // A command of `mi xeq` sees the results of the one before.
    let xeq = "mi xeq 0: regress x y; generate q = _b[_cons]\nassert q == _b[_cons]";
    session.run_script(xeq).unwrap();
}

const SMALL: &str = "set obs 9\ngenerate x = _n if _n > 2\ngenerate y = _n * _n\nmi set wide
mi register imputed x\nmi set M = 2\nregress y x";

const REFUSED: &str = "mi impute pmm x y if e(sample), add(1) knn(1)|\
    mi impute regress x y if y > _b[_cons], add(1)|mi impute chained (regress) x = y if x < _se[x], add(1)|\
    mi impute pmm x y if y > 0 & e(b)[1, 2] < y, add(1) knn(1)|mi impute regress x y if y < r(table) [1, 1], add(1)|\
    count if e(sample)\nassert r(N) == 7\nmi impute chained (regress) x = y if max(y, -r(N)) > 7, add(1)|\
    mi impute mvn x = y, add(1) prior(ridge, df(3))|mi impute poisson x y, add(1)|\
    mi impute mvn x = y, add(1) by(y)|mi impute chained (regress, omit(y)) x = y, add(1)|\
    mi impute monotone (regress) x = y, add(1)|mi impute chained (regress) x = y [aw = y], add(1)|\
    mi impute mvn x = y, add(1) emonly|mi test x|mi predict p|replace _1_x = y if x == .\n\
    mi impute chained (regress) x = y if x > 3, replace|\
    mi impute chained (regress) x = y if runiform() < .5, add(1)|\
    mi estimate, saving(f): regress y x|mi estimate (_b[x] * 2): regress y x|mi rename x z|\
    mi convert flongsep f, clear|mi import ice, automatic clear|mi import wide, imputed(y = x)|\
    mi xeq 1: drop in 5|mi merge 1:1 _n using f|\
    replace x = 5 in 1\nmi impute regress x y, add(1) noupdate|mi impute regress x y, add(1)|\
    assert _1_x == 1 in 1\nclear\nset obs 9\ngenerate y = _n * _n\ngenerate xyz = y if _n > 2\n\
    generate a = 1\ngenerate b = 1\nmi set wide\nmi register imputed xyz\nscalar xy = 1\n\
    mi impute chained (regress) xyz = y if xy > 0, add(1)";
