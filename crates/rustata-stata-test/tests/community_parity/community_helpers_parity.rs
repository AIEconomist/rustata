//! Differential parity for the native community commands: `unique`, `distinct`,
//! `ereplace`, `winsor`, `winsor2`, `renvars`, `mat2txt`, `outreg2`, `outreg`, `xtivreg2`,
//! `condivreg` and `avar`.
//!
//! The goldens were recorded with the SSC package installed for the reference `stata-se`. A live
//! run compares with Stata when the reference `PLUS` tree has the packages of the case, and with
//! the golden otherwise ([`run_parity`]).
//!
//! Observables are named scalars / matrices copied from `r()` / `e()` right after each command,
//! the final dataset (data-changing helpers) and the written files (`outreg2`, `outreg`,
//! `mat2txt`; `.dta` decoded, everything else byte-exact).

use std::io::Write;

use rustata_stata_test::driver::effective_reference_plus_dir;
use rustata_stata_test::{
    DiffCase, ExecutionMode, GoldenStore, OutputDecoder, RustataEngine, run_case_from_env,
    run_differential_case, scalar_key, should_update_golden, verify_tracked_package,
};

use crate::common::{counted, script_scalars};

fn scalars(names: &[&str]) -> Vec<String> {
    names.iter().map(|n| scalar_key::scalar(n)).collect()
}

/// The first package of the case that the reference `PLUS` tree lacks.
fn missing_package(case: &DiffCase) -> Option<String> {
    let plus = effective_reference_plus_dir(case);
    let mut packages = case.effective_reference_ssc_packages().into_iter();
    packages.find(|package| {
        plus.as_deref()
            .is_none_or(|plus| verify_tracked_package(plus, package).is_err())
    })
}

/// Stata without a package of the case only answers rc 199, so such a live run compares Rustata
/// with the golden, and cannot record one.
fn run_parity(case: &DiffCase) {
    let store = GoldenStore::workspace_default();
    let mode = ExecutionMode::from_env().unwrap_or_else(|e| panic!("{e:?}"));
    let missing = match mode {
        ExecutionMode::GoldenOnly => None,
        ExecutionMode::Live => missing_package(case),
    };
    let result = match missing {
        None => run_case_from_env(case, &store),
        Some(package) => {
            assert!(
                !should_update_golden(),
                "{}: cannot record without the `{package}` package",
                case.case_id
            );
            // libtest hides the output of `eprintln!` when the test passes.
            writeln!(
                std::io::stderr(),
                "{}: no `{package}` package for Stata, compared with the golden",
                case.case_id
            )
            .expect("write to stderr");
            run_differential_case(
                case,
                &RustataEngine::new(),
                None,
                &store,
                ExecutionMode::GoldenOnly,
                false,
            )
        }
    };
    result.unwrap_or_else(|e| panic!("parity failed for {}: {e:?}", case.case_id));
}

#[test]
fn community_helpers_unique_parity() {
    let script = r#"clear
set obs 12
gen g = mod(_n, 3)
gen h = cond(_n <= 6, 1, 2)
gen x = _n * 1.5
replace x = . in 4
gen str3 s = cond(mod(_n, 4) == 0, "a", cond(mod(_n, 4) == 1, "bb", ""))
unique g h
scalar u1_N = r(N)
scalar u1_sum = r(sum)
scalar u1_unique = r(unique)
unique s
scalar u2_N = r(N)
scalar u2_sum = r(sum)
scalar u2_unique = r(unique)
unique g if h == 1
scalar u3_N = r(N)
scalar u3_sum = r(sum)
scalar u3_unique = r(unique)
unique x
scalar u4_N = r(N)
scalar u4_sum = r(sum)
scalar u4_unique = r(unique)
unique g, by(h) gen(ng)
scalar u5_N = r(N)
scalar u5_sum = r(sum)
scalar u5_unique = r(unique)
gen long ng_pos = _n * !missing(ng)
quietly summarize ng_pos
scalar u5_pos = r(sum)
quietly summarize ng
scalar u5_ngsum = r(sum)
drop ng ng_pos
* @OBSERVE
"#;
    let case = DiffCase::new("community_helpers_unique", script)
        .with_reference_ssc_packages(["unique"])
        .require_scalars(counted(17, script_scalars(script)))
        .compare_dataset(true);
    run_parity(&case);
}

