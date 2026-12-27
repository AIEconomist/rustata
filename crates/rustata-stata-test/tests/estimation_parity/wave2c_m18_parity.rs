//! Clean-room synthetic differential parity tests:
//! - `estat teffects [, compact standardized nodirect noindirect nototal level(#) cformat()
//!   pformat() sformat() nolstretch coeflegend vsquish ...]` after `sem`:
//!   exact direct/indirect/total effects, analytic delta-method VCEs (diag & off-diag),
//!   standardized effects, exact equation/column stripe ordering & `o.` prefixes, `b_pclass`,
//!   `code_*`, `Cns_*` (fixed `@`, equality `@a`, linear constraints, exact cancellation),
//!   `nomeans`/`noconstant`/`noxconditional`/`cov(e.*)`/`estimates restore`/zero-paths,
//!   CFA/2nd-order CFA/latent mediation/MIMIC/mixed `oy_struct`+`oy_meas`+`lyvars`/
//!   `oy_meas`-empty+`lyvars`, stable/unstable/singular non-recursive cycles, `var(*@0)`,
//!   `vce(robust|cluster|sbentler)`, `[fw]`/`[pw]`/`[iw]`, `method(mlmv)` with missings,
//!   and extreme/mixed scales.
//! - Further cases in `estat residuals` (`raw` stdout table alongside
//!   `normalized`/`standardized`, numeric `format(varname)` adoption, and `format(-9.3f)`/`+9.3f`
//!   returning `r(198)`).

use std::sync::{Mutex, MutexGuard};

use rustata_kernel::session::StataSession;
use rustata_stata_test::{DiffCase, GoldenStore, live_engine_lock, run_case_from_env, scalar_key};

static ENGINE_LOCK: Mutex<()> = Mutex::new(());

fn engine_lock() -> Option<MutexGuard<'static, ()>> {
    live_engine_lock(&ENGINE_LOCK)
}

fn run(case: &DiffCase) {
    run_case_from_env(case, &GoldenStore::workspace_default())
        .unwrap_or_else(|e| panic!("wave2c_m18 parity failed for {}: {e:?}", case.case_id));
}

fn scalars(list: &str) -> Vec<String> {
    list.split_whitespace().map(scalar_key::scalar).collect()
}

