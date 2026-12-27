//! Clean-room synthetic differential parity tests:
//!
//! 1. `runtime::expr_ext::eval_ext_function` matrix scalar functions (`rowsof()`, `colsof()`,
//!    `el()`, `rownumb()`, `colnumb()`, `trace()`, `det()`, `issymmetric()`, `matmissing()`,
//!    `mreldif()`): string-named matrix resolution, direct `e()` / `r()` resolution in
//!    non-rewritten contexts (`while`, `_assert`, nested `el()`, `gen`), scalar/variable/matrix
//!    precedence, stripe & factor-canonical/abbreviation matching, extended-missing preservation,
//!    and exact StataNow/SE 19.5 return codes (`r(109)`, `r(111)`, `r(198)`).
//! 2. `runtime::ado_spine::exec_tab_object` & `lookup_class_macro` for Stata table/display
//!    classes (`._tab`, `._b_table`, `._b_diparm`): constructor variants (`.new`, bare, `.copy`,
//!    `.Global.*`, glued `=`, `==`, `()`), dot/space/space-dot method dispatch, option and
//!    argument validation (`r(7)`, `r(101)`, `r(111)`, `r(120)`, `r(198)`, `r(301)`, `r(4018)`,
//!    `r(4020)`, `r(4023)`), exact `r()` clearing/preservation, `width_of_table`, and tempname
//!    frame-exit cleanup.
//! 3. Dynamic Stata class arrays (`.a = {}`, `.a = {...}`, `Arrpush`, `Arrpop`, `Arrdropall`,
//!    `.a[i] = val`, `.a[i].Arrdropel`, `.c = .a` copy, and macro expansions `` `.a.arrnels' ``,
//!    `` `.a[i]' ``, `` `.a.arrindexof' ``, `` `.a.classname' `` across subprograms and loops).
//!
//! All scripts are clean-room synthetic probes observing only scalars, matrices, and return codes.

use std::sync::{Mutex, MutexGuard};

use rustata_stata_test::{DiffCase, GoldenStore, live_engine_lock, run_case_from_env, scalar_key};

static ENGINE_LOCK: Mutex<()> = Mutex::new(());

fn engine_lock() -> Option<MutexGuard<'static, ()>> {
    live_engine_lock(&ENGINE_LOCK)
}

fn run(case: &DiffCase) {
    run_case_from_env(case, &GoldenStore::workspace_default())
        .unwrap_or_else(|e| panic!("wave2g parity failed for {}: {e:?}", case.case_id));
}

fn scalars(names: &[&str]) -> Vec<String> {
    names.iter().map(|n| scalar_key::scalar(n)).collect()
}