#[test]
fn community_helpers_distinct_parity() {
    let script = r#"clear
set obs 12
gen g = mod(_n, 3)
gen h = cond(_n <= 6, 1, 2)
gen x = _n * 1.5
replace x = . in 4
gen str3 s = cond(mod(_n, 4) == 0, "a", cond(mod(_n, 4) == 1, "bb", ""))
distinct g h x s
scalar d1_N = r(N)
scalar d1_ndistinct = r(ndistinct)
distinct g h, joint
scalar d2_N = r(N)
scalar d2_ndistinct = r(ndistinct)
distinct x s, missing joint
scalar d3_N = r(N)
scalar d3_ndistinct = r(ndistinct)
distinct g h x, min(4)
scalar d4_N = r(N)
scalar d4_ndistinct = r(ndistinct)
distinct g if h == 2
scalar d5_N = r(N)
scalar d5_ndistinct = r(ndistinct)
distinct x s, missing
scalar d6_N = r(N)
scalar d6_ndistinct = r(ndistinct)
* @OBSERVE
"#;
    let case = DiffCase::new("community_helpers_distinct", script)
        .with_reference_ssc_packages(["distinct"])
        .require_scalars(counted(12, script_scalars(script)))
        .compare_dataset(true);
    run_parity(&case);
}

#[test]
fn community_helpers_ereplace_parity() {
    let script = r#"clear
set obs 8
gen id = _n
gen g = cond(_n <= 4, 1, 2)
gen double x = _n^2
replace x = . in 3
label variable x "x label"
format x %6.2f
gen y = 10 - _n
gen byte b = _n
order id g y x b
ereplace x = mean(x), by(g)
ereplace y = total(y) if g == 1
ereplace int id = max(id), by(g)
ereplace b = mean(b), by(g)
ereplace g = group(g)
* @OBSERVE
"#;
    let case = DiffCase::new("community_helpers_ereplace", script)
        .with_reference_ssc_packages(["ereplace"])
        .compare_dataset(true);
    run_parity(&case);
}

#[test]
fn community_helpers_winsor_parity() {
    let script = r#"clear
set obs 20
gen id = _n
gen grp = cond(_n <= 10, 1, 2)
gen double x = (_n - 10.3)^3 / 7
replace x = . in 5
gen float y = _n * 2 + mod(_n, 3)
gen int iv = _n * 3
label variable x "The X var"
format x %8.2f
winsor x, gen(xw) p(0.1)
winsor x, gen(xw2) h(2)
winsor x, gen(xw3) p(0.1) highonly
winsor x, gen(xw4) p(0.1) lowonly
winsor x if grp == 1, gen(xw5) p(0.2)
winsor y, gen(yw) p(0.15)
winsor iv, gen(ivw) p(0.1)
* @OBSERVE
"#;
    let case = DiffCase::new("community_helpers_winsor", script)
        .with_reference_ssc_packages(["winsor"])
        .compare_dataset(true);
    run_parity(&case);
}

#[test]
fn community_helpers_winsor2_parity() {
    let script = r#"clear
set obs 20
gen id = _n
gen grp = cond(_n <= 10, 1, 2)
gen double x = (_n - 10.3)^3 / 7
replace x = . in 5
gen float y = _n * 2 + mod(_n, 3)
gen int iv = _n * 3
label variable x "The X var"
format x %8.2f
winsor2 x
winsor2 x y, cuts(10 90) suffix(_t) trim
winsor2 x, cuts(5 80) by(grp) suffix(_b)
winsor2 x y, cuts(2.5 97.5) label suffix(_l)
winsor2 iv, cuts(10 90) by(grp) suffix(_f)
winsor2 y if grp == 2, cuts(20 80) replace
* @OBSERVE
"#;
    let case = DiffCase::new("community_helpers_winsor2", script)
        .with_reference_ssc_packages(["winsor2"])
        .compare_dataset(true);
    run_parity(&case);
}

