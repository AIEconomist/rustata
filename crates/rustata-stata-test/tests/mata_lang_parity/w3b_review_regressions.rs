//! Milestone W3-B adversarial reviews: #1 kernel execution and estimation P1 findings #5-#20
//! (`w3b_r1_*`), and #2 P1 findings #1-#13 (`w3b_r2_*`).
//!
//! Every case is a black-box differential workflow against live `stata-se` (run goldens
//! `tests/differential/golden/w3b_r1_*.run.json` and `w3b_r2_*.run.json`). Probe values are
//! collected into named Stata scalars (`scalar name = ...`); every such scalar in a script is
//! compared as an optional observable, so both engines must agree on its presence and value at
//! every checkpoint.

use rustata_stata_test::{DiffCase, GoldenStore, run_workflow_from_env, scalar_key};

use crate::common::{counted, script_scalars};

/// `count` is the number of scalars `script` defines.
#[track_caller]
fn case(case_id: &str, count: usize, script: &str) -> DiffCase {
    DiffCase::workflow(case_id, script).optional_scalars(counted(count, script_scalars(script)))
}

fn run(case: &DiffCase) {
    run_workflow_from_env(case, &GoldenStore::workspace_default())
        .unwrap_or_else(|e| panic!("parity failed for {}: {e:?}", case.case_id));
}

// ---------------------------------------------------------------------------------------------
// #5 preserve / ereturn clear / restore must not resurrect e(sample)
// ---------------------------------------------------------------------------------------------

const ESAMPLE_SCRIPT: &str = r#"
clear all
set obs 8
gen double x = _n
gen double y = x + mod(_n, 3)
save base5, replace
regress y x in 1/5
count if e(sample)
scalar c_fit = r(N)
preserve
ereturn clear
restore
count if e(sample)
scalar c_pres_clear_restore = r(N)
scalar has_cmd1 = "`e(cmd)'"
program define pe5
  preserve
  ereturn clear
end
regress y x in 1/5
pe5
count if e(sample)
scalar c_prog_exit = r(N)
regress y x in 1/5
preserve
ereturn clear
restore
matrix bb = (1, 2)
matrix colnames bb = x _cons
ereturn post bb
count if e(sample)
scalar c_clear_restore_post = r(N)
regress y x in 1/5
matrix bb = (1, 2)
matrix colnames bb = x _cons
ereturn post bb
count if e(sample)
scalar c_post_noesample = r(N)
regress y x in 1/5
estimates store A
ereturn clear
estimates restore A
count if e(sample)
scalar c_est_restore = r(N)
regress y x in 1/5
estimates store B
preserve
ereturn clear
restore
estimates restore B
count if e(sample)
scalar c_pres_est_restore = r(N)
* @OBSERVE
regress y x in 1/5
use base5, clear
count if e(sample)
scalar c_use = r(N)
regress y x in 1/5
drop _all
set obs 8
gen x = 1
count if e(sample)
scalar c_drop_all = r(N)
use base5, clear
regress y x in 1/5
preserve
regress y x in 1/3
ereturn clear
restore
count if e(sample)
scalar c_two_fits_clear = r(N)
regress y x in 1/5
preserve
ereturn clear
regress y x in 2/4
restore
count if e(sample)
scalar c_clear_refit = r(N)
regress y x in 1/5
ereturn clear
count if e(sample)
scalar c_plain_clear = r(N)
regress y x in 1/5
preserve
ereturn clear
restore
gen byte es = e(sample)
summarize es
scalar s_es = r(sum)
* @OBSERVE
"#;

#[test]
fn w3b_r1_05_preserve_ereturn_clear_restore_drops_esample() {
    run(&case("w3b_r1_05_esample_preserve_restore", 14, ESAMPLE_SCRIPT).compare_dataset(true));
}

// ---------------------------------------------------------------------------------------------
// #6 sortpreserve restores the order and re-declares only the surviving sort keys
// ---------------------------------------------------------------------------------------------

const SORTPRESERVE_SCRIPT: &str = r#"
clear all
set obs 8
gen k = _n
gen id = 9 - _n
gen v = mod(_n * 3, 5)
sort k
program define sp6, sortpreserve
  replace k = mod(k, 2)
end
program define sp6b, sortpreserve
  sort v
  replace k = k
end
program define sp6c, sortpreserve
  replace v = v + 1
end
program define sp6d, sortpreserve
  sort id
  replace k = mod(k, 2)
end
program define sp6g, sortpreserve
  drop k
end
sp6
local s : sortedby
scalar s_sorted1 = "`s'"
capture by k: gen ngrp = _N
scalar rc_by1 = _rc
capture drop ngrp
bysort k: gen ngrp = _N
scalar mn1 = ngrp[1]
* @OBSERVE
clear
set obs 8
gen k = _n
gen id = 9 - _n
gen v = mod(_n * 3, 5)
sort k
sp6b
local s : sortedby
scalar s_sorted2 = "`s'"
sp6c
local s : sortedby
scalar s_sorted3 = "`s'"
sort k id
sp6
local s : sortedby
scalar s_sorted4 = "`s'"
* @OBSERVE
clear
set obs 8
gen k = _n
gen id = 9 - _n
gen v = mod(_n * 3, 5)
sort k
sp6d
local s : sortedby
scalar s_sorted5 = "`s'"
* @OBSERVE
sort v id
sp6g
local s : sortedby
scalar s_sorted8 = "`s'"
* @OBSERVE
"#;

#[test]
fn w3b_r1_06_sortpreserve_redeclares_surviving_sort_keys() {
    run(&case("w3b_r1_06_sortpreserve_sort_keys", 8, SORTPRESERVE_SCRIPT).compare_dataset(true));
}

// ---------------------------------------------------------------------------------------------
// #7 xi drops only the variables it created under its own prefix
// ---------------------------------------------------------------------------------------------

const XI_DROP_SCRIPT: &str = r#"
clear all
set obs 12
gen group = mod(_n, 2)
gen area = mod(_n, 3) + 1
gen year = 2000 + mod(_n, 4)
gen double x = _n / 2
gen _Income = 100 + _n
gen _Ifoo = 7
xi i.group
local d : char _dta[__xi__Vars__To__Drop__]
scalar s_drop1 = "`d'"
capture confirm variable _Income
scalar rc_income1 = _rc
capture confirm variable _Ifoo
scalar rc_ifoo1 = _rc
xi i.area
local d : char _dta[__xi__Vars__To__Drop__]
scalar s_drop2 = "`d'"
capture confirm variable _Igroup_1
scalar rc_g1_after2 = _rc
* @OBSERVE
clear
set obs 12
gen group = mod(_n, 2)
gen area = mod(_n, 3) + 1
gen _Igroup_1 = 5
capture noisily xi i.group
scalar rc_pre_existing = _rc
* @OBSERVE
clear
set obs 12
gen group = mod(_n, 2)
gen area = mod(_n, 3) + 1
replace area = 2 in 3
gen _Igroup_1 = 5
gen _Igroupa1 = 6
gen _IgroXare_1_2 = 7
xi i.group*i.area
local d : char _dta[__xi__Vars__To__Drop__]
scalar s_drop3 = "`d'"
* @OBSERVE
"#;

#[test]
fn w3b_r1_07_xi_drops_only_its_own_variables() {
    run(&case("w3b_r1_07_xi_drop_own_vars", 7, XI_DROP_SCRIPT).compare_dataset(true));
}

// ---------------------------------------------------------------------------------------------
// #8 xi honours `char var[omit]`, `char _dta[omit] prevalent`, strings and interactions
// ---------------------------------------------------------------------------------------------

const XI_OMIT_SCRIPT: &str = r#"
clear all
set obs 12
gen group = mod(_n, 2)
gen area = mod(_n, 3) + 1
replace area = 2 in 3
gen double x = _n / 2
gen str1 s = substr("abc", mod(_n, 3) + 1, 1)
char group[omit] 1
xi i.group
local d : char _dta[__xi__Vars__To__Drop__]
scalar s_drop1 = "`d'"
char area[omit] 2
xi i.group*i.area
local d : char _dta[__xi__Vars__To__Drop__]
scalar s_drop2 = "`d'"
* @OBSERVE
xi i.group*x
local d : char _dta[__xi__Vars__To__Drop__]
scalar s_drop3 = "`d'"
local l : variable label _IgroXx_0
scalar s_lab_gx = "`l'"
char area[omit]
char _dta[omit] prevalent
xi i.area
local d : char _dta[__xi__Vars__To__Drop__]
scalar s_drop4 = "`d'"
char _dta[omit]
char s[omit] b
xi i.s
local d : char _dta[__xi__Vars__To__Drop__]
scalar s_drop5 = "`d'"
local l : variable label _Is_1
scalar s_lab_s1 = "`l'"
char group[omit] 7
capture noisily xi i.group
scalar rc_bad_omit = _rc
local d : char _dta[__xi__Vars__To__Drop__]
scalar s_drop6 = "`d'"
* @OBSERVE
"#;