#[test]
fn wave2g_m1_expr_ext_matrix_functions_parity() {
    let _guard = engine_lock();
    let script = r#"
clear all
set obs 6
gen double x = _n
gen double y = 2 * x + mod(_n, 3)
gen str10 mname = "M"
gen double vsboth = 1
scalar vsboth = "M"
scalar only_sca = 42
scalar str_sca = "M"
scalar str_sca_no = "NOPE"
gen str10 vboth = "S"
matrix vboth = (1, 2, 3 \ 4, 5, 6)

matrix M = (1, 2, 3 \ 4, 5, 6)
matrix S = (2, 1 \ 1, 3)
matrix A = (1, 2 \ 3, 4)
matrix MM = (1, .a \ 2, 3)
matrix MD = (.a, 1 \ 2, 3)
matrix SM1 = (1, .a \ .a, 2)
matrix SM2 = (1, .a \ .b, 2)
matrix Sing = (1, 2 \ 2, 4)
matrix N3 = (0, 1, 2 \ 1, 0, 3 \ 4, 5, 6)
matrix M1 = (7)
matrix OneMiss = (.)
matrix AlmostSym = (1, 2 \ 2 + 1e-12, 3)
matrix rownames M = eq1:longrow eq2:otherrow
matrix colnames M = 0b.g 1.g longcol1

quietly regress y x

* Post a 1x1 e() matrix + scalar + macros, and an r() matrix + scalar + macro
capture program drop post_both
program define post_both, eclass
    tempname b V m1
    matrix `b' = (1.5, 0.5)
    matrix colnames `b' = x _cons
    matrix `V' = (0.25, 0 \ 0, 0.1)
    matrix rownames `V' = x _cons
    matrix colnames `V' = x _cons
    matrix `m1' = (9)
    ereturn post `b' `V'
    ereturn matrix one = `m1'
    ereturn scalar sca = 9
    ereturn local mac = "M"
    ereturn local mac_no = "NO_SUCH"
end

capture program drop ret_both
program define ret_both, rclass
    tempname R
    matrix `R' = (1, 2 \ 3, 4 \ 5, 6)
    return matrix R = `R'
    return scalar s = 5
    return local loc = "M"
end

post_both
ret_both

* 1. String-named matrix resolution (rowsof / colsof / el / trace / det / issymmetric / matmissing)
scalar r_str_M = rowsof("M")
scalar c_str_M = colsof("M")
local concat_cnt = 0
while (`concat_cnt' < rowsof("M" + "")) {
    local ++concat_cnt
}
scalar r_str_concat_while = `concat_cnt'
scalar r_str_sub = rowsof(substr("MM", 1, 1))
scalar r_str_cond = rowsof(cond(1, "M", "S"))
scalar r_str_up = rowsof(upper("m"))
scalar r_str_lo = missing(rowsof(lower("m")))
scalar r_str_nosuch = missing(rowsof("NO_SUCH"))
scalar r_str_empty = missing(rowsof(""))
scalar r_str_spaces = missing(rowsof(" M "))
scalar r_str_eb = missing(rowsof("e(b)"))
scalar r_str_rtab = missing(rowsof("r(R)"))
scalar r_str_sca = rowsof(str_sca)
scalar r_str_sca_no = missing(rowsof(str_sca_no))
scalar r_e_mac = rowsof(e(mac))
scalar r_e_mac_no = missing(rowsof(e(mac_no)))
scalar r_r_loc = rowsof(r(loc))

* 2. Direct e()/r() resolution inside non-rewritten contexts (while, _assert, nested el, gen)
local cnt = 0
while (`cnt' < colsof(e(b))) {
    local ++cnt
}
scalar while_colsof_eb = `cnt'

local rcnt = 0
while (`rcnt' < rowsof(r(R))) {
    local ++rcnt
}
scalar while_rowsof_rR = `rcnt'

capture _assert rowsof(e(b)) == 1 & colsof(e(b)) == 2 & rowsof(e(one)) == 1 & rowsof(r(R)) == 3
scalar rc_assert_mat = _rc

scalar el_nested_eb = el(M, rowsof(e(b)), colsof(e(b)))
scalar el_nested_str = el("M", rowsof("M"), colsof("M"))
scalar el_str_trunc = el("M", 1.9, 2.9)
scalar el_str_oob = missing(el("M", 9, 9))
scalar el_str_zero = missing(el("M", 0, 1))
scalar el_str_neg = missing(el("M", -1, 1))
scalar el_str_miss_idx = missing(el("M", ., 1))
scalar el_str_nosuch = missing(el("NO_SUCH", 1, 1))
scalar el_str_extmiss = (el("MM", 1, 2) == .a)

gen double g_str = rowsof("M")
scalar gen_rowsof_str = g_str[1]

* 3. Variable / scalar / matrix precedence & dataset-var rejection (r(111))
scalar prec_vboth = colsof(vboth)
scalar prec_vsboth = rowsof(vsboth)
local vs_cnt = 0
while (`vs_cnt' < rowsof(str_sca + "")) {
    local ++vs_cnt
}
scalar prec_strsca_concat_while = `vs_cnt'
scalar prec_scalar_vsboth = rowsof(scalar(vsboth))

capture local v = rowsof(x)
scalar rc_only_var = _rc
capture local v = rowsof(mname)
scalar rc_str_var = _rc
capture local v = rowsof(substr(mname, 1, 1))
scalar rc_str_var_fn = _rc
capture local v = rowsof(mname[1])
scalar rc_str_var_sub = _rc

* 4. Type-mismatch (r(109)) and arity (r(198)) error contracts
capture local v = rowsof(e(no_such))
scalar rc_r_enosuch = _rc
capture local v = colsof(r(no_such))
scalar rc_c_rnosuch = _rc
capture local v = rowsof(e(sca))
scalar rc_r_esca = _rc
capture local v = rowsof(r(s))
scalar rc_r_rs = _rc
capture local v = rowsof(only_sca)
scalar rc_r_onlysca = _rc
capture local v = rowsof(999)
scalar rc_r_num = _rc
capture local v = rowsof(_pi)
scalar rc_r_pi = _rc
capture local v = rowsof(_rc)
scalar rc_r_rc = _rc
capture local v = rowsof(_n)
scalar rc_r_n = _rc
capture local v = rowsof(_N)
scalar rc_r_N = _rc
capture local v = el("NO_SUCH", "1", 1)
scalar rc_el_stri = _rc
capture local v = el("M", 1, "1")
scalar rc_el_strj = _rc
capture local v = rownumb("NO_SUCH", 1)
scalar rc_rn_num = _rc
capture local v = colnumb("M", 1)
scalar rc_cn_num = _rc
capture local v = mreldif("S", "S")
scalar rc_mrel_str = _rc
capture local v = mreldif(e(no_such), e(b))
scalar rc_mrel_enosuch = _rc
capture local v = rowsof()
scalar rc_r_0arg = _rc
capture local v = rowsof("M", 1)
scalar rc_r_2arg = _rc
capture local v = el("M", 1)
scalar rc_el_2arg = _rc
capture local v = rownumb("M")
scalar rc_rn_1arg = _rc
capture local v = colnumb("M", "0b.g", "1.g")
scalar rc_cn_3arg = _rc

* 5. rownumb / colnumb stripe matching (exact, eq:, :nm, factor canonical, unique abbrev)
scalar rn_exact = rownumb("M", "eq2:otherrow")
scalar rn_bare = rownumb("M", "otherrow")
scalar rn_eq_only = rownumb("M", "eq2:")
scalar rn_eq_miss = missing(rownumb("M", "eq9:"))
scalar rn_wrong_eq = missing(rownumb("M", "eq1:otherrow"))
scalar rn_empty = rownumb("M", "")
scalar rn_abbrev = rownumb("M", "longr")
scalar cn_factor_exact = colnumb("M", "0b.g")
scalar cn_factor_canon = colnumb("M", "0.g")
scalar cn_abbrev = colnumb("M", "longc")
scalar cn_nosuch = missing(colnumb("NO_SUCH", "0.g"))

* 6. trace, det, issymmetric, matmissing, mreldif on strings & e()
scalar tr_S = trace("S")
scalar tr_MM = trace("MM")
scalar tr_MD = missing(trace("MD"))
scalar tr_NS = missing(trace("M"))
scalar tr_no = missing(trace("NO_SUCH"))

scalar det_S = det("S")
scalar det_A = det("A")
scalar det_Sing = det("Sing")
scalar det_N3 = det("N3")
scalar det_M1 = det("M1")
scalar det_MD = missing(det("MD"))
scalar det_NS = missing(det("M"))
scalar det_no = missing(det("NO_SUCH"))

scalar sym_S = issymmetric("S")
scalar sym_M = issymmetric("M")
scalar sym_SM1 = issymmetric("SM1")
scalar sym_SM2 = issymmetric("SM2")
scalar sym_almost = issymmetric("AlmostSym")
scalar sym_1m = issymmetric("OneMiss")
scalar sym_no = missing(issymmetric("NO_SUCH"))

scalar mm_M = matmissing("M")
scalar mm_MM = matmissing("MM")
scalar mm_no = missing(matmissing("NO_SUCH"))

local mrel_eq = 0
while (`mrel_eq' == 0 & abs(mreldif(e(V), e(V))) < 1e-12) {
    local mrel_eq = 1
}
scalar while_mrel_eq = `mrel_eq'
local mrel_nc = 0
while (`mrel_nc' == 0 & missing(mreldif(e(b), e(V)))) {
    local mrel_nc = 1
}
scalar while_mrel_nonconf = `mrel_nc'

* 7. Bare matrix names in while / nested calls / tempname (no same-named var or scalar)
matrix BareM = (1, 2, 3 \ 4, 5, 6)
matrix colnames BareM = a b c
matrix rownames BareM = r1 r2
local k_bm = 0
while `k_bm' < rowsof(BareM) {
    local ++k_bm
}
scalar while_bare_rowsof = `k_bm'
local kc_bm = 0
while `kc_bm' < colsof(BareM) {
    local ++kc_bm
}
scalar while_bare_colsof = `kc_bm'
scalar nested_bare_el_cn = el(BareM, 1, colnumb(BareM, "b"))
local hit_nested = 0
while (`hit_nested' == 0 & el(BareM, 1, colnumb(BareM, "b")) == 2) {
    local hit_nested = 1
}
scalar while_bare_nested = `hit_nested'
local hit_el_rc = 0
while (`hit_el_rc' == 0 & el(BareM, rowsof(BareM), colsof(BareM)) == 6) {
    local hit_el_rc = 1
}
scalar while_bare_el_rc = `hit_el_rc'
tempname TM
matrix `TM' = (10, 20 \ 30, 40 \ 50, 60)
local k_tm = 0
while `k_tm' < rowsof(`TM') {
    local ++k_tm
}
scalar while_temp_rowsof = `k_tm'
local hit_tm_el = 0
while (`hit_tm_el' == 0 & el(`TM', 2, 1) == 30) {
    local hit_tm_el = 1
}
scalar while_temp_el = `hit_tm_el'
local hit_bare_sq = 0
while (`hit_bare_sq' == 0 & trace(S) == 5 & abs(det(S) - 5) < 1e-12 & issymmetric(S) == 1 & matmissing(S) == 0 & mreldif(BareM, BareM) == 0) {
    local hit_bare_sq = 1
}
scalar while_bare_sq_fns = `hit_bare_sq'
capture {
    while rowsof(BareM + BareM) > 0 {
        continue, break
    }
}
scalar rc_while_mat_op = _rc
capture {
    while rowsof(BareM, 2) > 0 {
        continue, break
    }
}
scalar rc_while_bare_arity = _rc
capture {
    while mreldif(NO_SUCH, BareM) == 0 {
        continue, break
    }
}
scalar rc_while_mrel_nosuch = _rc

* 8. Dataset string-var vs numeric-var arguments to el()/rownumb()/colnumb()
gen str10 sv_bm = "BareM"
replace sv_bm = "M" in 2
gen double x_ridx = _n
scalar el_strvar_s = el(sv_bm, 1, 2)
local hit_sv_concat = 0
while (`hit_sv_concat' == 0 & el(sv_bm + "", 2, 3) == 6) {
    local hit_sv_concat = 1
}
scalar el_strvar_concat = `hit_sv_concat'
scalar cn_strvar = colnumb(sv_bm, "b")
scalar rn_strvar = rownumb(sv_bm, "r2")
capture scalar _bad = el(x, 1, 1)
scalar rc_el_numvar = _rc
capture scalar _bad = colnumb(x, "b")
scalar rc_cn_numvar = _rc
gen double z_el_row = el(sv_bm, x_ridx, 1)
scalar gen_el_row1 = z_el_row[1]
scalar gen_el_row2 = z_el_row[2]

* 9. Canonical stripe matching for colnumb()/rownumb() (TS, factor, interaction, whitespace)
preserve
clear
set obs 20
gen double t = _n
tsset t
gen double x = mod(_n, 5) + 1
gen double z = mod(_n, 7) + 2
gen int g = mod(_n, 3)
gen double y = 1 + 2 * L.x + 3 * z + 0.5 * x * z + g + sin(_n)
quietly regress y L.x z i.g c.x#c.z
matrix B_fv = e(b)
scalar fv_el_cx_miss = missing(el(e(b), 1, colnumb(e(b), "c.x")))
scalar fv_el_1bg_miss = missing(el(e(b), 1, colnumb(e(b), "1b.g")))
scalar fv_el_lx = el(e(b), 1, colnumb(e(b), "l.x"))
scalar fv_el_l1x = el(e(b), 1, colnumb(e(b), "L1.x"))
scalar fv_B_czcx = colnumb("B_fv", "c.z#c.x")
scalar fv_B_1_miss = missing(colnumb("B_fv", "1"))
scalar fv_B_c_miss = missing(colnumb("B_fv", "c"))
scalar fv_B_leadsp = colnumb("B_fv", " z")
scalar fv_B_trailsp_miss = missing(colnumb("B_fv", "z "))
scalar fv_B_sp3 = colnumb("B_fv", "   ")
restore

* @OBSERVE
"#;

    let case =
        DiffCase::new("wave2g_m1_expr_ext_matrix_functions", script).require_scalars(scalars(&[
            "r_str_M",
            "c_str_M",
            "r_str_concat_while",
            "r_str_sub",
            "r_str_cond",
            "r_str_up",
            "r_str_lo",
            "r_str_nosuch",
            "r_str_empty",
            "r_str_spaces",
            "r_str_eb",
            "r_str_rtab",
            "r_str_sca",
            "r_str_sca_no",
            "r_e_mac",
            "r_e_mac_no",
            "r_r_loc",
            "while_colsof_eb",
            "while_rowsof_rR",
            "rc_assert_mat",
            "el_nested_eb",
            "el_nested_str",
            "el_str_trunc",
            "el_str_oob",
            "el_str_zero",
            "el_str_neg",
            "el_str_miss_idx",
            "el_str_nosuch",
            "el_str_extmiss",
            "gen_rowsof_str",
            "prec_vboth",
            "prec_vsboth",
            "prec_strsca_concat_while",
            "prec_scalar_vsboth",
            "rc_only_var",
            "rc_str_var",
            "rc_str_var_fn",
            "rc_str_var_sub",
            "rc_r_enosuch",
            "rc_c_rnosuch",
            "rc_r_esca",
            "rc_r_rs",
            "rc_r_onlysca",
            "rc_r_num",
            "rc_r_pi",
            "rc_r_rc",
            "rc_r_n",
            "rc_r_N",
            "rc_el_stri",
            "rc_el_strj",
            "rc_rn_num",
            "rc_cn_num",
            "rc_mrel_str",
            "rc_mrel_enosuch",
            "rc_r_0arg",
            "rc_r_2arg",
            "rc_el_2arg",
            "rc_rn_1arg",
            "rc_cn_3arg",
            "rn_exact",
            "rn_bare",
            "rn_eq_only",
            "rn_eq_miss",
            "rn_wrong_eq",
            "rn_empty",
            "rn_abbrev",
            "cn_factor_exact",
            "cn_factor_canon",
            "cn_abbrev",
            "cn_nosuch",
            "tr_S",
            "tr_MM",
            "tr_MD",
            "tr_NS",
            "tr_no",
            "det_S",
            "det_A",
            "det_Sing",
            "det_N3",
            "det_M1",
            "det_MD",
            "det_NS",
            "det_no",
            "sym_S",
            "sym_M",
            "sym_SM1",
            "sym_SM2",
            "sym_almost",
            "sym_1m",
            "sym_no",
            "mm_M",
            "mm_MM",
            "mm_no",
            "while_mrel_eq",
            "while_mrel_nonconf",
            "while_bare_rowsof",
            "while_bare_colsof",
            "nested_bare_el_cn",
            "while_bare_nested",
            "while_bare_el_rc",
            "while_temp_rowsof",
            "while_temp_el",
            "while_bare_sq_fns",
            "rc_while_mat_op",
            "rc_while_bare_arity",
            "rc_while_mrel_nosuch",
            "el_strvar_s",
            "el_strvar_concat",
            "cn_strvar",
            "rn_strvar",
            "rc_el_numvar",
            "rc_cn_numvar",
            "gen_el_row1",
            "gen_el_row2",
            "fv_el_cx_miss",
            "fv_el_1bg_miss",
            "fv_el_lx",
            "fv_el_l1x",
            "fv_B_czcx",
            "fv_B_1_miss",
            "fv_B_c_miss",
            "fv_B_leadsp",
            "fv_B_trailsp_miss",
            "fv_B_sp3",
        ]));
    run(&case);
}

#[test]
fn wave2g_m1_class_tab_and_btable_parity() {
    let _guard = engine_lock();
    let script = r#"
clear all
set obs 20
gen double x = _n
gen double y = 2 * x + mod(_n, 3)
matrix MM = (1, 2 \ 3, 4 \ 5, 6)

* 1. _b_table before estimation -> r(301)
tempname bt0
capture .`bt0' = ._b_table.new
scalar rc_bt_noest = _rc