#[test]
fn community_helpers_renvars_parity() {
    let script = r#"clear
set obs 2
gen a1 = 1
gen a2 = 2
gen Bx = 3
gen cc_old = 4
gen dd = 5
gen abcdefgh = 6
label variable a1 "lab a1"
renvars a1 a2, upper
renvars A1 A2 \ x1 x2
renvars x1 x2, prefix(p_)
renvars p_x1 p_x2, postfix(_s)
renvars cc_old, subst(old new)
renvars, presub(p_ q_)
renvars q_x1_s q_x2_s, predrop(2)
capture renvars abcdefgh, trimend(3)
scalar rv_rc_trimend = _rc
renvars abcdefgh, trim(3)
renvars Bx, lower
renvars dd, map(upper("@") + "_" + "@")
* @OBSERVE
"#;
    let case = DiffCase::new("community_helpers_renvars", script)
        .with_reference_ssc_packages(["dm88"])
        .require_scalars(counted(1, script_scalars(script)))
        .compare_dataset(true);
    run_parity(&case);
}

#[test]
fn community_helpers_mat2txt_parity() {
    let script = r#"clear
matrix A = (1, 2.5, -3 \ 4.125, ., 6e10)
matrix rownames A = r1 r2
matrix colnames A = c1 c2 c3
matrix B = (1, 2 \ 3, 4)
matrix rownames B = eq1:a eq2:b
matrix colnames B = x:c y:d
mat2txt, matrix(A) saving(m1.txt)
mat2txt, matrix(A) saving(m2.txt) replace format(%9.2f) title(My title) note(A note)
mat2txt, matrix(A) saving(m3.txt) title(First)
mat2txt, matrix(A) saving(m3.txt) append title(Second) format(%5.1f %6.2f %8.3e)
mat2txt, matrix(B) saving(m4.txt)
capture mat2txt, matrix(A) saving(m1.txt)
scalar m_rc_exists = _rc
* @OBSERVE
"#;
    let case = DiffCase::new("community_helpers_mat2txt", script)
        .with_reference_ssc_packages(["mat2txt"])
        .require_scalars(counted(1, script_scalars(script)))
        .capture_output_files(["m1.txt", "m2.txt", "m3.txt", "m4.txt"]);
    run_parity(&case);
}

#[test]
fn community_helpers_outreg2_parity() {
    let script = r#"clear
set obs 30
gen double x1 = mod(_n * 7, 11) / 3
gen double x2 = sin(_n)
gen g = mod(_n, 3)
gen double y = 1 + 0.5 * x1 - 0.8 * x2 + cos(_n * 1.7)
label variable x1 "First regressor"
quietly regress y x1
outreg2 using t1, replace
quietly regress y x1 x2
outreg2 using t1, append
outreg2 using t2.txt, replace dec(2) ctitle(Model A) addtext(FE, No) addstat(Adj R2, e(r2_a))
quietly regress y x1 x2, robust
outreg2 using t3, replace tex(frag) bdec(4) sdec(3) label
outreg2 using t4, replace se bracket nocons noobs nor2 title(My Title) addnote(Note one)
outreg2 using t5, replace tstat alpha(0.01, 0.05) symbol(**, *) keep(x1) ctitle(Robust)
outreg2 using t6, replace pval noparen
outreg2 using t7, replace ci
outreg2 using t8, replace excel
outreg2 using t9, replace dta
quietly regress y x1
outreg2 using u1, replace tex word label
quietly regress y x1 x2 i.g
outreg2 using u1, append tex word label ctitle(Second)
quietly regress y x1 x2
outreg2 using u2, replace drop(x2) e(rmse F) noaster
outreg2 using u3, replace bdec(2) sdec(4) rdec(2) nonotes
outreg2 using u4, replace tex(pretty) addstat(F test, e(F), Mean, 3.14159)
quietly summarize y
outreg2 using u6, replace tex(landscape) noobs
* @OBSERVE
"#;
    let case = DiffCase::new("community_helpers_outreg2", script)
        .with_reference_ssc_packages(["outreg2"])
        .capture_output_files([
            "t1.txt",
            "t2.txt",
            "t3.tex",
            "t3.txt",
            "t4.txt",
            "t5.txt",
            "t6.txt",
            "t7.txt",
            "t8.txt",
            "t8.xml",
            "t9.txt",
            "u1.txt",
            "u1.tex",
            "u1.rtf",
            "u2.txt",
            "u3.txt",
            "u4.txt",
            "u4.tex",
            "u6.txt",
            "u6.tex",
            "t9_dta.dta",
        ])
        .with_output_decoder("t9_dta.dta", OutputDecoder::Dta);
    run_parity(&case);
}