#[test]
fn wave2c_m18_sem_estat_teffects_core_and_options_parity() {
    let _guard = engine_lock();
    let script = r#"
clear all
set seed 481516
set obs 150
gen double w1 = rnormal() + 0.7
gen double w2 = 0.35*w1 + rnormal() - 0.5
gen double y1 = 0.8 + 0.75*w1 - 0.45*w2 + 0.5*rnormal()
gen double y2 = -0.3 + 0.65*y1 + 0.4*w1 + 0.5*rnormal()
gen double y3 = 0.2 + 0.55*y2 - 0.35*y1 + 0.25*w2 + 0.5*rnormal()

* 1. 3-equation observed path model: full r() matrices, stripes, diag & off-diag VCEs, Cns_*
sem (y1 <- w1 w2) (y2 <- y1 w1) (y3 <- y2 y1 w2)
estimates store path_est
estat teffects
scalar p1_ng = r(N_groups)
matrix NOBS = r(nobs)
local nrn : rowfullnames NOBS
local ncn : colfullnames NOBS
scalar p1_nobs_ok = (rowsof(NOBS) == 1) & (colsof(NOBS) == 1) & (`"`nrn'"' == "N") & (`"`ncn'"' == "c1") & (NOBS[1,1] == 150)
local rmacs : r(macros)
scalar p1_rmacs_empty = (`"`rmacs'"' == "")
capture confirm matrix r(Cns_total)
scalar p1_no_cnstot = (_rc != 0)
capture confirm matrix r(direct_std)
scalar p1_no_dstd = (_rc != 0)

matrix BP = r(b_pclass)
matrix D = r(direct)
matrix VD = r(V_direct)
matrix CD = r(code_direct)
matrix I = r(indirect)
matrix VI = r(V_indirect)
matrix CI = r(code_indirect)
matrix T = r(total)
matrix VT = r(V_total)
matrix CT = r(code_total)
matrix CNSD = r(Cns_direct)
matrix CNSI = r(Cns_indirect)

local d_fn : colfullnames D
local vd_r : rowfullnames VD
local i_fn : colfullnames I
local vi_r : rowfullnames VI
local t_fn : colfullnames T
local bp_fn : colfullnames BP
local cd_fn : colfullnames CD
local cnsd_c : colfullnames CNSD
local cnsd_r : rowfullnames CNSD
local cnsi_r : rowfullnames CNSI
local exp_base "y1:w1 y1:w2 y2:y1 y2:w1 y2:w2 y3:y1 y3:y2 y3:w1 y3:w2"
local exp_dir  "y1:w1 y1:w2 y2:y1 y2:w1 y2:o.w2 y3:y1 y3:y2 y3:o.w1 y3:w2"
local exp_ind  "y1:o.w1 y1:o.w2 y2:o.y1 y2:w1 y2:w2 y3:y1 y3:o.y2 y3:w1 y3:w2"
scalar p1_stripes_ok = (`"`d_fn'"' == "`exp_dir'") & (`"`vd_r'"' == "`exp_dir'") & ///
    (`"`i_fn'"' == "`exp_ind'") & (`"`vi_r'"' == "`exp_ind'") & ///
    (`"`t_fn'"' == "`exp_base'") & (`"`bp_fn'"' == "`exp_base'") & (`"`cd_fn'"' == "`exp_base'") & ///
    (`"`cnsd_c'"' == "`exp_base' _Cns:_r") & (`"`cnsd_r'"' == "r1 r2") & (`"`cnsi_r'"' == "r1 r2 r3 r4")
scalar p1_dims_ok = (colsof(T) == 9) & (rowsof(CNSD) == 2) & (colsof(CNSD) == 10) & (rowsof(CNSI) == 4) & (colsof(CNSI) == 10)
scalar p1_bp_ok = (BP[1,1] == 1) & (BP[1,5] == 1) & (BP[1,9] == 1)
scalar p1_codes_ok = (CD[1,5] == 10) & (CD[1,8] == 10) & (CD[1,9] == 0) & (CI[1,1] == 10) & (CI[1,3] == 10) & (CI[1,6] == 0) & (CI[1,7] == 10) & (CT[1,8] == 0)
scalar p1_cns_ok = (CNSD[1,5] == 1) & (CNSD[1,10] == 0) & (CNSD[2,8] == 1) & (CNSI[1,1] == 1) & (CNSI[4,7] == 1) & (CNSI[4,10] == 0)

scalar p1_d1 = D[1,1]
scalar p1_d4 = D[1,4]
scalar p1_d6 = D[1,6]
scalar p1_d9 = D[1,9]
scalar p1_i4 = I[1,4]
scalar p1_i5 = I[1,5]
scalar p1_i6 = I[1,6]
scalar p1_i8 = I[1,8]
scalar p1_i9 = I[1,9]
scalar p1_t4 = T[1,4]
scalar p1_t6 = T[1,6]
scalar p1_t8 = T[1,8]
scalar p1_t9 = T[1,9]
scalar p1_vd11 = VD[1,1]
scalar p1_vd12 = VD[1,2]
scalar p1_vd44 = VD[4,4]
scalar p1_vi44 = VI[4,4]
scalar p1_vi48 = VI[4,8]
scalar p1_vi66 = VI[6,6]
scalar p1_vi88 = VI[8,8]
scalar p1_vi89 = VI[8,9]
scalar p1_vt44 = VT[4,4]
scalar p1_vt48 = VT[4,8]
scalar p1_vt66 = VT[6,6]
scalar p1_vt88 = VT[8,8]
scalar p1_vt89 = VT[8,9]
scalar p1_vt99 = VT[9,9]

* 2. Standardized, display options, abbreviations, trailing commas, and all-three no* empty r()
estat tef, stand comp nodir l(90) cformat(%8.3f) pformat(%5.3f) sformat(%8.2f) nolstretch vsquish noomit noomitted noempty noemptycells base allbase nolab
capture confirm matrix r(V_direct_std)
scalar p2_no_vstd = (_rc != 0)
matrix DS = r(direct_std)
matrix IS = r(indirect_std)
matrix TS = r(total_std)
local ds_fn : colfullnames DS
scalar p2_std_stripes_ok = (`"`ds_fn'"' == "`exp_base'")
scalar p2_ds1 = DS[1,1]
scalar p2_ds4 = DS[1,4]
scalar p2_ds5 = DS[1,5]
scalar p2_is4 = IS[1,4]
scalar p2_is6 = IS[1,6]
scalar p2_is8 = IS[1,8]
scalar p2_is9 = IS[1,9]
scalar p2_ts4 = TS[1,4]
scalar p2_ts6 = TS[1,6]
scalar p2_ts8 = TS[1,8]
scalar p2_ts9 = TS[1,9]

estat teffects, coefl comp nodir noindir noci lstretch l(95.12)
scalar p2_coefl_ok = (r(N_groups) == 1)
estat teffects, selegend nopvalues
scalar p2_seleg_ok = (r(N_groups) == 1)

estat teffects,
scalar p2_tcomma1_ok = (r(N_groups) == 1)
estat teffects,,
scalar p2_tcomma2_ok = (r(N_groups) == 1)
estat teffects, compact,,
scalar p2_tcomma3_ok = (r(N_groups) == 1)
estat teffects, level(90) level(95) cformat(%9.3f) cformat()
scalar p2_lvl_ok = (r(N_groups) == 1)
estat teffects, level(90) level()
scalar p2_lvl2_ok = (r(N_groups) == 1)

estat teffects, nodirect noindirect nototal
local em_mat : r(matrices)
local em_sca : r(scalars)
local em_mac : r(macros)
scalar p2_allno_empty = (`"`em_mat'"' == "") & (`"`em_sca'"' == "") & (`"`em_mac'"' == "")

* 3. Fixed @, equality @a, Beta-before-Gamma Cns_direct order, exact cancellation, linear constraint
sem (y1 <- w1@0.5 w2) (y2 <- y1@0.6 w1@0.2)
estat teffects
matrix CD3 = r(Cns_direct)
matrix CI3 = r(Cns_indirect)
matrix CT3 = r(Cns_total)
matrix VI3 = r(V_indirect)
matrix VT3 = r(V_total)
scalar p3_cns_dims = (rowsof(CD3) == 4) & (rowsof(CI3) == 4) & (rowsof(CT3) == 3)
scalar p3_cnsd_ord = (CD3[1,3] == 1) & (abs(CD3[1,6] - 0.6) < 1e-10) & (CD3[2,1] == 1) & (abs(CD3[2,6] - 0.5) < 1e-10) & (CD3[3,4] == 1) & (abs(CD3[3,6] - 0.2) < 1e-10) & (CD3[4,5] == 1) & (CD3[4,6] == 0)
scalar p3_cnst_rhs = CT3[3,6]
scalar p3_cnsi_rhs = CI3[4,6]
scalar p3_vzero = (VI3[4,4] == 0) & (VT3[4,4] == 0)

sem (y1 <- w1@a w2) (y2 <- y1@a w1)
estat teffects
capture confirm matrix r(Cns_total)
scalar p3_eq_nocnst = (_rc != 0)
matrix I3e = r(indirect)
matrix VI3e = r(V_indirect)
scalar p3_eq_i4 = I3e[1,4]
scalar p3_eq_vi44 = VI3e[4,4]

sem (y1 <- w1@1 w2) (y2 <- y1@1 w1@-1)
estat teffects
matrix T3x = r(total)
matrix VT3x = r(V_total)
matrix CT3x = r(Cns_total)
scalar p3_canc_t4 = T3x[1,4]
scalar p3_canc_vt44 = VT3x[4,4]
scalar p3_canc_ct_ok = (rowsof(CT3x) == 3) & (CT3x[3,4] == 1) & (abs(CT3x[3,6]) < 1e-10)

* R2 P1-1: Cns_direct interleaving (Gamma no-path before fixed Gamma, Beta no-path between fixed Betas)
sem (y1 <- w1) (y2 <- y1 w2@0.4)
estat teffects
matrix CD3g = r(Cns_direct)
scalar p3_cns_g_ord = (rowsof(CD3g) == 2) & (CD3g[1,3] == 1) & (CD3g[1,5] == 0) & (CD3g[2,4] == 1) & (abs(CD3g[2,5] - 0.4) < 1e-10)

sem (y1 <- w1) (y2 <- y1@0.5) (y3 <- y2@0.6 w1)
estat teffects
matrix CD3b = r(Cns_direct)
matrix CI3b = r(Cns_indirect)
matrix CT3b = r(Cns_total)
scalar p3_cns_b_ord = (rowsof(CD3b) == 4) & (CD3b[1,2] == 1) & (abs(CD3b[1,7] - 0.5) < 1e-10) & ///
    (CD3b[2,4] == 1) & (CD3b[2,7] == 0) & (CD3b[3,5] == 1) & (abs(CD3b[3,7] - 0.6) < 1e-10) & ///
    (CD3b[4,3] == 1) & (CD3b[4,7] == 0) & (rowsof(CI3b) == 4) & (CI3b[3,4] == 1) & ///
    (abs(CI3b[3,7] - 0.3) < 1e-10) & (rowsof(CT3b) == 3) & (CT3b[2,4] == 1) & (abs(CT3b[2,7] - 0.3) < 1e-10)

* 4. nomeans, noconstant, noxconditional, cov(e.*), if-sample, zero paths, restore after clear
sem (y1 <- w1 w2) (y2 <- y1 w1), nomeans
estat teffects, standardized
matrix TS4m = r(total_std)
scalar p4_nm_ts4 = TS4m[1,4]

sem (y1 <- w1 w2) (y2 <- y1 w1), noconstant
estat teffects
matrix VT4nc = r(V_total)
scalar p4_nc_vt44 = VT4nc[4,4]

sem (y1 <- w1 w2) (y2 <- y1 w1), noxconditional cov(e.y1*e.y2)
estat teffects, standardized
matrix T4nx = r(total)
matrix VT4nx = r(V_total)
matrix TS4nx = r(total_std)
scalar p4_nx_t4 = T4nx[1,4]
scalar p4_nx_vt44 = VT4nx[4,4]
scalar p4_nx_ts4 = TS4nx[1,4]

sem (y1 <- w1 w2) (y2 <- y1 w1) if _n <= 110
estat teffects
matrix NOBS4 = r(nobs)
matrix T4s = r(total)
scalar p4_if_n = NOBS4[1,1]
scalar p4_if_t4 = T4s[1,4]

sem (y1 <- _cons)
estat teffects
local zm : r(matrices)
local zs : r(scalars)
scalar p4_zeropath_empty = (`"`zm'"' == "") & (`"`zs'"' == "")

* M17 P3-2 & P3-1 format(varname) live check before clear
capture estat residuals, format(-9.3f)
scalar p4_m17_neg_rc = _rc
capture estat residuals, format(+9.3f)
scalar p4_m17_pos_rc = _rc
format y1 %12.5f
sem (y1 <- w1) (y2 <- y1 w2)
capture estat residuals, format(y1)
scalar p4_m17_varfmt_rc = _rc

clear
estimates restore path_est
estat teffects
matrix TR = r(total)
matrix VTR = r(V_total)
scalar p4_rest_diff = abs(TR[1,8] - p1_t8) + abs(VTR[8,8] - p1_vt88) + abs(VTR[4,8] - p1_vt48)
"#;

    let keys = scalars(
        "p1_ng p1_nobs_ok p1_rmacs_empty p1_no_cnstot p1_no_dstd p1_stripes_ok p1_dims_ok \
         p1_bp_ok p1_codes_ok p1_cns_ok \
         p1_d1 p1_d4 p1_d6 p1_d9 p1_i4 p1_i5 p1_i6 p1_i8 p1_i9 p1_t4 p1_t6 p1_t8 p1_t9 \
         p1_vd11 p1_vd12 p1_vd44 p1_vi44 p1_vi48 p1_vi66 p1_vi88 p1_vi89 \
         p1_vt44 p1_vt48 p1_vt66 p1_vt88 p1_vt89 p1_vt99 \
         p2_no_vstd p2_std_stripes_ok p2_ds1 p2_ds4 p2_ds5 p2_is4 p2_is6 p2_is8 p2_is9 \
         p2_ts4 p2_ts6 p2_ts8 p2_ts9 p2_coefl_ok p2_seleg_ok p2_tcomma1_ok p2_tcomma2_ok p2_tcomma3_ok p2_lvl_ok p2_lvl2_ok \
         p2_allno_empty \
         p3_cns_dims p3_cnsd_ord p3_cnst_rhs p3_cnsi_rhs p3_vzero p3_eq_nocnst p3_eq_i4 \
         p3_eq_vi44 p3_canc_t4 p3_canc_vt44 p3_canc_ct_ok p3_cns_g_ord p3_cns_b_ord \
         p4_nm_ts4 p4_nc_vt44 p4_nx_t4 p4_nx_vt44 p4_nx_ts4 p4_if_n p4_if_t4 \
         p4_zeropath_empty p4_m17_neg_rc p4_m17_pos_rc p4_m17_varfmt_rc p4_rest_diff",
    );
    let case = DiffCase::new("wave2c_m18_estat_teffects_core", script)
        .require_scalars(keys)
        .tolerances(1e-5, 1e-4);
    run(&case);
}