quietly regress y x

* 2. _tab constructor forms, r() clearing, and width_of_table
tempname t1 t2 t3 t4 t5 t6 t7 t8
quietly summarize x
.`t1' = ._tab.new, col(2)
scalar r_after_new = ("`: r(scalars)'" == "")
scalar w_default_2 = `.`t1'.width_of_table'
scalar cls_tab = ("`.`t1'.classname'" == "_tab")

quietly summarize x
.`t2' = ._tab
scalar r_after_bare = ("`: r(scalars)'" == "")
scalar w_bare_empty = ("`.`t2'.width_of_table'" == "")
.`t2'.width 14 16
scalar w_bare_after_w = `.`t2'.width_of_table'

capture .`t3' = ._tab .new, col(3) lmargin(2) ignore(.b) comma
scalar rc_space_new = _rc
scalar w_col3_def = `.`t3'.width_of_table'

capture .`t4' = .Global._tab.new, col(4) width(8)
scalar rc_global_new = _rc
scalar w_col4_w8 = `.`t4'.width_of_table'

capture .`t5'=._tab.new, col(2)
scalar rc_glued_eq = _rc

capture .`t6' == ._tab.new, col(3)
scalar rc_eqeq = _rc
capture .`t6'.width 10 10 10
scalar rc_eqeq_w3 = _rc