#[test]
fn community_helpers_outreg_parity() {
    let script = r#"clear
set obs 30
gen double x1 = mod(_n * 7, 11) / 3
gen double x2 = sin(_n)
gen g = mod(_n, 3)
gen double y = 1 + 0.5 * x1 - 0.8 * x2 + cos(_n * 1.7)
label variable x1 "First regressor"
quietly regress y x1
outreg using r1, replace tex
quietly regress y x1 x2
outreg using r1, merge tex
outreg using r3, replace tex fragment starlevels(10 5 1) starloc(1)
outreg using r4, replace
outreg using r6, replace tex summstat(r2 \ N) summtitle("R2" \ "N")
outreg using r7, replace tex se nostars nocons
outreg, replay
* @OBSERVE
"#;
    let case = DiffCase::new("community_helpers_outreg", script)
        .with_reference_ssc_packages(["outreg"])
        .capture_output_files(["r1.tex", "r3.tex", "r4.doc", "r6.tex", "r7.tex"]);
    run_parity(&case);
}

#[test]
fn community_helpers_xtivreg2_parity() {
    let script = r#"clear
set obs 48
gen id = ceil(_n / 6)
bysort id: gen t = _n
gen double z1 = sin(_n * 1.3) + 0.1 * id
gen double z2 = cos(_n * 0.7) * 2
gen double w = mod(_n * 7, 5) / 3
gen double u = sin(_n * 2.1) * 0.5
gen double x = 0.8 * z1 - 0.5 * z2 + 0.3 * w + u + 0.2 * id
gen double y = 1 + 2 * x - 1.5 * w + 0.5 * id + u * 0.7 + cos(_n)
xtset id t
xtivreg2 y w (x = z1 z2), fe
scalar xa_N = e(N)
scalar xa_N_g = e(N_g)
scalar xa_df_m = e(df_m)
scalar xa_rss = e(rss)
scalar xa_rmse = e(rmse)
scalar xa_r2 = e(r2)
scalar xa_r2_a = e(r2_a)
scalar xa_idstat = e(idstat)
scalar xa_cdf = e(cdf)
scalar xa_widstat = e(widstat)
scalar xa_j = e(j)
scalar xa_F = e(F)
matrix xa_b = e(b)
matrix xa_V = e(V)
xtivreg2 y w (x = z1 z2), fe small
scalar xb_N = e(N)
scalar xb_df_r = e(df_r)
scalar xb_rmse = e(rmse)
scalar xb_F = e(F)
scalar xb_widstat = e(widstat)
matrix xb_b = e(b)
matrix xb_V = e(V)
xtivreg2 y w (x = z1 z2), fe robust
scalar xc_idstat = e(idstat)
scalar xc_widstat = e(widstat)
scalar xc_rkf = e(rkf)
scalar xc_j = e(j)
matrix xc_b = e(b)
matrix xc_V = e(V)
xtivreg2 y w (x = z1 z2), fe cluster(id)
scalar xd_N_clust = e(N_clust)
scalar xd_idstat = e(idstat)
scalar xd_widstat = e(widstat)
scalar xd_j = e(j)
scalar xd_F = e(F)
matrix xd_b = e(b)
matrix xd_V = e(V)
xtivreg2 y w (x = z1 z2), fd
scalar xe_N = e(N)
scalar xe_rss = e(rss)
scalar xe_r2 = e(r2)
scalar xe_idstat = e(idstat)
scalar xe_j = e(j)
matrix xe_b = e(b)
matrix xe_V = e(V)
xtivreg2 y w (x = z1 z2), fd small robust
scalar xf_N = e(N)
scalar xf_df_r = e(df_r)
scalar xf_F = e(F)
scalar xf_rmse = e(rmse)
matrix xf_b = e(b)
matrix xf_V = e(V)
* @OBSERVE
"#;
    let case = DiffCase::new("community_helpers_xtivreg2", script)
        .with_reference_ssc_packages(["xtivreg2", "ivreg2", "ranktest"])
        .require_scalars(counted(35, script_scalars(script)))
        .require_matrices([
            "xa_b", "xa_V", "xb_b", "xb_V", "xc_b", "xc_V", "xd_b", "xd_V", "xe_b", "xe_V", "xf_b",
            "xf_V",
        ])
        .tolerances(1e-07, 1e-06);
    run_parity(&case);
}

