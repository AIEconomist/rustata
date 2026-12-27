//! Clean-room synthetic differential parity tests:
//! 1. `estat gof [, stats(chi2|rmsea|ic|indices|residuals|all) nodescribe]` after `sem`:
//!    - Observed & latent models (1-factor/2-factor/2nd-order CFA, structural latent, MIMIC,
//!      mixed observed+latent, non-recursive positive/negative feedback cycles, saturated
//!      `df_ms == 0`, negative `df_ms < 0`, `var(e.*@0)`, `var(F1@0)`, `all_fixed`, `nomeans`,
//!      `xconditional`/`noxconditional`, `estimates restore`, extreme `1e-8` scale invariance).
//!    - `vce(oim|robust|cluster|sbentler)`, `[fw]`/`[pw]`/`[iw]`, `method(ml|mlmv)` (with &
//!      without missing values, with `nomeans` and `vce(robust)`), exact noncentral chi-square
//!      RMSEA CI (`lb90_rmsea`, `ub90_rmsea` including `.` when `F(chi2;df,0) < 0.05`, `pclose`),
//!      `AIC`/`BIC`, `CFI`/`TLI`, Satorra-Bentler scaled indices, `SRMR`, `CD`, and `r(nobs)`.
//! 2. `count_censored.rs` (`exec_nbreg`): boundary `V[/lnalpha, /lnalpha] = 0` / `V[/lndelta, /lndelta] = 0`
//!    and `e(rank)` drop by 1 when `alpha -> 0` across OIM, OPG, robust, cluster, constant-only,
//!    and `dispersion(constant)`.
//! 3. `sem.rs` M15 closures: multi-equation `e(covariates)` canonical `parsed.eqs`
//!    token ordering and `df_ms == 0` underidentified `e(chi2_ms)` without premature clamp.

use std::sync::{Mutex, MutexGuard};

use rustata_kernel::session::StataSession;
use rustata_stata_test::{DiffCase, GoldenStore, live_engine_lock, run_case_from_env, scalar_key};

static ENGINE_LOCK: Mutex<()> = Mutex::new(());

fn engine_lock() -> Option<MutexGuard<'static, ()>> {
    live_engine_lock(&ENGINE_LOCK)
}

fn run(case: &DiffCase) {
    run_case_from_env(case, &GoldenStore::workspace_default())
        .unwrap_or_else(|e| panic!("wave2c_m16 parity failed for {}: {e:?}", case.case_id));
}

fn scalars(names: &[&str]) -> Vec<String> {
    names.iter().map(|n| scalar_key::scalar(n)).collect()
}