#[test]
fn wave2c_m18_sem_estat_teffects_latent_cycles_vce_mlmv_parity() {
    let _guard = engine_lock();
    let script = r#"
clear all
set seed 771122
set obs 180
gen double w1 = rnormal()
gen double w2 = 0.3*w1 + rnormal()
gen double g_lat = rnormal()
gen double f1_lat = 0.7*g_lat + 0.5*w1 + 0.3*w2 + 0.6*rnormal()
gen double f2_lat = 0.65*g_lat + 0.55*f1_lat + 0.6*rnormal()
gen double x1 = 1.0*f1_lat + 0.5*rnormal()
gen double x2 = 0.85*f1_lat + 0.5*rnormal()
gen double x3 = 1.15*f1_lat + 0.5*rnormal()
gen double z1 = 1.0*f2_lat + 0.5*rnormal()
gen double z2 = 0.9*f2_lat + 0.5*rnormal()
gen double z3 = 1.1*f2_lat + 0.5*rnormal()
gen double yobs = 0.6*f1_lat + 0.4*w1 + 0.5*rnormal()
gen double y1 = 0.7*f1_lat + 0.3*w1 + 0.5*rnormal()
gen double y2 = 0.5*f1_lat - 0.2*w1 + 0.5*rnormal()
gen double y3 = 0.8*f1_lat + 0.4*w1 + 0.5*rnormal()
gen double e1 = 0.6*rnormal()
gen double e2 = 0.6*rnormal()
* Non-recursive equilibrium: cy1 = 0.35*cy2 + 0.7*w1 + e1, cy2 = 0.3*cy1 + 0.6*w2 + e2
gen double cy1 = (0.7*w1 + 0.35*0.6*w2 + e1 + 0.35*e2) / (1 - 0.35*0.3)
gen double cy2 = (0.3*0.7*w1 + 0.6*w2 + 0.3*e1 + e2) / (1 - 0.35*0.3)
gen int cl = mod(_n - 1, 18) + 1
gen int fw = mod(_n, 3) + 1
gen double pw = 0.5 + mod(_n, 5) * 0.25

* 1. Pure 2-factor CFA: b_pclass all 2, fixed @1 in Cns_direct & Cns_total
sem (F1 -> x1 x2 x3) (F2 -> z1 z2 z3)
estat teffects, standardized
matrix BP1 = r(b_pclass)
matrix D1 = r(direct)
matrix DS1 = r(direct_std)
matrix CD1 = r(Cns_direct)
matrix CT1 = r(Cns_total)
local fn1 : colfullnames D1
scalar l1_ok = (`"`fn1'"' == "x1:F1 x2:F1 x3:F1 z1:F2 z2:F2 z3:F2") & (BP1[1,1] == 2) & (BP1[1,6] == 2) & (rowsof(CD1) == 2) & (rowsof(CT1) == 2)
scalar l1_d2 = D1[1,2]
scalar l1_ds1 = DS1[1,1]
scalar l1_ds5 = DS1[1,5]

* 2. Mixed oy_struct + oy_meas + lyvars: verify exact equation-rotation stripe order & b_pclass
sem (F1 -> x1 x2 x3) (F2 -> z1 z2 z3) (F2 <- F1) (yobs <- F1 w1)
estat teffects, standardized
matrix BP2 = r(b_pclass)
matrix T2 = r(total)
matrix VT2 = r(V_total)
matrix IS2 = r(indirect_std)
matrix TS2 = r(total_std)
local fn2 : colfullnames T2
scalar l2_stripes_ok = (`"`fn2'"' == "F2:F1 x1:F1 x2:F1 x3:F1 z1:F2 z1:F1 z2:F2 z2:F1 z3:F2 z3:F1 yobs:w1 yobs:F1")
scalar l2_bp_ok = (BP2[1,1] == 1) & (BP2[1,2] == 2) & (BP2[1,6] == 2) & (BP2[1,11] == 1) & (BP2[1,12] == 1)
scalar l2_t1 = T2[1,1]
scalar l2_t6 = T2[1,6]
scalar l2_t10 = T2[1,10]
scalar l2_t11 = T2[1,11]
scalar l2_vt66 = VT2[6,6]
scalar l2_vt610 = VT2[6,10]
scalar l2_is6 = IS2[1,6]
scalar l2_ts6 = TS2[1,6]

* 3. oy_meas empty + lyvars present (F1 <- w2, y1..y3 <- F1 w1): verify exact stripe order & b_pclass
sem (F1 <- w2) (y1 <- F1 w1) (y2 <- F1 w1) (y3 <- F1 w1)
estat teffects, standardized
matrix T3 = r(total)
matrix BP3 = r(b_pclass)
matrix I3 = r(indirect)
matrix VI3 = r(V_indirect)
local fn3 : colfullnames T3
scalar l3_stripes_ok = (`"`fn3'"' == "y2:F1 y2:w2 y2:w1 y3:F1 y3:w2 y3:w1 F1:w2 y1:F1 y1:w2 y1:w1")
scalar l3_bp_ok = (BP3[1,1] == 1) & (BP3[1,7] == 1) & (BP3[1,10] == 1)
scalar l3_i3 = I3[1,3]
scalar l3_vi33 = VI3[3,3]
scalar l3_t10 = T3[1,10]

* 4. 2nd-order CFA (G -> F1@1 F2@1) & MIMIC (F1 <- w1 w2, F1 -> x1 x2 x3)
sem (G -> F1@1 F2@1) (F1 -> x1 x2 x3) (F2 -> z1 z2 z3)
estat teffects, standardized
matrix I4 = r(indirect)
matrix VI4 = r(V_indirect)
matrix TS4 = r(total_std)
local fn4 : colfullnames I4
scalar l4_i_ok = (`"`fn4'"' == "x1:o.F1 x1:G x2:o.F1 x2:G x3:o.F1 x3:G z1:o.F2 z1:G z2:o.F2 z2:G z3:o.F2 z3:G F1:o.G F2:o.G")
scalar l4_i10 = I4[1,10]
scalar l4_vi10 = VI4[10,10]
scalar l4_ts12 = TS4[1,12]

sem (F1 <- w1 w2) (F1 -> x1 x2 x3)
estat teffects, standardized
matrix I4m = r(indirect)
matrix TS4m = r(total_std)
scalar l4m_i5 = I4m[1,5]
scalar l4m_ts6 = TS4m[1,6]

* 5. Non-recursive stable feedback cycle + unstable cycle (rho > 1)
sem (cy1 <- cy2 w1) (cy2 <- cy1 w2)
estat teffects, standardized
matrix D5 = r(direct)
matrix I5 = r(indirect)
matrix T5 = r(total)
matrix VI5 = r(V_indirect)
matrix VT5 = r(V_total)
matrix TS5 = r(total_std)
local fn5 : colfullnames T5
scalar l5_fn_ok = (`"`fn5'"' == "cy1:cy1 cy1:cy2 cy1:w1 cy1:w2 cy2:cy1 cy2:cy2 cy2:w1 cy2:w2")
scalar l5_i1 = I5[1,1]
scalar l5_i3 = I5[1,3]
scalar l5_t1 = T5[1,1]
scalar l5_t4 = T5[1,4]
scalar l5_t6 = T5[1,6]
scalar l5_vi11 = VI5[1,1]
scalar l5_vi16 = VI5[1,6]
scalar l5_vt11 = VT5[1,1]
scalar l5_vt44 = VT5[4,4]
scalar l5_ts1 = TS5[1,1]
scalar l5_ts4 = TS5[1,4]

sem (cy1 <- cy2@1.5 w1) (cy2 <- cy1@1.0 w2)
estat teffects, standardized
matrix T5u = r(total)
matrix VT5u = r(V_total)
matrix TS5u = r(total_std)
scalar l5u_t1 = T5u[1,1]
scalar l5u_t4 = T5u[1,4]
scalar l5u_vt44 = VT5u[4,4]
scalar l5u_ts4 = TS5u[1,4]

* 6. Zero-variance standardized boundary cases: var(F1@0), var(e.x1@0)
sem (F1 -> x1 x2 x3), var(F1@0)
estat teffects, standardized
matrix DS6a = r(direct_std)
scalar l6_vf0 = DS6a[1,1]

sem (F1 -> x1 x2 x3), var(e.x1@0)
estat teffects, standardized
matrix DS6b = r(direct_std)
scalar l6_ve0 = DS6b[1,1]

* 7. VCEs (robust, cluster, sbentler), weights (fw, pw, iw), method(mlmv) with missings
sem (y1 <- w1 w2) (y2 <- y1 w1), vce(robust)
estat teffects
matrix VT7r = r(V_total)
scalar l7_rob_vt44 = VT7r[4,4]

sem (y1 <- w1 w2) (y2 <- y1 w1), vce(cluster cl)
estat teffects
matrix VT7c = r(V_total)
scalar l7_clu_vt44 = VT7c[4,4]

sem (y1 <- w1 w2) (y2 <- y1 w1), vce(sbentler)
estat teffects
matrix VT7s = r(V_total)
scalar l7_sb_vt44 = VT7s[4,4]

sem (y1 <- w1 w2) (y2 <- y1 w1) [fw=fw]
estat teffects
matrix N7f = r(nobs)
matrix VT7f = r(V_total)
scalar l7_fw_n = N7f[1,1]
scalar l7_fw_vt44 = VT7f[4,4]

sem (y1 <- w1 w2) (y2 <- y1 w1) [pw=pw]
estat teffects
matrix VT7p = r(V_total)
scalar l7_pw_vt44 = VT7p[4,4]

sem (y1 <- w1 w2) (y2 <- y1 w1) [iw=pw]
estat teffects
matrix VT7i = r(V_total)
scalar l7_iw_vt44 = VT7i[4,4]

gen double ym1 = y1
gen double ym2 = y2
replace ym1 = . if mod(_n, 13) == 0
replace ym2 = .a if mod(_n, 17) == 0
sem (ym1 <- w1 w2) (ym2 <- ym1 w1), method(mlmv)
estat teffects, standardized
matrix T7m = r(total)
matrix VT7m = r(V_total)
matrix TS7m = r(total_std)
scalar l7_mlmv_t4 = T7m[1,4]
scalar l7_mlmv_vt44 = VT7m[4,4]
scalar l7_mlmv_ts4 = TS7m[1,4]

* 8. Extreme uniform scales (1e-5, 1e+5) and mixed extreme scale (y=1e-5, w=1e+5)
gen double sw1 = w1 * 1e-5
gen double sw2 = w2 * 1e-5
gen double sy1 = y1 * 1e-5
gen double sy2 = y2 * 1e-5
sem (sy1 <- sw1 sw2) (sy2 <- sy1 sw1)
estat teffects, standardized
matrix T8s = r(total)
matrix VT8s = r(V_total)
matrix TS8s = r(total_std)
scalar l8_sm_t4 = T8s[1,4]
scalar l8_sm_vt44 = VT8s[4,4]
scalar l8_sm_ts4 = TS8s[1,4]

gen double bw1 = w1 * 1e5
gen double bw2 = w2 * 1e5
gen double by1 = y1 * 1e5
gen double by2 = y2 * 1e5
sem (by1 <- bw1 bw2) (by2 <- by1 bw1)
estat teffects, standardized
matrix T8b = r(total)
matrix VT8b = r(V_total)
matrix TS8b = r(total_std)
scalar l8_bg_t4 = T8b[1,4]
scalar l8_bg_vt44 = VT8b[4,4]
scalar l8_bg_ts4 = TS8b[1,4]

sem (sy1 <- bw1)
estat teffects
matrix VD8m = r(V_direct)
matrix VT8m = r(V_total)
capture confirm matrix r(Cns_direct)
scalar l8_mix_no_cnsd = (_rc != 0)
capture confirm matrix r(Cns_total)
scalar l8_mix_has_cnst = (_rc == 0)
scalar l8_mix_vd_pos = (VD8m[1,1] > 0)
scalar l8_mix_vt_zero = (VT8m[1,1] == 0)

* 9. R2 P1-1: Unrotated Cns_direct / Cns_indirect / Cns_total row ordering on latent & 3-cycle SEMs
sem (F1 -> x1 x2 x3) (F2 <- x1 F1) (F2 -> z1 z2 z3)
estat teffects
matrix CD9 = r(Cns_direct)
matrix CI9 = r(Cns_indirect)
matrix CT9 = r(Cns_total)
* cols: 1:F2:x1 2:F2:F1 3:x2:F1 4:x3:F1 5:z1:x1 6:z1:F2 7:z1:F1 8:z2:x1 9:z2:F2 10:z2:F1 11:z3:x1 12:z3:F2 13:z3:F1 14:x1:F1
* Cns_direct rows: z1:x1(5)=0, z1:F2(6)=1, z2:x1(8)=0, z3:x1(11)=0, x1:F1(14)=1, z1:F1(7)=0, z2:F1(10)=0, z3:F1(13)=0
* Cns_indirect rows: x1:F1(14), x2:F1(3), x3:F1(4), z1:F2(6), z2:F2(9), z3:F2(12), F2:x1(1)
* Cns_total rows: x1:F1(14)=1, z1:F2(6)=1
scalar l9_cns_x1f2_ok = (rowsof(CD9) == 8) & (CD9[1,5] == 1) & (CD9[2,6] == 1) & (CD9[2,15] == 1) & ///
    (CD9[4,11] == 1) & (CD9[5,14] == 1) & (CD9[5,15] == 1) & (CD9[8,13] == 1) & ///
    (rowsof(CI9) == 7) & (CI9[1,14] == 1) & (CI9[2,3] == 1) & (CI9[4,6] == 1) & (CI9[7,1] == 1) & ///
    (rowsof(CT9) == 2) & (CT9[1,14] == 1) & (abs(CT9[1,15] - 1) < 1e-10) & (CT9[2,6] == 1) & (abs(CT9[2,15] - 1) < 1e-10)

gen double e3 = 0.5*rnormal()
gen double c3_1 = (0.6*w1 + 0.1*w2 + e1 + 0.2*e3) / 0.99
gen double c3_2 = 0.3*c3_1 + 0.5*w2 + e2
gen double c3_3 = 0.2*c3_2 + e3
sem (c3_1 <- c3_3 w1) (c3_2 <- c3_1 w2) (c3_3 <- c3_2)
estat teffects
matrix CD9c = r(Cns_direct)
* All 6 Beta no-paths precede all 4 Gamma no-paths: r1=c3_1:c3_1(1), r6=c3_2:c3_2(13), r7=c3_1:w2(5), r10=c3_2:w1(14)
scalar l9_cns_cyc3_ok = (rowsof(CD9c) == 10) & (CD9c[1,1] == 1) & (CD9c[6,13] == 1) & (CD9c[7,5] == 1) & (CD9c[10,14] == 1)
"#;

    let keys = scalars(
        "l1_ok l1_d2 l1_ds1 l1_ds5 \
         l2_stripes_ok l2_bp_ok l2_t1 l2_t6 l2_t10 l2_t11 l2_vt66 l2_vt610 l2_is6 l2_ts6 \
         l3_stripes_ok l3_bp_ok l3_i3 l3_vi33 l3_t10 \
         l4_i_ok l4_i10 l4_vi10 l4_ts12 l4m_i5 l4m_ts6 \
         l5_fn_ok l5_i1 l5_i3 l5_t1 l5_t4 l5_t6 l5_vi11 l5_vi16 l5_vt11 l5_vt44 l5_ts1 l5_ts4 \
         l5u_t1 l5u_t4 l5u_vt44 l5u_ts4 \
         l6_vf0 l6_ve0 \
         l7_rob_vt44 l7_clu_vt44 l7_sb_vt44 l7_fw_n l7_fw_vt44 l7_pw_vt44 l7_iw_vt44 \
         l7_mlmv_t4 l7_mlmv_vt44 l7_mlmv_ts4 \
         l8_sm_t4 l8_sm_vt44 l8_sm_ts4 l8_bg_t4 l8_bg_vt44 l8_bg_ts4 \
         l8_mix_no_cnsd l8_mix_has_cnst l8_mix_vd_pos l8_mix_vt_zero \
         l9_cns_x1f2_ok l9_cns_cyc3_ok",
    );
    let case = DiffCase::new("wave2c_m18_estat_teffects_latent", script)
        .require_scalars(keys)
        .tolerances(1e-5, 1e-4);
    run(&case);
}