#[test]
fn community_helpers_condivreg_parity() {
    let script = r#"clear
set obs 60
gen id = ceil(_n / 6)
bysort id: gen t = _n
gen double z1 = sin(_n * 1.3) + 0.1 * id
gen double z2 = cos(_n * 0.7) * 2
gen double z3 = mod(_n * 3, 7) / 4
gen double w = mod(_n * 7, 5) / 3
gen double u = sin(_n * 2.1) * 0.5
gen double x = 0.4 * z1 - 0.3 * z2 + 0.2 * z3 + 0.3 * w + u + 0.2 * id
gen double y = 1 + 2 * x - 1.5 * w + 0.5 * id + u * 0.7 + cos(_n)
condivreg y w (x = z1 z2)
scalar ca_N = e(N)
scalar ca_df_m = e(df_m)
scalar ca_df_r = e(df_r)
scalar ca_F = e(F)
scalar ca_r2 = e(r2)
scalar ca_rmse = e(rmse)
scalar ca_F_first = e(F_first)
scalar ca_r2_first = e(r2_first)
scalar ca_b_instd_liml = e(b_instd_liml)
scalar ca_p_LR = e(p_LR)
scalar ca_LR_x1 = e(LR_x1)
scalar ca_LR_x2 = e(LR_x2)
scalar ca_LRtype = real("`e(LR_type)'")
matrix ca_b = e(b)
matrix ca_V = e(V)
condivreg y w (x = z1 z2 z3), ar lm
scalar cb_p_AR = e(p_AR)
scalar cb_p_LM = e(p_LM)
scalar cb_p_LR = e(p_LR)
scalar cb_AR_x1 = e(AR_x1)
scalar cb_AR_x2 = e(AR_x2)
scalar cb_LM_x1 = e(LM_x1)
scalar cb_LM_x2 = e(LM_x2)
scalar cb_LM_x3 = e(LM_x3)
scalar cb_LM_x4 = e(LM_x4)
scalar cb_LR_x1 = e(LR_x1)
scalar cb_LR_x2 = e(LR_x2)
scalar cb_ARtype = real("`e(AR_type)'")
scalar cb_LMtype = real("`e(LM_type)'")
scalar cb_LRtype = real("`e(LR_type)'")
matrix cb_b = e(b)
matrix cb_V = e(V)
condivreg y (x = z1), level(90)
scalar cc_N = e(N)
scalar cc_F = e(F)
scalar cc_p_LR = e(p_LR)
scalar cc_LR_x1 = e(LR_x1)
scalar cc_LR_x2 = e(LR_x2)
scalar cc_LRtype = real("`e(LR_type)'")
matrix cc_b = e(b)
matrix cc_V = e(V)
condivreg y w (x = z1 z2), test(1.5)
scalar cd_H0_b = e(H0_b)
scalar cd_p_LR = e(p_LR)
scalar cd_LRtype = real("`e(LR_type)'")
matrix cd_b = e(b)
matrix cd_V = e(V)
condivreg y w (x = z1 z2), liml
scalar ce_N = e(N)
scalar ce_wald = e(wald)
scalar ce_p_LR = e(p_LR)
scalar ce_LR_x1 = e(LR_x1)
scalar ce_LR_x2 = e(LR_x2)
scalar ce_LRtype = real("`e(LR_type)'")
matrix ce_b = e(b)
matrix ce_V = e(V)
capture condivreg y w (x = z1 z2), nocons
scalar cf_rc = _rc
* @OBSERVE
"#;
    let case = DiffCase::new("community_helpers_condivreg", script)
        .with_reference_ssc_packages(["st0033_2"])
        .require_scalars(counted(43, script_scalars(script)))
        .require_matrices([
            "ca_b", "ca_V", "cb_b", "cb_V", "cc_b", "cc_V", "cd_b", "cd_V", "ce_b", "ce_V",
        ])
        .tolerances(1e-07, 1e-06);
    run_parity(&case);
}