#[test]
fn wave2c_m16_sem_estat_gof_core_and_models_parity() {
    let _guard = engine_lock();
    let script = r#"
clear all
set seed 16101
set obs 340
gen double g_t = rnormal()
gen double f1_t = 0.6*g_t + rnormal()
gen double f2_t = 0.55*f1_t + 0.5*g_t + rnormal()
gen double f3_t = 0.5*g_t + rnormal()
gen double w1 = 0.5 + 0.7*f1_t + 0.6*rnormal()
gen double w2 = -0.3 + 0.4*w1 + 0.7*rnormal()
gen double x1 = 1.2 + 1.0*f1_t + 0.7*rnormal()
gen double x2 = 2.1 + 0.8*f1_t + 0.75*rnormal()
gen double x3 = -0.6 + 1.15*f1_t + 0.65*rnormal()
gen double y1 = 0.4 + 1.0*f2_t + 0.7*rnormal()
gen double y2 = 1.3 + 0.9*f2_t + 0.8*rnormal()
gen double y3 = -0.9 + 1.1*f2_t + 0.6*rnormal()
gen double z1 = 0.2 + 1.0*f3_t + 0.7*rnormal()
gen double z2 = 0.7 + 0.85*f3_t + 0.7*rnormal()
gen double z3 = -0.4 + 1.1*f3_t + 0.65*rnormal()
gen double yobs = 0.3 + 0.65*f1_t + 0.45*w1 + 0.2*w2 + 0.7*rnormal()
gen double e1 = rnormal()
gen double e2 = rnormal()
gen double cy1 = (0.5*w1 + 0.3*0.4*w2 + e1 + 0.3*e2) / (1 - 0.3*0.25)
gen double cy2 = 0.25*cy1 + 0.4*w2 + e2
gen double ny1 = (0.5*w1 - 0.5*0.4*w2 + e1 - 0.5*e2) / (1 + 0.5*0.3)
gen double ny2 = 0.3*ny1 + 0.4*w2 + e2
gen double n1 = rnormal()
gen double n2 = rnormal()

* 1. Overidentified 2-factor CFA: default, stats(all), individual/abbreviated stats, nodescribe, estimates restore
sem (F1 -> x1 x2 x3) (F2 -> y1 y2 y3)
estimates store cfa2_est
estat gof
scalar g1_def_ng = r(N_groups)
scalar g1_def_c2ms = r(chi2_ms)
scalar g1_def_rmsea = r(rmsea)
scalar g1_def_srmr = r(srmr)
scalar g1_def_cd = r(cd)

estat gof, stats(all)
matrix NOBS1 = r(nobs)
local rn1 : rowfullnames NOBS1
local cn1 : colfullnames NOBS1
scalar g1_nobs_ok = (rowsof(NOBS1) == 1) & (colsof(NOBS1) == 1) & (`"`rn1'"' == "N") & (`"`cn1'"' == "c1") & (NOBS1[1,1] == 340)
scalar g1_c2ms = r(chi2_ms)
scalar g1_dfms = r(df_ms)
scalar g1_pms = r(p_ms)
scalar g1_c2bs = r(chi2_bs)
scalar g1_dfbs = r(df_bs)
scalar g1_pbs = r(p_bs)
scalar g1_rmsea = r(rmsea)
scalar g1_lb90 = r(lb90_rmsea)
scalar g1_ub90 = r(ub90_rmsea)
scalar g1_pclose = r(pclose)
scalar g1_aic = r(aic)
scalar g1_bic = r(bic)
scalar g1_cfi = r(cfi)
scalar g1_tli = r(tli)
scalar g1_srmr = r(srmr)
scalar g1_cd = r(cd)

estat gof, st(rms ind res) nodes
scalar g1_ab_cfi = r(cfi)
scalar g1_ab_srmr = r(srmr)
estat gof, stats()
scalar g1_emp_cd = r(cd)

* 2. Saturated 1-factor CFA (df_ms == 0)
sem (F1 -> x1 x2 x3)
estat gof, stats(all)
scalar g2_dfms = r(df_ms)
scalar g2_pms_miss = missing(r(p_ms))
scalar g2_rmsea = r(rmsea)
scalar g2_lb90 = r(lb90_rmsea)
scalar g2_ub90 = r(ub90_rmsea)
scalar g2_pclose = r(pclose)
scalar g2_cfi = r(cfi)
scalar g2_tli = r(tli)
scalar g2_aic = r(aic)
scalar g2_bic = r(bic)
scalar g2_cd = r(cd)

* 3. 2nd-order CFA & structural latent + observed & MIMIC & mixed ox+lx
sem (G -> F1 F2 F3) (F1 -> x1 x2 x3) (F2 -> y1 y2 y3) (F3 -> z1 z2 z3)
estat gof, stats(all)
scalar g3_rmsea = r(rmsea)
scalar g3_ub90 = r(ub90_rmsea)
scalar g3_pclose = r(pclose)
scalar g3_cfi = r(cfi)
scalar g3_tli = r(tli)
scalar g3_srmr = r(srmr)
scalar g3_cd = r(cd)
scalar g3_aic = r(aic)
scalar g3_bic = r(bic)

sem (F1 -> x1 x2 x3) (F2 -> y1 y2 y3) (F1 -> F2) (yobs <- F1 F2 w1)
estat gof, stats(all)
scalar g4_rmsea = r(rmsea)
scalar g4_lb90 = r(lb90_rmsea)
scalar g4_ub90 = r(ub90_rmsea)
scalar g4_pclose = r(pclose)
scalar g4_cfi = r(cfi)
scalar g4_tli = r(tli)
scalar g4_srmr = r(srmr)
scalar g4_cd = r(cd)

sem (F1 -> x1 x2 x3) (w1 w2 -> F1)
estat gof, stats(all)
scalar g5_srmr = r(srmr)
scalar g5_cd = r(cd)
scalar g5_cfi = r(cfi)
scalar g5_tli = r(tli)

sem (F1 -> x1 x2 x3) (yobs <- F1 w1 w2)
estat gof, stats(all)
scalar g6_srmr = r(srmr)
scalar g6_cd = r(cd)
scalar g6_aic = r(aic)
scalar g6_bic = r(bic)

sem (F1 -> x1 x2 x3) (yobs <- F1 w1 w2), noxconditional
estat gof, stats(all)
scalar g6b_srmr = r(srmr)
scalar g6b_cd = r(cd)
scalar g6b_aic = r(aic)
scalar g6b_bic = r(bic)

* 4. Bad-fit 1-factor CFA (large chi2_ms, nonzero lb90/ub90, cfi < 1) & ub90 missing edge case
sem (F1 -> x1 x2 x3 y1 y2 y3)
estat gof, stats(all)
scalar g7_rmsea = r(rmsea)
scalar g7_lb90 = r(lb90_rmsea)
scalar g7_ub90 = r(ub90_rmsea)
scalar g7_pclose = r(pclose)
scalar g7_cfi = r(cfi)
scalar g7_tli = r(tli)
scalar g7_srmr = r(srmr)
scalar g7_cd = r(cd)

* 5. Zero error variance var(e.x1@0), var(e.F2@0), cov(e.x1*e.x2), all-fixed df_m==0, nomeans
sem (F1 -> x1 x2 x3) (F2 -> y1 y2 y3), var(e.x1@0)
estat gof, stats(all)
scalar g8_rmsea = r(rmsea)
scalar g8_lb90 = r(lb90_rmsea)
scalar g8_ub90 = r(ub90_rmsea)
scalar g8_srmr = r(srmr)
scalar g8_cd = r(cd)

sem (F1 -> x1 x2 x3) (F2 -> y1@1 y2 y3) (F1 -> F2), var(e.F2@0)
estat gof, stats(all)
scalar g9_srmr = r(srmr)
scalar g9_cd = r(cd)
scalar g9_cfi = r(cfi)
scalar g9_tli = r(tli)

sem (F1 -> x1) (w1 -> F1), var(e.x1@0)
estat gof, stats(all)
scalar g10_cd = r(cd)
scalar g10_cfi = r(cfi)
scalar g10_tli = r(tli)

sem (F1 -> x1@1 x2@1 x3@1), var(F1@1 e.x1@1 e.x2@1 e.x3@1) nomeans
estat gof, stats(all)
scalar g11_rmsea = r(rmsea)
scalar g11_lb90 = r(lb90_rmsea)
scalar g11_ub90 = r(ub90_rmsea)
scalar g11_aic = r(aic)
scalar g11_bic = r(bic)
scalar g11_cfi = r(cfi)
scalar g11_tli = r(tli)
scalar g11_srmr = r(srmr)
scalar g11_cd = r(cd)

sem (F1 -> x1 x2 x3) (F2 -> y1 y2 y3), nomeans
estat gof, stats(all)
scalar g12_srmr = r(srmr)
scalar g12_cd = r(cd)
scalar g12_aic = r(aic)
scalar g12_bic = r(bic)

* 6. Non-recursive positive & negative feedback cycles (CD < 0), fixed intercept, mean constraint, neg df_ms, noise fit
sem (cy1 <- cy2 w1) (cy2 <- cy1 w2)
estat gof, stats(all)
scalar g13_srmr = r(srmr)
scalar g13_cd = r(cd)
scalar g13_rmsea = r(rmsea)
scalar g13_ub90 = r(ub90_rmsea)

sem (ny1 <- ny2 w1) (ny2 <- ny1 w2)
estat gof, stats(all)
scalar g14_srmr = r(srmr)
scalar g14_cd = r(cd)

* True negative CD feedback cycle (r(cd) < 0)
gen double neg_c1 = rnormal()
gen double neg_c2 = rnormal()
sem (neg_c1 <- neg_c2@0.75) (neg_c2 <- neg_c1@-0.75)
estat gof, stats(all)
scalar g14b_cd = r(cd)

* All endogenous error variances fixed to @0 -> r(cd) == 0 (R1 P1-3)
sem (F1 -> x1) (F2 -> x2), var(e.x1@0 e.x2@0)
estat gof, stats(all)
scalar g14c_cd = r(cd)
scalar g14c_srmr = r(srmr)
sem (F1 -> x1) (F2 -> x2) (F3 -> x3), var(e.x1@0 e.x2@0 e.x3@0)
estat gof, stats(all)
scalar g14d_cd = r(cd)

sem (x1@2 x2 <- _cons)
estat gof, stats(all)
scalar g15_rmsea = r(rmsea)
scalar g15_lb90 = r(lb90_rmsea)
scalar g15_ub90 = r(ub90_rmsea)
scalar g15_cfi = r(cfi)
scalar g15_tli = r(tli)
scalar g15_srmr = r(srmr)
scalar g15_cd = r(cd)

sem (y1 <- w1 w2) (y2 <- w1), cov(e.y1*e.y2) mean(w1@0)
estat gof, stats(all)
scalar g16_srmr = r(srmr)
scalar g16_cd = r(cd)
scalar g16_rmsea = r(rmsea)

sem (x1 <- w1) (x2 <- x1 w1), cov(e.x1*e.x2)
estat gof, stats(all)
scalar g17_dfms = r(df_ms)
scalar g17_rmsea = r(rmsea)
scalar g17_cfi = r(cfi)
scalar g17_tli = r(tli)
scalar g17_cd = r(cd)

sem (n1 <- w1) (n2 <- n1)
estat gof, stats(all)
scalar g18_cfi = r(cfi)
scalar g18_tli = r(tli)
scalar g18_srmr = r(srmr)
scalar g18_cd = r(cd)

* 7. Scale invariance (1e-8) and estimates restore
gen double ux1 = 1e-8*x1
gen double ux2 = 1e-8*x2
gen double ux3 = 1e-8*x3
gen double uy1 = 1e-8*y1
gen double uy2 = 1e-8*y2
gen double uy3 = 1e-8*y3
sem (F1 -> ux1 ux2 ux3) (F2 -> uy1 uy2 uy3)
estat gof, stats(all)
scalar g19_srmr = r(srmr)
scalar g19_cd = r(cd)

estimates restore cfa2_est
estat gof, stats(all)
scalar g20_c2ms = r(chi2_ms)
scalar g20_srmr = r(srmr)
scalar g20_cd = r(cd)
"#;

    let case = DiffCase::new("wave2c_m16_sem_estat_gof_core_and_models", script)
        .require_scalars(scalars(&[
            "g1_def_ng",
            "g1_def_c2ms",
            "g1_def_rmsea",
            "g1_def_srmr",
            "g1_def_cd",
            "g1_nobs_ok",
            "g1_c2ms",
            "g1_dfms",
            "g1_pms",
            "g1_c2bs",
            "g1_dfbs",
            "g1_pbs",
            "g1_rmsea",
            "g1_lb90",
            "g1_ub90",
            "g1_pclose",
            "g1_aic",
            "g1_bic",
            "g1_cfi",
            "g1_tli",
            "g1_srmr",
            "g1_cd",
            "g1_ab_cfi",
            "g1_ab_srmr",
            "g1_emp_cd",
            "g2_dfms",
            "g2_pms_miss",
            "g2_rmsea",
            "g2_lb90",
            "g2_ub90",
            "g2_pclose",
            "g2_cfi",
            "g2_tli",
            "g2_aic",
            "g2_bic",
            "g2_cd",
            "g3_rmsea",
            "g3_ub90",
            "g3_pclose",
            "g3_cfi",
            "g3_tli",
            "g3_srmr",
            "g3_cd",
            "g3_aic",
            "g3_bic",
            "g4_rmsea",
            "g4_lb90",
            "g4_ub90",
            "g4_pclose",
            "g4_cfi",
            "g4_tli",
            "g4_srmr",
            "g4_cd",
            "g5_srmr",
            "g5_cd",
            "g5_cfi",
            "g5_tli",
            "g6_srmr",
            "g6_cd",
            "g6_aic",
            "g6_bic",
            "g6b_srmr",
            "g6b_cd",
            "g6b_aic",
            "g6b_bic",
            "g7_rmsea",
            "g7_lb90",
            "g7_ub90",
            "g7_pclose",
            "g7_cfi",
            "g7_tli",
            "g7_srmr",
            "g7_cd",
            "g8_rmsea",
            "g8_lb90",
            "g8_ub90",
            "g8_srmr",
            "g8_cd",
            "g9_srmr",
            "g9_cd",
            "g9_cfi",
            "g9_tli",
            "g10_cd",
            "g10_cfi",
            "g10_tli",
            "g11_rmsea",
            "g11_lb90",
            "g11_ub90",
            "g11_aic",
            "g11_bic",
            "g11_cfi",
            "g11_tli",
            "g11_srmr",
            "g11_cd",
            "g12_srmr",
            "g12_cd",
            "g12_aic",
            "g12_bic",
            "g13_srmr",
            "g13_cd",
            "g13_rmsea",
            "g13_ub90",
            "g14_srmr",
            "g14_cd",
            "g14b_cd",
            "g14c_cd",
            "g14c_srmr",
            "g14d_cd",
            "g15_rmsea",
            "g15_lb90",
            "g15_ub90",
            "g15_cfi",
            "g15_tli",
            "g15_srmr",
            "g15_cd",
            "g16_srmr",
            "g16_cd",
            "g16_rmsea",
            "g17_dfms",
            "g17_rmsea",
            "g17_cfi",
            "g17_tli",
            "g17_cd",
            "g18_cfi",
            "g18_tli",
            "g18_srmr",
            "g18_cd",
            "g19_srmr",
            "g19_cd",
            "g20_c2ms",
            "g20_srmr",
            "g20_cd",
        ]))
        .tolerances(1e-5, 1e-5);
    run(&case);
}