capture .`t7' = ._tab.new()
scalar rc_new_parens = _rc

capture .`t8' = ._tab.copy
scalar rc_cls_copy = _rc
capture .`t8'.width 10 10
scalar rc_cls_copy_w = _rc

* Invalid constructor forms
tempname tbad
quietly summarize x
capture .`tbad' = ._tab, col(2)
scalar rc_bare_comma = _rc
scalar r_kept_bare_comma = (r(N) == 20)

capture .`tbad' = ._tab.new, col(0)
scalar rc_col0 = _rc
capture .`tbad' = ._tab.new, lmargin(-1)
scalar rc_lm_neg = _rc
capture .`tbad' = ._tab.new, bogusopt
scalar rc_bad_opt = _rc
capture .`tbad' = ._tab.new col(2)
scalar rc_nocomma_opt = _rc

* 3. Space-separated and space-dot method dispatch + bar width accounting + reset
.`t1'.width 10 | 15
scalar w_10_bar_15 = `.`t1'.width_of_table'
.`t1' width | 10 | 15 |
scalar w_all_bars = `.`t1'.width_of_table'
.`t1' .width 12 .
scalar w_dot_keep = `.`t1'.width_of_table'
.`t1'.pad 2 3
scalar w_after_pad = `.`t1'.width_of_table'
.`t1'.reset, col(3)
scalar w_after_reset3 = `.`t1'.width_of_table'

* 4. Full layout, color, format, sep, titles, row, r() preservation, and errors
tempname tf
.`tf' = ._tab.new, col(4) lmargin(0) ignore(.b)
quietly summarize x
.`tf'.width 12 | 10 10 10
.`tf'.titlefmt %-12s %~10s %10s %10s
.`tf'.strfmt %-12s . . .
.`tf'.numfmt . %9.0g %9.2f %9.2fc
.`tf'.pad . 1 2 1
.`tf'.strcolor text txt green g
.`tf'.numcolor . result res yellow
.`tf'.titlecolor input error red white
.`tf'.ignore .b .b .b .b
.`tf'.sep, top
.`tf'.titles "FE" "Cat" "Red" "Num"
.`tf'.sep, mid
.`tf'.row "id" (10+1) _b[x] rowsof("MM")
.`tf'.row `"hello "world""' e(N) rowsof(MM) .b
.`tf'.sep, bot
scalar r_kept_layout = (r(N) == 20)

* Format / color / pad / sep / row validation errors
capture .`tf'.numfmt %9.2f %badfmt %9.0g %9.0g
scalar rc_bad_fmt = _rc
capture .`tf'.strcolor text blue text text
scalar rc_bad_color = _rc
capture .`tf'.pad abc 1 1 1
scalar rc_bad_pad = _rc
capture .`tf'.sep, bogus
scalar rc_bad_sep_opt = _rc
capture .`tf'.sep 1
scalar rc_bad_sep_arg = _rc
capture .`tf'.row "a" 1 2
scalar rc_row_3args = _rc
capture .`tf'.row "a" nonexistent_xyz 1 2
scalar rc_row_badvar = _rc
capture .`tf'.bogus_method_xyz
scalar rc_tab_bogus = _rc
capture .`tf'.Arrpush "x"
scalar rc_tab_arrpush = _rc
quietly summarize x
capture .`tf'
scalar rc_bare_live = _rc
scalar r_cleared_bare_tab = ("`: r(scalars)'" == "")