#[test]
fn community_helpers_avar_parity() {
    let script = r#"clear
set obs 60
gen id = ceil(_n / 6)
bysort id: gen t = _n
gen double z1 = sin(_n * 1.3) + 0.1 * id
gen double z2 = cos(_n * 0.7) * 2
gen double z3 = mod(_n * 3, 7) / 4
gen double w = mod(_n * 7, 5) / 3
gen double u = sin(_n * 2.1) * 0.5
gen double x = 0.4 * z1 - 0.3 * z2 + 0.2 * z3 + 0.3 * w + u + 0.2 * id
gen double y = 1 + 2 * x - 1.5 * w + 0.5 * id + u * 0.7 + cos(_n)
xtset id t
avar u (z1 z2)
scalar aa_N = r(N)
matrix aa_S = r(S)
avar u (z1 z2), robust
scalar ab_N = r(N)
matrix ab_S = r(S)
avar u (z1 z2), cluster(id)
scalar ac_N = r(N)
scalar ac_N_clust = r(N_clust)
matrix ac_S = r(S)
avar (u y) (z1 z2), robust
scalar ad_N = r(N)
matrix ad_S = r(S)
avar u (z1 z2), noconstant robust
scalar ae_N = r(N)
matrix ae_S = r(S)
avar u (z1 z2), bw(2) robust
scalar af_N = r(N)
matrix af_S = r(S)
avar u (z1 z2), bw(3) kernel(parzen)
scalar ag_N = r(N)
matrix ag_S = r(S)
avar u (z1 z2), cluster(id t)
scalar ah_N = r(N)
scalar ah_N_clust = r(N_clust)
matrix ah_S = r(S)
avar u (z1 z2), dkraay(2)
scalar ai_N = r(N)
scalar ai_N_clust = r(N_clust)
matrix ai_S = r(S)
avar u (z1 z2), robust dofminus(3)
scalar aj_N = r(N)
matrix aj_S = r(S)
avar u (z1 z2) [aw=w+1], robust
scalar ak_N = r(N)
matrix ak_S = r(S)
capture avar u (z1 z2), robust kiefer
scalar al_rc = _rc
* @OBSERVE
"#;
    let case = DiffCase::new("community_helpers_avar", script)
        .with_reference_ssc_packages(["avar"])
        .require_scalars(counted(15, script_scalars(script)))
        .require_matrices([
            "aa_S", "ab_S", "ac_S", "ad_S", "ae_S", "af_S", "ag_S", "ah_S", "ai_S", "aj_S", "ak_S",
        ])
        .tolerances(1e-09, 1e-07);
    run_parity(&case);
}

// ============================================================================================
// dispatch precedence

#[test]
fn community_helpers_user_program_precedence() {
    // A program defined in the session shadows the native command of the same name, exactly as a
    // defined program shadows an ado-file in Stata.
    let script = r#"
clear
set obs 3
gen x = _n
program define unique, rclass
    return scalar N = 99
end
program define xtivreg2
    scalar xt_called = 1
end
program define outreg2
    scalar outreg2_called = 1
end
program define winsor2
    scalar winsor2_called = 1
end
unique x
scalar u_N = r(N)
xtivreg2 x
outreg2 using never
winsor2 x
* @OBSERVE
"#;
    let case = DiffCase::new("community_helpers_user_program_precedence", script)
        .require_scalars(scalars(&[
            "u_N",
            "xt_called",
            "outreg2_called",
            "winsor2_called",
        ]))
        .compare_dataset(true);
    run_parity(&case);
}