#[test]
fn wave2c_m16_sem_estat_gof_vce_weights_mlmv_var0_parity() {
    let _guard = engine_lock();
    let script = r#"
clear all
set seed 16102
set obs 340
gen double f1_t = rnormal() + 0.3*(rnormal()^2 - 1)
gen double f2_t = 0.55*f1_t + rnormal() + 0.25*(rnormal()^2 - 1)
gen double w1 = 0.5 + 0.7*f1_t + 0.6*rnormal()
gen double x1 = 1.2 + 1.0*f1_t + 0.7*rnormal()
gen double x2 = 2.1 + 0.8*f1_t + 0.75*rnormal()
gen double x3 = -0.6 + 1.15*f1_t + 0.65*rnormal()
gen double y1 = 0.4 + 1.0*f2_t + 0.7*rnormal()
gen double y2 = 1.3 + 0.9*f2_t + 0.8*rnormal()
gen double y3 = -0.9 + 1.1*f2_t + 0.6*rnormal()
gen int cl = mod(_n - 1, 20) + 1
gen int fw = mod(_n, 3) + 1
gen double pw = 0.5 + runiform()

* 1. vce(robust) & vce(cluster): only N_groups, cd, srmr, nobs posted
sem (F1 -> x1 x2 x3) (F2 -> y1 y2 y3), vce(robust)
estat gof, stats(all)
scalar v1_cd = r(cd)
scalar v1_srmr = r(srmr)
scalar v1_omitted = missing(r(chi2_ms)) & missing(r(rmsea)) & missing(r(aic)) & missing(r(cfi))

sem (F1 -> x1 x2 x3) (F2 -> y1 y2 y3), vce(cluster cl)
estat gof, stats(chi2)
scalar v2_cd = r(cd)
scalar v2_srmr = r(srmr)
scalar v2_omitted = missing(r(chi2_ms)) & missing(r(bic))

* 2. vce(sbentler): 2-factor CFA, bad-fit 1-factor, saturated df_ms==0, neg df_ms, rank-deficient var(F1@0)
sem (F1 -> x1 x2 x3) (F2 -> y1 y2 y3), vce(sbentler)
estat gof, stats(all)
scalar sb1_c2sbms = r(chi2sb_ms)
scalar sb1_psbms = r(psb_ms)
scalar sb1_c2sbbs = r(chi2sb_bs)
scalar sb1_psbbs = r(psb_bs)
scalar sb1_rmseasb = r(rmsea_sb)
scalar sb1_cfisb = r(cfi_sb)
scalar sb1_tlisb = r(tli_sb)
scalar sb1_rmsea = r(rmsea)
scalar sb1_srmr = r(srmr)
scalar sb1_cd = r(cd)

sem (F1 -> x1 x2 x3 y1 y2 y3), vce(sbentler)
estat gof, stats(all)
scalar sb2_rmseasb = r(rmsea_sb)
scalar sb2_cfisb = r(cfi_sb)
scalar sb2_tlisb = r(tli_sb)

sem (F1 -> x1 x2 x3), vce(sbentler)
estat gof, stats(all)
scalar sb3_rmseasb = r(rmsea_sb)
scalar sb3_cfisb = r(cfi_sb)
scalar sb3_tlisb = r(tli_sb)
scalar sb3_rmsea = r(rmsea)

sem (x1 <- w1) (x2 <- x1 w1), cov(e.x1*e.x2) vce(sbentler)
estat gof, stats(all)
scalar sb4_rmseasb = r(rmsea_sb)
scalar sb4_cfisb = r(cfi_sb)
scalar sb4_tlisb = r(tli_sb)

sem (F1 -> x1 x2 x3) (F2 -> y1 y2 y3), var(F1@0) vce(sbentler)
estat gof, stats(all)
scalar sb5_c2sbms = r(chi2sb_ms)
scalar sb5_psbms = r(psb_ms)
scalar sb5_cfisb = r(cfi_sb)
scalar sb5_miss_ok = missing(r(rmsea_sb)) & missing(r(tli_sb)) & missing(r(df_ms)) & missing(r(rmsea)) & missing(r(ub90_rmsea))
scalar sb5_lb90 = r(lb90_rmsea)
scalar sb5_cfi = r(cfi)
scalar sb5_cd = r(cd)
scalar sb5_srmr = r(srmr)

* 3. Weights [fw], [pw], [iw]
sem (F1 -> x1 x2 x3) (F2 -> y1 y2 y3) [fw=fw]
estat gof, stats(all)
matrix NF = r(nobs)
scalar w1_nobs = NF[1,1]
scalar w1_aic = r(aic)
scalar w1_bic = r(bic)
scalar w1_rmsea = r(rmsea)
scalar w1_ub90 = r(ub90_rmsea)
scalar w1_srmr = r(srmr)
scalar w1_cd = r(cd)

sem (F1 -> x1 x2 x3) (F2 -> y1 y2 y3) [pw=pw]
estat gof, stats(all)
matrix NP = r(nobs)
scalar w2_nobs = NP[1,1]
scalar w2_cd = r(cd)
scalar w2_srmr = r(srmr)
scalar w2_omitted = missing(r(aic)) & missing(r(rmsea))

sem (F1 -> x1 x2 x3) (F2 -> y1 y2 y3) [iw=pw]
estat gof, stats(all)
matrix NI = r(nobs)
scalar w3_nobs = NI[1,1]
scalar w3_aic = r(aic)
scalar w3_bic = r(bic)
scalar w3_rmsea = r(rmsea)
scalar w3_srmr = r(srmr)
scalar w3_cd = r(cd)

* 4. method(mlmv): missing (no srmr), missing+nomeans, missing+robust, complete (with srmr)
preserve
replace x1 = . in 1/20
replace y2 = . in 15/35
sem (F1 -> x1 x2 x3) (F2 -> y1 y2 y3), method(mlmv)
estat gof, stats(all)
scalar ml1_srmr_miss = missing(r(srmr))
scalar ml1_cd = r(cd)
scalar ml1_rmsea = r(rmsea)
scalar ml1_ub90 = r(ub90_rmsea)
scalar ml1_pclose = r(pclose)
scalar ml1_cfi = r(cfi)
scalar ml1_tli = r(tli)
scalar ml1_aic = r(aic)
scalar ml1_bic = r(bic)

sem (F1 -> x1 x2 x3) (F2 -> y1 y2 y3), method(mlmv) nomeans
estat gof, stats(all)
scalar ml2_cd = r(cd)
scalar ml2_aic = r(aic)
scalar ml2_bic = r(bic)
scalar ml2_lb90 = r(lb90_rmsea)
scalar ml2_miss_ok = missing(r(srmr)) & missing(r(chi2_ms)) & missing(r(chi2_bs)) & missing(r(rmsea)) & missing(r(ub90_rmsea)) & missing(r(cfi)) & missing(r(tli))

sem (F1 -> x1 x2 x3) (F2 -> y1 y2 y3), method(mlmv) vce(robust)
estat gof, stats(all)
scalar ml3_cd = r(cd)
scalar ml3_miss_ok = missing(r(srmr)) & missing(r(chi2_ms)) & missing(r(aic))
restore

sem (F1 -> x1 x2 x3) (F2 -> y1 y2 y3), method(mlmv)
estat gof, stats(all)
scalar ml4_srmr = r(srmr)
scalar ml4_cd = r(cd)

* 5. Rank-deficient var(F1@0) & all-@0 paths under OIM + ub90 missing when F(chi2; df, 0) < 0.05
sem (F1 -> x1 x2 x3) (F2 -> y1 y2 y3), var(F1@0)
estat gof, stats(all)
scalar z1_cd = r(cd)
scalar z1_srmr = r(srmr)
scalar z1_aic = r(aic)
scalar z1_bic = r(bic)
scalar z1_cfi = r(cfi)
scalar z1_lb90 = r(lb90_rmsea)
scalar z1_c2bs = r(chi2_bs)
scalar z1_miss_ok = missing(r(df_ms)) & missing(r(chi2_ms)) & missing(r(rmsea)) & missing(r(ub90_rmsea)) & missing(r(pclose)) & missing(r(tli))

sem (F1 -> x1@0 x2@0 x3@0)
estat gof, stats(all)
scalar z2_cd = r(cd)
scalar z2_srmr = r(srmr)
scalar z2_cfi = r(cfi)
scalar z2_lb90 = r(lb90_rmsea)
scalar z2_miss_ok = missing(r(df_ms)) & missing(r(rmsea)) & missing(r(tli))

* Trigger F(chi2_ms; df_ms, 0) < 0.05 -> ub90_rmsea == . (R1 P3-1)
quietly summarize x1
gen double z_tiny = (x1 - r(mean)) / sqrt(r(Var) * (_N - 1) / _N)
sem (z_tiny@0 <- _cons), var(e.z_tiny@1)
estat gof, stats(all)
scalar z3_rmsea = r(rmsea)
scalar z3_lb90 = r(lb90_rmsea)
scalar z3_ub90_miss = missing(r(ub90_rmsea))
scalar z3_pclose = r(pclose)

* Stata nchi2/npnchi2 ncp <= 10,000 cap (R1 P1-1): pclose, ub90, lb90, and extreme chi2
preserve
clear
set seed 40401
set obs 100
gen double n1 = rnormal()
quietly summarize n1
gen double z0 = (n1 - r(mean)) / sqrt(r(Var) * 99 / 100)
gen long fw_cap = 20000
sem (z0@0.001 <- _cons) [fw=fw_cap], var(e.z0@1)
estat gof, stats(all)
scalar cap_pclose_in = r(pclose)
replace fw_cap = 20001 in 1
sem (z0@0.001 <- _cons) [fw=fw_cap], var(e.z0@1)
estat gof, stats(all)
scalar cap_pclose_eq_miss = missing(r(pclose))
replace fw_cap = 20001
sem (z0@0.001 <- _cons) [fw=fw_cap], var(e.z0@1)
estat gof, stats(all)
scalar cap_pclose_over_miss = missing(r(pclose))

sem (z0@9.83 <- _cons), var(e.z0@1)
estat gof, stats(all)
scalar cap_983_lb = r(lb90_rmsea)
scalar cap_983_ub = r(ub90_rmsea)

sem (z0@9.84 <- _cons), var(e.z0@1)
estat gof, stats(all)
scalar cap_984_lb = r(lb90_rmsea)
scalar cap_984_ub_miss = missing(r(ub90_rmsea))

sem (z0@10.17 <- _cons), var(e.z0@1)
estat gof, stats(all)
scalar cap_1017_lb = r(lb90_rmsea)
scalar cap_1017_ub_miss = missing(r(ub90_rmsea))

sem (z0@10000 <- _cons), var(e.z0@1)
estat gof, stats(all)
scalar cap_ext_rmsea = r(rmsea)
scalar cap_ext_lb = r(lb90_rmsea)
scalar cap_ext_ub_miss = missing(r(ub90_rmsea))
restore
"#;

    let case = DiffCase::new("wave2c_m16_sem_estat_gof_vce_weights_mlmv_var0", script)
        .require_scalars(scalars(&[
            "v1_cd",
            "v1_srmr",
            "v1_omitted",
            "v2_cd",
            "v2_srmr",
            "v2_omitted",
            "sb1_c2sbms",
            "sb1_psbms",
            "sb1_c2sbbs",
            "sb1_psbbs",
            "sb1_rmseasb",
            "sb1_cfisb",
            "sb1_tlisb",
            "sb1_rmsea",
            "sb1_srmr",
            "sb1_cd",
            "sb2_rmseasb",
            "sb2_cfisb",
            "sb2_tlisb",
            "sb3_rmseasb",
            "sb3_cfisb",
            "sb3_tlisb",
            "sb3_rmsea",
            "sb4_rmseasb",
            "sb4_cfisb",
            "sb4_tlisb",
            "sb5_c2sbms",
            "sb5_psbms",
            "sb5_cfisb",
            "sb5_miss_ok",
            "sb5_lb90",
            "sb5_cfi",
            "sb5_cd",
            "sb5_srmr",
            "w1_nobs",
            "w1_aic",
            "w1_bic",
            "w1_rmsea",
            "w1_ub90",
            "w1_srmr",
            "w1_cd",
            "w2_nobs",
            "w2_cd",
            "w2_srmr",
            "w2_omitted",
            "w3_nobs",
            "w3_aic",
            "w3_bic",
            "w3_rmsea",
            "w3_srmr",
            "w3_cd",
            "ml1_srmr_miss",
            "ml1_cd",
            "ml1_rmsea",
            "ml1_ub90",
            "ml1_pclose",
            "ml1_cfi",
            "ml1_tli",
            "ml1_aic",
            "ml1_bic",
            "ml2_cd",
            "ml2_aic",
            "ml2_bic",
            "ml2_lb90",
            "ml2_miss_ok",
            "ml3_cd",
            "ml3_miss_ok",
            "ml4_srmr",
            "ml4_cd",
            "z1_cd",
            "z1_srmr",
            "z1_aic",
            "z1_bic",
            "z1_cfi",
            "z1_lb90",
            "z1_c2bs",
            "z1_miss_ok",
            "z2_cd",
            "z2_srmr",
            "z2_cfi",
            "z2_lb90",
            "z2_miss_ok",
            "z3_rmsea",
            "z3_lb90",
            "z3_ub90_miss",
            "z3_pclose",
            "cap_pclose_in",
            "cap_pclose_eq_miss",
            "cap_pclose_over_miss",
            "cap_983_lb",
            "cap_983_ub",
            "cap_984_lb",
            "cap_984_ub_miss",
            "cap_1017_lb",
            "cap_1017_ub_miss",
            "cap_ext_rmsea",
            "cap_ext_lb",
            "cap_ext_ub_miss",
        ]))
        .tolerances(1e-5, 1e-5);
    run(&case);
}