* 4b. _tab special numeric formats, .reset width model, size caps, case/dup options, introspection
tempname tfmt trst
.`tfmt' = ._tab.new, col(1)
local fmt_ok = 1
foreach fmt in "%tg" "%21x" "%16H" "%16L" "%8H" "%8L" {
    capture .`tfmt'.numfmt `fmt'
    if _rc != 0 local fmt_ok = 0
}
scalar special_numfmt_ok = `fmt_ok'
capture .`trst' = ._tab.new, col(3000000000)
scalar rc_tab_col_huge = _rc
capture .`trst' = ._tab.new, col(2) col(3)
scalar rc_tab_dup_col = _rc
capture .`trst' = ._tab.new, COL(2)
scalar rc_tab_upper_opt = _rc
.`trst' = ._tab.new, col(3)
.`trst'.width 10 15 20
.`trst'.reset, col(2)
scalar w_rst_shrink2 = `.`trst'.width_of_table'
.`trst'.reset, col(3)
scalar w_rst_regrow3 = `.`trst'.width_of_table'
.`trst'.reset, col(4)
scalar w_rst_grow4 = `.`trst'.width_of_table'
.`trst'.reset, col(5)
scalar w_rst_grow5_empty = ("`.`trst'.width_of_table'" == "")
capture .`trst'.reset, col(2) width(20 25)
scalar rc_rst_width_opt = _rc
capture .`trst'.reset, col(3000000000)
scalar rc_rst_col_huge = _rc
scalar tab_introspect_ok = ("`.`trst'.isa'" == "class" & "`.`trst'.objtype'" == "_tab" & "`.`trst'.isofclass _tab'" == "1" & "`.`trst'.isofclass object'" == "1" & "`.`trst'.isofclass bogus'" == "0" & "`.`trst'.ref_n'" == "1")