#[test]
fn crater_m1_outreg2_extra_options_parity() {
    let script = r#"clear all
set obs 40
gen double x1 = mod(_n * 7, 13) * 0.25 - 1.5
gen double x2 = mod(_n * 5, 11) * 0.30 - 1.2
gen double y = 1.0 + 1.4 * x1 - 0.35 * x2 + 0.5 * sin(_n * 1.7)
regress y x1 x2
outreg2 using o_2aster, replace 2aster
outreg2 using o_10pct, replace 10pct
outreg2 using o_adjr2, replace adjr2
outreg2 using o_r2, replace r2
outreg2 using o_aster_se, replace aster(se)
* @OBSERVE
"#;
    let case = DiffCase::new("crater_m1_outreg2_extra_options", script)
        .with_reference_ssc_packages(["outreg2"])
        .capture_output_files([
            "o_2aster.txt",
            "o_10pct.txt",
            "o_adjr2.txt",
            "o_r2.txt",
            "o_aster_se.txt",
        ]);
    run_parity(&case);
}

#[test]
fn crater_m2_estpost_and_esttab_options() {
    let script = r#"
clear all
set obs 40
gen double x1 = mod(7 * _n, 13) * 0.25 - 1.5
gen double x2 = mod(5 * _n, 11) * 0.30 - 1.2
gen byte grp = mod(_n, 2)
gen double y = 1.0 + 1.4 * x1 - 0.5 * x2 + 0.2 * sin(_n)
label variable x1 "Primary regressor"
label variable x2 "Secondary regressor"
label variable y "Outcome"

* estpost summarize (default and detail)
estpost summarize y x1 x2
matrix ep_sum_mean = e(mean)
matrix ep_sum_sd = e(sd)
matrix ep_sum_cnt = e(count)
matrix ep_sum_min = e(min)
matrix ep_sum_max = e(max)

estpost summarize y x1, detail
matrix ep_det_p50 = e(p50)
matrix ep_det_sk = e(skewness)
matrix ep_det_ku = e(kurtosis)

* estpost correlate (default, matrix, bonferroni, sidak)
estpost correlate y x1 x2
matrix ep_cor_b = e(b)
matrix ep_cor_p = e(p)
estpost correlate y x1 x2, bonferroni
matrix ep_corb_p = e(p)
estpost correlate y x1 x2, sidak
matrix ep_cors_p = e(p)
estpost correlate y x1 x2, matrix
matrix ep_corm_b = e(b)

* estpost summarize with [fw=] and esample exclusion of all-missing rows
preserve
clear
set obs 10
gen double mx = _n
replace mx = . in 1/2
gen int mfw = 2
estpost summarize mx [fw=mfw], esample
scalar ep_fw_N = e(N)
matrix ep_fw_cnt = e(count)
count if e(sample)
scalar ep_fw_esamp = r(N)
restore

* estpost ttest
estpost ttest y x1, by(grp)
matrix ep_tt_b = e(b)
matrix ep_tt_t = e(t)
matrix ep_tt_p = e(p)

* estpost tabstat (both default and columns(statistics)) + estpost summarize CSV export
estpost tabstat x1 x2, statistics(mean sd)
esttab using "m2_estpost_tabstat.csv", replace cells("mean sd")
estpost tabstat x1 x2, statistics(mean sd) columns(statistics)
esttab using "m2_estpost_tabstat_cs.csv", replace cells("mean sd")
estpost summarize x1 x2
esttab using "m2_estpost_sum.csv", replace cells("mean sd")

* esttab / estout options: nogaps, r2, ar2, aic, bic, sfmt, label, brackets, wide, nolz, nonote, starlevel, preh, cell with space before (fmt(3))
eststo clear
eststo m1: quietly regress y x1
eststo m2: quietly regress y x1 x2
esttab m1 m2 using "m2_esttab_opts.csv", replace csv nogaps r2 ar2 aic bic sfmt(3) label brackets wide nolz nonote starlevel(* 0.10 ** 0.05 *** 0.01) noomit nodep cells("b (fmt(3) label(Coef)) se (par fmt(2))")
esttab m1 m2 using "m2_esttab_opts.txt", replace nogaps r2 ar2 aic bic sfmt(3) label brackets wide nolz nonote starlevel(* 0.10 ** 0.05 *** 0.01) noomit nodep legend lines noabb onecell cells("b (fmt(3) label(Coef)) se (par fmt(2))")
estout m1 m2 using "m2_estout_preh.tex", replace preh("\begin{tabular}{lcc}") cells("b (fmt(3)) se (par fmt(2))") stats(N r2, fmt(0 3))
confirm file "m2_esttab_opts.txt"
scalar rc_et_txt = _rc
confirm file "m2_estout_preh.tex"
scalar rc_et_tex = _rc

* @OBSERVE
"#;

    let case = DiffCase::new("crater_m2_estpost_and_esttab_options", script)
        .with_reference_ssc_packages(["estout"])
        .capture_output_files([
            "m2_estpost_tabstat.csv",
            "m2_estpost_tabstat_cs.csv",
            "m2_estpost_sum.csv",
            "m2_esttab_opts.csv",
        ])
        .require_scalars([
            scalar_key::scalar("ep_fw_N"),
            scalar_key::scalar("ep_fw_esamp"),
            scalar_key::scalar("rc_et_txt"),
            scalar_key::scalar("rc_et_tex"),
        ])
        .require_matrices([
            "ep_sum_mean",
            "ep_sum_sd",
            "ep_sum_cnt",
            "ep_sum_min",
            "ep_sum_max",
            "ep_det_p50",
            "ep_det_sk",
            "ep_det_ku",
            "ep_cor_b",
            "ep_cor_p",
            "ep_corb_p",
            "ep_cors_p",
            "ep_corm_b",
            "ep_fw_cnt",
            "ep_tt_b",
            "ep_tt_t",
            "ep_tt_p",
        ])
        .tolerances(1e-6, 1e-5);
    run_case_from_env(&case, &GoldenStore::workspace_default())
        .expect("M2 estpost and esttab/estout options must match Stata/SE 19.5");
}