#[test]
fn w3b_r1_08_xi_honours_omit_characteristics() {
    run(&case("w3b_r1_08_xi_omit_chars", 9, XI_OMIT_SCRIPT).compare_dataset(true));
}

const XI_CONTINUOUS_SCRIPT: &str = r#"
clear all
set obs 12
gen group = mod(_n, 2)
replace group = . in 12
gen area = mod(_n, 3) + 1
gen float xf = _n / 3
replace xf = . in 11
gen int xi2 = _n
gen double y = xf + group + area / 3 + mod(_n * 7, 5)
xi: regress y i.group*xf
local c : colnames e(b)
scalar s_cols1 = "`c'"
local d : char _dta[__xi__Vars__To__Drop__]
scalar s_drop1 = "`d'"
xi: regress y i.group|xf
local c : colnames e(b)
scalar s_cols2 = "`c'"
local d : char _dta[__xi__Vars__To__Drop__]
scalar s_drop2 = "`d'"
* @OBSERVE
char area[omit] 3
xi i.area*xi2
local d : char _dta[__xi__Vars__To__Drop__]
scalar s_drop3 = "`d'"
local l : variable label _IareXxi2_2
scalar s_lab3 = "`l'"
xi i.area|xi2 i.group
local d : char _dta[__xi__Vars__To__Drop__]
scalar s_drop4 = "`d'"
* @OBSERVE
"#;

#[test]
fn w3b_r1_08_xi_continuous_interactions_honour_omit() {
    run(&case(
        "w3b_r1_08_xi_continuous_interactions",
        7,
        XI_CONTINUOUS_SCRIPT,
    )
    .compare_dataset(true));
}

// ---------------------------------------------------------------------------------------------
// #9 xi reuses a main effect shared by several terms instead of failing with r(110)
// ---------------------------------------------------------------------------------------------

const XI_SHARED_SCRIPT: &str = r#"
clear all
set obs 12
gen group = mod(_n, 2)
gen area = mod(_n, 3) + 1
gen year = 2000 + mod(_n, 4)
gen double x = _n / 2
capture noisily xi i.group*i.area i.group*i.year
scalar rc_shared = _rc
local d : char _dta[__xi__Vars__To__Drop__]
scalar s_drop_shared = "`d'"
* @OBSERVE
capture noisily xi i.group*i.area i.group*x i.area
scalar rc_shared2 = _rc
local d : char _dta[__xi__Vars__To__Drop__]
scalar s_drop_shared2 = "`d'"
* @OBSERVE
"#;

#[test]
fn w3b_r1_09_xi_shares_main_effects_across_terms() {
    run(&case("w3b_r1_09_xi_shared_main_effect", 4, XI_SHARED_SCRIPT).compare_dataset(true));
}

// ---------------------------------------------------------------------------------------------
// #10 pca loading sign orientation
// ---------------------------------------------------------------------------------------------

const PCA_SIGN_SCRIPT: &str = r#"
clear all
set obs 20
gen double x = _n
gen double y = mod(_n, 6)
gen double z = mod(_n * 7, 11)
gen double w = -x + mod(_n, 3)
gen double v = mod(_n * 3, 5) - x / 4
gen double q = mod(_n * 5, 9)
pca x y
matrix L1 = e(L)
predict double p1a p1b
scalar s1a = p1a[1]
scalar s1b = p1b[1]
pca y x
matrix L2 = e(L)
pca x w
matrix L3 = e(L)
pca x y z
matrix L4 = e(L)
pca z y x
matrix L5 = e(L)
pca x w v
matrix L6 = e(L)
pca y z q v
matrix L7 = e(L)
pca v q y
matrix L8 = e(L)
pca w y
matrix L9 = e(L)
pca z q
matrix L10 = e(L)
pca q z
matrix L11 = e(L)
* @OBSERVE
clear
set obs 8
gen double a = _n
gen double b = cond(mod(_n, 2), _n + 1, _n - 1)
gen double c = ceil(_n / 2)
gen double d = 9 - c
gen double e = cond(mod(_n, 4) < 2, 1, 0)
gen double f = 9 - a
gen double g = 9 - b
pca a b c
matrix T1 = e(L)
pca c a b
matrix T3 = e(L)
pca a b e
matrix T4 = e(L)
pca a g c
matrix T5 = e(L)
pca f b c
matrix T6 = e(L)
pca c d
matrix T7 = e(L)
pca a g
matrix T8 = e(L)
pca e a b
matrix T9 = e(L)
pca f g e
matrix T10 = e(L)
* @OBSERVE
"#;

#[test]
fn w3b_r1_10_pca_loading_sign_orientation() {
    let matrices = [
        "L1", "L2", "L3", "L4", "L5", "L6", "L7", "L8", "L9", "L10", "L11", "T1", "T3", "T4", "T5",
        "T6", "T7", "T8", "T9", "T10",
    ];
    run(&case("w3b_r1_10_pca_sign_orientation", 2, PCA_SIGN_SCRIPT)
        .optional_matrices(matrices)
        .tolerances(1e-7, 1e-6));
}

// ---------------------------------------------------------------------------------------------
// #11 pca collinear / constant columns, e(f) rank, components() validation
// ---------------------------------------------------------------------------------------------

const PCA_RANK_SCRIPT: &str = r#"
clear all
set obs 20
gen double x = _n
gen double y = 2 * x
gen double z = mod(_n * 7, 11)
gen double k = 3
gen double q = mod(_n * 5, 9)
pca x y z
scalar f1 = e(f)
scalar rho1 = e(rho)
scalar tr1 = e(trace)
matrix L1 = e(L)
matrix Ev1 = e(Ev)
capture noisily predict double a1 a2 a3
scalar rc_pred3 = _rc
capture noisily predict double b1 b2
scalar rc_pred2 = _rc
scalar b2v = b2[3]
capture noisily pca x y z, components(3)
scalar rc_c3_rank2 = _rc
scalar f1c = e(f)
capture noisily pca x k z
scalar rc_const = _rc
scalar f2 = e(f)
scalar rho2 = e(rho)
scalar tr2 = e(trace)
scalar N2 = e(N)
matrix L2 = e(L)
matrix Ev2 = e(Ev)
matrix C2 = e(C)
capture noisily predict double c1 c2 c3
scalar rc_pred_const = _rc
capture noisily pca x z, components(0)
scalar rc_c0 = _rc
capture noisily pca x z, components(3)
scalar rc_c3 = _rc
capture noisily pca x z, components(-1)
scalar rc_cneg = _rc
capture noisily pca x z, components(1.5)
scalar rc_cfrac = _rc
capture noisily pca x z, components(2)
scalar rc_c2 = _rc
capture noisily pca x z q, components(2)
scalar rc_c2of3 = _rc
scalar f3 = e(f)
capture noisily pca x z q, comp(4)
scalar rc_c4of3 = _rc
capture noisily pca k x
scalar rc_const2 = _rc
capture noisily pca k x z q
scalar rc_const3 = _rc
scalar f4 = e(f)
matrix L4 = e(L)
matrix Ev4 = e(Ev)
pca x y z, components(1)
scalar rho5 = e(rho)
scalar f5 = e(f)
* @OBSERVE
"#;

#[test]
fn w3b_r1_11_pca_rank_constant_columns_and_components() {
    let matrices = ["L1", "Ev1", "L2", "Ev2", "C2", "L4", "Ev4"];
    run(&case("w3b_r1_11_pca_rank_components", 27, PCA_RANK_SCRIPT)
        .optional_matrices(matrices)
        .tolerances(1e-7, 1e-6));
}

// ---------------------------------------------------------------------------------------------
// #12 pca predict validates every new name before creating any variable
// ---------------------------------------------------------------------------------------------

