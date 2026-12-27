//! Clean-room synthetic differential parity tests for Crater M3b estimation, post-estimation,
//! `margins`, `esttab`/`estout`, and `outreg2` hardening:
//! - `matrix M = e(V)` / `e(b)` absence handling, `colsof((M))`, and matrix-slice `bn.`
//!   factor-stripe canonicalization (`M[1..1, 1..1]` vs `M[1..2, 1..1]` vs `0b.a`).
//! - `mlogit` versioned `e(b)`/`e(V)`/`e(k_cat)`/`e(cat)`/`e(basecat)` under `version 9..11`.
//! - Factor base propagation from standalone mains (`i.bn.g i.t#i.g`).
//! - `margins`: single-level factor `1.g`, `saving()` base omission, contrast `post` all-false
//!   `e(sample)` without `_est_<name>`, and multi-eq `mlogit`/`ologit` `r(_N)`/`e(_N)`/`e(at)`/
//!   `e(atstats#)` + `marginsplot, xdimension(...) plotd(,label(...))`.
//! - `esttab`/`estout` M3a follow-up flag/aux-stat pairing + M3b TeX/fixed parity (`unstack`,
//!   `mgroups`, `eqlabels(none)`, `booktabs nolines`, `%4.0g`, `stats(..., layout())`, `s()` abbrev,
//!   `scalars("name label")` `a3` vs `b(2)` inheritance, `cells(... label(...))`, `keep()`/`order()`,
//!   `plain` + `lines` + `parentheses` + `star(...)`, `legend`, `label` eq-header resolution, and
//!   `compress` wildcard-uniqueness abbreviation disambiguation).
//! - `outreg2`: `[m1 m2]`/`[m1 m1]`/`[m1 .]` validation, `bdec()` 3-dec SE default, `alpha()`
//!   verbatim tokens, `ologit` `/cut1` in `.tex`/`.rtf` under `label`, `xtreg, fe` 1-col vs 2-col
//!   stats order, interaction base/omitted `0b.a#0b.b` retention vs main `0b.a` suppression, and
//!   multi-eq `margins, post` columns.

use rustata_stata_test::{DiffCase, GoldenStore, run_case_from_env};

use crate::common::{counted, script_scalars};