* 5. Copy object & _b_table / _b_diparm + tempname program-exit cleanup
tempname tc bt bd bt2
quietly summarize x
.`tc' = .`t1'.copy
scalar r_after_copy = ("`: r(scalars)'" == "")
scalar w_copy = `.`tc'.width_of_table'

quietly summarize x
.`bt' = ._b_table.new
scalar r_after_bt_new = ("`: r(scalars)'" == "")
scalar cls_bt = ("`.`bt'.classname'" == "_b_table")
scalar bt_introspect_ok = ("`.`bt'.isa'" == "class" & "`.`bt'.objtype'" == "_b_table" & "`.`bt'.isofclass _b_table'" == "1" & "`.`bt'.ref_n'" == "1")
quietly summarize x
.`bt'.sep
scalar r_kept_bt_sep = (r(N) == 20)
quietly summarize x
capture .`bt'.finish
scalar rc_bt_finish = _rc
scalar r_kept_bt_finish = (r(N) == 20)
quietly summarize x
.`bt'.display_titles
scalar r_cleared_bt_titles = ("`: r(scalars)'" == "")
capture .`bt2' = ._b_table.new, bogus
scalar rc_bt_new_bogus = _rc
capture .`bt2' = ._b_table.new, level(90)
scalar rc_bt_new_level = _rc
capture .`bt'.display_titles, bogus
scalar rc_bt_dt_bogus = _rc

capture .`bd' = ._b_diparm.new
scalar rc_bd_new = _rc
scalar cls_bd = ("`.`bd'.classname'" == "_b_diparm")
scalar bd_introspect_ok = ("`.`bd'.isa'" == "class" & "`.`bd'.objtype'" == "_b_diparm" & "`.`bd'.isofclass _b_diparm'" == "1")

capture program drop mk_temp_tab
program define mk_temp_tab, rclass
    tempname tt
    .`tt' = ._tab.new, col(2)
    return local nm "`tt'"
end
mk_temp_tab
local leaked "`r(nm)'"
capture .`leaked'.sep
scalar rc_leaked_tab = _rc

* @OBSERVE
"#;

    let case = DiffCase::new("wave2g_m1_class_tab_and_btable", script).require_scalars(scalars(&[
        "rc_bt_noest",
        "r_after_new",
        "w_default_2",
        "cls_tab",
        "r_after_bare",
        "w_bare_empty",
        "w_bare_after_w",
        "rc_space_new",
        "w_col3_def",
        "rc_global_new",
        "w_col4_w8",
        "rc_glued_eq",
        "rc_eqeq",
        "rc_eqeq_w3",
        "rc_new_parens",
        "rc_cls_copy",
        "rc_cls_copy_w",
        "rc_bare_comma",
        "r_kept_bare_comma",
        "rc_col0",
        "rc_lm_neg",
        "rc_bad_opt",
        "rc_nocomma_opt",
        "w_10_bar_15",
        "w_all_bars",
        "w_dot_keep",
        "w_after_pad",
        "w_after_reset3",
        "r_kept_layout",
        "rc_bad_fmt",
        "rc_bad_color",
        "rc_bad_pad",
        "rc_bad_sep_opt",
        "rc_bad_sep_arg",
        "rc_row_3args",
        "rc_row_badvar",
        "rc_tab_bogus",
        "rc_tab_arrpush",
        "rc_bare_live",
        "r_cleared_bare_tab",
        "special_numfmt_ok",
        "rc_tab_col_huge",
        "rc_tab_dup_col",
        "rc_tab_upper_opt",
        "w_rst_shrink2",
        "w_rst_regrow3",
        "w_rst_grow4",
        "w_rst_grow5_empty",
        "rc_rst_width_opt",
        "rc_rst_col_huge",
        "tab_introspect_ok",
        "r_after_copy",
        "w_copy",
        "r_after_bt_new",
        "cls_bt",
        "bt_introspect_ok",
        "r_kept_bt_sep",
        "rc_bt_finish",
        "r_kept_bt_finish",
        "r_cleared_bt_titles",
        "rc_bt_new_bogus",
        "rc_bt_new_level",
        "rc_bt_dt_bogus",
        "rc_bd_new",
        "cls_bd",
        "bd_introspect_ok",
        "rc_leaked_tab",
    ]));
    run(&case);
}

#[test]
fn wave2g_m1_class_arrays_and_macros_parity() {
    let _guard = engine_lock();
    let script = r#"
clear all
set obs 10
gen double x = _n

* 1. Empty array & literal array preserve r()
tempname a b c
quietly summarize x
.`a' = {}
scalar r_kept_empty = (r(N) == 10)
scalar n0 = `.`a'.arrnels'
scalar cls_arr_empty = ("`.`a'.classname'" == "")