#[test]
fn wave2c_m18_estat_teffects_and_m17_p3_unit() {
    let mut s = StataSession::new(std::env::temp_dir());
    let rc_of = |sess: &mut StataSession, cmd: &str| match sess.run_script(cmd) {
        Ok(_) => 0,
        Err(e) => e.rc(),
    };
    // r(301) before any estimates
    assert_eq!(rc_of(&mut s, "estat teffects"), 301);

    s.run_script(
        "clear all\nset seed 101\nset obs 80\n\
         gen double w1 = rnormal()\ngen double w2 = rnormal()\n\
         gen double y1 = 0.6*w1 + 0.3*w2 + rnormal()\n\
         gen double y2 = 0.5*y1 + 0.2*w1 + rnormal()\n\
         regress y1 w1 w2",
    )
    .unwrap();
    // r(321) after non-sem estimator
    assert_eq!(rc_of(&mut s, "estat teffects"), 321);

    s.run_script("sem (y1 <- w1 w2) (y2 <- y1 w1)").unwrap();

    // Subcommand abbreviation & case-sensitivity: r(321)
    for bad_sub in ["estat te", "estat TEF", "estat Teffects", "estat teffects2"] {
        assert_eq!(
            rc_of(&mut s, bad_sub),
            321,
            "expected r(321) for `{bad_sub}`"
        );
    }

    // Positional / if / in: r(101)
    for bad_pos in [
        "estat teffects y1",
        "estat teffects if w1 > 0",
        "estat teffects in 1/20",
    ] {
        assert_eq!(
            rc_of(&mut s, bad_pos),
            101,
            "expected r(101) for `{bad_pos}`"
        );
    }

    // Option syntax errors, under-abbreviations, uppercase, duplicates, mid-comma, bad level(): r(198)
    for bad_opt in [
        "estat teffects, bogus",
        "estat teffects, com",
        "estat teffects, stan",
        "estat teffects, nodi",
        "estat teffects, noin",
        "estat teffects, noind",
        "estat teffects, noindi",
        "estat teffects, noto",
        "estat teffects, noc",
        "estat teffects, noci noci",
        "estat teffects, nop",
        "estat teffects, nopvalues nopvalues",
        "estat teffects, noci nopv",
        "estat teffects, lstr",
        "estat teffects, lstretch lstretch",
        "estat teffects, lstretch nolstretch",
        "estat teffects, seleg",
        "estat teffects, selegend selegend",
        "estat teffects, selegend standardized",
        "estat teffects, coeflegend selegend",
        "estat teffects, COMPACT",
        "estat teffects, compact compact",
        "estat teffects, standardized standardized",
        "estat teffects, nodirect nodirect",
        "estat teffects, noindirect noindirect",
        "estat teffects, nototal nototal",
        "estat teffects, compact(1)",
        "estat teffects, standardized(1)",
        "estat teffects, level",
        "estat teffects, level(9.99)",
        "estat teffects, level(100)",
        "estat teffects, level(95.123)",
        "estat teffects, level(95.120)",
        "estat teffects, level(abc)",
        "estat teffects, level() level(90)",
        "estat teffects, level(90) level(95) level(99)",
        "estat teffects, cformat",
        "estat teffects, cformat() cformat(%9.3f)",
        "estat teffects, cformat(%9.3f) cformat(%9.2f)",
        "estat teffects, nolst",
        "estat teffects, vsqu",
        "estat teffects, vsquish vsquish",
        "estat teffects, coeflegend coeflegend",
        "estat teffects, noom",
        "estat teffects, noemp",
        "estat teffects, bas",
        "estat teffects, base baselevels",
        "estat teffects, allbas",
        "estat teffects, allbase allbaselevels",
        "estat teffects, nola",
        "estat teffects, nolab nolabel",
        "estat teffects,, compact",
        "estat teffects, , compact",
        "estat teffects, compact, standardized",
        "estat teffects, standardized coeflegend",
        "estat teffects, notable",
        "estat teffects, nolegend",
    ] {
        assert_eq!(
            rc_of(&mut s, bad_opt),
            198,
            "expected r(198) for `{bad_opt}`"
        );
    }

    // Invalid cformat/pformat/sformat: r(7)
    for bad_fmt in [
        "estat teffects, cformat(%9s)",
        "estat teffects, cformat(9.3f)",
        "estat teffects, cformat(%+9.3f)",
        "estat teffects, cformat(%~9.3f)",
        "estat teffects, cformat(%10.2ec)",
        "estat teffects, cformat(%9.3f extra)",
        "estat teffects, pformat(%9s)",
        "estat teffects, sformat(bad)",
    ] {
        assert_eq!(rc_of(&mut s, bad_fmt), 7, "expected r(7) for `{bad_fmt}`");
    }

    // Singular I - B Moore-Penrose pseudoinverse fallback:
    // Fit a stable cycle first, then set B[y1,y2]=1 and B[y2,y1]=1 in e(b) so
    // A = I - B = [[1,-1],[-1,1]], pinv(A) = [[0.25,-0.25],[-0.25,0.25]],
    // T_yy = A^+ - I = [[-0.75,-0.25],[-0.25,-0.75]], T_yx = A^+ G = [[0.5,-0.75],[-0.5,0.75]].
    s.run_script("sem (y1 <- y2@0.5 w1@2) (y2 <- y1@0.5 w2@3)")
        .unwrap();
    {
        let mut b = s.e_returns().get_matrix("b").expect("e(b)").clone();
        for (idx, (eq, col)) in b.col_stripes.iter().enumerate() {
            if (eq == "y1" && col == "y2") || (eq == "y2" && col == "y1") {
                b.values[idx] = rustata_kernel::session::MatrixCell::Finite(1.0);
            }
        }
        s.e_returns_mut().set_matrix("b", b);
        if let Some(mut sm) = s.e_returns().get_matrix("S").cloned() {
            for v in &mut sm.values {
                *v = rustata_kernel::session::MatrixCell::Finite(0.0);
            }
            s.e_returns_mut().set_matrix("S", sm);
        }
    }
    s.run_script("estat teffects").unwrap();
    let tot = s.r_returns().get_matrix("total").expect("r(total)");
    let tv: Vec<f64> = tot
        .values
        .iter()
        .map(|c| match c {
            rustata_kernel::session::MatrixCell::Finite(v) => *v,
            _ => f64::NAN,
        })
        .collect();
    assert_eq!(tv.len(), 8);
    assert!((tv[0] - (-0.75)).abs() < 1e-10, "y1:y1 = {}", tv[0]);
    assert!((tv[1] - (-0.25)).abs() < 1e-10, "y1:y2 = {}", tv[1]);
    assert!((tv[2] - 0.5).abs() < 1e-10, "y1:w1 = {}", tv[2]);
    assert!((tv[3] - (-0.75)).abs() < 1e-10, "y1:w2 = {}", tv[3]);

    // Zero implied source & target variance standardized guard (vs == 0, vt == 0 -> 0.0, finite)
    {
        let mut b = s.e_returns().get_matrix("b").expect("e(b)").clone();
        for (idx, (eq, col)) in b.col_stripes.iter().enumerate() {
            if eq == "/" && col.starts_with("var(") {
                b.values[idx] = rustata_kernel::session::MatrixCell::Finite(0.0);
            }
        }
        s.e_returns_mut().set_matrix("b", b);
        if let Some(mut sm) = s.e_returns().get_matrix("S").cloned() {
            for v in &mut sm.values {
                *v = rustata_kernel::session::MatrixCell::Finite(0.0);
            }
            s.e_returns_mut().set_matrix("S", sm);
        }
    }
    s.run_script("estat teffects, standardized").unwrap();
    let dstd = s
        .r_returns()
        .get_matrix("direct_std")
        .expect("r(direct_std)");
    for c in &dstd.values {
        assert_eq!(*c, rustata_kernel::session::MatrixCell::Finite(0.0));
    }

    // format(-9.3f), format(+9.3f), format(.3f), format(@foo) -> r(198)
    s.run_script("sem (y1 <- w1) (y2 <- y1 w2)").unwrap();
    for bad_res_fmt in [
        "estat residuals, format(.3f)",
        "estat residuals, format(@foo)",
    ] {
        assert_eq!(
            rc_of(&mut s, bad_res_fmt),
            198,
            "expected r(198) for `{bad_res_fmt}`"
        );
    }

    // Coeflegend, selegend, pformat/sformat stdout rendering
    s.clear_output();
    s.run_script("estat teffects, coeflegend").unwrap();
    let cl_out = s.output().to_string();
    assert!(
        cl_out.contains("_b[y1:w1]") && cl_out.contains("_b[y2:y1]"),
        "expected coeflegend tokens in stdout:\n{cl_out}"
    );
    s.clear_output();
    s.run_script("estat teffects, selegend").unwrap();
    let sl_out = s.output().to_string();
    assert!(
        sl_out.contains("_se[y1:w1]") && sl_out.contains("_se[y2:y1]"),
        "expected selegend tokens in stdout:\n{sl_out}"
    );
    s.clear_output();
    s.run_script("estat teffects, pformat(%8.5f) sformat(%9.4f)")
        .unwrap();
    let fmt_out = s.output().to_string();
    assert!(
        fmt_out.contains("P>|z|") && fmt_out.contains("0.00000"),
        "expected custom pformat(%8.5f) in stdout:\n{fmt_out}"
    );

    // raw mean row + lower-triangular raw covariance table always print
    // alongside normalized & standardized, and format(y1) adopts y1's custom %12.5f display format.
    s.run_script("format y1 %12.5f").unwrap();
    s.clear_output();
    s.run_script("estat residuals, normalized standardized format(y1)")
        .unwrap();
    let out = s.output().to_string();
    assert!(out.contains("raw |"), "missing raw mean row:\n{out}");
    assert!(
        out.contains("normalized |"),
        "missing normalized mean row:\n{out}"
    );
    assert!(
        out.contains("standardized |"),
        "missing standardized mean row:\n{out}"
    );
    assert!(
        out.contains("Covariance residuals (raw)"),
        "missing raw covariance header:\n{out}"
    );
    assert!(
        out.contains("Covariance residuals (normalized)"),
        "missing normalized covariance header:\n{out}"
    );
    assert!(
        out.contains("Covariance residuals (standardized)"),
        "missing standardized covariance header:\n{out}"
    );
    assert!(
        out.contains("0.00000"),
        "expected %12.5f formatting from format(y1) in stdout:\n{out}"
    );
}