const PCA_PREDICT_SCRIPT: &str = r#"
clear all
set obs 20
gen double x = _n
gen double y = 2 * x
gen double z = mod(_n * 7, 11)
gen double q = mod(_n * 5, 9)
gen double k = 3
pca x z q
capture noisily predict s s
scalar rc_dup = _rc
capture confirm variable s
scalar rc_s_exists = _rc
gen s2 = 1
capture noisily predict s1 s2
scalar rc_collide = _rc
capture confirm variable s1
scalar rc_s1_exists = _rc
capture noisily predict t1 1bad
scalar rc_badname = _rc
capture confirm variable t1
scalar rc_t1_exists = _rc
capture noisily predict u1 u2 u3 u4
scalar rc_toomany = _rc
capture confirm variable u1
scalar rc_u1_exists = _rc
capture confirm variable u4
scalar rc_u4_exists = _rc
* @OBSERVE
pca x y z
predict double a1 a2 a3
capture confirm variable a3
scalar rc_a3 = _rc
summarize a2
scalar a2n = r(N)
pca x z q, components(2)
predict double w1 w2 w3 w4
capture confirm variable w3
scalar rc_w3 = _rc
capture confirm variable w4
scalar rc_w4 = _rc
pca x k z q
predict double m1
scalar m1v = m1[3]
* @OBSERVE
"#;

#[test]
fn w3b_r1_12_pca_predict_is_atomic() {
    run(&case("w3b_r1_12_pca_predict_atomic", 14, PCA_PREDICT_SCRIPT).tolerances(1e-7, 1e-6));
}

// ---------------------------------------------------------------------------------------------
// #13 esttab noomitted / nobaselevels blank flagged cells (CSV, TeX and text)
// ---------------------------------------------------------------------------------------------

const ESTTAB_SCRIPT: &str = r#"
clear all
set obs 30
gen double x = mod(_n * 7, 11) / 3
gen double z = x
gen byte g = mod(_n, 3) + 1
gen double y = 1 + 0.5 * x + g / 2 + mod(_n * 5, 7) / 4
regress y x z
estimates store m1
regress y z
estimates store m2
esttab m1 m2 using o1.csv, replace noomitted
esttab m1 m2 using o1.tex, replace noomitted
esttab m1 m2 using o2.csv, replace
regress y ibn.g, nocons
estimates store m3
regress y i.g
estimates store m4
esttab m3 m4 using o3.csv, replace nobaselevels
esttab m3 m4 using o3.tex, replace nobaselevels
esttab m3 m4 using o4.csv, replace
esttab m4 m3 using o5.csv, replace nobaselevels
esttab m1 m2 using o6.txt, replace noomitted
* @OBSERVE
"#;

#[test]
fn w3b_r1_13_esttab_noomitted_nobaselevels() {
    let outputs = [
        "o1.csv", "o1.tex", "o2.csv", "o3.csv", "o3.tex", "o4.csv", "o5.csv", "o6.txt",
    ];
    run(
        &case("w3b_r1_13_esttab_noomitted_nobaselevels", 0, ESTTAB_SCRIPT)
            .require_addons(["estout"])
            .capture_output_files(outputs),
    );
}

// ---------------------------------------------------------------------------------------------
// #14 egen evaluates a stochastic expression exactly once
// ---------------------------------------------------------------------------------------------

const EGEN_STOCHASTIC_SCRIPT: &str = r#"
clear all
set seed 12345
set obs 10
egen double m = mean(runiform())
scalar m1 = m[1]
scalar rmean = r(mean)
scalar rN = r(N)
scalar rmin = r(min)
scalar next1 = runiform()
set seed 777
egen double s = sd(rnormal())
scalar s1 = s[1]
scalar rsd = r(sd)
scalar rvar = r(Var)
scalar next2 = runiform()
set seed 999
egen double t = total(runiform()) if _n <= 4
scalar t1 = t[1]
scalar rsum = r(sum)
scalar next3 = runiform()
set seed 4242
egen double c = count(runiform() > .5)
scalar c1 = c[1]
scalar rcN = r(N)
scalar next4 = runiform()
set seed 31
egen double md = median(runiform())
scalar md1 = md[1]
scalar rr1 = r(r1)
scalar next5 = runiform()
set seed 32
egen double mx = max(runiform()) if _n > 20
scalar rmx = r(N)
scalar next6 = runiform()
set seed 34
egen double pc = pctile(runiform()), p(30)
scalar pc1 = pc[1]
scalar rpc = r(r1)
scalar next8 = runiform()
set seed 35
egen double rk = rank(runiform())
scalar rk1 = rk[1]
scalar next9 = runiform()
* @OBSERVE
"#;

#[test]
fn w3b_r1_14_egen_evaluates_stochastic_expressions_once() {
    run(&case("w3b_r1_14_egen_stochastic_once", 25, EGEN_STOCHASTIC_SCRIPT).compare_dataset(true));
}

// ---------------------------------------------------------------------------------------------
// #15 rename group validation and atomicity
// ---------------------------------------------------------------------------------------------

const RENAME_SCRIPT: &str = r#"
clear all
set obs 3
gen x = _n
gen y = 2 * _n
gen z = 3 * _n
gen __rename_tmp_0 = 9
capture noisily rename (x x) (foo bar)
scalar rc_dup_old = _rc
capture noisily rename (x y) (foo foo)
scalar rc_dup_new = _rc
capture noisily rename (x y) (z w)
scalar rc_collide = _rc
capture noisily rename (x y) (1bad w)
scalar rc_badname = _rc
capture noisily rename (x nosuch) (a b)
scalar rc_nosuch = _rc
capture noisily rename (x y) (a)
scalar rc_len = _rc
* @OBSERVE
rename (x y __rename_tmp_0) (y x q)
scalar s_x1 = x[1]
scalar s_y1 = y[1]
scalar s_q1 = q[1]
capture noisily rename (x y) (y y)
scalar rc_dup_new2 = _rc
capture noisily rename (x) (x)
scalar rc_same = _rc
capture noisily rename (x y) (x y)
scalar rc_same2 = _rc
* @OBSERVE
"#;

#[test]
fn w3b_r1_15_rename_group_validation_and_atomicity() {
    run(&case("w3b_r1_15_rename_group_atomic", 12, RENAME_SCRIPT).compare_dataset(true));
}

// ---------------------------------------------------------------------------------------------
// #16 kdensity bandwidth fallback for tied / constant data
// ---------------------------------------------------------------------------------------------

const KDENSITY_SCRIPT: &str = r#"
clear all
set obs 20
gen double x = cond(_n <= 18, 0, 1)
gen double atpoint = (_n - 1) / 19
gen double c = 5
gen double w = cond(_n <= 10, 2, 3)
replace w = 7 in 20
capture noisily kdensity x, at(atpoint) generate(newpt den) nograph
scalar rc_a = _rc
scalar bw_a = r(bwidth)
scalar n_a = r(n)
scalar sc_a = r(scale)
scalar d_a1 = den[1]
scalar d_a5 = den[5]
capture noisily kdensity c, at(atpoint) generate(np2 den2) nograph
scalar rc_b = _rc
scalar bw_b = r(bwidth)
scalar n_b = r(n)
scalar sc_b = r(scale)
capture scalar d_b1 = den2[1]
capture noisily kdensity c, at(atpoint) generate(np3 den3) nograph bwidth(0.5)
scalar rc_c = _rc
scalar bw_c = r(bwidth)
scalar sc_c = r(scale)
capture scalar d_c1 = den3[1]
capture noisily kdensity x, at(atpoint) generate(np4 den4) nograph bwidth(0.3)
scalar rc_d = _rc
scalar bw_d = r(bwidth)
scalar d_d1 = den4[1]
capture noisily kdensity w, at(atpoint) generate(np5 den5) nograph
scalar rc_e = _rc
scalar bw_e = r(bwidth)
scalar d_e1 = den5[20]
* @OBSERVE
"#;

#[test]
fn w3b_r1_16_kdensity_bandwidth_fallback() {
    run(&case("w3b_r1_16_kdensity_bandwidth", 21, KDENSITY_SCRIPT).compare_dataset(true));
}

// ---------------------------------------------------------------------------------------------
// #17 correlate: default varlist skips strings, single-variable r(rho), covariance
// ---------------------------------------------------------------------------------------------