#[test]
fn crater_m2_r3_estpost_grouped_csv_and_missing_regressions() {
    let script = r#"
clear all
set obs 36
gen double x1 = mod(7 * _n, 13) * 0.5 + 1.0
gen double x2 = mod(5 * _n, 11) * 0.25 + 0.5
gen byte grp = (_n <= 12)
gen str4 tag = cond(_n <= 18, "keep", "")
replace x1 = . in 1/6
replace x2 = . in 1/4

* 1. estpost correlate, esample excludes all-missing rows
estpost correlate x1 x2, esample
scalar ep_cor_N = e(N)
count if e(sample)
scalar ep_cor_esamp = r(N)

* 2. estpost summarize with string var in varlist preserves non-empty string rows in e(N)
estpost summarize x1 tag
scalar ep_sum_str_N = e(N)

* 3. grouped estpost tabstat, by(grp) exported to CSV preserves 0, 1, Total headers
estpost tabstat x1 x2, by(grp) statistics(mean sd) columns(statistics)
esttab using "m2_r3_estpost_by.csv", replace cells("mean sd")

* @OBSERVE
"#;

    let case = DiffCase::new(
        "crater_m2_r3_estpost_grouped_csv_and_missing_regressions",
        script,
    )
    .with_reference_ssc_packages(["estout"])
    .capture_output_files(["m2_r3_estpost_by.csv"])
    .require_scalars([
        scalar_key::scalar("ep_cor_N"),
        scalar_key::scalar("ep_cor_esamp"),
        scalar_key::scalar("ep_sum_str_N"),
    ])
    .tolerances(1e-6, 1e-5);
    run_case_from_env(&case, &GoldenStore::workspace_default())
        .expect("M2 R3 estpost grouped CSV and missing regressions must match Stata/SE 19.5");
}