quietly summarize x
.`b' = {"a, b", "cd", 123}
scalar r_kept_lit = (r(N) == 10)
scalar b_n = `.`b'.arrnels'
scalar b_ok = ("`.`b'[1]'" == "a, b" & "`.`b'[2]'" == "cd" & "`.`b'[3]'" == "123")

* 2. Arrpush (dot and space syntax), indexing, sparse assign, Arrdropel, Arrpop, Arrdropall
quietly summarize x
.`a'.Arrpush "hello world"
.`a' Arrpush "  padded  "
.`a'.Arrpush 1 + 2
.`a'.Arrpush ""
scalar r_kept_push = (r(N) == 10)
scalar a_n4 = `.`a'.arrnels'
scalar a_elems_ok = ("`.`a'[1]'" == "hello world" & "`.`a'[2]'" == "  padded  " & "`.`a'[3]'" == "1 + 2" & "`.`a'[4]'" == "")
scalar a_oob_empty = ("`.`a'[0]'" == "" & "`.`a'[-1]'" == "" & "`.`a'[9]'" == "")
scalar a_idxof_hit = `.`a'.arrindexof "hello world"'
scalar a_idxof_miss = `.`a'.arrindexof nope'
scalar a_global_n = `.Global.`a'.arrnels'

* Sparse assignment and Arrdropel hole semantics
.`a'[6] = "sparse"
scalar a_n6 = `.`a'.arrnels'
scalar a_sparse_ok = ("`.`a'[5]'" == "" & "`.`a'[6]'" == "sparse")

.`a'[2].Arrdropel
scalar a_n6_after_dropel = `.`a'.arrnels'
scalar a_hole_ok = ("`.`a'[2]'" == "" & "`.`a'[3]'" == "1 + 2")

.`a'.Arrpush "tail"
scalar a_n7 = `.`a'.arrnels'
scalar a_tail_ok = ("`.`a'[7]'" == "tail")

.`a'.Arrpop
scalar a_n6_after_pop = `.`a'.arrnels'

.`a'.Arrdropall
scalar a_n0_after_dropall = `.`a'.arrnels'
.`a'.Arrpop
scalar a_n0_after_pop_empty = `.`a'.arrnels'

* 3. Copy array clears r(); re-init {} preserves r()
.`a'.Arrpush "alpha"
.`a'.Arrpush "beta"
quietly summarize x
.`c' = .`a'
scalar r_cleared_arr_copy = ("`: r(scalars)'" == "")
scalar c_n = `.`c'.arrnels'
scalar c_ok = ("`.`c'[1]'" == "alpha" & "`.`c'[2]'" == "beta")

quietly summarize x
.`c' = {}
scalar r_kept_reinit = (r(N) == 10)
scalar c_n0 = `.`c'.arrnels'

* 4. Header-builder loop pattern + cross-subprogram read/mutate
capture program drop sub_arr_work
program define sub_arr_work, rclass
    args arr
    local acc ""
    forvalues i = 1/`.`arr'.arrnels' {
        local acc "`acc'|`.`arr'[`i']'"
    }
    .`arr'.Arrpush "gamma"
    return local joined "`acc'"
    return scalar before_n = `.`arr'.arrnels'
end

sub_arr_work `a'
scalar sub_joined_ok = ("`r(joined)'" == "|alpha|beta")
scalar sub_after_n = `.`a'.arrnels'
scalar sub_elem3_ok = ("`.`a'[3]'" == "gamma")

* 5. Error contracts & tempname cleanup on program exit
capture .`a'.arrpush "lower"
scalar rc_lower_push = _rc
capture .`a'.Arrdropel 2
scalar rc_arr_dropel_bad = _rc
capture .`a'[0] = "zero"
scalar rc_idx0 = _rc
capture .`a'[-1] = "neg"
scalar rc_idxneg = _rc
tempname uninit
capture .`uninit'[1] = "auto"
scalar rc_uninit_idx = _rc

capture program drop mk_temp_arr
program define mk_temp_arr, rclass
    tempname ta
    .`ta' = {}
    .`ta'.Arrpush "temp_item"
    return local nm "`ta'"
    return local item `"`.`ta'[1]'"'
    return scalar n = `.`ta'.arrnels'
end
mk_temp_arr
scalar prog_arr_ok = ("`r(item)'" == "temp_item" & r(n) == 1)
local leaked "`r(nm)'"
capture .`leaked'.Arrpush "after"
scalar rc_leaked_arr = _rc

* 6. Class-array rvalue evaluation, literals, Arrpush quoting, index expressions, tail drop, introspection
tempname rv lit1 lit2 lit3 lit4 lit5 lit6 lit7 pr ix dr1 dr2
scalar rv_num_s = 7
.`rv' = {}
.`rv'[1] = 2+3
.`rv'[2] = "glued"
.`rv'[3] = .`rv'[2]
.`rv'[4] = "a" + "b"
.`rv'[5] = substr("hello", 1, 2)
.`rv'[6] = rv_num_s
.`rv'[7] = .`rv'.arrnels
scalar rv_vals_ok = ("`.`rv'[1]'" == "5" & "`.`rv'[2]'" == "glued" & "`.`rv'[3]'" == "glued" & "`.`rv'[4]'" == "ab" & "`.`rv'[5]'" == "he" & "`.`rv'[6]'" == "7" & "`.`rv'[7]'" == "6")
capture .`rv'[8] = "x" "y"
scalar rc_rv_multitok = _rc
capture .`rv'[8] = undef_ident_xyz
scalar rc_rv_undef = _rc
capture .`rv'[8] = 1 2
scalar rc_rv_twonum = _rc
capture .`rv'[8] = .
scalar rc_rv_dot = _rc
capture .`rv'[8] = .`rv'[99]
scalar rc_rv_oob_ref = _rc

.`lit1' = {1+1}
.`lit2' = {("a" + "b"), .`rv'[2]}
scalar lit_eval_ok = ("`.`lit1'[1]'" == "2" & "`.`lit2'[1]'" == "ab" & "`.`lit2'[2]'" == "glued")
capture .`lit3' = {undef_ident_xyz}
scalar rc_lit_undef = _rc
capture .`lit4' = {1 2}
scalar rc_lit_twonum = _rc
.`lit5' = {"x" "y"}
scalar lit_twoq_ok = (`.`lit5'.arrnels' == 1 & "`.`lit5'[1]'" == "x")
capture .`lit6' = {foo_undef bar_undef}
scalar rc_lit_bare2 = _rc
.`lit7' = { 2 + 3 , "hi" }
scalar lit_sp_ok = ("`.`lit7'[1]'" == "5" & "`.`lit7'[2]'" == "hi")

.`pr' = {}
capture .`pr'.Arrpush "a" "b"
scalar rc_push_2q = _rc
capture .`pr'.Arrpush "a" + "b"
scalar rc_push_qplus = _rc
.`pr'.Arrpush a b c
.`pr'.Arrpush 2+3
.`pr'.Arrpush
scalar push_lit_ok = (`.`pr'.arrnels' == 3 & "`.`pr'[1]'" == "a b c" & "`.`pr'[2]'" == "2+3" & "`.`pr'[3]'" == "")

.`ix' = {"one", "two", "three"}
scalar ix_read_expr_ok = ("`.`ix'[1+1]'" == "two" & "`.`ix'[1.5]'" == "one")
.`ix'[1+9] = "ten"
.`ix'[1+1] = "two2"
.`ix'[1.9] = "one2"
scalar ix_write_expr_ok = (`.`ix'.arrnels' == 10 & "`.`ix'[10]'" == "ten" & "`.`ix'[2]'" == "two2" & "`.`ix'[1]'" == "one2")
capture .`ix'[3000000000] = "huge"
scalar rc_ix_huge = _rc