const CORRELATE_SCRIPT: &str = r#"
clear all
set obs 10
gen double x = _n
gen str3 s = "a"
gen double y = mod(_n * 3, 7)
capture noisily correlate
scalar rc_bare = _rc
scalar N_bare = r(N)
scalar rho_bare = r(rho)
matrix C_bare = r(C)
capture noisily correlate x
scalar rc_one = _rc
scalar N_one = r(N)
local rs : r(scalars)
scalar n_rs_one = wordcount("`rs'")
matrix C_one = r(C)
capture noisily correlate x, covariance
scalar rc_cov1 = _rc
scalar var1_cov1 = r(Var_1)
local rs : r(scalars)
scalar n_rs_cov1 = wordcount("`rs'")
matrix C_cov1 = r(C)
capture noisily correlate x y, covariance
scalar rc_cov2 = _rc
scalar rho_cov2 = r(rho)
scalar cov_cov2 = r(cov_12)
scalar v1_cov2 = r(Var_1)
scalar v2_cov2 = r(Var_2)
scalar N_cov2 = r(N)
matrix C_cov2 = r(C)
capture noisily correlate x y s
scalar rc_str = _rc
gen double k = 4
capture noisily correlate k
scalar rc_const1 = _rc
local rs : r(scalars)
scalar n_rs_const1 = wordcount("`rs'")
matrix C_const1 = r(C)
capture noisily correlate x y
scalar rho_xy = r(rho)
scalar cov_xy = r(cov_12)
scalar var1_xy = r(Var_1)
* @OBSERVE
gen double z = mod(_n * 5, 3)
replace z = . in 2
capture noisily correlate s
scalar rc_onlystr = _rc
capture noisily correlate x y z, covariance
scalar rc_cov3 = _rc
scalar cov12 = r(cov_12)
scalar var3 = r(Var_3)
scalar N3 = r(N)
scalar rho3 = r(rho)
matrix C3 = r(C)
local rs : r(scalars)
scalar n_rs3 = wordcount("`rs'")
capture noisily correlate x y, cov
scalar rc_covabbr = _rc
local rs : r(scalars)
scalar n_rs2 = wordcount("`rs'")
capture noisily correlate x
local rs : r(scalars)
scalar n_rs1 = wordcount("`rs'")
capture noisily correlate x if _n > 20
scalar rc_empty = _rc
local rs : r(scalars)
scalar n_rs_empty = wordcount("`rs'")
scalar N_empty = r(N)
correlate k, covariance
scalar v1k = r(Var_1)
local rs : r(scalars)
scalar n_rs_k = wordcount("`rs'")
matrix CK = r(C)
correlate x k
scalar rxk = r(rho)
matrix CXK = r(C)
* @OBSERVE
"#;

#[test]
fn w3b_r1_17_correlate_strings_single_variable_and_covariance() {
    let matrices = [
        "C_bare", "C_one", "C_cov1", "C_cov2", "C_const1", "C3", "CK", "CXK",
    ];
    run(&case(
        "w3b_r1_17_correlate_varlist_covariance",
        37,
        CORRELATE_SCRIPT,
    )
    .optional_matrices(matrices));
}

// ---------------------------------------------------------------------------------------------
// #18 tabstat stats() abbreviations, r(StatTotal) only with save, by() r(Stat#) / r(name#)
// ---------------------------------------------------------------------------------------------

const TABSTAT_SCRIPT: &str = r#"
clear all
set obs 10
gen double x = _n
gen double y = mod(_n * 3, 7)
gen byte g = mod(_n, 2)
capture noisily tabstat x y, stats(mean sd) save
scalar rc_stats = _rc
matrix T1 = r(StatTotal)
capture noisily tabstat x y, s(mean n) save
scalar rc_s = _rc
matrix T2 = r(StatTotal)
capture noisily tabstat x y, st(max) save
scalar rc_st = _rc
matrix T3 = r(StatTotal)
capture noisily tabstat x y, stat(min) save
scalar rc_stat = _rc
matrix T4 = r(StatTotal)
capture noisily tabstat x y, statistics(sum) save
scalar rc_statistics = _rc
matrix T5 = r(StatTotal)
capture noisily tabstat x y, statis(range) save
scalar rc_statis = _rc
matrix T6 = r(StatTotal)
capture noisily tabstat x y, sta(var) save
scalar rc_sta = _rc
matrix T7 = r(StatTotal)
capture noisily tabstat x y, stats(mean)
scalar rc_nosave = _rc
capture matrix T8 = r(StatTotal)
scalar rc_t8 = _rc
local rm : r(matrices)
scalar n_rm = wordcount("`rm'")
* @OBSERVE
capture noisily tabstat x y, by(g) stats(mean) save
scalar rc_by = _rc
local rm : r(matrices)
scalar n_rm_by = wordcount("`rm'")
local rmac : r(macros)
scalar n_rmac_by = wordcount("`rmac'")
scalar s_name1 = "`r(name1)'"
scalar s_name2 = "`r(name2)'"
matrix B1 = r(Stat1)
matrix B2 = r(Stat2)
matrix BT = r(StatTotal)
capture noisily tabstat x y, by(g) stats(mean)
scalar rc_by_nosave = _rc
local rm : r(matrices)
scalar n_rm_by_ns = wordcount("`rm'")
capture matrix B3 = r(Stat1)
scalar rc_b3 = _rc
* @OBSERVE
"#;

#[test]
fn w3b_r1_18_tabstat_stats_abbreviations_save_and_by() {
    let matrices = [
        "T1", "T2", "T3", "T4", "T5", "T6", "T7", "T8", "B1", "B2", "BT", "B3",
    ];
    run(&case("w3b_r1_18_tabstat_save_by", 18, TABSTAT_SCRIPT).optional_matrices(matrices));
}

// ---------------------------------------------------------------------------------------------
// #19 gsort -x, mfirst orders extended missing values
// ---------------------------------------------------------------------------------------------

const GSORT_SCRIPT: &str = r#"
clear all
set obs 9
gen int id = _n
gen double x = .
replace x = 3 in 1
replace x = . in 2
replace x = .a in 3
replace x = 1 in 4
replace x = .z in 5
replace x = .m in 6
replace x = 2 in 7
replace x = 5 in 8
replace x = -4 in 9
gsort -x, mfirst
* @OBSERVE
gsort -x
* @OBSERVE
gsort +x, mfirst
* @OBSERVE
gsort +x
* @OBSERVE
gen str2 s = cond(id == 3, "", substr("abcdefghi", id, 1))
gsort -s
* @OBSERVE
gsort -s, mfirst
* @OBSERVE
gen byte g = mod(id, 2)
gsort +g -id, mfirst
local s : sortedby
scalar s_sorted = "`s'"
* @OBSERVE
gsort g -x id
* @OBSERVE
"#;

#[test]
fn w3b_r1_19_gsort_mfirst_extended_missing_order() {
    run(&case("w3b_r1_19_gsort_mfirst", 1, GSORT_SCRIPT).compare_dataset(true));
}

// ---------------------------------------------------------------------------------------------
// #20 reghdfe scale-invariant convergence and e(ic)
// ---------------------------------------------------------------------------------------------