#[test]
fn wave2c_m16_nbreg_boundary_and_sem_p3_parity() {
    let _guard = engine_lock();
    let script = r#"
clear all
set seed 16103
set obs 260
gen double w1 = rnormal()
gen double w2 = rnormal()
gen double f1_t = rnormal()
gen double x1 = 1.0 + 1.0*f1_t + 0.7*rnormal()
gen double x2 = 2.0 + 0.8*f1_t + 0.75*rnormal()
gen double x3 = -0.5 + 1.15*f1_t + 0.65*rnormal()
gen double y1 = 0.5*w1 + rnormal()
gen double y2 = 0.4*y1 + 0.3*w2 + rnormal()
gen double yobs = 0.6*f1_t + 0.3*w2 + rnormal()
gen int y_under = round(exp(0.5 + 0.3*w1 - 0.2*w2))
gen int y_over = floor(exp(0.6 + 0.3*w1 + 0.85*rnormal()))
gen int cl = mod(_n - 1, 15) + 1
gen int cl4 = mod(_n - 1, 4) + 1

* 1. nbreg at Poisson boundary (alpha -> 0): V[/lnalpha, /lnalpha] == 0 and e(rank) drops by 1
nbreg y_under w1 w2
matrix V1 = e(V)
scalar nb1_ll = e(ll)
scalar nb1_rank = e(rank)
scalar nb1_rank0 = e(rank0)
scalar nb1_chi2 = e(chi2)
scalar nb1_chi2c = e(chi2_c)
scalar nb1_v11 = V1[1,1]
scalar nb1_v22 = V1[2,2]
scalar nb1_vaux = V1[4,4]
scalar nb1_v1aux = V1[1,4]

nbreg y_under w1 w2, vce(robust)
matrix V2 = e(V)
scalar nb2_rank = e(rank)
scalar nb2_chi2 = e(chi2)
scalar nb2_v11 = V2[1,1]
scalar nb2_vaux = V2[4,4]

nbreg y_under w1 w2, vce(cluster cl)
matrix V3 = e(V)
scalar nb3_rank = e(rank)
scalar nb3_chi2 = e(chi2)
scalar nb3_v11 = V3[1,1]
scalar nb3_vaux = V3[4,4]

nbreg y_under w1 w2, vce(opg)
matrix V4 = e(V)
scalar nb4_rank = e(rank)
scalar nb4_v11 = V4[1,1]
scalar nb4_vaux = V4[4,4]

nbreg y_under w1 w2, dispersion(constant)
matrix V5 = e(V)
scalar nb5_rank = e(rank)
scalar nb5_v11 = V5[1,1]
scalar nb5_vaux = V5[4,4]

nbreg y_under w1 w2, dispersion(constant) vce(robust)
matrix V6 = e(V)
scalar nb6_rank = e(rank)
scalar nb6_v11 = V6[1,1]
scalar nb6_vaux = V6[4,4]

nbreg y_under
matrix V7 = e(V)
scalar nb7_rank = e(rank)
scalar nb7_rank0 = e(rank0)
scalar nb7_v11 = V7[1,1]
scalar nb7_vaux = V7[2,2]

nbreg y_under, vce(robust)
matrix V8 = e(V)
scalar nb8_rank = e(rank)
scalar nb8_v11 = V8[1,1]
scalar nb8_vaux = V8[2,2]

* Small cluster count G = px + 1 = 4: boundary rank = 3 allows full 2-df Wald test!
nbreg y_under w1 w2, vce(cluster cl4)
matrix V9 = e(V)
scalar nb9_rank = e(rank)
scalar nb9_dfm = e(df_m)
scalar nb9_chi2 = e(chi2)
scalar nb9_vaux = V9[4,4]

* Non-boundary overdispersed nbreg unchanged (rank = 4, V[/lnalpha, /lnalpha] > 0)
nbreg y_over w1 w2
matrix V10 = e(V)
scalar nb10_rank = e(rank)
scalar nb10_vaux = V10[4,4]

* R1 P1-4: boundary full model (e(rank)=px) with overdispersed null (e(rank0)=2) -> e(df_m) = rank - rank0
preserve
clear
set seed 40405
set obs 200
gen double w1 = rnormal()
gen double w2 = rnormal()
gen int y_sm2 = round(exp(0.5 + 0.9*w1 - 0.7*w2))
nbreg y_sm2 w1 w2
scalar nb11_rank = e(rank)
scalar nb11_rank0 = e(rank0)
scalar nb11_dfm = e(df_m)
scalar nb11_chi2 = e(chi2)
scalar nb11_p = e(p)

nbreg y_sm2 w1 w2, vce(opg)
scalar nb12_rank = e(rank)
scalar nb12_rank0 = e(rank0)
scalar nb12_dfm = e(df_m)
scalar nb12_p = e(p)

nbreg y_sm2 w1 w2, vce(robust)
scalar nb12r_rank = e(rank)
scalar nb12r_dfm = e(df_m)

gen long y_sm1 = round(1000 * exp(0.4*w1))
nbreg y_sm1 w1
scalar nb13_rank = e(rank)
scalar nb13_rank0 = e(rank0)
scalar nb13_dfm = e(df_m)
scalar nb13_p_miss = missing(e(p))
restore

* R1 P1-5 & P2-1: zero-score constant response under OPG & robust
gen int y_const = 3
nbreg y_const, vce(opg)
matrix V14 = e(V)
scalar nb14_rank = e(rank)
scalar nb14_rank0 = e(rank0)
scalar nb14_dfm = e(df_m)
scalar nb14_p_miss = missing(e(p))
scalar nb14_v11 = V14[1,1]
scalar nb14_v22 = V14[2,2]

nbreg y_const w1, vce(opg)
matrix V15 = e(V)
scalar nb15_rank = e(rank)
scalar nb15_rank0 = e(rank0)
scalar nb15_dfm = e(df_m)
scalar nb15_v11 = V15[1,1]

nbreg y_const, dispersion(constant) vce(opg)
matrix V16 = e(V)
scalar nb16_rank = e(rank)
scalar nb16_dfm = e(df_m)
scalar nb16_v11 = V16[1,1]
scalar nb16_v22 = V16[2,2]

nbreg y_const w1, vce(robust)
scalar nb17_rank = e(rank)
scalar nb17_dfm = e(df_m)
scalar nb17_chi2_miss = missing(e(chi2))
scalar nb17_p_miss = missing(e(p))

* 2. [P3-A] Multi-equation e(covariates) canonical parsed.eqs ordering
sem (y1 <- w1) (y2 <- y1 w2)
scalar c1_ok = (`"`e(covariates)'"' == "w1 y1 w2")

sem (y2 <- y1 w2) (y1 <- w1)
scalar c2_ok = (`"`e(covariates)'"' == "y1 w2 w1")

sem (y1 <- w2 w1) (y2 <- y1)
scalar c3_ok = (`"`e(covariates)'"' == "w2 w1 y1")

sem (F1 -> x1 x2 x3) (w1 -> F1) (yobs <- F1 w2)
scalar c4_ok = (`"`e(covariates)'"' == "w2 w1")

preserve
replace x1 = . in 1/15
sem (F1 -> x1 x2 x3) (w1 -> F1) (yobs <- F1 w2), method(mlmv)
scalar c5_ok = (`"`e(covariates)'"' == "w2 w1")
restore

* 3. [P3-B] df_ms == 0 underidentified sem preserves 2*(ll_sat - ll_hat) > 0 in e(chi2_ms) and estat gof
sem (F1 -> x1@a x2@a x3)
scalar u1_dfms = e(df_ms)
scalar u1_c2ms = e(chi2_ms)
scalar u1_pms_miss = missing(e(p_ms))
estat gof, stats(all)
scalar u1_gof_c2ms = r(chi2_ms)
scalar u1_gof_rmsea = r(rmsea)
scalar u1_gof_cfi = r(cfi)
scalar u1_gof_tli = r(tli)
scalar u1_gof_srmr = r(srmr)
scalar u1_gof_cd = r(cd)
"#;

    let case = DiffCase::new("wave2c_m16_nbreg_boundary_and_sem_p3", script)
        .require_scalars(scalars(&[
            "nb1_ll",
            "nb1_rank",
            "nb1_rank0",
            "nb1_chi2",
            "nb1_chi2c",
            "nb1_v11",
            "nb1_v22",
            "nb1_vaux",
            "nb1_v1aux",
            "nb2_rank",
            "nb2_chi2",
            "nb2_v11",
            "nb2_vaux",
            "nb3_rank",
            "nb3_chi2",
            "nb3_v11",
            "nb3_vaux",
            "nb4_rank",
            "nb4_v11",
            "nb4_vaux",
            "nb5_rank",
            "nb5_v11",
            "nb5_vaux",
            "nb6_rank",
            "nb6_v11",
            "nb6_vaux",
            "nb7_rank",
            "nb7_rank0",
            "nb7_v11",
            "nb7_vaux",
            "nb8_rank",
            "nb8_v11",
            "nb8_vaux",
            "nb9_rank",
            "nb9_dfm",
            "nb9_chi2",
            "nb9_vaux",
            "nb10_rank",
            "nb10_vaux",
            "nb11_rank",
            "nb11_rank0",
            "nb11_dfm",
            "nb11_chi2",
            "nb11_p",
            "nb12_rank",
            "nb12_rank0",
            "nb12_dfm",
            "nb12_p",
            "nb12r_rank",
            "nb12r_dfm",
            "nb13_rank",
            "nb13_rank0",
            "nb13_dfm",
            "nb13_p_miss",
            "nb14_rank",
            "nb14_rank0",
            "nb14_dfm",
            "nb14_p_miss",
            "nb14_v11",
            "nb14_v22",
            "nb15_rank",
            "nb15_rank0",
            "nb15_dfm",
            "nb15_v11",
            "nb16_rank",
            "nb16_dfm",
            "nb16_v11",
            "nb16_v22",
            "nb17_rank",
            "nb17_dfm",
            "nb17_chi2_miss",
            "nb17_p_miss",
            "c1_ok",
            "c2_ok",
            "c3_ok",
            "c4_ok",
            "c5_ok",
            "u1_dfms",
            "u1_c2ms",
            "u1_pms_miss",
            "u1_gof_c2ms",
            "u1_gof_rmsea",
            "u1_gof_cfi",
            "u1_gof_tli",
            "u1_gof_srmr",
            "u1_gof_cd",
        ]))
        .tolerances(1e-5, 1e-5);
    run(&case);
}