#[test]
fn crater_m3b_matrix_mlogit_margins_and_factor_base() {
    let script = r#"
clear all
set obs 80
gen int g = mod(_n, 3)
gen int t = mod(floor((_n - 1) / 3), 2)
gen int b = mod(_n, 2)
gen double x = mod(7 * _n, 13) * 0.25 - 1.2
gen double z = sin(_n * 0.5)
gen double y = 1.0 + 0.8 * x + 0.5 * (g == 1) - 0.3 * (g == 2) + 0.6 * t + 0.4 * (g == 1) * t + cos(_n * 0.7)

* 1. Factor base propagation: standalone i.bn.g propagates bn. to i.t#i.g
quietly regress y i.bn.g i.t#i.g x, nocons
local fp_cn : colnames e(b)
scalar fp_has_bn = strpos("`fp_cn'", "1.t#0bn.g") > 0 | strpos("`fp_cn'", "0bn.g") > 0

* 2. colsof((M)), matrix M = e(V) absent vs ereturn clear
matrix A = (1, 2 \ 3, 4)
scalar c_paren = colsof((A))
ereturn clear
capture matrix B_empty = e(b)
scalar rc_eb_clear = _rc
capture matrix V_empty = e(V)
scalar rc_ev_clear = _rc

* 3. Matrix slice bn. canonicalization: 1-level strips bn, 2-level keeps bn, plain 0b stays
quietly regress y i.b i.t
matrix RB = e(b)
matrix RB1 = RB[1..1, 1..1]
local rb1 : colnames RB1
scalar slice_plain_b_kept = ("`rb1'" == "0b.b")

quietly regress y b##t
margins, dydx(b) over(t) post
matrix BT = e(b)'
matrix S1 = BT[1..1, 1..1]
matrix S3 = BT[3..3, 1..1]
matrix S12 = BT[1..2, 1..1]
local rn1 : rownames S1
local rn3 : rownames S3
local rn12 : rownames S12
scalar slice_1_o = ("`rn1'" == "0o.t")
scalar slice_3_plain = ("`rn3'" == "0.t")
scalar slice_12_bn = ("`rn12'" == "0bno.t 1o.t")

* 4. margins single-level factor (1.b), saving() omits base rows, contrast post e(sample)
quietly regress y 1.b x
margins, dydx(b) saving("m3b_m_1b.dta", replace)
local m1b_cn : colnames r(b)
scalar m1b_cols = colsof(r(b))
preserve
use "m3b_m_1b.dta", clear
scalar m1b_save_N = _N
restore

quietly regress y i.b x
margins r.b, post
quietly count if e(sample)
scalar m_con_esamp = r(N)
estimates store m3b_con_est
capture confirm variable _est_m3b_con_est
scalar m_con_no_estvar = _rc

* 5. mlogit version < 10 / < 11 vs >= 11
clear
set obs 120
gen int y = mod(_n, 3)
gen double x = 1 + mod(_n, 4)
gen double z = sin(_n * 0.4)
version 9: quietly mlogit y x z, base(0)
scalar ml9_k_eq = e(k_eq)
scalar ml9_cols = colsof(e(b))
scalar ml9_k_cat = e(k_cat)
scalar ml9_basecat = e(basecat)
version 10: quietly mlogit y x z, base(0)
scalar ml10_k_eq = e(k_eq)
scalar ml10_cols = colsof(e(b))
version 11: quietly mlogit y x z, base(0)
scalar ml11_k_eq = e(k_eq)
scalar ml11_cols = colsof(e(b))

* 6. Multi-eq mlogit & ologit margins: r(_N), e(at), e(atstats#), and marginsplot xdimension + plotd(,label())
margins, at((mean) _all x=(1(1)4)) post
scalar mlm_cols = colsof(e(b))
scalar mlm_has_N = colsof(e(_N))
scalar mlm_at_rows = rowsof(e(at))
local ats1 `"`e(atstats1)'"'
scalar mlm_ats_has_val = strpos("`ats1'", "values") > 0
marginsplot, xdimension(x) plotd(,label("Cat0" "Cat1" "Cat2")) nodraw
scalar rc_ml_mplot = _rc

quietly ologit y x z
margins, at(x=(1 2)) post
scalar olm_cols = colsof(e(b))
scalar olm_has_N = colsof(e(_N))
scalar olm_at_rows = rowsof(e(at))
matrix olm_b = e(b)
* @OBSERVE
"#;

    let case = DiffCase::new("crater_m3b_matrix_mlogit_margins_and_factor_base", script)
        .require_scalars(counted(28, script_scalars(script)))
        .require_matrices(["olm_b"])
        .tolerances(1e-5, 1e-4);

    run_case_from_env(&case, &GoldenStore::workspace_default())
        .expect("M3b matrix/mlogit/margins/factor parity must match StataNow/SE 19.5");
}

#[test]
fn crater_m3b_esttab_estout_tex_and_fixed_parity() {
    let script = r#"
clear all
set obs 50
gen int grp = mod(_n, 2)
gen double x1 = mod(7 * _n, 13) * 0.25 - 1.2
gen double x2 = cos(_n * 0.6)
gen double y = 1.2 + 0.9 * x1 - 0.5 * x2 + 0.4 * grp + sin(_n * 0.7)
gen int ybin = (y > 1.3)
label var ybin "%noshow"
label var x1 "Predictor One"
label var x2 "Predictor Two"

* 1. Option validation (M3a follow-ups): flag pairs, bare+arg aux stat pairing, eform dup
quietly regress y x1 x2
estimates store m1
quietly regress y x1 x2 i.grp
estimates store m2

capture esttab m1 using "m3b_et_flag2.tex", replace nobaselevels nobaselevels
scalar rc_et_nobase2 = _rc
capture esttab m1 using "m3b_et_flag3.tex", replace nobaselevels nobaselevels nobaselevels
scalar rc_et_nobase3 = _rc
capture esttab m1 using "m3b_et_pair.tex", replace baselevels nobaselevels omitted noomitted
scalar rc_et_pair = _rc
capture esttab m1 using "m3b_et_se_ba.tex", replace se se(2)
scalar rc_et_se_ba = _rc
capture esttab m1 using "m3b_et_se_ab.tex", replace se(2) se
scalar rc_et_se_ab = _rc
capture esttab m1 using "m3b_et_se_bb.tex", replace se se
scalar rc_et_se_bb = _rc
capture esttab m1 using "m3b_et_se_aa.tex", replace se(2) se(3)
scalar rc_et_se_aa = _rc
capture esttab m1 using "m3b_et_ef2.tex", replace eform eform
scalar rc_et_ef2 = _rc

* 2. scalars("name label") with cells() (Auto(3)) vs b(2) (inherits b(2)) + s() stats abbrev
esttab m1 m2 using "m3b_et_sc_cells.tex", replace label cells(b(fmt(2) star) se(fmt(2) par)) scalars("N Observations" "r2 R-squared") nobaselevels nonumbers eqlabels(none)
esttab m1 m2 using "m3b_et_sc_b2.tex", replace label b(2) se(2) scalars("N Observations" "r2 R-squared")
esttab m1 m2 using "m3b_et_s_layout.tex", replace label b(3) se(3) s(r2 N, fmt(%9.3f %9.0f) labels("R-sq" "Obs") layout(@ "\multicolumn{1}{c}{@}"))

* 3. cells(... label(...)), keep() + order(nonexistent) vs order(nonexistent) alone, plain + lines + parentheses + star
esttab m1 using "m3b_et_cell_lab.tex", replace cells("b(fmt(3) label(Diff (T-C)) star) se(fmt(3) label(SE))") nomtitle nonumber
esttab m1 m2 using "m3b_et_keep_ord.tex", replace keep(x1) order(nonexistent x1) b(3) se(3)
esttab m1 m2 using "m3b_et_plain_par.tex", replace plain b(%9.4f) se(%9.4f) se lines parentheses star(+ 0.10 * 0.05 ** 0.01) nonumbers fragment

* 4. booktabs nolines (\addlinespace), %4.0g, legend with explicit cells, label eq-header on logit
esttab m1 m2 using "m3b_et_bk_nol.tex", replace booktabs nolines b(%4.0g) se(%4.0g)
quietly logit ybin x1 x2
estimates store mlog
esttab mlog using "m3b_et_logit_eqlab.tex", replace label b(2) se(2) nomtitles

* 5. Fixed-width compress with wildcard-uniqueness variable-name abbreviation disambiguation
gen double longprefix_alpha_one = x1 + 1
gen double longprefix_beta_one = x2 + 2
gen double longprefix_unique_z = x1 - x2
quietly regress y longprefix_alpha_one longprefix_unique_z
estimates store m_ab
esttab m_ab using "m3b_et_abbrev.txt", replace b(3) se(3) nomtitle nonumber compress
* @OBSERVE
"#;

    let case = DiffCase::new("crater_m3b_esttab_estout_tex_and_fixed_parity", script)
        .require_addons(["estout"])
        .require_scalars(counted(8, script_scalars(script)))
        .capture_output_files([
            "m3b_et_sc_cells.tex",
            "m3b_et_sc_b2.tex",
            "m3b_et_s_layout.tex",
            "m3b_et_cell_lab.tex",
            "m3b_et_keep_ord.tex",
            "m3b_et_plain_par.tex",
            "m3b_et_bk_nol.tex",
            "m3b_et_logit_eqlab.tex",
            "m3b_et_abbrev.txt",
        ])
        .tolerances(1e-5, 1e-4);

    run_case_from_env(&case, &GoldenStore::workspace_default())
        .expect("M3b esttab/estout TeX and fixed parity must match StataNow/SE 19.5");
}

#[test]
fn crater_m3b_outreg2_parity_unit() {
    use rustata_kernel::session::StataSession;

    let dir = tempfile::tempdir().expect("tempdir");
    let mut s = StataSession::new(dir.path());
    s.run_script(
        r#"
clear all
set obs 60
gen int id = mod(_n - 1, 12) + 1
gen int t = floor((_n - 1) / 12) + 1
gen int a = mod(_n, 2)
gen int b = mod(floor((_n - 1) / 2), 2)
gen double x = mod(7 * _n, 13) * 0.25 - 1.2
gen double y = 1.0 + 0.6 * a - 0.3 * b + 0.8 * a * b + 0.5 * x + sin(_n)
gen int yord = cond(y < 0.8, 1, cond(y < 1.8, 2, 3))
label var x "Covariate X"

* 1. [m1 m2] cttop, [m1 m1] dedup, and [m1 .] rejected with r(101)
quietly regress y x
estimates store m1
quietly regress y x a
estimates store m2
outreg2 [m1 m2] using "m3b_bracket.xls", replace
outreg2 [m1 m1] using "m3b_dedup.xls", replace
capture outreg2 [m1 .] using "m3b_bad.xls", replace
scalar rc_or2_dot = _rc

* 2. bdec(2) -> 3-dec SE default, verbatim alpha() tokens, interaction base/omitted retention
quietly regress y i.a##i.b x
outreg2 using "m3b_inter.doc", replace bdec(2) alpha(0.01, 0.05, 0.10)
outreg2 using "m3b_inter.tex", replace tex bdec(2) alpha(0.01, 0.05, 0.10)

* 3. ologit /cut1 fallback in BOTH .tex and .rtf under label
quietly ologit yord x a
outreg2 using "m3b_olog.rtf", replace label
outreg2 using "m3b_olog.tex", replace tex label

* 4. xtreg, fe 1-col vs 2-col stats order (Number of id vs R-squared)
xtset id t
quietly xtreg y x a, fe
outreg2 using "m3b_fe1.xls", replace
outreg2 using "m3b_fe2.xls", replace
outreg2 using "m3b_fe2.xls", append

* 5. Multi-eq margins, post emits one column per equation with equation name in header
quietly ologit yord x a
margins, dydx(x a) post
outreg2 using "m3b_mpost.xls", replace
"#,
    )
    .expect("M3b outreg2 synthetic parity suite");

    // 1. [m1 .] -> r(101); [m1 m1] deduplicated to 1 model column.
    assert!(matches!(
        s.scalar("rc_or2_dot"),
        Some(rustata_kernel::session::StataScalar::Float(v)) if (v - 101.0).abs() < 1e-9
    ));
    let dedup = std::fs::read_to_string(dir.path().join("m3b_dedup.txt")).expect("m3b_dedup.txt");
    assert!(
        dedup.contains("(1)"),
        "m3b_dedup must have col (1):\n{dedup}"
    );
    assert!(
        !dedup.contains("(2)"),
        "m3b_dedup [m1 m1] must deduplicate to 1 col:\n{dedup}"
    );
    let bracket =
        std::fs::read_to_string(dir.path().join("m3b_bracket.txt")).expect("m3b_bracket.txt");
    assert!(
        bracket.contains("m1") && bracket.contains("m2"),
        "m3b_bracket must include model titles:\n{bracket}"
    );

    // 2. Interaction base/omitted retained (0b.a#0b.b), main base (0b.a) omitted, alpha(0.10) kept.
    let inter = std::fs::read_to_string(dir.path().join("m3b_inter.txt")).expect("m3b_inter.txt");
    assert!(
        inter.contains("0b.a#0b.b\t"),
        "interaction base level must be retained:\n{inter}"
    );
    assert!(
        !inter.contains("\n0b.a\t"),
        "main-effect base level must be suppressed:\n{inter}"
    );
    assert!(
        inter.contains("p<0.10"),
        "verbatim alpha(0.10) token must be preserved:\n{inter}"
    );

    // 3. ologit /cut1 rendered in BOTH .tex and .rtf under `label`.
    let olog_rtf = std::fs::read_to_string(dir.path().join("m3b_olog.rtf")).expect("m3b_olog.rtf");
    let olog_tex = std::fs::read_to_string(dir.path().join("m3b_olog.tex")).expect("m3b_olog.tex");
    assert!(
        olog_rtf.contains("/cut1") && olog_rtf.contains("/cut2"),
        "ologit .rtf under label must fall back to /cut1, /cut2:\n{olog_rtf}"
    );
    assert!(
        olog_tex.contains("/cut1") && olog_tex.contains("/cut2"),
        "ologit .tex under label must fall back to /cut1, /cut2:\n{olog_tex}"
    );

    // 4. xtreg, fe stats order: 1-col has Number of id before R-squared; 2-col reverses them.
    let fe1 = std::fs::read_to_string(dir.path().join("m3b_fe1.txt")).expect("m3b_fe1.txt");
    let fe2 = std::fs::read_to_string(dir.path().join("m3b_fe2.txt")).expect("m3b_fe2.txt");
    assert!(
        fe1.find("Number of id").expect("fe1 nid") < fe1.find("R-squared").expect("fe1 r2"),
        "1-col xtreg, fe puts Number of id before R-squared:\n{fe1}"
    );
    assert!(
        fe2.find("R-squared").expect("fe2 r2") < fe2.find("Number of id").expect("fe2 nid"),
        "2-col xtreg, fe puts R-squared before Number of id:\n{fe2}"
    );

    // 5. Multi-eq margins, post emits one column per equation with equation name in header.
    let mpost = std::fs::read_to_string(dir.path().join("m3b_mpost.txt")).expect("m3b_mpost.txt");
    assert!(
        mpost.contains("1._predict") || mpost.contains("1bn._predict"),
        "multi-eq margins, post must preserve _predict rows:\n{mpost}"
    );
    assert!(
        mpost.contains("VARIABLES\tx\ta"),
        "multi-eq margins, post must place equation names `x` and `a` in header row:\n{mpost}"
    );
}

#[test]
fn crater_m3b_r2_est_mlogit_margins_factor_matrix_and_tables_parity() {
    let script = r#"
clear all
set seed 7721
set obs 180
gen int grp = cond(_n <= 30, 1, cond(_n <= 90, 2, 3))
gen int cat = mod(_n, 2) + 1
gen double x = rnormal()
gen double z = runiform() * 2 - 1
gen double lin = 0.6 * x - 0.5 * z + 0.7 * (grp == 2) - 0.4 * (grp == 3) + rnormal()
gen int y3 = cond(lin < -0.5, 1, cond(lin < 0.7, 2, 3))
gen int yb = (lin > 0.1)
label var x "Predictor X"
label var z "Predictor Z"
label var yb "Binary Outcome"

* 1. Legacy version 10 mlogit (base equation omitted from e(b)) + predict + margins
version 10: quietly mlogit y3 x z, baseoutcome(1)
predict p10_1 p10_2 p10_3, pr
quietly summarize p10_2
scalar mlog10_p2_mean = r(mean)
margins, predict(outcome(2))
matrix M10 = r(b)
scalar mlog10_m2 = M10[1, 1]
margins, dydx(x) predict(outcome(2))
matrix D10 = r(b)
scalar mlog10_d2x = D10[1, 1]

* 2. ologit & mlogit margins, over(grp) e(_N) subgroup counts (30, 60, 90)
quietly ologit y3 x z
margins, over(grp) predict(outcome(2))
matrix N_ol = r(_N)
scalar ol_n1 = N_ol[1, 1]
scalar ol_n2 = N_ol[1, 2]
scalar ol_n3 = N_ol[1, 3]
quietly mlogit y3 x z
margins, over(grp) predict(outcome(2))
matrix N_ml = r(_N)
scalar ml_n1 = N_ml[1, 1]
scalar ml_n2 = N_ml[1, 2]
scalar ml_n3 = N_ml[1, 3]

* 3. Single-level 1.grp logit margins, dydx(grp) exact continuous derivative + rowname r1
quietly logit yb 1.grp x
margins, dydx(grp)
matrix B_1g = r(b)
local rn_1g : rownames B_1g
local cn_1g : colnames B_1g
scalar dydx_1g_val = B_1g[1, 1]
scalar dydx_1g_names_ok = ("`rn_1g'" == "r1") & ("`cn_1g'" == "1.grp")

* 4. marginsplot with over(grp) at(x=(0 1)) + xdimension(x)
quietly regress lin i.grp##c.x z
quietly margins, over(grp) at(x=(0 1))
capture marginsplot, xdimension(x)
scalar rc_mplot_at_over = _rc

* 5. Factor base propagation: reverse order & conflicting explicit bases -> r(198)
quietly regress lin i.cat#ib2.grp i.grp
matrix B_rev = e(b)
local cn_rev : colnames B_rev
scalar fac_rev_has_2b = (strpos("`cn_rev'", "2b.grp") > 0)
capture regress lin ib2.grp i.cat#ib1.grp
scalar rc_fac_conflict = _rc

* 6. Matrix scalar function error codes & all 8 bn-slice stripe canonicalizations
matrix A = (1, 2 \ 3, 4)
scalar m_col_par = colsof((A))
capture scalar m_bad_add = colsof((A+A))
scalar rc_mat_add = _rc
capture scalar m_bad_num = colsof((999))
scalar rc_mat_num = _rc
capture scalar m_bad_tr = colsof(A')
scalar rc_mat_tr = _rc

quietly regress lin ibn.grp x, noconstant
matrix Bfull = e(b)
matrix S14 = Bfull[1, 1..4]
matrix S12 = Bfull[1, 1..2]
matrix S23 = Bfull[1, 2..3]
matrix S11 = Bfull[1, 1..1]
matrix S22 = Bfull[1, 2..2]
matrix S13 = Bfull[1, 1..3]
matrix S24 = Bfull[1, 2..4]
local c14 : colnames S14
local c12 : colnames S12
local c23 : colnames S23
local c11 : colnames S11
local c22 : colnames S22
local c13 : colnames S13
local c24 : colnames S24
scalar bn_slices_ok = ("`c14'" == "1bn.grp 2.grp 3.grp x") ///
    & ("`c12'" == "1bn.grp 2.grp") ///
    & ("`c23'" == "2bn.grp 3.grp") ///
    & ("`c11'" == "1.grp") ///
    & ("`c22'" == "2.grp") ///
    & ("`c13'" == "1bn.grp 2.grp 3.grp") ///
    & ("`c24'" == "2bn.grp 3.grp x")

* 7. estout vs esttab option parity, file preservation on error, main eq header, layout("@ (@)"), unstack + noomitted nobaselevels
quietly regress lin x z
estimates store r2_m1
quietly regress lin x z i.grp
estimates store r2_m2
quietly logit yb x z
estimates store r2_mlog
quietly mlogit y3 x z i.grp
estimates store r2_mm3

file open efh using "r2_est_keep.tex", write replace text
file write efh "KEEP_TEX_SENTINEL" _n
file close efh
capture esttab r2_m1 using "r2_est_keep.tex", replace eform eform
scalar rc_et_ef_dup = _rc
capture estout r2_m1 using "r2_est_keep.tex", replace se se(2)
scalar rc_eo_se_ba = _rc
capture estout r2_m1 using "r2_est_keep.tex", replace nostar nostar
scalar rc_eo_nostar2 = _rc
capture estout r2_m1 using "r2_est_keep.tex", replace nolabel nolabel nolabel
scalar rc_eo_nolab3 = _rc
capture esttab r2_m1 using "r2_et_ok_opt.tex", replace nostar nostar nolabel nolabel nolabel
scalar rc_et_nostar2_nolab3 = _rc
capture estout r2_m1 using "r2_eo_ok_opt.tex", replace label nolabel nobaselevels nobaselevels
scalar rc_eo_lab_pair = _rc

esttab r2_mlog r2_m1 using "r2_et_main_eq.tex", replace label b(2) se(2)
esttab r2_m1 r2_m2 using "r2_et_lay_stk.tex", replace b(2) se(2) stats(r2 N, layout("@ (@)"))
esttab r2_m1 r2_m2 using "r2_et_lay_wide.tex", replace wide b(2) se(2) stats(r2 N, layout("@ (@)"))
esttab r2_mm3 r2_m1 using "r2_et_unstack.tex", replace unstack noomitted nobaselevels b(2) se(2)
* @OBSERVE
"#;

    let mut keys = script_scalars(script);
    // Never defined: their expressions are errors.
    keys.retain(|k| !(k.starts_with("scalar(m_bad_")));
    let case = DiffCase::new(
        "crater_m3b_r2_est_mlogit_margins_factor_matrix_and_tables_parity",
        script,
    )
    .require_addons(["estout"])
    .require_scalars(counted(25, keys))
    .capture_output_files([
        "r2_est_keep.tex",
        "r2_et_main_eq.tex",
        "r2_et_lay_stk.tex",
        "r2_et_lay_wide.tex",
        "r2_et_unstack.tex",
    ])
    .tolerances(1e-4, 1e-3);

    run_case_from_env(&case, &GoldenStore::workspace_default()).expect(
        "M3b R2 estimation/margins/factor/matrix/tables parity must match StataNow/SE 19.5",
    );
}

#[test]
fn crater_m3b_r3_est_margins_factor_mlogit_and_tables_parity() {
    let script = r#"
clear all
set obs 180
gen double x = mod(13 * _n, 19) * 0.2 - 1.7
gen double z = mod(_n * _n * 29 + 5 * _n, 97) / 97 - 0.5
gen int g = cond(_n <= 35, 0, cond(_n <= 105, 1, 2))
gen int h = mod(_n, 2)
gen int w = 1 + mod(_n, 4)
gen double u = mod(_n * 6997 + 19, 1000) / 1000
gen double eta = 0.8 * x - 0.9 * z + 0.5 * (g == 1) - 0.4 * (g == 2)
gen double y = 2.0 + 1.4 * x - 0.6 * z + 3.2 * (g == 1) + 5.5 * (g == 2) + 0.7 * (u - 0.5)
gen byte yb = (eta + u > 0.55)
gen int yo = 1 + (eta + u > 0.15) + (eta + u > 0.8) + (eta + u > 1.4)
gen int y4 = cond(u < invlogit(eta - 1.1), 3, cond(u < invlogit(eta - 0.1), 7, cond(u < invlogit(eta + 0.8), 10, 14)))

* 1. margins, dydx(*) with single-level factor on logit, probit, poisson (+ post) & eyex/dyex guard
quietly logit yb 2.g x
margins, dydx(*)
matrix ML = r(b)
local cn_ml : colfullnames ML
scalar dydx_star_logit_ok = ("`cn_ml'" == "2.g x")
scalar dydx_star_logit_1 = ML[1, 1]
scalar dydx_star_logit_2 = ML[1, 2]
capture margins, eyex(g)
scalar rc_eyex_1g = _rc
capture margins, dyex(g)
scalar rc_dyex_1g = _rc

quietly probit yb 1.g x
margins, dydx(*)
matrix MP = r(b)
local cn_mp : colfullnames MP
scalar dydx_star_probit_ok = ("`cn_mp'" == "1.g x")
scalar dydx_star_probit_1 = MP[1, 1]
scalar dydx_star_probit_2 = MP[1, 2]

quietly poisson yo 1.g x
margins, dydx(*) post
matrix MPO = e(b)
local cn_mpo : colfullnames MPO
scalar dydx_star_pois_ok = ("`cn_mpo'" == "1.g x")
scalar dydx_star_pois_1 = MPO[1, 1]
scalar dydx_star_pois_2 = MPO[1, 2]

* 2. Multi single-level 1.g 2.g: implicit base 1b.g & non-estimable 2o.g on g in {0,1,2} vs estimable controls
quietly regress y 1.g 2.g x
margins, dydx(g) saving("r3_m_nonest.dta", replace)
matrix BM = r(b)
matrix TM = r(table)
local cn_bm : colfullnames BM
scalar nonest_cn_ok = ("`cn_bm'" == "1b.g 2o.g")
scalar nonest_b2 = BM[1, 2]
scalar nonest_t2_miss = missing(TM[1, 2])
preserve
use "r3_m_nonest.dta", clear
scalar nonest_sav_m_miss = missing(_margin[1])
scalar nonest_sav_se_miss = missing(_se_margin[1])
restore

margins, dydx(g) noestimcheck
matrix BMN = r(b)
scalar nonest_nocheck_b2 = BMN[1, 2]

quietly regress y 1bn.g 2.g x
margins, dydx(g)
matrix BMBN = r(b)
scalar bn_ctrl_b2 = BMBN[1, 2]

quietly regress y 1.g 2.g x if g > 0
margins, dydx(g)
matrix BM2L = r(b)
scalar twolev_ctrl_b2 = BM2L[1, 2]

* 3. margins, over(h) at(x=(1.5 7.5)) saving() _at1 grid indexing
quietly regress y x
margins, over(h) at(x=(1.5 7.5)) saving("r3_m_overat.dta", replace)
preserve
use "r3_m_overat.dta", clear
scalar overat_ok = (abs(_at1[1] - 1.5) < 1e-9) & (abs(_at1[2] - 1.5) < 1e-9) ///
    & (abs(_at1[3] - 7.5) < 1e-9) & (abs(_at1[4] - 7.5) < 1e-9)
scalar overat_m3 = _margin[3]
restore

* 4. ologit & mlogit fweight margins, over(g) r(_N) weighted subgroup counts
quietly ologit yo x z [fw=w]
margins, over(g)
matrix NOL = r(_N)
scalar fw_ol_n1 = NOL[1, 1]
scalar fw_ol_n2 = NOL[1, 2]
scalar fw_ol_n3 = NOL[1, 3]

quietly mlogit y4 x z [fw=w]
margins, over(g) predict(outcome(7))
matrix NML = r(_N)
scalar fw_ml_n1 = NML[1, 1]
scalar fw_ml_n2 = NML[1, 2]
scalar fw_ml_n3 = NML[1, 3]

* 5. Factor single-level explicit base conflict with interaction
capture regress y 1b.g i.h#ib2.g
scalar rc_fac_1b_int = _rc
capture regress y ib2.g i.h#1b.g
scalar rc_fac_int_1b = _rc

* 6. Legacy version 9 mlogit: predict outcome(#1..#4) & outcome(val) + margins without predict() -> r(102)
version 9: quietly mlogit y4 x z, base(3)
capture predict double p9a_1, outcome(#1)
scalar rc_ml9a_k1 = _rc
quietly summarize p9a_1
scalar ml9a_k1_mean = r(mean)
capture predict double p9a_4, outcome(#4)
scalar rc_ml9a_k4 = _rc
capture predict double p9a_o3, outcome(3)
scalar rc_ml9a_o3 = _rc
quietly summarize p9a_o3
scalar ml9a_o3_mean = r(mean)
capture margins, at(x=(0 1))
scalar rc_ml9a_marg = _rc

version 9: quietly mlogit y4 x z, base(7)
capture predict double p9b_1, outcome(#1)
scalar rc_ml9b_k1 = _rc
quietly summarize p9b_1
scalar ml9b_k1_mean = r(mean)
capture predict double p9b_2, outcome(#2)
scalar rc_ml9b_k2 = _rc
quietly summarize p9b_2
scalar ml9b_k2_mean = r(mean)
capture predict double p9b_4, outcome(#4)
scalar rc_ml9b_k4 = _rc

quietly mlogit y4 x z, base(3)
capture predict double p19_4, outcome(#4)
scalar rc_ml19_k4 = _rc
quietly summarize p19_4
scalar ml19_k4_mean = r(mean)

* 7. estout rejects esttab-only options & esttab rejects dup/unknown stats suboptions + label/nolabel conflicts (preserving files)
quietly regress y x z
estimates store r3_ols
file open efh using "r3_keep_a.txt", write replace text
file write efh "KEEP_A" _n
file close efh
file open efh using "r3_keep_b.tex", write replace text
file write efh "KEEP_B" _n
file close efh
file open efh using "r3_keep_c.tex", write replace text
file write efh "KEEP_C" _n
file close efh

capture estout r3_ols using "r3_keep_a.txt", replace se
scalar rc_eo_se = _rc
capture estout r3_ols using "r3_keep_a.txt", replace nostar
scalar rc_eo_nostar = _rc
capture estout r3_ols using "r3_keep_a.txt", replace p
scalar rc_eo_p = _rc
capture estout r3_ols using "r3_keep_a.txt", replace ci
scalar rc_eo_ci = _rc
capture esttab r3_ols using "r3_keep_b.tex", replace stats(N, fmt(2) fmt(3))
scalar rc_et_dup_fmt = _rc
capture esttab r3_ols using "r3_keep_b.tex", replace stats(N, bogusopt)
scalar rc_et_bad_sub = _rc
capture esttab r3_ols using "r3_keep_c.tex", replace label nolabel nolabel
scalar rc_et_lab_dup = _rc
capture esttab r3_ols using "r3_keep_c.tex", replace nolabel nolabel label
scalar rc_et_nolab_dup = _rc

* 8. stepwise with i.g retains both 1bn.g and 2.g when both survive, and plain 1.g when one survives
quietly stepwise, pr(.99): regress y x z i.g
local sw_all_cn : colnames e(b)
scalar sw_both_ok = ("`sw_all_cn'" == "x z 1bn.g 2.g _cons")
gen double y_one = 1.0 + 1.5 * x + 4.0 * (g == 1) + 0.8 * cos(_n * 2.3)
quietly stepwise, pr(.01): regress y_one x i.g
local sw_one_cn : colnames e(b)
scalar sw_one_ok = ("`sw_one_cn'" == "x 1.g _cons")
* @OBSERVE
"#;

    let case = DiffCase::new(
        "crater_m3b_r3_est_margins_factor_mlogit_and_tables_parity",
        script,
    )
    .require_addons(["estout"])
    .require_scalars(counted(52, script_scalars(script)))
    .capture_output_files(["r3_keep_a.txt", "r3_keep_b.tex", "r3_keep_c.tex"])
    .tolerances(1e-4, 1e-3);

    run_case_from_env(&case, &GoldenStore::workspace_default()).expect(
        "M3b R3 estimation/margins/factor/mlogit/tables parity must match StataNow/SE 19.5",
    );
}

#[test]
fn crater_m3b_r4_est_factor_margins_mlogit_stepwise_and_tables_parity() {
    let script = r#"
clear all
set obs 150
gen int g = mod(_n, 3)
gen int g3 = 1 + mod(_n, 3)
gen int g4 = 1 + mod(_n, 4)
gen int h = mod(_n, 2)
gen double x = mod(_n * 7, 13) * 0.5 - 2.0
gen double u = mod(_n * 73 + 11, 101) / 101
gen double y = 4.0 + 1.8 * (g == 1) + 5.4 * (g == 2) + 0.9 * x + 0.4 * (g == 2) * x + (u - 0.5)
gen byte yb = (u < 0.25 + 0.04 * x + 0.12 * g)
gen int yo = 1 + (u < 0.35 + 0.03 * x) + (u < 0.6 + 0.03 * x + 0.07 * g)
gen int ym = cond(mod(_n, 10) < 4, 2, cond(mod(_n, 10) < 7, 5, 9))
label define ymlbl 2 "low" 5 "mid" 9 "high"
label values ym ymlbl

* 1. Factor single-level base, omitted smallest level, grouping/sorting, fvset base, interaction propagation
quietly regress y 0o.g 1.g 2.g x
local cn_0o : colnames e(b)
scalar fac_0o_ok = ("`cn_0o'" == "0b.g 1.g 2.g x _cons") & (e(rank) == 4)
scalar fac_0o_rss = e(rss)

quietly regress y 2o.g3 3.g3 x
local cn_2o : colnames e(b)
scalar fac_2o_ok = ("`cn_2o'" == "2b.g3 3.g3 x _cons") & (e(rank) == 3)

quietly regress y 2.g x 1.g
local cn_ord : colnames e(b)
scalar fac_ord_ok = ("`cn_ord'" == "1b.g 2.g x _cons") & (e(rank) == 3)

fvset base 2 g
quietly regress y 1.g 2.g x
local cn_fv2 : colnames e(b)
scalar fac_fv2_ok = ("`cn_fv2'" == "1.g 2b.g x _cons") & (e(rank) == 3)
scalar fac_fv2_rss = e(rss)
fvset base default g

quietly regress y 1.g 2.g x 1.g#c.x 2.g#c.x
local cn_int : colnames e(b)
scalar fac_int_ok = ("`cn_int'" == "1b.g 2.g x 1b.g#co.x 2.g#c.x _cons") & (e(rank) == 4)
scalar fac_int_rss = e(rss)

quietly regress y x 1.g#c.x 2.g#c.x
local cn_int_nobase : colnames e(b)
scalar fac_int_bn_ok = ("`cn_int_nobase'" == "x 1bn.g#c.x 2.g#c.x _cons") & (e(rank) == 4)

* 2. margins at() rejects level absent from e(b) before touching saving(), eydx allowed on 1.g, eyex/dyex rejected
quietly regress y 1.g 2.g x
file open fh using "r4_excl_keep.dta", write replace text
file write fh "EXCL_SENTINEL" _n
file close fh
capture margins, at(g=0) saving("r4_excl_keep.dta", replace)
scalar rc_marg_at_excl = _rc

quietly logit yb 1.g x
margins, eydx(g)
matrix M_LEY = r(b)
scalar m_logit_eydx = M_LEY[1, 1]
margins, eydx(*)
matrix M_LEYS = r(b)
scalar m_logit_eydx_star = M_LEYS[1, 1]
capture margins, eyex(g)
scalar rc_logit_eyex = _rc
capture margins, dyex(g)
scalar rc_logit_dyex = _rc

quietly poisson yo 2.g x
margins, eydx(g)
matrix M_PEY = r(b)
scalar m_pois_eydx = M_PEY[1, 1]
capture margins, eyex(g)
scalar rc_pois_eyex = _rc

quietly ologit yo 1.g x
margins, eydx(g) predict(outcome(2))
matrix M_OEY = r(b)
scalar m_olog_eydx = M_OEY[1, 1]
capture margins, eyex(g) predict(outcome(2))
scalar rc_olog_eyex = _rc
capture margins, dyex(g) predict(outcome(2))
scalar rc_olog_dyex = _rc

* 3. margins saving() _at1=.o, _at2=x, _deriv=2..4
quietly regress y i.g x
margins, dydx(*) over(h) at(x=(1.5 5.5)) saving("r4_grid.dta", replace)
preserve
use "r4_grid.dta", clear
local lbl1 : variable label _at1
local lbl2 : variable label _at2
scalar grid_ok = ("`lbl1'" == "g") & ("`lbl2'" == "x") ///
    & (_at1[1] == .o) & (abs(_at2[1] - 1.5) < 1e-9) & (abs(_at2[3] - 5.5) < 1e-9) ///
    & (_deriv[1] == 2) & (_deriv[_N] == 4) & (_N == 12)
restore

* 4. Legacy version 10 mlogit: predict & margins outcome(label_of_base), outcome(#k), predict(pr/xb)
version 10: quietly mlogit ym x, base(5)
predict double p_mid, outcome(mid)
quietly summarize p_mid
scalar v10_pred_mid = r(mean)
margins, predict(outcome(mid))
matrix M_V10_MID = r(b)
scalar v10_marg_mid = M_V10_MID[1, 1]
margins, predict(outcome(#1))
matrix M_V10_K1 = r(b)
scalar v10_marg_k1 = M_V10_K1[1, 1]
capture margins, predict(outcome(#3))
scalar rc_v10_marg_k3 = _rc
capture margins, predict(pr)
scalar rc_v10_marg_pr = _rc
capture margins, predict(xb)
scalar rc_v10_marg_xb = _rc
capture predict double p_v10_plain, pr
scalar rc_v10_pred_plain = _rc

version 19: quietly mlogit ym x, base(5)
margins, predict(pr)
matrix M_V19_PR = r(b)
local cn_v19_pr : colnames M_V19_PR
scalar v19_marg_pr_ok = ("`cn_v19_pr'" == "_cons")
scalar v19_marg_pr_val = M_V19_PR[1, 1]
capture predict double p_v19_plain, pr
scalar rc_v19_pred_plain = _rc

* 5. stepwise with parenthesized (i.g4) does not double-tag 3bn.g4
gen double y4 = 1.5 + 0.8 * x + 1.2 * g4 + (u - 0.5)
quietly stepwise, pr(.5): regress y4 x (i.g4)
local cn_sw4 : colnames e(b)
scalar sw_paren_ok = ("`cn_sw4'" == "x 2bn.g4 3.g4 4.g4 _cons")

* 6. esttab / estout stats() suboption abbrevs, case-sensitivity, estout guards, sentinel preservation
quietly regress y x
estimates store r4_m1
capture esttab r4_m1 using "r4_et_f.tex", replace stats(N r2, f(0 3))
scalar rc_et_sub_f = _rc
capture esttab r4_m1 using "r4_et_l.tex", replace stats(N r2, l("Obs" "R2"))
scalar rc_et_sub_l = _rc
capture esttab r4_m1 using "r4_et_lay.tex", replace stats(N r2, lay(@ @))
scalar rc_et_sub_lay = _rc

file open fh using "r4_sent_et.tex", write replace text
file write fh "ET_SENTINEL" _n
file close fh
file open fh using "r4_sent_eo.txt", write replace text
file write fh "EO_SENTINEL" _n
file close fh

capture esttab r4_m1 using "r4_sent_et.tex", replace stats(N, fmts(2))
scalar rc_et_fmts = _rc
capture esttab r4_m1 using "r4_sent_et.tex", replace stats(N, pchar)
scalar rc_et_pchar_bare = _rc
capture esttab r4_m1 using "r4_sent_et.tex", replace stats(N, fmt)
scalar rc_et_fmt_bare = _rc
capture esttab r4_m1 using "r4_sent_et.tex", replace nostar nostars
scalar rc_et_nostars = _rc
capture esttab r4_m1 using "r4_sent_et.tex", replace noeqlabels
scalar rc_et_noeqlab = _rc
capture esttab r4_m1 using "r4_sent_et.tex", REPLACE
scalar rc_et_uc_rep = _rc
capture estout r4_m1 using "r4_sent_eo.txt", replace nodepvars nodepvars
scalar rc_eo_nodep = _rc
capture estout r4_m1 using "r4_sent_eo.txt", replace r2
scalar rc_eo_r2 = _rc
capture estout r4_m1 using "r4_sent_eo.txt", REPLACE
scalar rc_eo_uc_rep = _rc
* @OBSERVE
"#;

    let case = DiffCase::new(
        "crater_m3b_r4_est_factor_margins_mlogit_stepwise_and_tables_parity",
        script,
    )
    .require_addons(["estout"])
    .require_scalars(counted(43, script_scalars(script)))
    .capture_output_files([
        "r4_excl_keep.dta",
        "r4_sent_et.tex",
        "r4_sent_eo.txt",
        "r4_et_f.tex",
        "r4_et_l.tex",
        "r4_et_lay.tex",
    ])
    .tolerances(1e-4, 1e-3);

    run_case_from_env(&case, &GoldenStore::workspace_default()).expect(
        "M3b R4 estimation/factor/margins/mlogit/stepwise/tables parity must match StataNow/SE 19.5",
    );
}

#[test]
fn crater_m3b_r5_est_factor_eydx_stepwise_mlogit_and_tables_parity() {
    let script = r#"
clear all
set obs 180
gen int k = mod(_n, 3)
gen int k1 = 1 + mod(_n, 3)
gen int q4 = 1 + mod(floor(_n / 5), 4)
gen int yr = 2001 + mod(_n, 5)
gen byte tr = mod(_n, 2)
gen double z = mod(_n * 13, 19) * 0.25 - 2.0
gen double w = mod(_n * 29 + 7, 53) / 53
gen double u = mod(_n * 97 + 17, 131) / 131
gen double y = 6.5 + 1.4 * z + 2.7 * k + 0.6 * q4 + 0.5 * k * z + 0.8 * w * q4 + (u - 0.5)
gen double yneg = -3.0 + 1.2 * z + 2.0 * k + (u - 0.5)
gen byte yb = (0.4 * z - 0.8 * w + 0.5 * (k == 1) + 0.9 * (k == 2) + u > 0.7)
gen int yc = 1 + (0.3 * z + 0.4 * k + u > 0.6) + (0.3 * z + 0.4 * k + u > 1.2)
gen int ym = cond(mod(_n, 9) < 3, 2, cond(mod(_n, 9) < 6, 5, 8))
label define ymlbl 2 "low inc" 5 "mid" 8 "high"
label values ym ymlbl

* 1. Factor listed levels with absent ib#. base, fvset base absent from listed levels, standalone full-factor base into interaction
quietly regress y 1.k1 2.k1 ib3.k1#c.z
scalar f_ib3_rank = e(rank)
scalar f_ib3_b1 = _b[1.k1]
scalar f_ib3_b2 = _b[2.k1]

quietly regress y 1.k 2.k z ib0.k#c.z
scalar f_ib0_rank = e(rank)
scalar f_ib0_rss = e(rss)

quietly regress y 2001.yr 2002.yr 2004.yr 2005.yr ib2003.yr#1.tr z
scalar f_ev_rank = e(rank)
scalar f_ev_b2001 = _b[2001.yr]

fvset base 3 k1
quietly regress y 1.k1 2.k1 z
scalar f_fv3_rank = e(rank)
scalar f_fv3_b1 = _b[1.k1]
scalar f_fv3_b2 = _b[2.k1]
fvset base default k1

fvset base 0 k
quietly regress y 1.k 2.k z
scalar f_fv0_rank = e(rank)
scalar f_fv0_rss = e(rss)
fvset base default k

quietly regress y ib1.k z 1.k#c.z 2.k#c.z
local cn_ib1_wz : colnames e(b)
scalar f_ib1_wz_ok = ("`cn_ib1_wz'" == "0.k 1b.k 2.k z 1b.k#co.z 2.k#c.z _cons") & (e(rank) == 5)
scalar f_ib1_wz_rss = e(rss)

quietly regress y ib1.k 1.k#c.z 2.k#c.z
local cn_ib1_nz : colnames e(b)
scalar f_ib1_nz_ok = ("`cn_ib1_nz'" == "0.k 1b.k 2.k 1b.k#c.z 2.k#c.z _cons") & (e(rank) == 5)
scalar f_ib1_nz_rss = e(rss)

* 2. Multi-level factor margins, eydx() across regress, poisson, logit, probit, at(), atmeans, plus nonpositive r(459)
quietly regress y i.k z
margins, eydx(k)
matrix B_R = r(b)
matrix V_R = r(V)
scalar m_reg_ey2 = B_R[1, 2]
scalar m_reg_ey3 = B_R[1, 3]
scalar m_reg_v22 = V_R[2, 2]

quietly poisson yc i.k z
margins, eydx(k)
matrix B_P = r(b)
scalar m_pois_ey2 = B_P[1, 2]
scalar m_pois_ey3 = B_P[1, 3]
margins, eydx(*) atmeans
matrix B_PA = r(b)
scalar m_pois_atm2 = B_PA[1, 2]
scalar m_pois_atmz = B_PA[1, 4]

quietly logit yb i.k z
margins, eydx(k)
matrix B_L = r(b)
scalar m_log_ey2 = B_L[1, 2]
scalar m_log_ey3 = B_L[1, 3]

quietly probit yb i.k z w
margins, eydx(k) at(z=0)
matrix B_PR = r(b)
scalar m_prob_ey2 = B_PR[1, 2]

quietly regress yneg i.k z
capture margins, eydx(k)
scalar rc_eydx_neg = _rc

* 3. margins saving() suboption case/dup guards (preserving sentinels) & _deriv coding (plain 1..3 + 105-level int widening)
quietly regress y i.k z
file open fh using "r5_m_up.dta", write replace text
file write fh "R5_M_UP_KEEP" _n
file close fh
file open fh using "r5_m_dup.dta", write replace text
file write fh "R5_M_DUP_KEEP" _n
file close fh
capture margins, eydx(k) saving("r5_m_up.dta", REPLACE)
scalar rc_m_sav_uc = _rc
capture margins, eydx(k) saving("r5_m_dup.dta", replace replace)
scalar rc_m_sav_dup = _rc

margins, dydx(*) saving("r5_m_plain.dta", replace)
preserve
use "r5_m_plain.dta", clear
scalar m_plain_deriv_ok = (_N == 3) & (_deriv[1] == 1) & (_deriv[2] == 2) & (_deriv[3] == 3)
restore

* 4. stepwise with (i.q4) (c.w#i.q4) and (i.q4) (i.q4#c.z) preserves exact Stata colnames and rank
capture stepwise, pr(.5): regress y z (i.q4) (c.w#i.q4)
scalar rc_sw_int1 = _rc
local cn_sw_int1 : colnames e(b)
scalar sw_int1_ok = ("`cn_sw_int1'" == "z 2.q4 3.q4 4.q4 1b.q4#c.w 2.q4#c.w 3.q4#c.w 4.q4#c.w _cons") & (e(rank) == 9)
capture stepwise, pr(.5): regress y z (i.q4) (i.q4#c.w)
scalar rc_sw_int2 = _rc
scalar sw_int2_rank = e(rank)
capture stepwise, pr(.99): regress y z (i.q4) (i.q4#c.z)
scalar rc_sw_int3 = _rc
scalar sw_int3_rank = e(rank)

* 5. Legacy version 10 mlogit predict xb/stdp without outcome() -> r(198) + no vars; ologit/oprobit & modern mlogit outcome(label)
version 10: quietly mlogit ym z, base(5)
capture predict double p_xb_v10, xb
scalar rc_v10_xb = _rc
capture confirm variable p_xb_v10
scalar rc_v10_xb_var = _rc
capture predict double p_sp_v10, stdp
scalar rc_v10_stdp = _rc
capture confirm variable p_sp_v10
scalar rc_v10_stdp_var = _rc

version 19: quietly ologit ym z
capture predict double p_olog_lbl, pr outcome(mid)
scalar rc_olog_lbl = _rc
quietly oprobit ym z
capture predict double p_oprob_lbl, pr outcome(mid)
scalar rc_oprob_lbl = _rc
quietly mlogit ym z
capture predict double p_mlog_spc, pr outcome("low inc")
scalar rc_mlog_spc = _rc
capture predict double p_mlog_mid, pr outcome(mid)
scalar rc_mlog_mid = _rc

* 6. estout/esttab labels() suboptions, scalars() comma guard, stats(..., s) abbrev, sentinel preservation
quietly regress y z
estimates store r5_m1
file open fh using "r5_eo_keep.txt", write replace text
file write fh "R5_EO_KEEP" _n
file close fh
file open fh using "r5_et_keep.tex", write replace text
file write fh "R5_ET_KEEP" _n
file close fh
file open fh using "r5_sca_keep.tex", write replace text
file write fh "R5_SCA_KEEP" _n
file close fh

capture estout r5_m1 using "r5_eo_keep.txt", replace stats(N, l(Obs, fmt(2)))
scalar rc_eo_lfmt = _rc
capture esttab r5_m1 using "r5_et_keep.tex", replace s(N, l(Obs, fmt(2)))
scalar rc_et_lfmt = _rc
capture esttab r5_m1 using "r5_sca_keep.tex", replace sca(N, fmt(1))
scalar rc_et_scasub = _rc
capture esttab r5_m1 using "r5_et_s.tex", replace stats(N r2, s)
scalar rc_et_stats_s = _rc
capture estout r5_m1 using "r5_eo_lp.txt", replace stats(N, l(Obs, prefix($) suffix($)))
scalar rc_eo_lpre = _rc

* 7. 105-level saved margins _deriv widens cleanly from byte to int without missing overflow
clear
set obs 420
gen int g105 = mod(_n, 105)
gen double x = mod(_n, 11)
gen double y = 3 + x + 2 * g105 + mod(_n, 5)
quietly regress y i.g105 x
margins, dydx(*) saving("r5_m105.dta", replace)
use "r5_m105.dta", clear
local ty105 : type _deriv
scalar m105_ok = ("`ty105'" == "int") & (_N == 105) & (_deriv[1] == 1) & (_deriv[104] == 104) & (_deriv[105] == 105)
* @OBSERVE
"#;

    let case = DiffCase::new(
        "crater_m3b_r5_est_factor_eydx_stepwise_mlogit_and_tables_parity",
        script,
    )
    .require_addons(["estout"])
    .require_scalars(counted(50, script_scalars(script)))
    .capture_output_files([
        "r5_m_up.dta",
        "r5_m_dup.dta",
        "r5_eo_keep.txt",
        "r5_et_keep.tex",
        "r5_sca_keep.tex",
    ])
    .tolerances(1e-4, 1e-3);

    run_case_from_env(&case, &GoldenStore::workspace_default()).expect(
        "M3b R5 estimation/factor/eydx/stepwise/mlogit/tables parity must match StataNow/SE 19.5",
    );
}

#[test]
fn crater_m3b_r6_est_factor_stepwise_margins_mlogit_and_tables_parity() {
    let script = r#"
clear all
set obs 150
gen int g = mod(_n, 3)
gen int h = mod(_n, 4)
gen double x = mod(_n * 5, 11)
gen double z = mod(_n * 3, 7)
gen double y = 4 + 1.2 * x + 4.5 * g + mod(_n, 5)
gen double big = 1000000000 + 0.5 * x + 1.5 * g
gen int ym = cond(mod(_n, 10) < 4, 2, cond(mod(_n, 10) < 7, 5, 9))
label define ymlbl6 2 "low inc" 5 "mid" 9 "high"
label values ym ymlbl6

* 1. esttab/estout stats(..., s(1)/star(1)) r(7) sentinel preservation + labels(..., prefix/suffix) rendering
quietly regress y i.g x
estimates store r6_m1
file open fh using "r6_et_s1.tex", write replace text
file write fh "R6_ET_S1_KEEP" _n
file close fh
file open fh using "r6_eo_s1.txt", write replace text
file write fh "R6_EO_S1_KEEP" _n
file close fh
capture esttab r6_m1 using "r6_et_s1.tex", replace stats(N r2, s(1))
scalar rc_et_s1 = _rc
capture estout r6_m1 using "r6_eo_s1.txt", replace stats(N r2, star(1))
scalar rc_eo_s1 = _rc
estout r6_m1 using "r6_eo_ps.txt", replace stats(N, labels(Obs, prefix(AA) suffix(BB)))

* 2. margins option case-sensitivity, flag arg guard, duplicate guard (preserving sentinels)
file open fh using "r6_m_uc.dta", write replace text
file write fh "R6_M_UC_KEEP" _n
file close fh
file open fh using "r6_m_arg.dta", write replace text
file write fh "R6_M_ARG_KEEP" _n
file close fh
file open fh using "r6_m_dup.dta", write replace text
file write fh "R6_M_DUP_KEEP" _n
file close fh
capture margins, dydx(g) SAVING("r6_m_uc.dta", replace)
scalar rc_m_uc_sav = _rc
capture margins, dydx(g) saving("r6_m_arg.dta", replace) atmeans(bad)
scalar rc_m_arg_atm = _rc
capture margins, dydx(g) saving("r6_m_dup.dta", replace) nose nose
scalar rc_m_dup_nose = _rc

* 3. margins eydx(level.var) single-level factor derivatives
margins, eydx(1.g)
matrix B1G = r(b)
local cn_ey1g : colnames B1G
scalar m_ey1g_ok = ("`cn_ey1g'" == "0b.g 1.g")
scalar m_ey1g_v1 = B1G[1, 1]
scalar m_ey1g_v2 = B1G[1, 2]

margins, eydx(0.g)
matrix B0G = r(b)
scalar m_ey0g_cols = colsof(B0G)

* 4. Saved margins: double precision, repeated at() _atopt codes, 105-point _at int widening
quietly regress big i.g x
margins, at(x=(0 1)) saving("r6_dbl.dta", replace double)
preserve
use "r6_dbl.dta", clear
local ty_dbl : type _margin
scalar m_dbl_ok = ("`ty_dbl'" == "double")
scalar m_dbl_diff = _margin[2] - _margin[1]
restore

quietly regress y i.g x
margins, dydx(*) at(x=0) at(x=2) saving("r6_atopt.dta", replace double)
preserve
use "r6_atopt.dta", clear
scalar m_atopt_ok = (_N == 6) & (_at[1] == 1) & (_at[_N] == 2) & (_atopt[1] == 1) & (_atopt[_N] == 2)
restore

margins, dydx(x) at(x=(0(1)104)) saving("r6_at105.dta", replace)
preserve
use "r6_at105.dta", clear
local ty_at : type _at
scalar m_at105_ok = ("`ty_at'" == "int") & (_N == 105) & (_at[1] == 1) & (_at[100] == 100) & (_at[101] == 101) & (_at[105] == 105)
restore

* 5. Factor expansion: ib1.g 2.g before single-level + explicit base propagation into multi-level interaction
quietly regress y ib1.g 2.g x 1.g#c.x 2.g#c.x
local cn_m0 : colnames e(b)
scalar f_m0_ok = ("`cn_m0'" == "1b.g 2.g x 1b.g#co.x 2.g#c.x _cons") & (e(rank) == 4)
scalar f_m0_rss = e(rss)

quietly regress y 1.g 2.g ib0.g#c.z x 0.g#c.x 1.g#c.x
local cn_m1 : colnames e(b)
scalar f_m1_ok = ("`cn_m1'" == "1.g 2.g 0b.g#c.z 1.g#c.z 2.g#c.z x 0b.g#co.x 1.g#c.x _cons") & (e(rank) == 8)
scalar f_m1_rss = e(rss)

* 6. stepwise full-model expansion: (i.g) (c.x#i.g) and (i.h) (i.h#i.g)
quietly stepwise, pr(.99): regress y x (i.g) (c.x#i.g)
local cn_m2 : colnames e(b)
scalar sw_m2_ok = ("`cn_m2'" == "x 1bn.g 2.g 1bn.g#c.x 2.g#c.x _cons") & (e(rank) == 6)
scalar sw_m2_rss = e(rss)

quietly stepwise, pr(.5): regress y x (i.h) (i.h#i.g)
local cn_m3 : colnames e(b)
scalar sw_m3_ok = ("`cn_m3'" == "x 0b.h#1bn.g 0b.h#2.g 1.h#1bn.g 1.h#2.g 2.h#1bn.g 2.h#2.g 3.h#1bn.g 3.h#2.g _cons") & (e(rank) == 10)
scalar sw_m3_rss = e(rss)

* 7. Legacy mlogit rejects sanitized low_inc (r(303)) & accepts "low inc"; modern rejects duplicate outcome()
version 10: quietly mlogit ym x, base(5)
capture predict double p_san_r6, pr outcome(low_inc)
scalar rc_leg_san = _rc
capture confirm variable p_san_r6
scalar rc_leg_san_var = _rc
capture predict double p_lbl_r6, pr outcome("low inc")
scalar rc_leg_lbl = _rc

version 19: quietly mlogit ym x, base(5)
capture predict double p_dup_r6, pr outcome(5) outcome(2)
scalar rc_mod_dup = _rc
capture confirm variable p_dup_r6
scalar rc_mod_dup_var = _rc
* @OBSERVE
"#;

    let case = DiffCase::new(
        "crater_m3b_r6_est_factor_stepwise_margins_mlogit_and_tables_parity",
        script,
    )
    .require_addons(["estout"])
    .require_scalars(counted(26, script_scalars(script)))
    .capture_output_files([
        "r6_et_s1.tex",
        "r6_eo_s1.txt",
        "r6_eo_ps.txt",
        "r6_m_uc.dta",
        "r6_m_arg.dta",
        "r6_m_dup.dta",
    ])
    .tolerances(1e-4, 1e-3);

    run_case_from_env(&case, &GoldenStore::workspace_default()).expect(
        "M3b R6 estimation/factor/stepwise/margins/mlogit/tables parity must match StataNow/SE 19.5",
    );
}

#[test]
fn crater_m3b_r7_est_factor_stepwise_margins_mlogit_and_tables_parity() {
    let script = r#"
clear all
set obs 150
gen int g = mod(_n, 3)
gen int g4 = 1 + mod(floor(_n / 7), 4)
gen int h = mod(floor(_n / 9), 2)
gen double x = mod(_n, 11) * 0.4 - 1.5
gen double z = mod(_n * 7, 13) * 0.2
gen double y = 2 + 1.2 * x + 4.5 * g + 0.6 * g4 + mod(_n, 5) * 0.5
gen double a = 3 + 1.1 * x + 3.5 * (g == 1) + mod(_n, 5) * 0.3
gen byte yb = (0.8 * x - 0.5 * z + 0.6 * (g == 1) + mod(_n, 5) * 0.25) > 0.7
gen int yo = 1 + (0.4 * x + 0.5 * h + mod(_n, 4) * 0.3 > 0.5) + (0.4 * x + 0.5 * h > 1.0)
gen int ym = cond(mod(_n, 10) < 4, 2, cond(mod(_n, 10) < 8, 5, 9))
label define ymlab_r7 2 "low inc" 5 "mid" 9 "high"
label values ym ymlab_r7

* 1. estout / esttab: reserved names, >32 chars, stats(N 5), star("N r2"), star(N), prefix/suffix fallback, labels() subopts
quietly regress y i.g x
file open fh using "r7_eo_res.txt", write replace text
file write fh "R7_EO_RES_KEEP" _n
file close fh
file open fh using "r7_et_33.tex", write replace text
file write fh "R7_ET_33_KEEP" _n
file close fh
file open fh using "r7_eo_num.txt", write replace text
file write fh "R7_EO_NUM_KEEP" _n
file close fh

capture estout using "r7_eo_res.txt", replace stats(N, star(_N))
scalar rc_eo_res = _rc
capture esttab using "r7_et_33.tex", replace stats(N, star(abcdefghijabcdefghijabcdefghijabc))
scalar rc_et_33 = _rc
capture estout using "r7_eo_num.txt", replace stats(N 5)
scalar rc_eo_num = _rc
estout using "r7_eo_ps.txt", replace stats(N r2, labels(Obs, prefix(AA) suffix(BB)))
estout using "r7_eo_starn.txt", replace stats(N, star(N))
estout using "r7_eo_starq.txt", replace stats(N, star("N r2"))
capture estout using "r7_eo_abbr.txt", replace stats(N r2, labels("Obs" "R2", p("<") s(">") b("x") e("y") er("z") la f rep))
scalar rc_eo_abbr = _rc
capture esttab using "r7_et_nof.txt", replace stats(N r2, labels("Obs" "R2", nofirst nolast nospan nonone))
scalar rc_et_nof = _rc

* 2. factor: ib#.g before matching SingleLevel (ib1.g 1.g 2.g & ib2.g 2.g)
quietly regress y ib1.g 1.g 2.g x
local cn1 : colnames e(b)
scalar f_ib112_ok = ("`cn1'" == "1b.g 2.g x _cons")
scalar f_ib112_rank = e(rank)
scalar f_ib112_rss = e(rss)

quietly regress y ib2.g 2.g x
local cn2 : colnames e(b)
scalar f_ib22_ok = ("`cn2'" == "2b.g x _cons")
scalar f_ib22_rank = e(rank)
scalar f_ib22_rss = e(rss)

* 3. stepwise: multiple listed concrete levels, interactions, and cross-term duplicate x (i.g##c.x)
quietly stepwise, pr(.99): regress y x 1.g 2.g
local sw1 : colnames e(b)
scalar sw_c12_ok = ("`sw1'" == "x 1bn.g 2.g _cons")
scalar sw_c12_rank = e(rank)
scalar sw_c12_rss = e(rss)

quietly stepwise, pr(.99): regress y x 2.g4 3.g4 4.g4
local sw2 : colnames e(b)
scalar sw_g4_ok = ("`sw2'" == "x 2bn.g4 3.g4 4.g4 _cons")
scalar sw_g4_rank = e(rank)
scalar sw_g4_rss = e(rss)

quietly stepwise, pr(.99): regress y x (1.g#c.x) (2.g#c.x)
local sw3 : colnames e(b)
scalar sw_int_ok = ("`sw3'" == "x 1bn.g#c.x 2.g#c.x _cons")
scalar sw_int_rss = e(rss)

quietly stepwise, pr(.99): regress y x (i.g##c.x)
local sw4 : colnames e(b)
scalar sw_dup_ok = ("`sw4'" == "1bn.g 2.g 1bn.g#c.x 2.g#c.x _cons")
scalar sw_dup_rank = e(rank)
scalar sw_dup_rss = e(rss)

* 4. margins: option guards preserving saving() sentinels, lone indicator dydx/eydx, merged/sorted levels, saving() _atopt/base-only
quietly regress y i.g x
file open fh using "r7_m_bare.dta", write replace text
file write fh "R7_M_BARE_KEEP" _n
file close fh
file open fh using "r7_m_conf.dta", write replace text
file write fh "R7_M_CONF_KEEP" _n
file close fh
file open fh using "r7_m_vce.dta", write replace text
file write fh "R7_M_VCE_KEEP" _n
file close fh

capture margins, dydx(g) at saving("r7_m_bare.dta", replace)
scalar rc_m_at_bare = _rc
capture margins, dydx(g) asbalanced asobserved saving("r7_m_conf.dta", replace)
scalar rc_m_asb_aso = _rc
capture margins, dydx(g) nose vce(delta) saving("r7_m_vce.dta", replace)
scalar rc_m_nose_vce = _rc
capture margins, dydx(g) nolegend
scalar rc_m_noleg = _rc
capture margins, dydx(g) noheader
scalar rc_m_nohdr = _rc
capture margins, dydx(g) vce(DELTA)
scalar rc_m_vce_uc = _rc
capture margins, dydx(x) level(90) level(95)
scalar rc_m_dup_lvl = _rc
capture margins, dydx(x) nochainrule nochainrule
scalar rc_m_dup_ncr = _rc

* Lone fitted indicator (regress & poisson)
quietly regress a 1.g x
quietly margins, dydx(1.g)
matrix m_l1 = r(b)
matrix v_l1 = r(V)
local cn_l1 : colnames m_l1
scalar m_lone_ok = ("`cn_l1'" == "1.g")
scalar m_lone_b = m_l1[1, 1]
scalar m_lone_v = v_l1[1, 1]
quietly margins, eydx(1.g)
matrix m_l2 = r(b)
scalar m_lone_ey = m_l2[1, 1]

quietly poisson yo 1.h x
quietly margins, dydx(1.h)
matrix m_p1 = r(b)
scalar m_pois_b = m_p1[1, 1]

* Non-first base order, multi-level merge/dedup, and model-order sorting
quietly regress y ib2.g x
quietly margins, dydx(1.g)
matrix m_b2 = r(b)
local cn_b2 : colnames m_b2
scalar m_ib2_ok = ("`cn_b2'" == "1.g 2b.g")
scalar m_ib2_b1 = m_b2[1, 1]

quietly regress y i.g x
quietly margins, eydx(1.g 2.g)
matrix m_e12 = r(b)
local cn_e12 : colnames m_e12
scalar m_e12_ok = ("`cn_e12'" == "0b.g 1.g 2.g")
scalar m_e12_b2 = m_e12[1, 2]
scalar m_e12_b3 = m_e12[1, 3]

quietly margins, dydx(x 1.g 1.g)
matrix m_ord = r(b)
local cn_ord : colnames m_ord
scalar m_ord_ok = ("`cn_ord'" == "0b.g 1.g x")

* saving(): base-only row, lone-indicator row, single-at missing _atopt, multi-at _atopt
quietly regress y i.g x
quietly margins, dydx(0.g) saving("r7_sa_base.dta", replace double)
preserve
use "r7_sa_base.dta", clear
scalar sa_base_N = _N
scalar sa_base_m = _margin[1]
restore

quietly margins, at(x=0) saving("r7_sa_at1.dta", replace double)
preserve
use "r7_sa_at1.dta", clear
scalar sa_at1_N = _N
scalar sa_at1_at_miss = missing(_at[1])
scalar sa_at1_opt_miss = missing(_atopt[1])
restore

quietly regress a 1.g x
quietly margins, dydx(1.g) saving("r7_sa_lone.dta", replace double)
preserve
use "r7_sa_lone.dta", clear
scalar sa_lone_N = _N
scalar sa_lone_m = _margin[1]
restore

* 5. mlogit predict strict duplicate/arg/case guards + modern margins predict(outcome("low inc"))
quietly version 10: mlogit ym x, base(5)
capture predict double p10_dup, pr pr outcome(2)
scalar rc_v10_dup = _rc
capture confirm variable p10_dup
scalar rc_v10_dup_v = _rc
capture predict double p10_arg, pr(x) outcome(2)
scalar rc_v10_arg = _rc
capture predict double p10_uc, pr OUTCOME(2)
scalar rc_v10_uc = _rc

quietly version 19: mlogit ym x, base(5)
capture predict double p19_dup, xb xb outcome(2)
scalar rc_v19_dup = _rc
capture confirm variable p19_dup
scalar rc_v19_dup_v = _rc
capture predict double p19_uc, stdp OUTCOME(2)
scalar rc_v19_uc = _rc
capture margins, predict(outcome("low inc"))
scalar rc_m_mlog_lbl = _rc
* @OBSERVE
"#;

    let case = DiffCase::new(
        "crater_m3b_r7_est_factor_stepwise_margins_mlogit_and_tables_parity",
        script,
    )
    .require_addons(["estout"])
    .require_scalars(counted(56, script_scalars(script)))
    .capture_output_files([
        "r7_eo_res.txt",
        "r7_et_33.tex",
        "r7_eo_num.txt",
        "r7_eo_ps.txt",
        "r7_eo_starn.txt",
        "r7_eo_starq.txt",
        "r7_m_bare.dta",
        "r7_m_conf.dta",
        "r7_m_vce.dta",
    ])
    .tolerances(1e-4, 1e-3);

    run_case_from_env(&case, &GoldenStore::workspace_default()).expect(
        "M3b R7 estimation/factor/stepwise/margins/mlogit/tables parity must match StataNow/SE 19.5",
    );
}

#[test]
fn crater_m3b_r8_est_factor_stepwise_margins_mlogit_and_tables_parity() {
    let script = r#"
clear all
set obs 120
gen int g = mod(_n,3)
gen int h = mod(_n,4)
gen double x = mod(_n,11)
gen double z = mod(_n,7)
gen double y = 2 + x + 5*g + mod(_n,5)
gen byte yy = mod(_n*5,17) < 3 + x + 1.5*(g==1)
gen int ym = cond(mod(_n,10)<5, 2, cond(mod(_n,10)<8, 5, 9))
label define mlabels 2 "low inc" 5 "mid" 9 "high"
label values ym mlabels

* 1. estout / esttab: quoted primary stats() rejected with r(7) preserving sentinels, star("N r2") ok
quietly regress y i.g x
file open ff using "r8_eo_q.txt", write replace text
file write ff "KEEP" _n
file close ff
file open ff using "r8_et_q.tex", write replace text
file write ff "KEEP" _n
file close ff
file open ff using "r8_eo_qs.txt", write replace text
file write ff "KEEP" _n
file close ff
file open ff using "r8_et_qs.tex", write replace text
file write ff "KEEP" _n
file close ff
capture estout using "r8_eo_q.txt", replace stats("N r2")
scalar rc_eo_q = _rc
capture esttab using "r8_et_q.tex", replace stats("N" r2)
scalar rc_et_q = _rc
capture estout using "r8_eo_qs.txt", replace stats("N r2", star("N r2"))
scalar rc_eo_qs = _rc
capture esttab using "r8_et_qs.tex", replace stats("N r2", star("N r2"))
scalar rc_et_qs = _rc
estout using "r8_eo_ok.txt", replace stats(N, star("N r2"))

* 2. factor ib1.g + 1bn.g conflict (r(198)) and stepwise grouped concrete levels
capture regress y ib1.g 1bn.g 2.g x
scalar rc_fac_conflict = _rc
stepwise, pr(.99): regress y x (1.g 2.g)
scalar sw_grp_rank = e(rank)
scalar sw_grp_rss = e(rss)
stepwise, pr(.99): regress y x (1.g) (2.g)
scalar sw_sep_rank = e(rank)
scalar sw_sep_rss = e(rss)
stepwise, pr(.99): regress y x (0.g 1.g 2.g)
scalar sw_012_rank = e(rank)
scalar sw_012_rss = e(rss)

* 3. margins option validation, duplicates, conflicts, vce(unconditional), predict() sentinels
quietly regress y i.g x
file open ff using "r8_m_cf.dta", write replace text
file write ff "KEEP" _n
file close ff
file open ff using "r8_m_cfdup.dta", write replace text
file write ff "KEEP" _n
file close ff
file open ff using "r8_m_dfdup.dta", write replace text
file write ff "KEEP" _n
file close ff
file open ff using "r8_m_crconf.dta", write replace text
file write ff "KEEP" _n
file close ff
file open ff using "r8_m_unc.dta", write replace text
file write ff "KEEP" _n
file close ff
file open ff using "r8_m_pxb.dta", write replace text
file write ff "KEEP" _n
file close ff
file open ff using "r8_m_pmu.dta", write replace text
file write ff "KEEP" _n
file close ff
file open ff using "r8_m_cl.dta", write replace text
file write ff "KEEP" _n
file close ff
file open ff using "r8_m_notab.dta", write replace text
file write ff "KEEP" _n
file close ff
file open ff using "r8_m_noci.dta", write replace text
file write ff "KEEP" _n
file close ff
capture margins, dydx(g) cformat(%9s) saving("r8_m_cf.dta", replace)
scalar rc_m_cf = _rc
capture margins, dydx(g) cformat(%8.2f) cformat(%8.3f) saving("r8_m_cfdup.dta", replace)
scalar rc_m_cfdup = _rc
capture margins, dydx(g) df(1) df(2) saving("r8_m_dfdup.dta", replace)
scalar rc_m_dfdup = _rc
capture margins, dydx(g) nochainrule chainrule saving("r8_m_crconf.dta", replace)
scalar rc_m_crconf = _rc
capture margins, dydx(g) vce(unconditional) saving("r8_m_unc.dta", replace)
scalar rc_m_unc = _rc
capture margins, dydx(g) predict(XB) saving("r8_m_pxb.dta", replace)
scalar rc_m_pxb = _rc
capture margins, dydx(g) predict(mu) predict(xb) saving("r8_m_pmu.dta", replace)
scalar rc_m_pmu = _rc
capture margins, dydx(g) coeflegend saving("r8_m_cl.dta", replace)
scalar rc_m_cl = _rc
capture margins, dydx(g) notable saving("r8_m_notab.dta", replace)
scalar rc_m_notab = _rc
capture margins, dydx(g) noci nopvalues saving("r8_m_noci.dta", replace)
scalar rc_m_noci = _rc

* 4. margins df(), continuous, saving(), vce() nose, nofvlabel nofvlabel, asbalanced lone indicator
margins, dydx(x) df(3) saving("r8_sa_df3.dta", replace double)
matrix tb = r(table)
scalar m_df3_p = tb[4,1]
scalar m_df3_ll = tb[5,1]
scalar m_df3_ul = tb[6,1]
scalar m_df3_df = tb[7,1]
preserve
use "r8_sa_df3.dta", clear
scalar sa_df3_p = _pvalue[1]
scalar sa_df3_ll = _ci_lb[1]
restore

margins, eydx(1.g) continuous saving("r8_sa_cont.dta", replace double)
matrix tb = r(table)
scalar m_econt_cols = colsof(tb)
scalar m_econt_b2 = tb[1,2]
scalar m_econt_se2 = tb[2,2]
preserve
use "r8_sa_cont.dta", clear
scalar sa_cont_N = _N
scalar sa_cont_d1 = _deriv[1]
scalar sa_cont_m1 = _margin[1]
scalar sa_cont_d2 = _deriv[2]
scalar sa_cont_m2 = _margin[2]
restore

margins, dydx(0.g) saving("r8_sa_base.dta", replace double)
preserve
use "r8_sa_base.dta", clear
scalar sa_base_N = _N
scalar sa_base_dmiss = missing(_deriv[1])
scalar sa_base_m = _margin[1]
restore

capture margins, dydx(g) vce() nose
scalar rc_m_vcenose = _rc
capture margins, dydx(g) nofvlabel nofvlabel
scalar rc_m_nofvl2 = _rc
capture margins, dydx(g) post coeflegend
scalar rc_m_postcl = _rc

quietly logit yy i.g x
margins, dydx(x) df(3)
matrix tb = r(table)
scalar ml_df3_p = tb[4,1]
scalar ml_df3_df = tb[7,1]
margins, dydx(g) cont
matrix tb = r(table)
scalar ml_cont_b2 = tb[1,2]
scalar ml_cont_b3 = tb[1,3]
scalar ml_cont_se2 = tb[2,2]

quietly logit yy 1.g##c.x
margins, dydx(1.g) asbalanced
matrix tb = r(table)
scalar ml_asbal_b = tb[1,1]
scalar ml_asbal_se = tb[2,1]

* 5. mlogit nested predict() case sensitivity and r(303)
quietly version 19: mlogit ym x, base(5)
capture margins, predict(OUTCOME(2))
scalar rc_ml_uc1 = _rc
capture margins, predict(PR outcome(2))
scalar rc_ml_uc2 = _rc
capture margins, predict(outcome(101))
scalar rc_ml_101 = _rc
capture margins, predict(outcome(#4))
scalar rc_ml_h4 = _rc
capture margins, predict(outcome(2.5))
scalar rc_ml_25 = _rc
capture margins, predict(eta outcome(2))
scalar rc_ml_eta = _rc
* @OBSERVE
"#;

    let case = DiffCase::new(
        "crater_m3b_r8_est_factor_stepwise_margins_mlogit_and_tables_parity",
        script,
    )
    .require_addons(["estout"])
    .require_scalars(counted(54, script_scalars(script)))
    .capture_output_files([
        "r8_eo_q.txt",
        "r8_et_q.tex",
        "r8_eo_qs.txt",
        "r8_et_qs.tex",
        "r8_eo_ok.txt",
        "r8_m_cf.dta",
        "r8_m_cfdup.dta",
        "r8_m_dfdup.dta",
        "r8_m_crconf.dta",
        "r8_m_unc.dta",
        "r8_m_pxb.dta",
        "r8_m_pmu.dta",
        "r8_m_cl.dta",
        "r8_m_notab.dta",
        "r8_m_noci.dta",
    ])
    .tolerances(1e-4, 1e-3);

    run_case_from_env(&case, &GoldenStore::workspace_default()).expect(
        "M3b R8 estimation/factor/stepwise/margins/mlogit/tables parity must match StataNow/SE 19.5",
    );
}

#[test]
fn crater_m3b_r9_est_margins_uncond_factor_stepwise_and_tables_parity() {
    let script = r#"
clear all
set obs 120
gen int g = mod(_n, 3)
gen int h = mod(_n, 4)
gen double x = mod(_n, 11)
gen double z = mod(_n, 7)
gen double y = 2 + x + 5*g + mod(_n, 5)
gen byte yy = mod(_n * 5, 17) < 3 + x + 1.5*(g == 1)
gen int ym = cond(mod(_n, 10) < 5, 2, cond(mod(_n, 10) < 8, 5, 9))
label define mlabels 2 "low inc" 5 "mid" 9 "high"
label values ym mlabels

* 1. margins display format validation, large df, df(.), fvwrap float-int, and sentinel preservation
quietly regress y i.g x
file open __s using "r9_mf1.dta", write text replace
file write __s "KEEP" _n
file close __s
file open __s using "r9_mf2.dta", write text replace
file write __s "KEEP" _n
file close __s
file open __s using "r9_mf3.dta", write text replace
file write __s "KEEP" _n
file close __s
file open __s using "r9_mf4.dta", write text replace
file write __s "KEEP" _n
file close __s
file open __s using "r9_eo_fmt.txt", write text replace
file write __s "KEEP" _n
file close __s
file open __s using "r9_et_fmt.tex", write text replace
file write __s "KEEP" _n
file close __s
capture margins, dydx(g) cformat(%9f) saving("r9_mf1.dta", replace)
scalar rc_mf_nodot = _rc
capture margins, dydx(g) cformat(%2.2f) saving("r9_mf2.dta", replace)
scalar rc_mf_dw = _rc
capture margins, dydx(g) pformat(%~7.2f) saving("r9_mf3.dta", replace)
scalar rc_mf_tilde = _rc
capture margins, dydx(g) sformat(%8.8e) saving("r9_mf4.dta", replace)
scalar rc_mf_e88 = _rc

capture margins, dydx(g) cformat("%6.2f") pformat(%9,3f) sformat(%21x)
scalar rc_mf_altok = _rc
capture margins, dydx(g) cformat(%td) fvwrap(2.0)
scalar rc_mf_tdok = _rc
capture margins, dydx(g) df(3 4)
scalar rc_m_df2 = _rc
capture margins, dydx(g) df(2/3)
scalar rc_m_dfsl = _rc

margins, dydx(x) df(.)
matrix __tb = r(table)
scalar m_dfdot_miss = missing(r(df_r))
scalar m_dfdot_p = __tb[4, 1]
scalar m_dfdot_ll = __tb[5, 1]

margins, dydx(x) df(2000000000)
matrix __tb = r(table)
scalar m_df2e9_crit = __tb[8, 1]
scalar m_df2e9_df = __tb[7, 1]

* 2. estout / esttab star("N,r2") & fmt(%9f) -> r(120) with sentinels preserved
capture estout using "r9_eo_c.txt", replace stats(N, star("N,r2"))
scalar rc_eo_comma = _rc
capture esttab using "r9_et_c.tex", replace stats(N, star("N,"))
scalar rc_et_comma = _rc
capture estout using "r9_eo_fmt.txt", replace stats(N, star(N) fmt(%9f))
scalar rc_eo_badfmt = _rc
capture esttab using "r9_et_fmt.tex", replace stats(N, star(N) fmt(%9f))
scalar rc_et_badfmt = _rc

* 3. Multi-predict() after logit (including empty predict() & continuous dydx)
quietly logit yy i.g x
margins, predict(pr) predict(xb)
matrix __tb = r(table)
scalar mp_prxb_cols = colsof(__tb)
scalar mp_prxb_b1 = __tb[1, 1]
scalar mp_prxb_b2 = __tb[1, 2]
scalar mp_prxb_se1 = __tb[2, 1]
scalar mp_prxb_se2 = __tb[2, 2]

margins, predict(xb) predict()
matrix __tb = r(table)
scalar mp_xbe_cols = colsof(__tb)
scalar mp_xbe_b1 = __tb[1, 1]

margins, dydx(g) continuous predict(xb) predict(pr)
matrix __tb = r(table)
scalar mp_cg_cols = colsof(__tb)
scalar mp_cg_b3 = __tb[1, 3]
scalar mp_cg_b4 = __tb[1, 4]

* 4. vce(unconditional) after robust OLS, cluster OLS, robust logit, cluster logit, robust probit, robust poisson
quietly regress y i.g x, vce(robust)
margins, vce(unconditional) df(3)
matrix __tb = r(table)
scalar u_rols_b = __tb[1, 1]
scalar u_rols_se = __tb[2, 1]
scalar u_rols_p = __tb[4, 1]

quietly regress y i.g x, vce(cluster h)
margins, vce(unconditional)
matrix __tb = r(table)
scalar u_cols_b = __tb[1, 1]
scalar u_cols_se = __tb[2, 1]
margins, dydx(x) vce(unconditional)
matrix __tb = r(table)
scalar u_cols_dx_se = __tb[2, 1]

quietly logit yy i.g x, vce(robust)
margins, vce(unconditional)
matrix __tb = r(table)
scalar u_rlog_b = __tb[1, 1]
scalar u_rlog_se = __tb[2, 1]

quietly logit yy i.g x, vce(cluster h)
margins, vce(unconditional)
matrix __tb = r(table)
scalar u_clog_b = __tb[1, 1]
scalar u_clog_se = __tb[2, 1]

quietly probit yy i.g x, vce(robust)
margins, vce(unconditional)
matrix __tb = r(table)
scalar u_rprob_se = __tb[2, 1]

quietly poisson y i.g x, vce(robust)
margins, vce(unconditional)
matrix __tb = r(table)
scalar u_rpois_se = __tb[2, 1]

* 5. mlogit & ologit continuous dydx, empty outcome(), #01 rejection, xb base outcome o._cons
quietly mlogit ym i.g x, base(5)
margins, dydx(g) continuous predict(outcome(9))
matrix __tb = r(table)
scalar ml_cg9_b2 = __tb[1, 2]
scalar ml_cg9_b3 = __tb[1, 3]
scalar ml_cg9_se2 = __tb[2, 2]
margins, predict(outcome())
matrix __tb = r(table)
scalar ml_emp_b1 = __tb[1, 1]
capture margins, predict(outcome(#01))
scalar rc_ml_h01 = _rc
margins, predict(xb outcome(5))
local __bcn : colfullnames r(b)
local __tcn : colfullnames r(table)
scalar ml_xb5_cn_ok = ("`__bcn'" == "_cons") & ("`__tcn'" == "o._cons")

quietly ologit ym i.g x
margins, dydx(g) continuous predict(outcome(5))
matrix __tb = r(table)
scalar ol_cg5_b2 = __tb[1, 2]
scalar ol_cg5_b3 = __tb[1, 3]
scalar ol_cg5_se2 = __tb[2, 2]
margins, predict(outcome())
matrix __tb = r(table)
scalar ol_emp_b1 = __tb[1, 1]

* 6. factor order invariance (ib1.g at end, 1b.g#c.z) and stepwise full-model grouping
quietly regress y 2.g ib1.g 1.g x
local __cn : colnames e(b)
scalar f_r29_ok = (e(rank) == 3) & ("`__cn'" == "1b.g 2.g x _cons")
scalar f_r29_rss = e(rss)

quietly regress y ib1.g 2.g 1.g#c.z x
local __cn : colnames e(b)
scalar f_r18_ok = (e(rank) == 4) & ("`__cn'" == "1b.g 2.g 1b.g#c.z x _cons")
scalar f_r18_rss = e(rss)

quietly stepwise, pr(.99): regress y x (1.g 2.g) 1.g
local __cn : colnames e(b)
scalar sw_10_ok = (e(rank) == 3) & ("`__cn'" == "x 2.g _cons")
scalar sw_10_rss = e(rss)

quietly stepwise, pr(.99): regress y x (1.g 2.g i.g)
local __cn : colnames e(b)
scalar sw_32_ok = (e(rank) == 3) & ("`__cn'" == "x 2.g _cons")

quietly stepwise, pr(.99): regress y x (1.g 2.g z 1.g#c.z 2.g#c.z)
local __cn : colnames e(b)
scalar sw_35_ok = (e(rank) == 5) & ("`__cn'" == "x 2.g z 2.g#c.z _cons")
scalar sw_35_rss = e(rss)

quietly stepwise, pr(.99): regress y x (1.g##c.z 2.g##c.z)
local __cn : colnames e(b)
scalar sw_37_ok = (e(rank) == 4) & ("`__cn'" == "x 2.g 2.g#c.z _cons")
scalar sw_37_rss = e(rss)

quietly stepwise, pr(.99): regress y x (1.g 2.g) (1.g#c.z 2.g#c.z)
local __cn : colnames e(b)
scalar sw_38_ok = (e(rank) == 5) & ("`__cn'" == "x 2bn.g 1.g#c.z 2bn.g#c.z _cons")

quietly stepwise, pr(.99): regress y x (1.g 2.g 0bn.g)
local __cn : colnames e(b)
scalar sw_43_ok = (e(rank) == 4) & ("`__cn'" == "x 0bn.g 1.g _cons")

capture stepwise, pr(.99): regress y x (1.h 2.h) (0.h 3.h)
scalar rc_sw_28 = _rc
capture stepwise, pr(.99): regress y x (1.g 2.g) (i.g#c.z)
scalar rc_sw_39 = _rc
* @OBSERVE
"#;

    let case = DiffCase::new(
        "crater_m3b_r9_est_margins_uncond_factor_stepwise_and_tables_parity",
        script,
    )
    .require_addons(["estout"])
    .require_scalars(counted(64, script_scalars(script)))
    .capture_output_files([
        "r9_mf1.dta",
        "r9_mf2.dta",
        "r9_mf3.dta",
        "r9_mf4.dta",
        "r9_eo_fmt.txt",
        "r9_et_fmt.tex",
    ])
    .tolerances(1e-4, 1e-3);

    run_case_from_env(&case, &GoldenStore::workspace_default()).expect(
        "M3b R9 estimation/margins/uncond/factor/stepwise/tables parity must match StataNow/SE 19.5",
    );
}

#[test]
fn crater_m3b_r10_est_formats_uncond_predict_and_factor_parity() {
    let script = r#"
clear all
set obs 120
gen int g = mod(_n, 3)
gen int h = mod(_n, 4)
gen double x = mod(_n, 11)
gen double z = mod(_n, 7)
gen double y = 2 + x + 5*g + mod(_n, 5)
gen int w = 1 + mod(_n, 4)
gen double ex = 1 + mod(_n, 5)
gen byte yy = mod(_n * 5, 17) < 3 + x + 1.5*(g == 1)
gen int ym = cond(mod(_n, 10) < 5, 2, cond(mod(_n, 10) < 8, 5, 9))

* 1. Datetime & wide numeric display format validation in margins (r(7)) & estout/esttab (r(120)) with sentinels preserved
quietly regress y i.g x
file open __s using "r10_fmt_m1.dta", write text replace
file write __s "KEEP" _n
file close __s
file open __s using "r10_fmt_m2.dta", write text replace
file write __s "KEEP" _n
file close __s
file open __s using "r10_fmt_m3.dta", write text replace
file write __s "KEEP" _n
file close __s
file open __s using "r10_fmt_eo.txt", write text replace
file write __s "KEEP" _n
file close __s
file open __s using "r10_fmt_et.tex", write text replace
file write __s "KEEP" _n
file close __s
file open __s using "r10_areg_u.dta", write text replace
file write __s "KEEP" _n
file close __s
file open __s using "r10_mp_bad.dta", write text replace
file write __s "KEEP" _n
file close __s

capture margins, dydx(g) cformat(%tdDow) saving("r10_fmt_m1.dta", replace)
scalar rc_fmt_m_dow = _rc
capture margins, dydx(g) cformat(%tcHH:MM:S) saving("r10_fmt_m2.dta", replace)
scalar rc_fmt_m_hms = _rc
capture margins, dydx(g) cformat(%00009.3f) saving("r10_fmt_m3.dta", replace)
scalar rc_fmt_m_w5 = _rc
capture margins, dydx(g) cformat(%tdDDmonCCYY) pformat(%0009.3f) sformat(%tg)
scalar rc_fmt_m_ok = _rc

capture estout using "r10_fmt_eo.txt", replace stats(N, fmt(%tdDow))
scalar rc_fmt_eo_dow = _rc
capture esttab using "r10_fmt_et.tex", replace stats(N, fmt(%00009.3f))
scalar rc_fmt_et_w5 = _rc
capture estout using "r10_fmt_eo.txt", replace stats(N, fmt(%00009s))
scalar rc_fmt_eo_s5 = _rc

* 2. areg + margins, vce(unconditional) -> r(322) with saving() sentinel preserved
quietly areg y x z, absorb(h) vce(robust)
capture margins, vce(unconditional) saving("r10_areg_u.dta", replace)
scalar rc_areg_uncond = _rc

* 3. margins predict() normalization (interior/extra empty -> r(198)), outcome() -> r(303), predict(n) -> r(322), multi-eq saving() & 2o._predict
quietly logit yy i.g x
capture margins, predict(pr) predict() predict(xb) saving("r10_mp_bad.dta", replace)
scalar rc_mp_mid_emp = _rc
margins, predict() predict() predict(xb)
matrix __tb = r(table)
scalar mp_log_ee_cols = colsof(__tb)
scalar mp_log_ee_b1 = __tb[1, 1]
scalar mp_log_ee_b2 = __tb[1, 2]
capture margins, predict(outcome(1))
scalar rc_log_out = _rc
capture margins, predict(n)
scalar rc_log_n = _rc

quietly mlogit ym i.g x, base(5)
margins, predict() predict(pr)
matrix __tb = r(table)
scalar mp_ml_epr_cols = colsof(__tb)
scalar mp_ml_epr_b1 = __tb[1, 1]
scalar mp_ml_epr_b4 = __tb[1, 4]
margins, predict(pr outcome(2)) predict(xb outcome(5)) saving("r10_ml_sav.dta", replace)
local __tcn : colfullnames r(table)
scalar mp_ml_2o_ok = ("`__tcn'" == "1bn._predict 2o._predict")
assert mp_ml_2o_ok == 1
preserve
use "r10_ml_sav.dta", clear
scalar sav_ml_N = _N
scalar sav_ml_p1 = _predict[1]
scalar sav_ml_p2 = _predict[2]
scalar sav_ml_m1 = _margin[1]
scalar sav_ml_m2 = _margin[2]
restore

quietly ologit ym i.g x
margins, predict() predict(pr) saving("r10_ol_sav.dta", replace)
matrix __tb = r(table)
scalar mp_ol_epr_cols = colsof(__tb)
preserve
use "r10_ol_sav.dta", clear
scalar sav_ol_N = _N
scalar sav_ol_m1 = _margin[1]
scalar sav_ol_se1 = _se_margin[1]
restore

* 4. vce(unconditional): poisson exposure + predict(ir), fweight/aweight robust & cluster, probit observed Hessian
quietly poisson y i.g x, exposure(ex) vce(cluster h)
margins, predict(ir) vce(unconditional)
matrix __tb = r(table)
scalar u_pois_ir_cl_b = __tb[1, 1]
scalar u_pois_ir_cl_se = __tb[2, 1]
scalar u_pois_ir_cl_p = __tb[4, 1]

quietly poisson y i.g x, exposure(ex) vce(robust)
margins, predict(ir) vce(unconditional)
matrix __tb = r(table)
scalar u_pois_ir_rb_se = __tb[2, 1]

quietly regress y i.g x [fw=w], vce(robust)
margins, dydx(x) vce(unconditional)
matrix __tb = r(table)
scalar u_fw_rb_dx_se = __tb[2, 1]

quietly regress y i.g x [fw=w], vce(cluster h)
margins, vce(unconditional)
matrix __tb = r(table)
scalar u_fw_cl_se = __tb[2, 1]

quietly regress y i.g x [aw=w], vce(robust)
margins, over(g) vce(unconditional)
matrix __tb = r(table)
scalar u_aw_rb_over_se1 = __tb[2, 1]
scalar u_aw_rb_over_se2 = __tb[2, 2]

quietly regress y i.g x [aw=w], vce(cluster h)
margins, vce(unconditional)
matrix __tb = r(table)
scalar u_aw_cl_se = __tb[2, 1]

quietly probit yy i.g x, vce(cluster h)
margins, predict(xb) dydx(x) vce(unconditional)
matrix __tb = r(table)
scalar u_prob_cl_se = __tb[2, 1]

quietly probit yy i.g x, vce(robust)
margins, vce(unconditional)
matrix __tb = r(table)
scalar u_prob_rb_se = __tb[2, 1]

* 5. Factor interaction structural omission & ordering (1.g 2.g i.g#i.h, single-level bn propagation, dedup & grouping)
quietly regress y 1.g 2.g i.g#i.h x
local __cn : colnames e(b)
scalar f10_c1_rank = e(rank)
scalar f10_c1_rss = e(rss)
scalar f10_c1_cn_ok = ("`__cn'" == "1b.g 2.g 0o.g#0b.h 0.g#1.h 0.g#2.h 0.g#3.h 1b.g#0b.h 1b.g#1.h 1b.g#2.h 1b.g#3.h 2o.g#0b.h 2.g#1.h 2.g#2.h 2.g#3.h x _cons")
assert f10_c1_cn_ok == 1

quietly regress y 1.g i.g#i.h x
local __cn : colnames e(b)
scalar f10_c2_rank = e(rank)
scalar f10_c2_rss = e(rss)
scalar f10_c2_cn_ok = ("`__cn'" == "1bn.g 0o.g#0b.h 0.g#1.h 0.g#2.h 0.g#3.h 1bno.g#0b.h 1bn.g#1.h 1bn.g#2.h 1bn.g#3.h 2o.g#0b.h 2.g#1.h 2.g#2.h 2.g#3.h x _cons")

quietly regress y 2.g i.g#i.h x
local __cn : colnames e(b)
scalar f10_c3_rank = e(rank)
scalar f10_c3_rss = e(rss)
scalar f10_c3_cn_ok = ("`__cn'" == "2bn.g 0o.g#0b.h 0.g#1.h 0.g#2.h 0.g#3.h 1o.g#0b.h 1.g#1.h 1.g#2.h 1.g#3.h 2bno.g#0b.h 2bn.g#1.h 2bn.g#2.h 2bn.g#3.h x _cons")

quietly regress y 1.g 2.g 2.g##c.z x
local __cn : colnames e(b)
scalar f10_dup_rank = e(rank)
scalar f10_dup_cn_ok = ("`__cn'" == "1b.g 2.g z 2.g#c.z x _cons")
assert f10_dup_cn_ok == 1

quietly regress y ib1.g##c.z 1.g 2.g x
local __cn : colnames e(b)
scalar f10_ord_rank = e(rank)
scalar f10_ord_cn_ok = ("`__cn'" == "1b.g 2.g z 0.g#c.z 1b.g#co.z 2.g#c.z x _cons")
assert f10_ord_cn_ok == 1

quietly regress y 2.g 2.g#c.z 1.g#c.z x
local __cn : colnames e(b)
scalar f10_grp_rank = e(rank)
scalar f10_grp_cn_ok = ("`__cn'" == "2bn.g 1.g#c.z 2bn.g#c.z x _cons")
assert f10_grp_cn_ok == 1
* @OBSERVE
"#;

    let case = DiffCase::new(
        "crater_m3b_r10_est_formats_uncond_predict_and_factor_parity",
        script,
    )
    .require_addons(["estout"])
    .require_scalars(counted(53, script_scalars(script)))
    .capture_output_files([
        "r10_fmt_m1.dta",
        "r10_fmt_m2.dta",
        "r10_fmt_m3.dta",
        "r10_fmt_eo.txt",
        "r10_fmt_et.tex",
        "r10_areg_u.dta",
        "r10_mp_bad.dta",
    ])
    .tolerances(1e-4, 1e-3);

    run_case_from_env(&case, &GoldenStore::workspace_default()).expect(
        "M3b R10 estimation/formats/uncond/predict/factor parity must match StataNow/SE 19.5",
    );
}

#[test]
fn crater_m3b_r11_est_formats_vce_predict_saving_factor_parity() {
    // M3b R11 regressions:
    // 1. Display format validation (`%08H`/`%016L`/`%td!x!x`/`%td!!!x` valid, `%tcMonth_Y` &
    //    >56-byte datetime rejected, `margins` dot-width<=9 datetime -> r(198) preserving KEEP).
    // 2. `margins, vce(unconditional)`: `if`/`in` sample subset & `[fw]` + `noweights` -> r(459)
    //    preserving KEEP; `noesample` ignored; `[aw]`/`[pw]` + `noweights` exact SEs; contrasts
    //    `r.g` and `over(r.g)` exact SEs.
    // 3. `margins, predict( )` whitespace vs `predict()`, `outcome()`/`pr outcome(#1)`/`ir` rules.
    // 4. Multi-eq `ologit`/`mlogit`/`oprobit` `saving()` exact schema (`_m1`, `_at1`, `_at2`,
    //    `_by1` after `_ci_ub`) and `_at`/`_atopt`/`_m1` values.
    // 5. Factor interaction base propagation (`2.g ib2.g#i.h x` rank 11), `bn.` position/target,
    //    `SingleLevel#Factor` sorting, and interaction deduplication (with `assert == 1`).
    let script = r#"
clear all
set obs 120
gen int g = mod(_n, 3)
gen int h = mod(_n, 4)
gen double x = mod(_n, 11)
gen double z = mod(_n, 7)
gen double y = 2 + x + 5*g + mod(_n, 5)
gen int w = 1 + mod(_n, 4)
gen double ex = 1 + mod(_n, 5)
gen byte yy = mod(_n * 5, 17) < 3 + x + 1.5*(g == 1)
gen int ym = cond(mod(_n, 10) < 5, 2, cond(mod(_n, 10) < 8, 5, 9))

* 1. Display format validation & KEEP sentinels
quietly regress y i.g##c.x z, vce(robust)
capture noisily margins, cformat(%08H)
scalar rc_f11_08H = _rc
capture noisily margins, cformat(%016L)
scalar rc_f11_016L = _rc
capture noisily margins, cformat(%td!x!x)
scalar rc_f11_esc = _rc
capture noisily margins, cformat(%td!!!x)
scalar rc_f11_esc3 = _rc

file open __s using "r11_fmt_dot.dta", write text replace
file write __s "KEEP" _n
file close __s
capture noisily margins, cformat(%tcHH.MM.SS) saving("r11_fmt_dot.dta", replace)
scalar rc_f11_dot = _rc

file open __s using "r11_fmt_mix.dta", write text replace
file write __s "KEEP" _n
file close __s
capture noisily margins, cformat(%tcMonth_Y) saving("r11_fmt_mix.dta", replace)
scalar rc_f11_mix = _rc

file open __s using "r11_fmt_eo.txt", write text replace
file write __s "KEEP" _n
file close __s
capture estout using "r11_fmt_eo.txt", replace stats(N, fmt(%tcMonth_Y))
scalar rc_f11_eo_mix = _rc

capture estout using "r11_fmt_eo_ok.txt", replace stats(N, fmt(%08H))
scalar rc_f11_eo_08H = _rc

* 2. vce(unconditional): r(459) sentinels, contrasts, aw/pw noweights, noesample
file open __s using "r11_vce_if.dta", write text replace
file write __s "KEEP" _n
file close __s
capture noisily margins if h!=2, vce(unconditional) saving("r11_vce_if.dta", replace)
scalar rc_u11_if = _rc

margins r.g, vce(unconditional)
matrix __tb = r(table)
scalar u11_rg_b1 = __tb[1, 1]
scalar u11_rg_se1 = __tb[2, 1]
scalar u11_rg_se2 = __tb[2, 2]

margins, over(r.g) vce(unconditional)
matrix __tb = r(table)
scalar u11_org_b1 = __tb[1, 1]
scalar u11_org_se1 = __tb[2, 1]
scalar u11_org_se2 = __tb[2, 2]

quietly regress y i.g##c.x z [fw=w], vce(robust)
file open __s using "r11_vce_fw.dta", write text replace
file write __s "KEEP" _n
file close __s
capture noisily margins, noweights vce(unconditional) saving("r11_vce_fw.dta", replace)
scalar rc_u11_fw_nw = _rc

quietly regress y i.g##c.x z [aw=w], vce(robust)
margins, noweights vce(unconditional)
matrix __tb = r(table)
scalar u11_aw_nw_se = __tb[2, 1]
margins, noweights dydx(x) vce(unconditional)
matrix __tb = r(table)
scalar u11_aw_nw_dx_se = __tb[2, 1]

quietly regress y i.g##c.x z [aw=w], vce(cluster h)
margins, noweights vce(unconditional)
matrix __tb = r(table)
scalar u11_aw_cl_nw_se = __tb[2, 1]

quietly poisson y i.g##c.x z [pw=w], vce(robust) exposure(ex)
margins, noweights vce(unconditional)
matrix __tb = r(table)
scalar u11_pw_pois_se = __tb[2, 1]

quietly regress y i.g##c.x z if h!=2, vce(robust)
margins, noesample vce(unconditional)
matrix __tb = r(table)
scalar u11_noes_b = __tb[1, 1]
scalar u11_noes_se = __tb[2, 1]

* 3. margins predict( ) whitespace vs predict(), outcome(), ir/n
quietly regress y i.g x
margins, predict( ) predict(xb)
matrix __tb = r(table)
scalar mp11_reg_ws_cols = colsof(__tb)

file open __s using "r11_pred_ws.dta", write text replace
file write __s "KEEP" _n
file close __s
capture noisily margins, predict(xb) predict( ) saving("r11_pred_ws.dta", replace)
scalar rc_mp11_ws_tail = _rc

quietly logit yy i.g x
margins, predict(outcome())
matrix __tb = r(table)
scalar mp11_log_out0_b = __tb[1, 1]
capture margins, predict(ir)
scalar rc_mp11_log_ir = _rc
capture margins, predict(ir) predict(n)
scalar rc_mp11_log_irn = _rc
capture margins, predict(pr outcome())
scalar rc_mp11_log_pro0 = _rc
capture margins, predict(pr outcome(#1))
scalar rc_mp11_log_pro1 = _rc
capture margins, predict(pr outcome(2))
scalar rc_mp11_log_pro2 = _rc

quietly mlogit ym i.g x, base(5)
margins, predict( )
matrix __tb = r(table)
scalar mp11_ml_ws_cols = colsof(__tb)
scalar mp11_ml_ws_b1 = __tb[1, 1]

* 4. Multi-eq margins, saving() schema & values
margins g, at(x=(1 3)) at(x=7) predict(pr outcome(2)) saving("r11_ml_sav.dta", replace)
preserve
use "r11_ml_sav.dta", clear
unab __cn : _all
scalar sav11_ml_cols_ok = ("`__cn'" == "_deriv _term _predict _at _atopt _margin _se_margin _statistic _pvalue _ci_lb _ci_ub _m1 _at1 _at2")
assert sav11_ml_cols_ok == 1
scalar sav11_ml_opt1 = _atopt[1]
scalar sav11_ml_opt7 = _atopt[7]
scalar sav11_ml_m1_1 = _m1[1]
scalar sav11_ml_m1_9 = _m1[9]
restore

quietly ologit ym i.g x
margins, over(h) at(x=7) saving("r11_ol_sav.dta", replace)
preserve
use "r11_ol_sav.dta", clear
unab __cn : _all
scalar sav11_ol_cols_ok = ("`__cn'" == "_deriv _term _predict _at _atopt _margin _se_margin _statistic _pvalue _ci_lb _ci_ub _at1 _at2 _by1")
assert sav11_ol_cols_ok == 1
scalar sav11_ol_at1 = _at[1]
scalar sav11_ol_opt1 = _atopt[1]
restore

* 5. Factor interactions: explicit base propagation, bn. target, sorting & dedup
quietly regress y 2.g ib2.g#i.h x
local __cn : colnames e(b)
scalar f11_r42_rank = e(rank)
scalar f11_r42_rss = e(rss)
scalar f11_r42_ok = ("`__cn'" == "2b.g 0o.g#0b.h 0.g#1.h 0.g#2.h 0.g#3.h 1o.g#0b.h 1.g#1.h 1.g#2.h 1.g#3.h 2b.g#0b.h 2b.g#1.h 2b.g#2.h 2b.g#3.h x _cons")
assert f11_r42_ok == 1

quietly regress y ib2.g#i.h 2.g x
local __cn : colnames e(b)
scalar f11_r43_rank = e(rank)
scalar f11_r43_rss = e(rss)
scalar f11_r43_ok = ("`__cn'" == "0o.g#0b.h 0.g#1.h 0.g#2.h 0.g#3.h 1o.g#0b.h 1.g#1.h 1.g#2.h 1.g#3.h 2b.g#0b.h 2b.g#1.h 2b.g#2.h 2b.g#3.h 2b.g x _cons")
assert f11_r43_ok == 1

quietly regress y i.g#i.h 1.g x
local __cn : colnames e(b)
scalar f11_r6_ok = ("`__cn'" == "0bno.g#0b.h 0bn.g#1.h 0bn.g#2.h 0bn.g#3.h 1o.g#0b.h 1.g#1.h 1.g#2.h 1.g#3.h 2o.g#0b.h 2.g#1.h 2.g#2.h 2.g#3.h 1.g x _cons")
assert f11_r6_ok == 1

quietly regress y i.g##i.h 1.g x
local __cn : colnames e(b)
scalar f11_r24_ok = ("`__cn'" == "1bn.g 0b.h 1.h 2.h 3.h 0o.g#0b.h 0.g#1.h 0.g#2.h 0.g#3.h 1bno.g#0b.h 1bn.g#1.h 1bn.g#2.h 1bn.g#3.h 2o.g#0b.h 2o.g#1o.h 2o.g#2o.h 2o.g#3o.h x _cons")
assert f11_r24_ok == 1

quietly regress y 1.g 2.g#i.h 1.g#i.h x
local __cn : colnames e(b)
scalar f11_r33_ok = ("`__cn'" == "1bn.g 1bno.g#0b.h 1bn.g#1.h 1bn.g#2.h 1bn.g#3.h 2o.g#0b.h 2.g#1.h 2.g#2.h 2.g#3.h x _cons")
assert f11_r33_ok == 1

quietly regress y 1bn.g i.g#i.h x
local __cn : colnames e(b)
scalar f11_r122_ok = ("`__cn'" == "1bn.g 0o.g#0b.h 0.g#1.h 0.g#2.h 0.g#3.h 1bno.g#0b.h 1bn.g#1.h 1bn.g#2.h 1bn.g#3.h 2o.g#0b.h 2.g#1.h 2.g#2.h 2.g#3.h x _cons")
assert f11_r122_ok == 1

quietly regress y 1.g##c.z 2.g#c.z 1.g#c.z x
local __cn : colnames e(b)
scalar f11_r416_ok = ("`__cn'" == "1bn.g z 1bn.g#c.z 2.g#c.z x _cons")
assert f11_r416_ok == 1
* @OBSERVE
"#;

    let case = DiffCase::new(
        "crater_m3b_r11_est_formats_vce_predict_saving_factor_parity",
        script,
    )
    .require_addons(["estout"])
    .require_scalars(counted(51, script_scalars(script)))
    .capture_output_files([
        "r11_fmt_dot.dta",
        "r11_fmt_mix.dta",
        "r11_fmt_eo.txt",
        "r11_vce_if.dta",
        "r11_vce_fw.dta",
        "r11_pred_ws.dta",
    ])
    .tolerances(1e-4, 1e-3);

    run_case_from_env(&case, &GoldenStore::workspace_default()).expect(
        "M3b R11 estimation/formats/vce/predict/saving/factor parity must match StataNow/SE 19.5",
    );
}

#[test]
fn crater_m3b_r12_est_fable_ab_margins_saving_and_factor_parity() {
    let script = r#"
clear all
set obs 240
gen int g = mod(_n, 3)
gen int g4 = 1 + mod(int(_n / 3), 4)
gen int h = mod(int(_n / 5), 2)
gen double x = mod(_n * 7, 23) / 4
gen double z = mod(_n * 11, 17) / 3
gen double e1 = sin(_n * 1.7) * 2
gen double y = 2 + 0.5 * x - 0.3 * z + 1.2 * (g == 1) - 0.8 * (g == 2) + 0.4 * h * x + e1
gen byte yy = (y + cos(_n * 2.3) * 2) > 3
gen int cnt = int(exp(0.2 + 0.1 * x + 0.2 * (g == 1) + 0.3 * sin(_n)))
gen int ym = cond(y < 2, 2, cond(y < 4, 5, 9))
gen double aw = 0.5 + mod(_n * 3, 7) / 3
gen int fw1 = 1
gen int cl = int((_n - 1) / 12)

* 1. Fable R11 P1-A: i.A#... + listed single-level interaction base + dedup across estimators
quietly areg y i.g4#i.h 2.g4#c.x 3.g4#c.x 4.g4#c.x x, absorb(cl)
scalar a1_rank = e(rank)
scalar a1_rss = e(rss)
scalar a1_b2x = _b[2.g4#c.x]
scalar a1_bx = _b[x]
local __cn : colnames e(b)
scalar a1_cn_ok = ("`__cn'" == "1b.g4#0b.h 1b.g4#1.h 2.g4#0b.h 2.g4#1.h 3.g4#0b.h 3.g4#1.h 4.g4#0b.h 4.g4#1.h 2.g4#c.x 3.g4#c.x 4.g4#c.x x _cons")
assert a1_cn_ok == 1

quietly regress y i.g4#i.h 2.g4#c.x 3.g4#c.x z
scalar a2_rank = e(rank)
scalar a2_rss = e(rss)
scalar a2_b2x = _b[2.g4#c.x]
local __cn : colnames e(b)
scalar a2_cn_ok = ("`__cn'" == "1b.g4#0b.h 1b.g4#1.h 2.g4#0b.h 2.g4#1.h 3.g4#0b.h 3.g4#1.h 4.g4#0b.h 4.g4#1.h 2.g4#c.x 3.g4#c.x z _cons")
assert a2_cn_ok == 1

quietly regress y i.g4#c.z z 2.g4#1.h 3.g4#1.h 4.g4#1.h
scalar a3_rank = e(rank)
scalar a3_rss = e(rss)
scalar a3_b2h = _b[2.g4#1.h]
local __cn : colnames e(b)
scalar a3_cn_ok = ("`__cn'" == "1b.g4#co.z 2.g4#c.z 3.g4#c.z 4.g4#c.z z 2.g4#1.h 3.g4#1.h 4.g4#1.h _cons")
assert a3_cn_ok == 1

quietly logit yy i.g4#i.h 2.g4#c.x 3.g4#c.x 4.g4#c.x x
scalar a4_rank = e(rank)
scalar a4_ll = e(ll)
scalar a4_b2x = _b[2.g4#c.x]
local __cn : colnames e(b)
scalar a4_cn_ok = ("`__cn'" == "1b.g4#0b.h 1b.g4#1.h 2.g4#0b.h 2.g4#1.h 3.g4#0b.h 3.g4#1.h 4.g4#0b.h 4.g4#1.h 2.g4#c.x 3.g4#c.x 4.g4#c.x x _cons")
assert a4_cn_ok == 1

quietly reghdfe y i.g4#c.z z 2.g4#1.h 3.g4#1.h 4.g4#1.h, absorb(cl)
scalar a5_rank = e(rank)
scalar a5_rss = e(rss)
scalar a5_b2h = _b[2.g4#1.h]
local __cn : colnames e(b)
scalar a5_cn_ok = ("`__cn'" == "1b.g4#co.z 2.g4#c.z 3.g4#c.z 4.g4#c.z z 2.g4#1.h 3.g4#1.h 4.g4#1.h _cons")
assert a5_cn_ok == 1

* Explicit-base interaction collapse, narrowing, and active-wins-over-base dedup
quietly regress y 4.g4#1.h ib(last).g4#ib(last).h
scalar f87_rank = e(rank)
scalar f87_rss = e(rss)
local __cn : colnames e(b)
scalar f87_cn_ok = ("`__cn'" == "4.g4#1.h _cons")
assert f87_cn_ok == 1

quietly regress y ib2.g#i.h 1.g#i.h x
scalar fib2_rank = e(rank)
scalar fib2_rss = e(rss)
local __cn : colnames e(b)
scalar fib2_cn_ok = ("`__cn'" == "1.g#0b.h 1.g#1.h 2b.g#0b.h 2b.g#1.h x _cons")
assert fib2_cn_ok == 1

quietly regress y i.g#i.h 2b.g x
scalar f2bg_rank = e(rank)
scalar f2bg_rss = e(rss)
local __cn : colnames e(b)
scalar f2bg_cn_ok = ("`__cn'" == "0o.g#0b.h 0.g#1.h 1o.g#0b.h 1.g#1.h 2b.g#0b.h 2b.g#1.h 2b.g x _cons")
assert f2bg_cn_ok == 1

quietly regress y 1.g#c.z ib2.g#c.z x
scalar fcz_rank = e(rank)
scalar fcz_rss = e(rss)
local __cn : colnames e(b)
scalar fcz_cn_ok = ("`__cn'" == "1.g#c.z 2b.g#c.z x _cons")
assert fcz_cn_ok == 1

quietly regress y i.g#1.h 2.g#i.h x
scalar fmix_rank = e(rank)
scalar fmix_rss = e(rss)
local __cn : colnames e(b)
scalar fmix_cn_ok = ("`__cn'" == "0b.g#1.h 2.g#0b.h x _cons")
assert fmix_cn_ok == 1

* 2. Fable R11 P1-B: weighted H = G X' W X estimability vs unweighted H & multi-eq estimability
quietly regress y 2.g4 3.g4 4.g4 x [pw=aw]
margins, dydx(x)
matrix __tb = r(table)
scalar b1_b = __tb[1, 1]
scalar b1_se = __tb[2, 1]

quietly regress y 2.g4 3.g4 4.g4 x [aw=aw]
margins
matrix __tb = r(table)
scalar b2_b = __tb[1, 1]
scalar b2_se = __tb[2, 1]

quietly logit yy 2.g4 3.g4 4.g4 x [pw=aw]
margins, at(x=(1 3))
matrix __tb = r(table)
matrix __er = r(error)
scalar b3_b1 = __tb[1, 1]
scalar b3_b2 = __tb[1, 2]
scalar b3_err1 = __er[1, 1]

quietly poisson cnt 1.g 2.g x [pw=aw]
margins, dydx(x)
matrix __tb = r(table)
scalar b4_b = __tb[1, 1]
scalar b4_se = __tb[2, 1]

quietly areg y 2.g4 3.g4 4.g4 x [aw=aw], absorb(cl)
margins, dydx(x)
matrix __tb = r(table)
scalar b5_b = __tb[1, 1]
scalar b5_se = __tb[2, 1]

quietly reghdfe y 2.g4 3.g4 4.g4 x [aw=aw], absorb(cl)
margins, dydx(x)
matrix __tb = r(table)
matrix __er = r(error)
scalar b6_b = __tb[1, 1]
scalar b6_err = __er[1, 1]

quietly ivregress 2sls y 2.g4 3.g4 4.g4 (x=z) [pw=aw]
margins, dydx(x)
matrix __tb = r(table)
matrix __er = r(error)
scalar b7_b = __tb[1, 1]
scalar b7_err = __er[1, 1]

quietly regress y 2.g4 3.g4 4.g4 i.h##c.x [pw=aw], vce(cluster cl)
margins h, dydx(x)
matrix __tb = r(table)
matrix __er = r(error)
scalar b8_b1 = __tb[1, 1]
scalar b8_b2 = __tb[1, 2]
scalar b8_err1 = __er[1, 1]

* Multi-eq listed-level weighted estimability (ologit unweighted H + cutpoints vs mlogit weighted H)
quietly ologit ym 1.g 2.g x [pw=aw]
margins
matrix __tb = r(table)
matrix __er = r(error)
scalar ol_pw_b1 = __tb[1, 1]
scalar ol_pw_err1 = __er[1, 1]
margins, dydx(x)
matrix __tb = r(table)
matrix __er = r(error)
scalar ol_pw_dx1 = __tb[1, 1]
scalar ol_pw_dx_err1 = __er[1, 1]

quietly mlogit ym 1.g 2.g x [pw=aw], base(5)
margins
matrix __tb = r(table)
scalar ml_pw_b1 = __tb[1, 1]
scalar ml_pw_se1 = __tb[2, 1]
margins, dydx(x)
matrix __tb = r(table)
scalar ml_pw_dx1 = __tb[1, 1]
scalar ml_pw_dx_se1 = __tb[2, 1]

* 3. Formats (pformat, %td widths), predict() whitespace/probit, repeated level() clobber guard
quietly regress y i.g x
capture noisily margins, pformat(%tcHH.MM.SS)
scalar rc_r12_pfmt_tc_ok = _rc
file open __s using "r12_pfmt_tc.dta", write text replace
file write __s "KEEP" _n
file close __s
capture noisily margins, pformat(%tcHH.MM) saving("r12_pfmt_tc.dta", replace)
scalar rc_r12_pfmt_tc = _rc

file open __s using "r12_cfmt_td.dta", write text replace
file write __s "KEEP" _n
file close __s
capture noisily margins, cformat(%tdy.m.d) saving("r12_cfmt_td.dta", replace)
scalar rc_r12_cfmt_td = _rc

file open __s using "r12_sfmt_td.dta", write text replace
file write __s "KEEP" _n
file close __s
capture noisily margins, sformat(%tdy.N.D) saving("r12_sfmt_td.dta", replace)
scalar rc_r12_sfmt_td = _rc

capture noisily margins, sformat(%tdy.m.d)
scalar rc_r12_sfmt_td_ok = _rc
capture noisily margins, pformat(%tdy.N.D)
scalar rc_r12_pfmt_td_ok = _rc
capture noisily margins, pformat(%tdy.N)
scalar rc_r12_pfmt_td = _rc

file open __s using "r12_lvl_keep.dta", write text replace
file write __s "KEEP" _n
file close __s
capture margins, level(95) level(90) saving("r12_lvl_keep.dta", replace)
scalar rc_r12_lvl_bad = _rc
capture margins, level(90) level(95)
scalar rc_r12_lvl_ok = _rc

capture margins, predict ( )
scalar rc_r12_pred_sp = _rc
quietly logit yy i.g x
capture margins, predict(pr ( ))
scalar rc_r12_pr_sp = _rc
capture margins, predict(pr())
scalar rc_r12_pr_emp = _rc
capture margins, predict(outcome(#1))
scalar rc_r12_out1 = _rc
quietly probit yy i.g x
capture margins, predict(n)
scalar rc_r12_prob_n = _rc

* 4. vce(unconditional): contrasts, over(r.g h), r.g#h, noesample if, [fw=1] noweights, asbalanced
quietly regress y i.g##i.h x, vce(robust)
margins r.g r.h, vce(unconditional)
matrix __tb = r(table)
scalar u12_rgrh_b1 = __tb[1, 1]
scalar u12_rgrh_se1 = __tb[2, 1]
scalar u12_rgrh_se3 = __tb[2, 3]

margins, over(r.g h) vce(unconditional)
matrix __tb = r(table)
scalar u12_or_b1 = __tb[1, 1]
scalar u12_or_se1 = __tb[2, 1]

margins r.g#h, vce(unconditional)
matrix __tb = r(table)
scalar u12_rgh_b1 = __tb[1, 1]
scalar u12_rgh_se1 = __tb[2, 1]

margins, over(h) asbalanced vce(unconditional)
matrix __tb = r(table)
scalar u12_asb_b1 = __tb[1, 1]
scalar u12_asb_se1 = __tb[2, 1]

quietly regress y i.g##c.x z if h != 1, vce(robust)
margins if x < 3, noesample vce(unconditional)
matrix __tb = r(table)
scalar u12_noes_if_b = __tb[1, 1]
scalar u12_noes_if_se = __tb[2, 1]

quietly regress y i.g x [fw=fw1], vce(robust)
margins, noweights vce(unconditional)
matrix __tb = r(table)
scalar u12_fw1_nw_se = __tb[2, 1]

* 5. Multi-eq saving(): grand, _term, atmeans _at1.._atK, linear continuous dydx
quietly ologit ym i.g i.h x
margins g h, grand saving("r12_ol_gr.dta", replace)
preserve
use "r12_ol_gr.dta", clear
scalar s12_olgr_N = _N
scalar s12_olgr_t1 = _term[1]
scalar s12_olgr_t4 = _term[4]
scalar s12_olgr_t6 = _term[6]
scalar s12_olgr_m1_1 = _m1[1]
scalar s12_olgr_m2_4 = _m2[4]
scalar s12_olgr_marg1 = _margin[1]
scalar s12_olgr_marg6 = _margin[6]
restore

quietly mlogit ym i.g x, base(5)
margins, atmeans saving("r12_ml_am.dta", replace)
preserve
use "r12_ml_am.dta", clear
unab __cn : _all
scalar s12_mlam_cols_ok = ("`__cn'" == "_deriv _term _predict _at _atopt _margin _se_margin _statistic _pvalue _ci_lb _ci_ub _at1 _at2")
assert s12_mlam_cols_ok == 1
scalar s12_mlam_N = _N
scalar s12_mlam_at1 = _at1[1]
scalar s12_mlam_at2 = _at2[1]
scalar s12_mlam_marg1 = _margin[1]
restore

margins, dydx(x) saving("r12_ml_dx.dta", replace)
preserve
use "r12_ml_dx.dta", clear
scalar s12_mldx_N = _N
scalar s12_mldx_d1 = _deriv[1]
scalar s12_mldx_marg1 = _margin[1]
restore
* @OBSERVE
"#;

    let case = DiffCase::new(
        "crater_m3b_r12_est_fable_ab_margins_saving_and_factor_parity",
        script,
    )
    .require_addons(["estout", "ftools", "reghdfe"])
    .require_scalars(counted(104, script_scalars(script)))
    .capture_output_files([
        "r12_pfmt_tc.dta",
        "r12_cfmt_td.dta",
        "r12_sfmt_td.dta",
        "r12_lvl_keep.dta",
    ])
    .tolerances(1e-4, 1e-3);

    run_case_from_env(&case, &GoldenStore::workspace_default()).expect(
        "M3b R12 estimation/factor/weighted-estimability/margins-saving parity must match StataNow/SE 19.5",
    );
}

#[test]
fn crater_m3b_r13_est_margins_saving_vs_contrast_estimability_factor_parity() {
    let script = r#"
clear all
set obs 120
gen int t = _n
gen int g = mod(_n, 4) + 1
gen int h = mod(floor((_n - 1) / 4), 3)
gen int tvset = h
gen double x = sin(_n * 1.7) + _n / 60
gen double z = cos(_n * 2.3) + _n / 50
gen double e = sin(_n * 12.9898)
gen double y = 1 + 0.5 * g + 0.3 * h + 0.8 * x + e
gen int yo = cond(y < 3, 1, cond(y < 5, 2, 3))
gen byte yb = (y > 3)
gen double w = 0.5 + mod(_n * 3, 7) / 3

* 1. P1-B: margins, saving() _at* columns across eyex/dydx/at/over/marginlist/dydx(*)/logit/ologit
quietly regress y i.g x
margins, eyex(x) at(x=(1 2)) saving("r13_eyex2.dta", replace)
preserve
use "r13_eyex2.dta", clear
scalar s13_ey2_ok = (_N == 2) & (_at1[1] == .o) & (_at1[2] == .o) & (_at2[1] == 1) & (_at2[2] == 2)
assert s13_ey2_ok == 1
scalar s13_ey2_m1 = _margin[1]
scalar s13_ey2_m2 = _margin[2]
restore

margins, dydx(x) at(x=(1 2)) saving("r13_dydx2.dta", replace)
preserve
use "r13_dydx2.dta", clear
scalar s13_dx2_ok = (_N == 2) & (_at1[1] == .o) & (_at1[2] == .o) & (_at2[1] == 1) & (_at2[2] == 2)
assert s13_dx2_ok == 1
restore

margins, dydx(x) at(x=1) saving("r13_dydx1.dta", replace)
preserve
use "r13_dydx1.dta", clear
scalar s13_dx1_ok = (_N == 1) & (_at1[1] == .) & (_at2[1] == .)
assert s13_dx1_ok == 1
restore

margins, dydx(x) over(h) at(x=1) saving("r13_over1.dta", replace)
preserve
use "r13_over1.dta", clear
scalar s13_ov1_ok = (_N == 3) & (_at1[1] == .o) & (_at2[1] == 1) & (_at2[3] == 1)
assert s13_ov1_ok == 1
restore

margins g, dydx(x) at(x=1) saving("r13_ml1.dta", replace)
preserve
use "r13_ml1.dta", clear
scalar s13_ml1_ok = (_N == 4) & (_at1[1] == .o) & (_at2[1] == 1) & (_at2[4] == 1)
assert s13_ml1_ok == 1
restore

margins, dydx(*) at(x=1) saving("r13_star1.dta", replace)
preserve
use "r13_star1.dta", clear
scalar s13_st1_ok = (_N == 4) & (_at1[1] == .o) & (_at2[1] == 1) & (_at1[4] == .) & (_at2[4] == .)
assert s13_st1_ok == 1
restore

margins, dydx(*) at(x=(1 2)) saving("r13_star2.dta", replace)
preserve
use "r13_star2.dta", clear
scalar s13_st2_ok = (_N == 8) & (_at1[1] == .o) & (_at2[1] == 1) & (_at1[7] == .o) & (_at2[7] == 1) & (_at2[8] == 2)
assert s13_st2_ok == 1
restore

quietly logit yb i.g x
margins, dydx(*) at(x=1) saving("r13_log1.dta", replace)
preserve
use "r13_log1.dta", clear
scalar s13_lg1_ok = (_N == 4) & (_at1[1] == .o) & (_at2[1] == 1) & (_at1[4] == .) & (_at2[4] == .)
assert s13_lg1_ok == 1
restore

quietly ologit yo i.g x
margins, dydx(x) at(x=1) saving("r13_ol1.dta", replace)
preserve
use "r13_ol1.dta", clear
scalar s13_ol1_ok = (_N == 3) & (_at1[1] == .o) & (_at2[1] == 1) & (_at2[3] == 1)
assert s13_ol1_ok == 1
restore

* 2. P1-C: factor variable name containing "vs" (`tvset`) in contrasts across mlogit, ologit, regress
quietly mlogit yo i.tvset x
margins r.tvset
matrix MB = r(b)
matrix MV = r(V)
local __cn : colnames MB
scalar vs13_ml_cn_ok = ("`__cn'" == "r1vs0.tvset@1bn._predict r1vs0.tvset@2._predict r1vs0.tvset@3._predict r2vs0.tvset@1bn._predict r2vs0.tvset@2._predict r2vs0.tvset@3._predict")
assert vs13_ml_cn_ok == 1
scalar vs13_ml_b1 = MB[1, 1]
scalar vs13_ml_b2 = MB[1, 2]
scalar vs13_ml_b4 = MB[1, 4]
scalar vs13_ml_v2 = MV[2, 2]

quietly ologit yo i.tvset x
margins r.tvset
matrix MB = r(b)
local __cn : colnames MB
scalar vs13_ol_cn_ok = ("`__cn'" == "r1vs0.tvset@1bn._predict r1vs0.tvset@2._predict r1vs0.tvset@3._predict r2vs0.tvset@1bn._predict r2vs0.tvset@2._predict r2vs0.tvset@3._predict")
assert vs13_ol_cn_ok == 1
scalar vs13_ol_b1 = MB[1, 1]
scalar vs13_ol_b2 = MB[1, 2]
scalar vs13_ol_b4 = MB[1, 4]

quietly regress y i.tvset##i.g x
margins r.tvset
matrix MB = r(b)
local __cn : colnames MB
scalar vs13_reg_cn_ok = ("`__cn'" == "r1vs0.tvset r2vs0.tvset")
assert vs13_reg_cn_ok == 1
scalar vs13_reg_b1 = MB[1, 1]
scalar vs13_reg_b2 = MB[1, 2]

* 3. P2-1: newey [aw] unweighted H (err 8) and qreg estimability (err 0)
tsset t
quietly newey y 2.g 3.g 4.g x [aw=w], lag(1)
margins
matrix MB = r(b)
matrix ME = r(error)
scalar e13_newey_b = MB[1, 1]
scalar e13_newey_err = ME[1, 1]

quietly qreg y 2.g 3.g 4.g x
margins
matrix MB = r(b)
matrix ME = r(error)
scalar e13_qreg_b = MB[1, 1]
scalar e13_qreg_err = ME[1, 1]
margins g
matrix MB = r(b)
matrix ME = r(error)
scalar e13_qreg_gb1 = MB[1, 1]
scalar e13_qreg_gb2 = MB[1, 2]
scalar e13_qreg_ge1 = ME[1, 1]
scalar e13_qreg_ge2 = ME[1, 2]

* 4. P2-2: Factor rank & colnames on ib(last)/ib(freq) narrowing and multi-level vs lone standalone base
quietly regress y 1.g 2.g##ib(last).h ib2.g#c.x
local __cn : colnames e(b)
scalar f13_1_rank = e(rank)
scalar f13_1_rss = e(rss)
scalar f13_1_cn_ok = ("`__cn'" == "1.g 2b.g 0.h 1.h 2b.h 2b.g#0.h 2b.g#1.h 2b.g#2b.h 1.g#c.x 2b.g#c.x 3.g#c.x 4.g#c.x _cons")
assert f13_1_cn_ok == 1

quietly regress y ib(last).g#c.z 3o.g#c.z
local __cn : colnames e(b)
scalar f13_2_rank = e(rank)
scalar f13_2_rss = e(rss)
scalar f13_2_cn_ok = ("`__cn'" == "3.g#c.z _cons")
assert f13_2_cn_ok == 1

quietly regress y ib(freq).g#c.x 4.g#c.x
local __cn : colnames e(b)
scalar f13_3_rank = e(rank)
scalar f13_3_rss = e(rss)
scalar f13_3_cn_ok = ("`__cn'" == "4.g#c.x _cons")
assert f13_3_cn_ok == 1

quietly regress y 2b.g##i.h
local __cn : colnames e(b)
scalar f13_4_rank = e(rank)
scalar f13_4_cn_ok = ("`__cn'" == "2b.g 0b.h 1.h 2.h 2b.g#0b.h 2b.g#1o.h 2b.g#2o.h _cons")
assert f13_4_cn_ok == 1

quietly regress y 1.g 2b.g##i.h
local __cn : colnames e(b)
scalar f13_5_rank = e(rank)
scalar f13_5_cn_ok = ("`__cn'" == "1.g 2b.g 0b.h 1.h 2.h 2b.g#0b.h 2b.g#1.h 2b.g#2.h _cons")
assert f13_5_cn_ok == 1

quietly regress y 2.g##i.h ib2.g#c.x
local __cn : colnames e(b)
scalar f13_6_rank = e(rank)
scalar f13_6_cn_ok = ("`__cn'" == "2b.g 0b.h 1.h 2.h 2b.g#0b.h 2b.g#1o.h 2b.g#2o.h 1.g#c.x 2b.g#c.x 3.g#c.x 4.g#c.x _cons")
assert f13_6_cn_ok == 1

* 5. P2-3: margins r.g, grand omits _cons; margins g, grand keeps _cons
quietly regress y i.g i.h x
margins r.g, grand
matrix MB = r(b)
local __cn : colnames MB
scalar gr13_rg_ok = (colsof(MB) == 3) & ("`__cn'" == "r2vs1.g r3vs1.g r4vs1.g")
assert gr13_rg_ok == 1

margins r.g r.h, grand
matrix MB = r(b)
local __cn : colnames MB
scalar gr13_rgh_ok = (colsof(MB) == 5) & ("`__cn'" == "r2vs1.g r3vs1.g r4vs1.g r1vs0.h r2vs0.h")
assert gr13_rgh_ok == 1

margins g, grand
matrix MB = r(b)
local __cn : colnames MB
scalar gr13_g_ok = (colsof(MB) == 5) & ("`__cn'" == "1bn.g 2.g 3.g 4.g _cons")
assert gr13_g_ok == 1

quietly ologit yo i.g i.h x
margins r.g, grand
matrix MB = r(b)
local __cn : colnames MB
scalar gr13_ol_ok = (colsof(MB) == 9) & ("`__cn'" == "r2vs1.g@1bn._predict r2vs1.g@2._predict r2vs1.g@3._predict r3vs1.g@1bn._predict r3vs1.g@2._predict r3vs1.g@3._predict r4vs1.g@1bn._predict r4vs1.g@2._predict r4vs1.g@3._predict")
assert gr13_ol_ok == 1
* @OBSERVE
"#;

    let case = DiffCase::new(
        "crater_m3b_r13_est_margins_saving_vs_contrast_estimability_factor_parity",
        script,
    )
    .require_scalars(counted(50, script_scalars(script)))
    .tolerances(1e-4, 1e-3);

    run_case_from_env(&case, &GoldenStore::workspace_default()).expect(
        "M3b R13 margins saving/vs-contrast/estimability/factor/grand parity must match StataNow/SE 19.5",
    );
}

#[test]
fn crater_m3b_r14_est_margins_saving_binary_contrast_and_at_codes_parity() {
    let script = r#"
clear all
set obs 200
gen double x = mod(_n, 7) / 3
gen double z = mod(_n, 5)
gen int k = mod(_n, 2)
gen int g = mod(_n, 3) + 1
gen double y = 1 + x + 0.5 * z + 0.6 * k + 0.2 * k * x + 0.3 * g + mod(_n, 11) / 10
gen byte yb = (mod(_n * 7, 3) == 0)
gen int yo = cond(y < 3, 1, cond(y < 4.5, 2, 3))

* 1. Binary factor dydx(k) and single-row contrast r.k at(x=1) & atmeans (Cases A & B)
quietly regress y x i.k
margins, dydx(k) at(x=1) saving("r14_a.dta", replace)
preserve
use "r14_a.dta", clear
scalar s14_a_ok = (_N == 1) & (_at[1] == 1) & (_atopt[1] == 1) & (_at1[1] == 1) & (_at2[1] == .o)
assert s14_a_ok == 1
scalar s14_a_m = _margin[1]
restore

margins r.k, at(x=1) saving("r14_b.dta", replace)
preserve
use "r14_b.dta", clear
scalar s14_b_ok = (_N == 1) & (_at[1] == 1) & (_atopt[1] == 1) & (_at1[1] == 1) & (_at2[1] == .o)
assert s14_b_ok == 1
scalar s14_b_m = _margin[1]
restore

margins, dydx(k) atmeans saving("r14_a_am.dta", replace)
preserve
use "r14_a_am.dta", clear
scalar s14_aam_ok = (_N == 1) & (_at[1] == 1) & (_atopt[1] == 1) & (_at2[1] == .)
assert s14_aam_ok == 1
scalar s14_aam_a1 = _at1[1]
restore

margins r.k, atmeans saving("r14_b_am.dta", replace)
preserve
use "r14_b_am.dta", clear
scalar s14_bam_ok = (_N == 1) & (_at[1] == 1) & (_atopt[1] == 1) & (_at2[1] == .)
assert s14_bam_ok == 1
scalar s14_bam_a1 = _at1[1]
restore

* Bare _cons at(x=1) and atmeans stay missing across _at, _atopt, _at1.._at2
margins, at(x=1) saving("r14_bare.dta", replace)
preserve
use "r14_bare.dta", clear
scalar s14_bare_ok = (_N == 1) & (_at[1] == .) & (_atopt[1] == .) & (_at1[1] == .) & (_at2[1] == .)
assert s14_bare_ok == 1
restore

* 2. Contrast + multiple continuous derivatives (Case C) + bare dydx(x z) at(x=1) (P2 #1)
quietly logit yb x z i.k
margins r.k, dydx(x z) at(x=1) saving("r14_c.dta", replace)
preserve
use "r14_c.dta", clear
scalar s14_c_ok = (_N == 2) & (_at[1] == 1) & (_atopt[1] == 1) & (_at1[1] == 1) & (_at2[1] == .o) & (_at3[1] == .o) ///
    & (_at[2] == 1) & (_atopt[2] == 1) & (_at1[2] == 1) & (_at2[2] == .o) & (_at3[2] == .o)
assert s14_c_ok == 1
scalar s14_c_m1 = _margin[1]
scalar s14_c_m2 = _margin[2]
restore

margins, dydx(x z) at(x=1) saving("r14_xz.dta", replace)
preserve
use "r14_xz.dta", clear
scalar s14_xz_ok = (_N == 2) & (_at[1] == .) & (_atopt[1] == .) & (_at1[1] == .) & (_at2[1] == .) & (_at3[1] == .) ///
    & (_at[2] == .) & (_atopt[2] == .) & (_at1[2] == .) & (_at2[2] == .) & (_at3[2] == .)
assert s14_xz_ok == 1
restore

* Ordering: continuous before factor (`x z` then `1.k`) vs factor before continuous (`i.g` then `x`)
margins, dydx(*) at(x=1) saving("r14_xzk.dta", replace)
preserve
use "r14_xzk.dta", clear
scalar s14_xzk_ok = (_N == 3) ///
    & (_at[1] == .) & (_atopt[1] == .) & (_at1[1] == .) & (_at2[1] == .) & (_at3[1] == .) ///
    & (_at[2] == .) & (_atopt[2] == .) & (_at1[2] == .) & (_at2[2] == .) & (_at3[2] == .) ///
    & (_at[3] == 1) & (_atopt[3] == 1) & (_at1[3] == 1) & (_at2[3] == .o) & (_at3[3] == .o)
assert s14_xzk_ok == 1
restore

quietly regress y i.g x
margins, dydx(*) at(x=1) saving("r14_gx.dta", replace)
preserve
use "r14_gx.dta", clear
scalar s14_gx_ok = (_N == 3) ///
    & (_at[1] == 1) & (_atopt[1] == 1) & (_at1[1] == .o) & (_at2[1] == 1) ///
    & (_at[2] == 1) & (_atopt[2] == 1) & (_at1[2] == .o) & (_at2[2] == 1) ///
    & (_at[3] == 1) & (_atopt[3] == 1) & (_at1[3] == .) & (_at2[3] == .)
assert s14_gx_ok == 1
restore

* Grand row after indexed marginlist (`_at=1, _atopt=1, _at1=., _at2=.`)
quietly regress y x i.g
margins g, grand at(x=1) saving("r14_gr.dta", replace)
preserve
use "r14_gr.dta", clear
scalar s14_gr_ok = (_N == 4) ///
    & (_at[1] == 1) & (_atopt[1] == 1) & (_at1[1] == 1) & (_at2[1] == .o) ///
    & (_at[4] == 1) & (_atopt[4] == 1) & (_at1[4] == .) & (_at2[4] == .)
assert s14_gr_ok == 1
restore

* 3. Multi-eq ologit / mlogit single-predict binary dydx(k), r.k, and bare _cons
quietly ologit yo x i.k
margins, predict(pr outcome(1)) dydx(k) at(x=1) saving("r14_ol_dk.dta", replace)
preserve
use "r14_ol_dk.dta", clear
scalar s14_oldk_ok = (_N == 1) & (_at[1] == 1) & (_atopt[1] == 1) & (_at1[1] == 1) & (_at2[1] == .o)
assert s14_oldk_ok == 1
restore

margins r.k, predict(pr outcome(1)) at(x=1) saving("r14_ol_rk.dta", replace)
preserve
use "r14_ol_rk.dta", clear
scalar s14_olrk_ok = (_N == 1) & (_at[1] == 1) & (_atopt[1] == 1) & (_at1[1] == 1) & (_at2[1] == .o)
assert s14_olrk_ok == 1
restore

margins, predict(pr outcome(1)) at(x=1) saving("r14_ol_bare.dta", replace)
preserve
use "r14_ol_bare.dta", clear
scalar s14_olb_ok = (_N == 1) & (_at[1] == .) & (_atopt[1] == .) & (_at1[1] == .) & (_at2[1] == .)
assert s14_olb_ok == 1
restore

quietly mlogit yo x i.k
margins, predict(pr outcome(1)) dydx(k) at(x=1) saving("r14_ml_dk.dta", replace)
preserve
use "r14_ml_dk.dta", clear
scalar s14_mldk_ok = (_N == 1) & (_at[1] == 1) & (_atopt[1] == 1) & (_at1[1] == 1) & (_at2[1] == .o)
assert s14_mldk_ok == 1
restore

margins r.k, predict(pr outcome(1)) at(x=1) saving("r14_ml_rk.dta", replace)
preserve
use "r14_ml_rk.dta", clear
scalar s14_mlrk_ok = (_N == 1) & (_at[1] == 1) & (_atopt[1] == 1) & (_at1[1] == 1) & (_at2[1] == .o)
assert s14_mlrk_ok == 1
restore

margins, predict(pr outcome(1)) at(x=1) saving("r14_ml_bare.dta", replace)
preserve
use "r14_ml_bare.dta", clear
scalar s14_mlb_ok = (_N == 1) & (_at[1] == .) & (_atopt[1] == .) & (_at1[1] == .) & (_at2[1] == .)
assert s14_mlb_ok == 1
restore
* @OBSERVE
"#;

    let case = DiffCase::new(
        "crater_m3b_r14_est_margins_saving_binary_contrast_and_at_codes_parity",
        script,
    )
    .require_scalars(counted(22, script_scalars(script)))
    .tolerances(1e-4, 1e-3);

    run_case_from_env(&case, &GoldenStore::workspace_default()).expect(
        "M3b R14 margins saving binary/contrast/_at/_atopt parity must match StataNow/SE 19.5",
    );
}

#[test]
fn crater_m3b_r15_est_margins_saving_marginlist_deriv_parity() {
    let script = r#"
clear all
set obs 240
gen double x = mod(_n, 7) / 3
gen int treat = mod(int(_n / 2), 2)
gen int g = mod(_n, 3) + 1
gen double y = 1 + x + 0.6 * treat + 0.3 * g * treat + mod(_n * _n, 11) / 10
gen byte yb = (y > 2.4)
gen int yo = cond(y < 2.2, 1, cond(y < 3.0, 2, 3))

* 1. OLS marginlist + dydx(treat) & dydx(*) include base level in _deriv codes
quietly regress y x i.g##i.treat
margins g, dydx(treat) saving("r15_reg_a.dta", replace)
preserve
use "r15_reg_a.dta", clear
quietly count if _deriv == 2
scalar s15_reg_a_n2 = r(N)
assert s15_reg_a_n2 == 3
quietly summarize _margin if _deriv == 2
scalar s15_reg_a_m2 = r(mean)
restore

margins g, dydx(*) saving("r15_reg_b.dta", replace)
preserve
use "r15_reg_b.dta", clear
quietly count if _deriv == 3
scalar s15_reg_b_n3 = r(N)
assert s15_reg_b_n3 == 3
quietly summarize _margin if _deriv == 3
scalar s15_reg_b_m3 = r(mean)
quietly count if _deriv == 6
scalar s15_reg_b_n6 = r(N)
assert s15_reg_b_n6 == 3
quietly summarize _margin if _deriv == 6
scalar s15_reg_b_m6 = r(mean)
restore

* 2. logit marginlist + dydx(treat) & dydx(*)
quietly logit yb x i.g##i.treat
margins g, dydx(treat) saving("r15_log_a.dta", replace)
preserve
use "r15_log_a.dta", clear
quietly count if _deriv == 2
scalar s15_log_a_n2 = r(N)
assert s15_log_a_n2 == 3
quietly summarize _margin if _deriv == 2
scalar s15_log_a_m2 = r(mean)
restore

margins g, dydx(*) saving("r15_log_b.dta", replace)
preserve
use "r15_log_b.dta", clear
quietly count if _deriv == 3
scalar s15_log_b_n3 = r(N)
assert s15_log_b_n3 == 3
quietly summarize _margin if _deriv == 3
scalar s15_log_b_m3 = r(mean)
restore

* 3. Single-predict ologit & mlogit with marginlist + dydx(treat)
quietly ologit yo x i.g##i.treat
margins g, predict(pr outcome(1)) dydx(treat) saving("r15_ol_a.dta", replace)
preserve
use "r15_ol_a.dta", clear
quietly count if _deriv == 2
scalar s15_ol_a_n2 = r(N)
assert s15_ol_a_n2 == 3
quietly summarize _margin if _deriv == 2
scalar s15_ol_a_m2 = r(mean)
restore

quietly mlogit yo x i.g##i.treat
margins g, predict(pr outcome(1)) dydx(treat) saving("r15_ml_a.dta", replace)
preserve
use "r15_ml_a.dta", clear
quietly count if _deriv == 2
scalar s15_ml_a_n2 = r(N)
assert s15_ml_a_n2 == 3
quietly summarize _margin if _deriv == 2
scalar s15_ml_a_m2 = r(mean)
restore
* @OBSERVE
"#;

    let case = DiffCase::new(
        "crater_m3b_r15_est_margins_saving_marginlist_deriv_parity",
        script,
    )
    .require_scalars(counted(14, script_scalars(script)))
    .tolerances(1e-4, 1e-3);

    run_case_from_env(&case, &GoldenStore::workspace_default())
        .expect("M3b R15 margins saving marginlist _deriv parity must match StataNow/SE 19.5");
}