const REGHDFE_IC_SCRIPT: &str = r#"
clear all
set obs 320
gen double g = mod(13*_n, 43)
gen double h = mod(23*_n + floor(_n/7), 35)
gen double y0 = sin(.7*_n) + cos(5*_n)
gen double x0 = cos(.4*_n)
local i = 0
foreach s in 1e-12 1e-9 1e-6 1e-4 1e-3 1 1e4 1e8 {
    local ++i
    gen double y = `s' * y0
    gen double x = `s' * x0
    reghdfe y x, absorb(g h)
    scalar ic8_`i' = e(ic)
    reghdfe y x, absorb(g h) tolerance(1e-6)
    scalar ic6_`i' = e(ic)
    reghdfe y x, absorb(g h) tolerance(1e-10)
    scalar ic10_`i' = e(ic)
    reghdfe y x, absorb(g h) tolerance(1e-14)
    scalar ic14_`i' = e(ic)
    gen double xm = x0
    reghdfe y xm, absorb(g h) tolerance(1e-14)
    scalar icmix_`i' = e(ic)
    drop y x xm
}
* @OBSERVE
local i = 0
foreach off in 1e2 -1e3 {
    local ++i
    gen double y = `off' + y0
    reghdfe y x0, absorb(g h) tolerance(1e-14)
    scalar o14_`i' = e(ic)
    reghdfe y x0, absorb(g h)
    scalar o8_`i' = e(ic)
    gen double ys = `off' + 1e-4 * y0
    gen double xs = 1e-4 * x0
    reghdfe ys xs, absorb(g h) tolerance(1e-14)
    scalar s14_`i' = e(ic)
    reghdfe ys xs, absorb(g h)
    scalar s8_`i' = e(ic)
    drop y ys xs
}
* @OBSERVE
"#;

/// The loop-generated scalar names of [`REGHDFE_IC_SCRIPT`].
fn reghdfe_ic_scalars() -> Vec<String> {
    let mut out = Vec::new();
    for i in 1..=8 {
        for stem in ["ic8", "ic6", "ic10", "ic14", "icmix"] {
            out.push(scalar_key::scalar(&format!("{stem}_{i}")));
        }
    }
    for i in 1..=2 {
        for stem in ["o14", "o8", "s14", "s8"] {
            out.push(scalar_key::scalar(&format!("{stem}_{i}")));
        }
    }
    out
}

#[test]
fn w3b_r1_20_reghdfe_scale_invariant_iteration_count() {
    let case = DiffCase::workflow("w3b_r1_20_reghdfe_ic_scale", REGHDFE_IC_SCRIPT)
        .require_addons(["reghdfe", "ftools"])
        .optional_scalars(reghdfe_ic_scalars())
        .tolerances(1e-8, 1e-6);
    run(&case);
}

// =============================================================================================
// Milestone W3-B adversarial review #2 (goldens `w3b_r2_*`)
// =============================================================================================

// ---------------------------------------------------------------------------------------------
// #1 sortpreserve restores nothing when a saved sort key no longer exists by name
// ---------------------------------------------------------------------------------------------

const R2_SORTPRESERVE_SCRIPT: &str = r#"
clear all
program define change, sortpreserve
  drop j
  sort id
end
program define dropkey, sortpreserve
  drop j
end
program define renamekey, sortpreserve
  rename j jj
  sort id
end
program define recreate, sortpreserve
  drop j
  gen j = _n
  sort id
end
program define failafter, sortpreserve
  drop j
  sort id
  error 459
end
set obs 12
gen k = ceil(_n/3)
gen j = _n
gen id = 13 - _n
sort k j
capture change
scalar rc1 = _rc
local s : sortedby
scalar s = "`s'"
scalar id1 = id[1]
scalar idlast = id[12]
clear
set obs 12
gen k = ceil(_n/3)
gen j = mod(_n * 5, 7)
gen id = 13 - _n
sort k j
dropkey
local s : sortedby
scalar s_drop = "`s'"
scalar id1_drop = id[1]
scalar id5_drop = id[5]
clear
set obs 12
gen k = ceil(_n/3)
gen j = mod(_n * 5, 7)
gen id = 13 - _n
sort k j
renamekey
local s : sortedby
scalar s_ren = "`s'"
scalar id1_ren = id[1]
scalar id5_ren = id[5]
clear
set obs 12
gen k = ceil(_n/3)
gen j = mod(_n * 5, 7)
gen id = 13 - _n
sort k j
recreate
local s : sortedby
scalar s_rec = "`s'"
scalar id1_rec = id[1]
scalar id5_rec = id[5]
clear
set obs 12
gen k = ceil(_n/3)
gen j = mod(_n * 5, 7)
gen id = 13 - _n
sort k j
capture failafter
scalar rc_fail = _rc
local s : sortedby
scalar s_fail = "`s'"
scalar id1_fail = id[1]
* @OBSERVE
"#;

#[test]
fn w3b_r2_01_sortpreserve_skips_restore_after_key_drop() {
    run(&case(
        "w3b_r2_01_sortpreserve_dropped_key",
        16,
        R2_SORTPRESERVE_SCRIPT,
    )
    .compare_dataset(true));
}

// ---------------------------------------------------------------------------------------------
// #2 a failed xi still owns (and records) the indicators it created before the failure
// ---------------------------------------------------------------------------------------------

const R2_XI_FAILURE_SCRIPT: &str = r#"
clear all
set obs 12
gen g = mod(_n,3)
gen h = mod(_n,2)
capture xi i.g i.noexist
scalar fail = _rc
capture confirm variable _Ig_1
scalar gafterfail = _rc
local d : char _dta[__xi__Vars__To__Drop__]
scalar d1 = "`d'"
xi i.h
capture confirm variable _Ig_1
scalar gafterok = _rc
local d : char _dta[__xi__Vars__To__Drop__]
scalar d2 = "`d'"
capture xi i.g i.h i.noexist
scalar rc3 = _rc
local d : char _dta[__xi__Vars__To__Drop__]
scalar d3 = "`d'"
capture xi i.g*i.noexist
scalar rc4 = _rc
local d : char _dta[__xi__Vars__To__Drop__]
scalar d4 = "`d'"
capture xi i.noexist*i.g
scalar rc5 = _rc
local d : char _dta[__xi__Vars__To__Drop__]
scalar d5 = "`d'"
capture confirm variable _Ig_1
scalar g5 = _rc
capture xi i.g*noexist
scalar rc6 = _rc
local d : char _dta[__xi__Vars__To__Drop__]
scalar d6 = "`d'"
capture xi i.g|noexist
scalar rc7 = _rc
local d : char _dta[__xi__Vars__To__Drop__]
scalar d7 = "`d'"
xi i.g
capture xi, prefix(_Z) i.h i.noexist
scalar rc8 = _rc
local d : char _dta[__xi__Vars__To__Drop__]
scalar d8 = "`d'"
local p : char _dta[__xi__Prefix__]
scalar p8 = "`p'"
gen double y = _n
capture xi: regress y i.g i.noexist
scalar rc9 = _rc
local d : char _dta[__xi__Vars__To__Drop__]
scalar d9 = "`d'"
* @OBSERVE
"#;

#[test]
fn w3b_r2_02_xi_failure_records_created_indicators() {
    run(&case("w3b_r2_02_xi_failure_ownership", 21, R2_XI_FAILURE_SCRIPT).compare_dataset(true));
}

// ---------------------------------------------------------------------------------------------
// #3 xi omit characteristics: float-precision numeric match, r(198) for non-numbers,
// prevalent base for any nonblank char _dta[omit]
// ---------------------------------------------------------------------------------------------

const R2_XI_FLOAT_OMIT_SCRIPT: &str = r#"
clear all
set obs 20
gen float group = mod(_n,3)/10
char group[omit] 0.1
xi i.group
local d : char _dta[__xi__Vars__To__Drop__]
scalar droplist = "`d'"
capture confirm variable _Igroup_1
scalar havefirst = _rc
capture confirm variable _Igroup_2
scalar havesecond = _rc
char group[omit] .1
xi i.group
local d : char _dta[__xi__Vars__To__Drop__]
scalar dot1 = "`d'"
char group[omit] 0.100000001
xi i.group
local d : char _dta[__xi__Vars__To__Drop__]
scalar long1 = "`d'"
char group[omit] 0.2
xi i.group
local d : char _dta[__xi__Vars__To__Drop__]
scalar two = "`d'"
gen double dg = mod(_n,3)/10
char dg[omit] 0.1000000001
xi i.dg
local d : char _dta[__xi__Vars__To__Drop__]
scalar dclose = "`d'"
char dg[omit] 0.10000001
xi i.dg
local d : char _dta[__xi__Vars__To__Drop__]
scalar dfar = "`d'"
gen byte bg = mod(_n,4)
char bg[omit] 2.9999999
xi i.bg
local d : char _dta[__xi__Vars__To__Drop__]
scalar bnear = "`d'"
char bg[omit] 7
xi i.bg
local d : char _dta[__xi__Vars__To__Drop__]
scalar bnone = "`d'"
gen long lg = cond(mod(_n,2), 100001, 5)
char lg[omit] 100001.4
xi i.lg
local d : char _dta[__xi__Vars__To__Drop__]
scalar lnear = "`d'"
* @OBSERVE
"#;

#[test]
fn w3b_r2_03_xi_numeric_omit_matches_in_float_precision() {
    run(&case(
        "w3b_r2_03_xi_float_omit",
        11,
        R2_XI_FLOAT_OMIT_SCRIPT,
    ));
}

const R2_XI_TEXT_OMIT_SCRIPT: &str = r#"
clear all
set obs 10
gen byte group = cond(_n<9,2,1)
label define groupname 1 control 2 treated
label values group groupname
char group[omit] treated
capture xi i.group
scalar invalidrc = _rc
local d : char _dta[__xi__Vars__To__Drop__]
scalar droplist = "`d'"
capture confirm variable _Igroup_2
scalar second = _rc
char group[omit] +2
capture xi i.group
scalar rc_plus = _rc
local d : char _dta[__xi__Vars__To__Drop__]
scalar d_plus = "`d'"
char group[omit] 2e0
capture xi i.group
scalar rc_exp = _rc
local d : char _dta[__xi__Vars__To__Drop__]
scalar d_exp = "`d'"
char group[omit] .
capture xi i.group
scalar rc_dot = _rc
char group[omit] abc
capture xi i.group
scalar rc_abc = _rc
char group[omit] 2 3
capture xi i.group
scalar rc_two = _rc
char group[omit] 0x2
capture xi i.group
scalar rc_hex = _rc
char group[omit] 1+1
capture xi i.group
scalar rc_sum = _rc
char group[omit] treated
capture xi, noomit i.group
scalar rc_noomit = _rc
gen str3 sg = cond(_n<5,"b c","a")
char sg[omit] b c
xi i.sg
local d : char _dta[__xi__Vars__To__Drop__]
scalar d_str = "`d'"
* @OBSERVE
"#;

#[test]
fn w3b_r2_03_xi_nonnumeric_omit_is_invalid() {
    run(&case("w3b_r2_03_xi_text_omit", 14, R2_XI_TEXT_OMIT_SCRIPT));
}

const R2_XI_PREVALENT_SCRIPT: &str = r#"
clear all
set obs 10
gen g = cond(_n <= 2, 1, cond(_n <= 8, 2, 3))
char _dta[omit] p
xi i.g
local d : char _dta[__xi__Vars__To__Drop__]
scalar d_p = "`d'"
char _dta[omit] xprev
xi i.g
local d : char _dta[__xi__Vars__To__Drop__]
scalar d_xprev = "`d'"
char _dta[omit] other
xi i.g
local d : char _dta[__xi__Vars__To__Drop__]
scalar d_other = "`d'"
char _dta[omit] PREVALENT
xi i.g
local d : char _dta[__xi__Vars__To__Drop__]
scalar d_upper = "`d'"
char _dta[omit]
xi i.g
local d : char _dta[__xi__Vars__To__Drop__]
scalar d_none = "`d'"
* @OBSERVE
"#;

#[test]
fn w3b_r2_03_xi_any_dta_omit_selects_prevalent_base() {
    run(&case("w3b_r2_03_xi_prevalent", 5, R2_XI_PREVALENT_SCRIPT));
}

// ---------------------------------------------------------------------------------------------
// #4 pca retains eigenvalues >= mineigen(1e-5), capped by components(); covariance metric
// ---------------------------------------------------------------------------------------------

const R2_PCA_RETAIN_SCRIPT: &str = r#"
clear all
set obs 100
gen double x = _n
gen double y = x + mod(_n,7)/1000
gen double z = sin(_n)
pca x y z
scalar retained = e(f)
predict double score1 score2 score3
capture confirm variable score3
scalar third = _rc
gen double w = cos(3*_n)
gen double y1 = x + 1e-2 * mod(_n,7)
gen double a = cond(mod(_n,2), 1, -1)
gen double b = cond(mod(floor((_n-1)/2),2), 1, -1)
capture pca x y1 z, components(3)
scalar rc_c1 = _rc
scalar f_c1 = e(f)
capture pca x y z, mineigen(0)
scalar rc_m0 = _rc
scalar f_m0 = e(f)
capture pca a b, mineigen(1)
scalar rc_ab1 = _rc
scalar f_ab1 = e(f)
matrix Eab = e(Ev)
capture pca x z w, mineigen(5)
scalar rc_m5 = _rc
scalar f_m5 = e(f)
scalar rho_m5 = e(rho)
capture predict double q1
scalar rc_p5 = _rc
capture pca x y1 z, components(2) mineigen(1)
scalar f_cm = e(f)
capture pca x z w, mineig(0.9)
scalar rc_abbr1 = _rc
capture pca x z w, min(0.9)
scalar rc_abbr3 = _rc
capture pca x z w, mineigen(abc)
scalar rc_bad = _rc
capture pca x z w, mineigen(-1)
scalar rc_neg = _rc
capture pca x z w, covariance components(2)
scalar f_cc = e(f)
scalar rho_cc = e(rho)
capture pca x z w, cov mineigen(0.505)
scalar f_cm2 = e(f)
gen double xt = x * 1e-6
gen double yt = y1 * 1e-6
gen double zt = z * 1e-6
capture pca xt yt zt, cov
scalar f_ct = e(f)
scalar tr_ct = e(trace)
capture pca x y1 z, cov
scalar f_cy1 = e(f)
matrix Ecy1 = e(Ev)
pca x z w, covariance
predict double cs1 cs2 cs3, score
scalar cs1v = cs1[5]
scalar cs3v = cs3[7]
local ct = e(Ctype)
scalar ctype = "`ct'"
scalar trace_cov = e(trace)
matrix CM = e(means)
matrix CC = e(C)
capture matrix CSD = e(sds)
scalar sds_rows = rowsof(CSD)
* @OBSERVE
"#;

#[test]
fn w3b_r2_04_pca_mineigen_components_and_covariance() {
    run(&case("w3b_r2_04_pca_retention", 28, R2_PCA_RETAIN_SCRIPT)
        .optional_matrices(["Eab", "Ecy1", "CM", "CC"]));
}

// ---------------------------------------------------------------------------------------------
// #5 pca predict: a storage type applies to the next name only
// ---------------------------------------------------------------------------------------------

const R2_PCA_TYPES_SCRIPT: &str = r#"
clear all
set obs 16
gen x = _n
gen y = mod(_n,3)
pca x y
capture predict double pc1 double pc2
scalar status = _rc
capture confirm variable pc1
scalar first = _rc
capture confirm variable pc2
scalar second = _rc
unab names : _all
scalar resulting_vars = "`names'"
local t1 : type pc1
local t2 : type pc2
scalar types0 = "`t1' `t2'"
clear
set obs 16
gen x = _n
gen y = mod(_n,3)
gen z = mod(_n*7, 5)
pca x y z
capture predict double a b
scalar rc_1 = _rc
local t1 : type a
local t2 : type b
scalar types1 = "`t1' `t2'"
drop a b
capture predict a double b
local t1 : type a
local t2 : type b
scalar types2 = "`t1' `t2'"
drop a b
capture predict long a int b
scalar rc_3 = _rc
local t1 : type a
local t2 : type b
scalar types3 = "`t1' `t2'"
drop a b
capture predict a double
scalar rc_4 = _rc
unab names : _all
scalar v4 = "`names'"
drop a
capture predict (double a b)
scalar rc_5 = _rc
capture predict str10 a
scalar rc_6 = _rc
capture predict double a double a
scalar rc_7 = _rc
unab names : _all
scalar v7 = "`names'"
capture predict pc*
scalar rc_8 = _rc
unab names : _all
scalar v8 = "`names'"
drop pc*
capture predict double qq*
local t1 : type qq1
local t3 : type qq3
scalar types9 = "`t1' `t3'"
drop qq*
capture predict a b c d
scalar rc_10 = _rc
unab names : _all
scalar v10 = "`names'"
drop a b c
capture predict double
scalar rc_11 = _rc
unab names : _all
scalar v11 = "`names'"
* @OBSERVE
"#;

#[test]
fn w3b_r2_05_pca_predict_per_variable_storage_types() {
    run(&case(
        "w3b_r2_05_pca_predict_types",
        23,
        R2_PCA_TYPES_SCRIPT,
    ));
}

// ---------------------------------------------------------------------------------------------
// #6 reserved destination names are rejected before anything is created or renamed
// ---------------------------------------------------------------------------------------------

const R2_RESERVED_SCRIPT: &str = r#"
clear all
set obs 16
gen x = _n
gen y = mod(_n,3)
pca x y
capture predict double score _N
scalar rc1 = _rc
capture confirm variable score
scalar exists1 = _rc
capture predict _all
scalar p_all = _rc
capture predict _skip
scalar p_skip = _rc
capture predict using
scalar p_using = _rc
capture predict str2046
scalar p_str2046 = _rc
capture predict _pred
scalar p_pred = _rc
clear
set obs 3
gen x = _n
gen y = 2*_n
capture rename (x y) (a _N)
scalar invalidrc = _rc
capture confirm variable a
scalar exists_a = _rc
capture confirm variable x
scalar exists_x = _rc
capture rename x _rc
scalar r_rc = _rc
capture rename x str80
scalar r_str80 = _rc
capture rename x with
scalar r_with = _rc
capture rename y _se
scalar r_se = _rc
capture rename x _all
scalar r_all = _rc
unab vv : _all
scalar vars1 = "`vv'"
clear
set obs 4
gen x = _n
gen y = mod(_n, 3)
capture gen _all = 1
scalar g_all = _rc
capture gen byte = 1
scalar g_byte = _rc
capture gen str01 = 1
scalar g_str01 = _rc
capture gen with = 1
scalar g_with = _rc
capture gen _se = 1
scalar g_se = _rc
capture gen using = 1
scalar g_using = _rc
capture gen _N = 1
scalar g_N = _rc
capture gen str2046 = 1
scalar g_str2046 = _rc
capture gen double double = 1
scalar g_dd = _rc
capture gen strl = 1
scalar g_strl = _rc
capture egen _pi = mean(x)
scalar e_pi = _rc
capture egen double str7 = mean(x)
scalar e_str7 = _rc
capture label define _N 1 "a"
scalar l_N = _rc
capture label define byte 1 "a"
scalar l_byte = _rc
regress y x
capture predict double score other
scalar p_multi = _rc
capture predict double score _N
scalar p_multiN = _rc
capture predict _N
scalar p_N = _rc
capture predict float
scalar p_float = _rc
capture estimates store _cons
scalar es_cons = _rc
unab vv : _all
scalar vars2 = "`vv'"
* @OBSERVE
"#;

#[test]
fn w3b_r2_06_reserved_names_rejected_before_mutation() {
    run(&case("w3b_r2_06_reserved_names", 36, R2_RESERVED_SCRIPT));
}

// ---------------------------------------------------------------------------------------------
// #7 esttab: an estimated and an omitted copy of one regressor are separate rows
// ---------------------------------------------------------------------------------------------

const R2_ESTTAB_DUP_SCRIPT: &str = r#"
clear all
set obs 30
gen double x = _n
gen double y = x + mod(_n,3)
regress y x x
esttab using tab.csv, replace noomitted
esttab using taball.csv, replace
gen double w = mod(_n * 7, 11)
gen double z = x
replace y = x + mod(_n,3) + w / 5
regress y x x
estimates store m1
regress y x z w
estimates store m2
esttab m1 m2 using m.csv, replace
esttab m1 m2 using mn.csv, replace noomitted
esttab m1 m2 using m.tex, replace
esttab m1 m2 using mn.tex, replace noomitted
esttab m1 m2 using mn.txt, replace noomitted
regress y w x w x
esttab using w.csv, replace noomitted
* @OBSERVE
"#;

#[test]
fn w3b_r2_07_esttab_noomitted_keeps_estimated_duplicate() {
    let outputs = [
        "tab.csv",
        "taball.csv",
        "m.csv",
        "mn.csv",
        "m.tex",
        "mn.tex",
        "mn.txt",
        "w.csv",
    ];
    run(
        &case("w3b_r2_07_esttab_duplicate_terms", 0, R2_ESTTAB_DUP_SCRIPT)
            .require_addons(["estout"])
            .capture_output_files(outputs),
    );
}

// ---------------------------------------------------------------------------------------------
// #8 a factor with a single observed level has no base and is omitted (`1o.region`);
// esttab's automatic format prints integers without decimals
// ---------------------------------------------------------------------------------------------

const R2_CONSTANT_FACTOR_SCRIPT: &str = r#"
clear all
set obs 20
gen region = 1
gen treatment = mod(_n,2)
gen y = _n
regress y i.treatment##i.region
esttab using tab.csv, replace noomitted
esttab using tab.tex, replace noomitted
local c : colnames e(b)
scalar c0 = "`c'"
clear
set obs 30
gen g = mod(_n, 3) + 1
gen region = 1
gen double x = mod(_n * 7, 11)
gen double y = _n + x / 3 + g
gen t = mod(_n, 2)
regress y i.region##c.x
local c : colnames e(b)
scalar c5 = "`c'"
regress y i.t##i.region##i.g
local c : colnames e(b)
scalar c6 = "`c'"
regress y i.region#i.g
local c : colnames e(b)
scalar c7 = "`c'"
regress y ib1.region##i.t
local c : colnames e(b)
scalar c8 = "`c'"
regress y ibn.region#i.t
local c : colnames e(b)
scalar c9 = "`c'"
regress y i.region i.g, nocons
local c : colnames e(b)
scalar c10 = "`c'"
logit t i.region x
local c : colnames e(b)
scalar c11 = "`c'"
regress y i.region if g == 1
local c : colnames e(b)
scalar c12 = "`c'"
regress y i.g if g == 2
local c : colnames e(b)
scalar c13 = "`c'"
regress y ib(last).region
local c : colnames e(b)
scalar c14 = "`c'"
regress y ib(freq).region
local c : colnames e(b)
scalar c15 = "`c'"
* @OBSERVE
"#;

#[test]
fn w3b_r2_08_single_level_factor_has_no_base() {
    run(
        &case("w3b_r2_08_constant_factor", 12, R2_CONSTANT_FACTOR_SCRIPT)
            .require_addons(["estout"])
            .capture_output_files(["tab.csv", "tab.tex"]),
    );
}

const R2_ESTTAB_FORMAT_SCRIPT: &str = r#"
clear all
set obs 30
gen y = _n
gen x = mod(_n, 3)
regress y x
matrix b = (9999999999, 1e10, 12345678901, 1e11, 1e12, 1e13, 123456789012345, 999999999.5, 123456789.5, 12345678.9, 99999999.5, -1e10, -2e9, 1e9, 4e9, 4294967296, 2147483647, -12345678.9, 2e-5, 3e-7, 0.000123456, 1, -1, 11, 0.5)
matrix V = I(25)
matrix colnames b = a0 a1 a2 a3 a4 a5 a6 a7 a8 a9 a10 a11 a12 a13 a14 a15 a16 a17 a18 a19 a20 a21 a22 a23 a24
matrix colnames V = a0 a1 a2 a3 a4 a5 a6 a7 a8 a9 a10 a11 a12 a13 a14 a15 a16 a17 a18 a19 a20 a21 a22 a23 a24
matrix rownames V = a0 a1 a2 a3 a4 a5 a6 a7 a8 a9 a10 a11 a12 a13 a14 a15 a16 a17 a18 a19 a20 a21 a22 a23 a24
ereturn post b V
esttab using a.csv, replace
esttab using b.csv, replace se
esttab using a.tex, replace
matrix b = (1e7, -1e7, 99999999, 99999999.995, 1e8, -99999999, 12345678.9, -1234567.8, 123456.789, 5e7)
matrix V = I(10)
matrix colnames b = t0 t1 t2 t3 t4 t5 t6 t7 t8 t9
matrix colnames V = t0 t1 t2 t3 t4 t5 t6 t7 t8 t9
matrix rownames V = t0 t1 t2 t3 t4 t5 t6 t7 t8 t9
ereturn post b V
esttab using c.csv, replace
* @OBSERVE
"#;

#[test]
fn w3b_r2_08_esttab_automatic_and_fixed_formats() {
    run(
        &case("w3b_r2_08_esttab_formats", 0, R2_ESTTAB_FORMAT_SCRIPT)
            .require_addons(["estout"])
            .capture_output_files(["a.csv", "b.csv", "a.tex", "c.csv"]),
    );
}

// ---------------------------------------------------------------------------------------------
// #9 filtered stochastic egen: statistics draw over the `in` range, median/pctile over
// the selected observations only
// ---------------------------------------------------------------------------------------------

const R2_EGEN_DRAWS_SCRIPT: &str = r#"
clear all
set obs 18
gen group = mod(_n,3)
set seed 666
egen double q = median(runiform()) if group == 1
scalar median_val = q[1]
scalar returned = r(r1)
scalar nextval = runiform()
set seed 666
egen double m1 = mean(runiform()) if group == 1
scalar v_m1 = m1[1]
scalar n_m1 = runiform()
set seed 666
egen double m2 = mean(runiform()) in 4/9
scalar v_m2 = m2[4]
scalar n_m2 = runiform()
set seed 666
egen double m3 = mean(runiform()) if group == 1 in 4/12
scalar v_m3 = m3[4]
scalar n_m3 = runiform()
set seed 666
egen double t1 = total(runiform()) if group == 2 in 2/10
scalar v_t1 = t1[2]
scalar r_t1 = r(sum)
scalar n_t1 = runiform()
set seed 666
egen double s1 = sd(runiform()) if group == 0
scalar v_s1 = s1[3]
scalar n_s1 = runiform()
set seed 666
egen double c1 = count(runiform()) in 5/8
scalar v_c1 = c1[5]
scalar n_c1 = runiform()
set seed 666
egen double md = median(runiform()) if group == 1 in 4/12
scalar v_md = md[4]
scalar n_md = runiform()
set seed 666
egen double pc = pctile(runiform()) in 3/9, p(25)
scalar v_pc = pc[3]
scalar r_pc = r(r1)
scalar n_pc = runiform()
* @OBSERVE
"#;

#[test]
fn w3b_r2_09_egen_filtered_stochastic_draws() {
    run(&case("w3b_r2_09_egen_filtered_draws", 21, R2_EGEN_DRAWS_SCRIPT).compare_dataset(true));
}

// ---------------------------------------------------------------------------------------------
// #10 kdensity of a constant decimal: zero bandwidth, zero density, missing r(scale)
// ---------------------------------------------------------------------------------------------

const R2_KDENSITY_CONSTANT_SCRIPT: &str = r#"
clear all
set obs 20
gen double x = 0.1
kdensity x, at(x) generate(pt den) nograph
scalar bw = r(bwidth)
scalar first = den[1]
scalar scale = r(scale)
gen double third = 1/3
kdensity third, at(third) generate(pt3 den3) nograph
scalar bw3 = r(bwidth)
scalar first3 = den3[1]
scalar scale3 = r(scale)
gen double big = 1e9
kdensity big, at(big) generate(ptb denb) nograph
scalar bwb = r(bwidth)
scalar firstb = denb[1]
gen double odd = 123456.789
kdensity odd, at(odd) generate(pto deno) nograph
scalar bwo = r(bwidth)
scalar firsto = deno[1]
* @OBSERVE
"#;

#[test]
fn w3b_r2_10_kdensity_constant_decimal_has_zero_bandwidth() {
    run(&case(
        "w3b_r2_10_kdensity_constant",
        10,
        R2_KDENSITY_CONSTANT_SCRIPT,
    )
    .tolerances(1e-8, 1e-9));
}

// ---------------------------------------------------------------------------------------------
// #11 correlate needs two complete observations: r(2001), r(N) = 0
// ---------------------------------------------------------------------------------------------

const R2_CORRELATE_ONE_SCRIPT: &str = r#"
clear all
set obs 5
gen x = _n
gen y = 2*_n
capture correlate x y in 1, covariance
scalar rc1 = _rc
scalar N1 = r(N)
scalar v1 = r(Var_1)
capture matrix T = r(C)
scalar matrc = _rc
capture scalar cell = T[1,1]
capture correlate x y in 1
scalar rc2 = _rc
scalar N2 = r(N)
scalar rho2 = r(rho)
capture correlate x in 1, covariance
scalar rc3 = _rc
gen z = mod(_n, 4)
capture correlate x y z in 1
scalar rc4 = _rc
capture correlate x y if x > 10
scalar rc5 = _rc
scalar N5 = r(N)
correlate x z
capture correlate x y in 1
scalar rc6 = _rc
matrix C6 = r(C)
scalar c6 = C6[1,2]
tabstat x, save
capture correlate x y in 1
scalar rc7 = _rc
capture matrix C7 = r(C)
scalar rc7m = _rc
correlate x z in 1/2
scalar rho8 = r(rho)
scalar N8 = r(N)
* @OBSERVE
"#;

#[test]
fn w3b_r2_11_correlate_single_observation_is_r2001() {
    run(&case(
        "w3b_r2_11_correlate_one_obs",
        18,
        R2_CORRELATE_ONE_SCRIPT,
    ));
}

// ---------------------------------------------------------------------------------------------
// #12 / #13 tabstat by(): StatTotal leaves out missing groups unless `missing`; r(name#)
// carries value labels
// ---------------------------------------------------------------------------------------------

const R2_TABSTAT_GROUPS_SCRIPT: &str = r#"
clear all
set obs 5
gen x = _n
gen g = cond(_n<3,1,cond(_n<5,2,.))
label define gr 1 "treated" 2 "control"
label values g gr
tabstat x, by(g) stats(n sum) save
scalar first = "`r(name1)'"
scalar second = "`r(name2)'"
matrix T = r(StatTotal)
scalar n = T[1,1]
scalar sumx = T[2,1]
* @OBSERVE
"#;

#[test]
fn w3b_r2_12_tabstat_by_total_and_labelled_names() {
    run(&case(
        "w3b_r2_12_tabstat_by_groups",
        4,
        R2_TABSTAT_GROUPS_SCRIPT,
    ));
}

const R2_TABSTAT_MISSING_SCRIPT: &str = r#"
clear all
set obs 6
gen x = _n
gen z = mod(_n, 4)
replace z = . in 3
gen g = cond(_n<3,1,cond(_n<5,2,.))
replace g = .b in 6
label define gr 1 "treated arm" 2 "a very long label text exceeding sixteen characters"
label values g gr
tabstat x z, by(g) stats(n sum mean) save
scalar t1 = "`r(name1)'"
scalar t2 = "`r(name2)'"
scalar t3 = "`r(name3)'"
matrix T = r(StatTotal)
matrix S1 = r(Stat1)
tabstat x z, by(g) stats(n sum) save missing
scalar u3 = "`r(name3)'"
scalar u4 = "`r(name4)'"
matrix U = r(StatTotal)
matrix U3 = r(Stat3)
matrix U4 = r(Stat4)
tabstat x if g < ., by(g) stats(n) save missing
matrix V = r(StatTotal)
gen str4 sg = cond(_n<3,"b",cond(_n<5,"a",""))
tabstat x, by(sg) stats(n sum) save
scalar s1 = "`r(name1)'"
scalar s3 = "`r(name3)'"
matrix W = r(StatTotal)
tabstat x, by(sg) stats(n sum) save missing
scalar m1 = "`r(name1)'"
matrix W1 = r(Stat1)
gen g2 = cond(_n<3,1.5,2)
tabstat x, by(g2) stats(n) save
scalar f1 = "`r(name1)'"
capture tabstat x, by(g) stats(n) save nolabel
scalar rc_nolabel = _rc
scalar nl1 = "`r(name1)'"
* @OBSERVE
"#;

#[test]
fn w3b_r2_13_tabstat_missing_groups_and_names() {
    run(&case(
        "w3b_r2_13_tabstat_missing_groups",
        11,
        R2_TABSTAT_MISSING_SCRIPT,
    )
    .optional_matrices(["T", "S1", "U", "U3", "U4", "V", "W", "W1"]));
}

// =============================================================================
// Findings (#1–#2): PCA metric conflicts & predict default storage type
// =============================================================================

const R3_PCA_METRIC_CONFLICT_SCRIPT: &str = r#"
clear all
set obs 20
gen double x = _n
gen double y = mod(_n, 6) + _n/3
capture pca x y, covariance correlation
scalar rc_cov_cor = _rc
capture pca x y, correlation covariance
scalar rc_cor_cov = _rc
capture pca x y, covariance covariance
scalar rc_cov_cov = _rc
capture pca x y, correlation correlation
scalar rc_cor_cor = _rc
pca x y, covariance
scalar f_cov = e(f)
pca x y, correlation
scalar f_cor = e(f)
* @OBSERVE
"#;

#[test]
fn w3b_r3_01_pca_conflicting_or_duplicate_metrics_rc198() {
    run(&case(
        "w3b_r3_01_pca_metric_conflict",
        6,
        R3_PCA_METRIC_CONFLICT_SCRIPT,
    ));
}

const R3_PCA_PREDICT_DEFAULT_TYPE_SCRIPT: &str = r#"
clear all
set obs 20
gen double x = _n
gen double y = mod(_n, 6)
set type double
qui pca x y
predict double pc1 pc2
local t_pc1 : type pc1
local t_pc2 : type pc2
scalar ty_pc1 = "`t_pc1'"
scalar ty_pc2 = "`t_pc2'"
scalar v_pc1_1 = pc1[1]
scalar v_pc2_1 = pc2[1]
predict float f1 f2
local t_f1 : type f1
local t_f2 : type f2
scalar ty_f1 = "`t_f1'"
scalar ty_f2 = "`t_f2'"
predict s*
local t_s1 : type s1
local t_s2 : type s2
scalar ty_s1 = "`t_s1'"
scalar ty_s2 = "`t_s2'"
set type float
predict double d1 d2
local t_d1 : type d1
local t_d2 : type d2
scalar ty_d1 = "`t_d1'"
scalar ty_d2 = "`t_d2'"
* @OBSERVE
"#;

#[test]
fn w3b_r3_02_pca_predict_honors_session_default_numeric_type() {
    run(&case(
        "w3b_r3_02_pca_predict_default_type",
        10,
        R3_PCA_PREDICT_DEFAULT_TYPE_SCRIPT,
    )
    .compare_dataset(true));
}

#[test]
fn script_scalars_collects_plain_and_captured_definitions() {
    let keys = script_scalars("scalar a = 1\n  capture scalar b = 2\nscalar a = 3\nlocal c = 4\n");
    assert_eq!(keys, vec![scalar_key::scalar("a"), scalar_key::scalar("b")]);
}

#[test]
fn script_scalars_takes_only_names() {
    let keys = script_scalars(
        "scalar = 1\nscalar 1a = 1\nscalar r`i' = 1\nscalar define c = 1\nscalar drop d\n\
         quietly scalar e = 1\n* scalar f = 1\nscalar _g1 = 1\nscalar H=1\n",
    );
    assert_eq!(
        keys,
        vec![scalar_key::scalar("_g1"), scalar_key::scalar("H")]
    );
}