#[test]
fn wave2c_m16_estat_gof_sem_errors_unit() {
    let mut session = StataSession::new(std::env::temp_dir());
    let setup = r#"
clear all
set seed 16104
set obs 120
gen double f1 = rnormal()
gen double x1 = 1.0*f1 + 0.7*rnormal()
gen double x2 = 0.8*f1 + 0.7*rnormal()
gen double x3 = 1.2*f1 + 0.7*rnormal()
sem (F1 -> x1 x2 x3)
"#;
    session.run_script(setup).expect("setup failed");

    let expected_rcs: &[(&str, i32)] = &[
        ("estat gof if _n <= 50", 101),
        ("estat gof x1", 101),
        ("estat gof, stats(default)", 198),
        ("estat gof, stats(chi)", 198),
        ("estat gof, stats(rm)", 198),
        ("estat gof, stats(i)", 198),
        ("estat gof, stats(in)", 198),
        ("estat gof, stats(re)", 198),
        ("estat gof, stats(al)", 198),
        ("estat gof, stats(bad)", 198),
        ("estat gof, stats", 198),
        ("estat gof, s(all)", 198),
        ("estat gof, node", 198),
        ("estat gof, format(%9.3f)", 198),
        ("estat gof, badopt", 198),
        // Duplicate tokens, mixing `all`, repeated options, and case sensitivity
        ("estat gof, stats(chi2 chi2)", 198),
        ("estat gof, stats(rmsea rms)", 198),
        ("estat gof, stats(ic ic)", 198),
        ("estat gof, stats(ind indices)", 198),
        ("estat gof, stats(res residuals)", 198),
        ("estat gof, stats(all all)", 198),
        ("estat gof, stats(chi2 all)", 198),
        ("estat gof, stats(all rmsea)", 198),
        ("estat gof, stats(chi2) stats(rmsea)", 198),
        ("estat gof, stats() stats()", 198),
        ("estat gof, stats() stats(chi2)", 198),
        ("estat gof, nodes nodescribe", 198),
        ("estat gof, nodescribe nodescribe", 198),
        ("estat gof, STATS(chi2)", 198),
        ("estat gof, stats(CHI2)", 198),
        ("estat gof, stats(ALL)", 198),
        ("estat gof, stats(Rmsea)", 198),
        ("estat gof, NODESCRIBE", 198),
    ];
    for &(cmd, want_rc) in expected_rcs {
        let err = session
            .run_script(cmd)
            .expect_err(&format!("expected r({want_rc}) for `{cmd}`"));
        assert_eq!(
            err.rc(),
            want_rc,
            "expected r({want_rc}) for `{cmd}`, got r({}): {err}",
            err.rc(),
        );
    }
}