.`dr1' = {"a", "b", "c"}
.`dr1'[2].Arrdropel
scalar dr1_after2 = `.`dr1'.arrnels'
.`dr1'[3].Arrdropel
scalar dr1_after3 = `.`dr1'.arrnels'
.`dr2' = {"a", "", "c"}
.`dr2'[3].Arrdropel
scalar dr2_after3 = `.`dr2'.arrnels'
.`dr2'[2].Arrdropel
scalar dr2_after2 = `.`dr2'.arrnels'

scalar arr_introspect_ok = ("`.`rv'.isa'" == "array" & "`.`rv'.objtype'" == "array" & "`.`rv'.isofclass array'" == "0" & "`.`rv'.ref_n'" == "1")
quietly summarize x
.`rv'
scalar r_cleared_bare_arr = ("`: r(scalars)'" == "")

* @OBSERVE
"#;

    let case =
        DiffCase::new("wave2g_m1_class_arrays_and_macros", script).require_scalars(scalars(&[
            "r_kept_empty",
            "n0",
            "cls_arr_empty",
            "r_kept_lit",
            "b_n",
            "b_ok",
            "r_kept_push",
            "a_n4",
            "a_elems_ok",
            "a_oob_empty",
            "a_idxof_hit",
            "a_idxof_miss",
            "a_global_n",
            "a_n6",
            "a_sparse_ok",
            "a_n6_after_dropel",
            "a_hole_ok",
            "a_n7",
            "a_tail_ok",
            "a_n6_after_pop",
            "a_n0_after_dropall",
            "a_n0_after_pop_empty",
            "r_cleared_arr_copy",
            "c_n",
            "c_ok",
            "r_kept_reinit",
            "c_n0",
            "sub_joined_ok",
            "sub_after_n",
            "sub_elem3_ok",
            "rc_lower_push",
            "rc_arr_dropel_bad",
            "rc_idx0",
            "rc_idxneg",
            "rc_uninit_idx",
            "prog_arr_ok",
            "rc_leaked_arr",
            "rv_vals_ok",
            "rc_rv_multitok",
            "rc_rv_undef",
            "rc_rv_twonum",
            "rc_rv_dot",
            "rc_rv_oob_ref",
            "lit_eval_ok",
            "rc_lit_undef",
            "rc_lit_twonum",
            "lit_twoq_ok",
            "rc_lit_bare2",
            "lit_sp_ok",
            "rc_push_2q",
            "rc_push_qplus",
            "push_lit_ok",
            "ix_read_expr_ok",
            "ix_write_expr_ok",
            "rc_ix_huge",
            "dr1_after2",
            "dr1_after3",
            "dr2_after3",
            "dr2_after2",
            "arr_introspect_ok",
            "r_cleared_bare_arr",
        ]));
    run(&case);
}
