//! Clean-room synthetic differential parity tests:
//! - `glm, family(nbinomial [ml | #])`: default `k=1`, fixed `k`, `ml` dispersion (`e(a)`,
//!   `e(nbml)=1`), links (`log`, `identity`, `power #`), VCEs (`oim`, `eim`, `opg`, `robust`,
//!   `cluster`), `scale(x2|#)`, `[fw|aw|pw|iw]`, `offset`/`exposure`, `noconstant`, constant-only,
//!   factors/collinearity, extreme scale, underdispersed & non-integer `y`, `eform` + replay,
//!   `predict`, `test`, `margins` (`delta` & `vce(unconditional)`).
//! - `glm, irls`: all 6 GLM families (`gaussian`, `binomial`, `poisson`, `gamma`, `igaussian`,
//!   `nbinomial [ml|#]`), canonical & non-canonical links, `scale(x2|dev|#)`, `vce(eim|oim|opg|
//!   robust|cluster)`, `[fw|aw|pw|iw]`, `ltolerance(#)`/`iterate(#)`, `offset`/`exposure`,
//!   `noconstant`, constant-only, rank-deficient clustering, `eform` + replay, exact `e()` scalar/
//!   macro presence & omission (`e(ll)`/`e(aic)`/`e(chi2)`/`e(p)`/`e(converged)` omitted),
//!   `predict`, `test`, `margins` (`delta` & `vce(unconditional)`).
//! - Exact Stata 19.5 error codes & fail-closed `r(199)` boundaries.

use std::sync::{Mutex, MutexGuard};

use rustata_kernel::session::StataSession;
use rustata_stata_test::{DiffCase, GoldenStore, live_engine_lock, run_case_from_env};

use crate::common::{counted, script_scalars};

static ENGINE_LOCK: Mutex<()> = Mutex::new(());

fn engine_lock() -> Option<MutexGuard<'static, ()>> {
    live_engine_lock(&ENGINE_LOCK)
}

fn run(case: &DiffCase) {
    run_case_from_env(case, &GoldenStore::workspace_default())
        .unwrap_or_else(|e| panic!("wave2c_m11 parity failed for {}: {e:?}", case.case_id));
}

#[test]
fn wave2c_m11_glm_nbinomial_parity() {
    let _guard = engine_lock();
    let script = r#"
clear all
set seed 11101
set obs 220
gen double x1 = rnormal()
gen double x2 = 0.25*x1 + rnormal()
gen double x1dup = 2*x1
gen double x1_tiny = x1 * 1e-5
gen double x2_huge = x2 * 1e+5
gen byte f = 1 + mod(_n, 3)
gen byte g = 1 + mod(_n, 20)
gen double off = 0.2 * rnormal()
gen double expv = exp(0.25 + 0.2 * rnormal())
gen int fw = 1 + mod(_n, 3)
gen double pw = 0.5 + runiform()
* Overdispersed non-negative integer counts (NB2-like, alpha ~ 0.6-1.2)
gen double u_od = exp(0.85 * rnormal())
gen double mu0 = exp(0.6 + 0.45*x1 - 0.35*x2 + 0.2*(f==2) - 0.15*(f==3))
gen double y = floor(mu0 * u_od + runiform())
gen double y_lin = floor(max(0, 6.0 + 0.9*x1 - 0.6*x2) * (0.4 + 1.2*runiform()) + runiform())
gen double y_nonint = y + 0.35
gen byte y_under = (x1 > 0) + (x2 > 0)
gen double y_ext = floor(exp(0.2 + 0.3*x1 + 1.5*rnormal()))
gen double y_huge = floor(50000 * exp(0.2*x1 - 0.1*x2 + 0.5*rnormal()))

* 1. Default family(nbinomial) == k=1
glm y x1 x2, family(nbinomial)
scalar d1_b1 = _b[x1]
scalar d1_se1 = _se[x1]
scalar d1_b0 = _b[_cons]
scalar d1_ll = e(ll)
scalar d1_aic = e(aic)
scalar d1_bic = e(bic)
scalar d1_dev = e(deviance)
scalar d1_disp = e(dispers)
scalar d1_devp = e(deviance_p)
scalar d1_dispp = e(dispers_p)
scalar d1_chi2 = e(chi2)
scalar d1_p = e(p)
scalar d1_phi = e(phi)
scalar d1_nbml = e(nbml)
scalar d1_canon = e(canonical)
scalar d1_a = real("`e(a)'")
scalar d1_meta_ok = (`"`e(varfunc)'"' == "glim_v6" & `"`e(varfunct)'"' == "Neg. Binomial" & `"`e(varfuncf)'"' == "u+(1)u^2" & `"`e(link)'"' == "glim_l03" & `"`e(vce)'"' == "oim" & `"`e(oim)'"' == "oim")

* 2. Fixed k=0.5, tiny k=1e-12
glm y x1 x2, f(nb 0.5)
scalar k05_b1 = _b[x1]
scalar k05_se1 = _se[x1]
scalar k05_ll = e(ll)
scalar k05_dev = e(deviance)
scalar k05_vf_ok = (`"`e(varfuncf)'"' == "u+(.5)u^2")

glm y x1 x2, f(nb 1e-6)
scalar kt_b1 = _b[x1]
scalar kt_se1 = _se[x1]
scalar kt_ll = e(ll)
scalar kt_dev = e(deviance)

* 3. family(nbinomial ml) vs nbreg + all VCEs
nbreg y x1 x2
scalar nbr_alpha = e(alpha)
scalar nbr_ll = e(ll)

glm y x1 x2, family(nbinomial ml)
scalar ml_a = real("`e(a)'")
scalar ml_adiff = abs(ml_a - nbr_alpha)
scalar ml_nbml = e(nbml)
scalar ml_b1 = _b[x1]
scalar ml_se1 = _se[x1]
scalar ml_ll = e(ll)
scalar ml_chi2 = e(chi2)
scalar ml_dev = e(deviance)
scalar ml_keq = e(k_eq)
scalar ml_k = e(k)

glm y x1 x2, family(nbinomial ml) vce(eim)
scalar mle_se1 = _se[x1]
scalar mle_chi2 = e(chi2)
scalar mle_meta_ok = (`"`e(vce)'"' == "eim" & `"`e(vcetype)'"' == "EIM" & `"`e(oim)'"' == "")

glm y x1 x2, family(nbinomial ml) vce(opg)
scalar mlo_se1 = _se[x1]
scalar mlo_meta_ok = (`"`e(vce)'"' == "opg" & `"`e(vcetype)'"' == "OPG" & `"`e(oim)'"' == "")

glm y x1 x2, family(nbinomial ml) vce(robust)
scalar mlr_se1 = _se[x1]
scalar mlr_chi2 = e(chi2)
scalar mlr_meta_ok = (`"`e(vce)'"' == "robust" & `"`e(vcetype)'"' == "Robust" & `"`e(oim)'"' == "oim")
margins, dydx(x1 x2) vce(unconditional)
matrix mu_b = r(b)
matrix mu_V = r(V)
scalar mlr_mu_b1 = mu_b[1,1]
scalar mlr_mu_se1 = sqrt(mu_V[1,1])

glm y x1 x2, family(nbinomial ml) vce(cluster g)
scalar mlc_se1 = _se[x1]
scalar mlc_chi2 = e(chi2)
scalar mlc_ncl = e(N_clust)

* 4. Compatible links: identity, power 0.5, power 0
glm y_lin x1 x2, family(nbinomial 0.5) link(identity)
scalar lid_b1 = _b[x1]
scalar lid_se1 = _se[x1]
scalar lid_ll = e(ll)
scalar lid_dev = e(deviance)

glm y x1 x2, family(nbinomial ml) link(power 0.5)
scalar lp5_a = real("`e(a)'")
scalar lp5_b1 = _b[x1]
scalar lp5_se1 = _se[x1]
scalar lp5_ll = e(ll)

glm y x1 x2, family(nbinomial 0.5) link(power 0)
scalar lp0_b1 = _b[x1]
scalar lp0_ll = e(ll)

* 5. Weights: [fw], [pw], [aw] (fixed k), [iw]
glm y x1 x2 [fw=fw], family(nbinomial ml)
scalar fw_N = e(N)
scalar fw_a = real("`e(a)'")
scalar fw_b1 = _b[x1]
scalar fw_se1 = _se[x1]
scalar fw_ll = e(ll)

glm y x1 x2 [pw=pw], family(nbinomial ml)
scalar pw_N = e(N)
scalar pw_a = real("`e(a)'")
scalar pw_b1 = _b[x1]
scalar pw_se1 = _se[x1]
scalar pw_ll = e(ll)
scalar pw_vce_empty = (`"`e(vce)'"' == "" & `"`e(vcetype)'"' == "Robust")

glm y x1 x2 [aw=pw], family(nbinomial 0.5)
scalar aw_N = e(N)
scalar aw_b1 = _b[x1]
scalar aw_se1 = _se[x1]
scalar aw_ll = e(ll)
scalar aw_dev = e(deviance)

glm y x1 x2 [iw=pw], family(nbinomial ml)
scalar iw_N = e(N)
scalar iw_a = real("`e(a)'")
scalar iw_b1 = _b[x1]
scalar iw_se1 = _se[x1]
scalar iw_ll = e(ll)

* 6. offset, exposure, noconstant, consonly, factors, collinearity, extreme scale, scale(x2), scale(2)
glm y x1 x2, family(nbinomial ml) offset(off)
scalar off_a = real("`e(a)'")
scalar off_b1 = _b[x1]
scalar off_se1 = _se[x1]
scalar off_ll = e(ll)
predict double p_mu, mu
predict double p_xb, xb
predict double p_eta, eta
predict double p_stdp, stdp
predict double p_res, response
predict double p_pea, pearson
predict double p_dev, deviance
predict double p_ansc, anscombe
predict double p_ansc_no, ansc nooffset
predict double p_ansc_noc, ansc noc
predict double p_m, m noc
predict double p_muno, mu nooffset
scalar pr_mu1 = p_mu[1]
scalar pr_xb1 = p_xb[1]
scalar pr_eta1 = p_eta[1]
scalar pr_st1 = p_stdp[1]
scalar pr_res1 = p_res[1]
scalar pr_pea1 = p_pea[1]
scalar pr_dev1 = p_dev[1]
scalar pr_ansc1 = p_ansc[1]
scalar pr_ansc2 = p_ansc[2]
scalar pr_ansc_no1 = p_ansc_no[1]
scalar pr_ansc_noc1 = p_ansc_noc[1]
scalar pr_m_noc1 = p_m[1]
scalar pr_muno1 = p_muno[1]

glm y x1 x2, family(nbinomial ml) exposure(expv)
scalar exp_a = real("`e(a)'")
scalar exp_b1 = _b[x1]
scalar exp_off_ok = (`"`e(offset)'"' == "ln(expv)")

glm y x1 x2, family(nbinomial ml) noconstant
scalar nc_a = real("`e(a)'")
scalar nc_b1 = _b[x1]
scalar nc_se1 = _se[x1]
scalar nc_df = e(df)
scalar nc_dfm = e(df_m)

glm y, family(nbinomial ml)
scalar co_a = real("`e(a)'")
scalar co_b0 = _b[_cons]
scalar co_se0 = _se[_cons]
scalar co_flag = e(consonly)
scalar co_chi2_miss = missing(e(chi2))

glm y x1 x1dup i.f, family(nbinomial ml)
scalar col_a = real("`e(a)'")
scalar col_b1 = _b[x1]
scalar col_bdup = _b[x1dup]
scalar col_bf2 = _b[2.f]
scalar col_rank = e(rank)
test x1 2.f
scalar col_test_chi2 = r(chi2)
margins f
matrix mf_b = r(b)
matrix mf_V = r(V)
scalar col_mf1 = mf_b[1,1]
scalar col_mf1_se = sqrt(mf_V[1,1])

glm y x1_tiny x2_huge, family(nbinomial ml)
scalar scx_a = real("`e(a)'")
scalar scx_b1 = _b[x1_tiny]
scalar scx_b2 = _b[x2_huge]
scalar scx_se1 = _se[x1_tiny]

glm y x1 x2, family(nbinomial 0.5) scale(x2)
scalar sx2_phi = e(phi)
scalar sx2_se1 = _se[x1]
scalar sx2_chi2 = e(chi2)

glm y x1 x2, family(nbinomial 0.5) scale(2)
scalar s2_phi = e(phi)
scalar s2_se1 = _se[x1]
scalar s2_chi2 = e(chi2)

* 7. eform r(table) & replay
glm y x1 x2, family(nbinomial ml) eform
matrix tef = r(table)
scalar ef_b1 = _b[x1]
scalar ef_rtab_b1 = tef[1,1]
scalar ef_rtab_se1 = tef[2,1]
scalar ef_rtab_ef = tef[9,1]
glm
matrix trep = r(table)
scalar rep_rtab_b1 = trep[1,1]
scalar rep_rtab_ef = trep[9,1]
glm, eform
matrix trepef = r(table)
scalar repef_rtab_b1 = trepef[1,1]
scalar repef_rtab_ef = trepef[9,1]

* 8. Underdispersed, non-integer y, extreme overdispersion
glm y_under x1 x2, family(nbinomial ml)
scalar und_b1 = _b[x1]
scalar und_se1 = _se[x1]
scalar und_dev = e(deviance)
scalar und_nbml = e(nbml)

glm y_nonint x1 x2, family(nbinomial 0.5)
scalar ni5_b1 = _b[x1]
scalar ni5_ll = e(ll)
scalar ni5_dev = e(deviance)

glm y_nonint x1 x2, family(nbinomial ml)
scalar nim_a = real("`e(a)'")
scalar nim_b1 = _b[x1]
scalar nim_ll = e(ll)

glm y_ext x1 x2, family(nbinomial ml)
scalar ext_a = real("`e(a)'")
scalar ext_b1 = _b[x1]
scalar ext_se1 = _se[x1]
scalar ext_ll = e(ll)

glm y_huge x1 x2, family(nbinomial ml)
scalar hml_a = real("`e(a)'")
scalar hml_b1 = _b[x1]
scalar hml_se1 = _se[x1]
scalar hml_ll = e(ll)

glm y_huge x1 x2, family(nbinomial 1e-4)
scalar hk_b1 = _b[x1]
scalar hk_se1 = _se[x1]
scalar hk_ll = e(ll)

glm y x1 x2 [pw=pw], family(nbinomial 0.5) vce(oim) scale(2)
scalar pwo_s2_se1 = _se[x1]
scalar pwo_s2_chi2 = e(chi2)

* @OBSERVE
"#;
    // nbr_* feed ml_* and are not in the golden.
    let mut keys = script_scalars(script);
    keys.retain(|k| !k.starts_with("scalar(nbr_"));
    run(&DiffCase::new("wave2c_m11_glm_nbinomial_parity", script)
        .require_scalars(counted(159, keys))
        .tolerances(1e-5, 1e-4));
}

#[test]
fn wave2c_m11_glm_irls_parity() {
    let _guard = engine_lock();
    let script = r#"
clear all
set seed 11102
set obs 180
gen double x1 = rnormal()
gen double x2 = 0.2*x1 + rnormal()
gen double x1dup = 3*x1
gen byte f = 1 + mod(_n, 3)
gen byte g = 1 + mod(_n, 18)
gen byte c3 = 1 + mod(_n, 3)
gen double off = 0.15 * rnormal()
gen double expv = exp(0.2 + 0.15 * rnormal())
gen int fw = 1 + mod(_n, 3)
gen double pw = 0.5 + runiform()
gen double w_big = 10 * pw
gen double y_gaus = 2.0 + 1.1*x1 - 0.6*x2 + rnormal()
gen byte   y_bin  = (0.2 + 0.8*x1 - 0.5*x2 + rnormal() > 0)
gen int    n_bin  = 3 + mod(_n, 4)
gen int    y_binn = min(n_bin, max(0, floor(n_bin * invlogit(0.1 + 0.5*x1 - 0.3*x2 + 0.5*rnormal()) + runiform())))
gen double y_pois = floor(exp(0.5 + 0.4*x1 - 0.3*x2 + 0.4*rnormal()) + runiform())
gen double y_gam  = exp(0.4 + 0.3*x1 - 0.2*x2 + 0.5*rnormal())
gen double y_ig   = exp(0.5 + 0.2*x1 - 0.1*x2 + 0.25*rnormal())
gen double y_nb   = floor(exp(0.5 + 0.4*x1 - 0.3*x2 + 0.9*rnormal()) + runiform())

* 1. All 6 families under IRLS + exact e() omission/presence checks + anscombe residuals
glm y_gaus x1 x2, family(gaussian) irls
predict double ag1, anscombe
scalar ig_b1 = _b[x1]
scalar ig_se1 = _se[x1]
scalar ig_ic = e(ic)
scalar ig_phi = e(phi)
scalar ig_disp = e(disp)
scalar ig_dev = e(deviance)
scalar ig_bic = e(bic)
scalar ig_ansc1 = ag1[1]
scalar ig_omit_ok = (missing(e(ll)) & missing(e(aic)) & missing(e(chi2)) & missing(e(p)) & missing(e(converged)))
scalar ig_meta_ok = (`"`e(opt)'"' == "irls" & `"`e(opt1)'"' == "MQL Fisher scoring" & `"`e(opt2)'"' == "(IRLS EIM)" & `"`e(crittype)'"' == "deviance" & `"`e(vce)'"' == "eim" & `"`e(vcetype)'"' == "EIM" & `"`e(oim)'"' == "")

glm y_bin x1 x2, family(binomial) irls
predict double ab1, anscombe
scalar ib_b1 = _b[x1]
scalar ib_se1 = _se[x1]
scalar ib_dev = e(deviance)
scalar ib_ansc1 = ab1[1]
scalar ib_ansc2 = ab1[2]

glm y_bin x1 x2, family(binomial) link(probit) irls
scalar ibp_b1 = _b[x1]
scalar ibp_se1 = _se[x1]
scalar ibp_dev = e(deviance)

glm y_binn x1 x2, family(binomial n_bin) scale(dev) irls
predict double abn1, anscombe
scalar ibn_b1 = _b[x1]
scalar ibn_se1 = _se[x1]
scalar ibn_dev = e(deviance)
scalar ibn_phi = e(phi)
scalar ibn_ansc1 = abn1[1]

glm y_pois x1 x2, family(poisson) irls
predict double ap1, anscombe
scalar ip_b1 = _b[x1]
scalar ip_se1 = _se[x1]
scalar ip_dev = e(deviance)
scalar ip_devp = e(deviance_p)
scalar ip_ansc1 = ap1[1]

glm y_gam x1 x2, family(gamma) link(log) irls
predict double agm1, anscombe
scalar igm_b1 = _b[x1]
scalar igm_se1 = _se[x1]
scalar igm_dev = e(deviance)
scalar igm_phi = e(phi)
scalar igm_disp = e(disp)
scalar igm_devs = e(deviance_s)
scalar igm_devps = e(deviance_ps)
scalar igm_ansc1 = agm1[1]

glm y_ig x1 x2, family(igaussian) link(log) irls
predict double aig1, anscombe
scalar iig_b1 = _b[x1]
scalar iig_se1 = _se[x1]
scalar iig_dev = e(deviance)
scalar iig_ansc1 = aig1[1]

glm y_nb x1 x2, family(nbinomial 0.5) irls
predict double anb1, anscombe
scalar inb_b1 = _b[x1]
scalar inb_se1 = _se[x1]
scalar inb_dev = e(deviance)
scalar inb_ansc1 = anb1[1]

* mu() / init() initial mean estimates under IRLS & ML (missing values preserved)
gen double mu_start = max(0.5, y_pois + 0.5)
replace mu_start = . in 1/5
glm y_pois x1 x2, family(poisson) irls mu(mu_start)
scalar imu_N = e(N)
scalar imu_b1 = _b[x1]
scalar imu_se1 = _se[x1]
glm y_pois x1 x2, family(poisson) init(mu_start)
scalar imuml_b1 = _b[x1]

glm y_nb x1 x2, family(nbinomial ml) irls
scalar inbm_a = real("`e(a)'")
scalar inbm_nbml = e(nbml)
scalar inbm_b1 = _b[x1]
scalar inbm_se1 = _se[x1]
scalar inbm_dev = e(deviance)

glm y_nb x1 x2, family(nbinomial ml) link(identity) irls
scalar inbi_a = real("`e(a)'")
scalar inbi_b1 = _b[x1]
scalar inbi_se1 = _se[x1]

* 2. scale(x2), scale(dev), scale(2) across continuous & discrete families under IRLS
glm y_pois x1 x2, family(poisson) irls scale(x2)
scalar psx2_se1 = _se[x1]
scalar psx2_phi = e(phi)
glm y_pois x1 x2, family(poisson) irls scale(dev)
scalar psdev_se1 = _se[x1]
glm y_pois x1 x2, family(poisson) irls scale(2)
scalar ps2_se1 = _se[x1]

glm y_gam x1 x2, family(gamma) link(log) irls scale(dev)
scalar gsdev_se1 = _se[x1]
glm y_gam x1 x2, family(gamma) link(log) irls scale(2)
scalar gs2_se1 = _se[x1]

glm y_nb x1 x2, family(nbinomial 0.5) irls scale(dev) vce(oim)
scalar nsdev_oim_se1 = _se[x1]
scalar nsdev_oim_ok = (`"`e(vce)'"' == "oim" & `"`e(vcetype)'"' == "OIM" & `"`e(oim)'"' == "oim" & `"`e(opt2)'"' == "(IRLS OIM)")

* 3. All VCEs under IRLS: oim, opg, robust (canonical vs non-canonical), cluster (full & rank-def)
glm y_bin x1 x2, family(binomial) link(probit) irls vce(oim) ltol(1e-10)
scalar bpo_b1 = _b[x1]
scalar bpo_se1 = _se[x1]

glm y_pois x1 x2, family(poisson) irls vce(opg)
scalar popg_se1 = _se[x1]

glm y_gaus x1 x2, family(gaussian) irls vce(opg)
scalar gopg_se1 = _se[x1]

glm y_nb x1 x2, family(nbinomial 0.5) irls vce(opg)
scalar nbopg_se1 = _se[x1]

glm y_pois x1 x2, family(poisson) irls vce(robust)
scalar pr_se1 = _se[x1]
scalar pr_meta_ok = (`"`e(vce)'"' == "robust" & `"`e(vcetype)'"' == "Robust" & `"`e(oim)'"' == "")

glm y_gam x1 x2, family(gamma) link(log) irls vce(robust) ltol(1e-10)
scalar gr_se1 = _se[x1]
scalar gr_meta_ok = (`"`e(vce)'"' == "robust" & `"`e(vcetype)'"' == "Semirobust" & `"`e(oim)'"' == "")
margins, dydx(x1) vce(unconditional)
matrix grm_b = r(b)
matrix grm_V = r(V)
scalar gr_mu_b1 = grm_b[1,1]
scalar gr_mu_se1 = sqrt(grm_V[1,1])

glm y_nb x1 x2, family(nbinomial 0.5) irls vce(robust) ltol(1e-10)
scalar nbr_se1 = _se[x1]
scalar nbr_meta_ok = (`"`e(vce)'"' == "robust" & `"`e(vcetype)'"' == "Semirobust")
margins, dydx(x1) vce(unconditional)
matrix nbrm_b = r(b)
matrix nbrm_V = r(V)
scalar nbr_mu_b1 = nbrm_b[1,1]
scalar nbr_mu_se1 = sqrt(nbrm_V[1,1])

glm y_gam x1 x2, family(gamma) link(log) irls vce(cluster g) ltol(1e-10)
scalar gcl_se1 = _se[x1]
scalar gcl_meta_ok = (`"`e(vce)'"' == "cluster" & `"`e(vcetype)'"' == "Semirobust")

glm y_pois x1 x2, family(poisson) irls vce(cluster c3)
scalar c3_rank = e(rank)
scalar c3_dfm = e(df_m)
scalar c3_df = e(df)
scalar c3_ncl = e(N_clust)
scalar c3_bic = e(bic)

* 4. Weights under IRLS: [fw], [pw] (default, + scale(dev), + vce(oim), + vce(cluster)), [aw], [iw]
glm y_pois x1 x2 [fw=fw], family(poisson) irls
scalar ifw_N = e(N)
scalar ifw_b1 = _b[x1]
scalar ifw_se1 = _se[x1]

glm y_pois x1 x2 [pw=pw], family(poisson) irls scale(dev)
scalar ipw_se1 = _se[x1]
scalar ipw_meta_ok = (`"`e(vce)'"' == "robust" & `"`e(vcetype)'"' == "Robust")

glm y_nb x1 x2 [pw=pw], family(nbinomial 0.5) irls vce(oim) ltol(1e-10)
scalar ipwo_se1 = _se[x1]
scalar ipwo_meta_ok = (`"`e(vce)'"' == "robust" & `"`e(vcetype)'"' == "Robust" & `"`e(oim)'"' == "oim")

glm y_nb x1 x2 [pw=pw], family(nbinomial 0.5) irls vce(cluster g) ltol(1e-10)
scalar ipwc_se1 = _se[x1]
scalar ipwc_meta_ok = (`"`e(vce)'"' == "cluster" & `"`e(vcetype)'"' == "Semirobust")

glm y_nb x1 x2 [aw=pw], family(nbinomial 0.5) irls ltol(1e-10)
scalar iaw_b1 = _b[x1]
scalar iaw_se1 = _se[x1]
scalar iaw_dev = e(deviance)

glm y_nb x1 x2 [iw=w_big], family(nbinomial 0.5) irls ltol(1e-10)
scalar iiw_N = e(N)
scalar iiw_df = e(df)
scalar iiw_se1 = _se[x1]
scalar iiw_dev = e(deviance)

* 5. ltolerance, offset, exposure, noconstant, consonly, collinear, eform, predict, margins
glm y_pois x1 x2, family(poisson) irls ltolerance(1e-10) offset(off)
scalar ilt_b1 = _b[x1]
scalar ilt_se1 = _se[x1]
predict double ip_mu, mu
predict double ip_xb, xb
predict double ip_st, stdp
predict double ip_dv, deviance
scalar ip_mu1 = ip_mu[1]
scalar ip_xb1 = ip_xb[1]
scalar ip_st1 = ip_st[1]
scalar ip_dv1 = ip_dv[1]
margins, dydx(x1 x2)
matrix ipm_b = r(b)
matrix ipm_V = r(V)
scalar ipm_b1 = ipm_b[1,1]
scalar ipm_se1 = sqrt(ipm_V[1,1])

glm y_pois x1 x2, family(poisson) irls ltol(0)
scalar ilt0_b1 = _b[x1]
glm y_pois x1 x2, family(poisson) irls ltol(-1)
scalar iltn_b1 = _b[x1]

glm y_nb x1 x2, family(nbinomial 0.5) exposure(expv) irls noconstant
scalar inc_b1 = _b[x1]
scalar inc_se1 = _se[x1]
scalar inc_off_ok = (`"`e(offset)'"' == "ln(expv)")

glm y_nb, family(nbinomial ml) irls
scalar ico_a = real("`e(a)'")
scalar ico_b0 = _b[_cons]
scalar ico_se0 = _se[_cons]

glm y_pois x1 x2, family(poisson) irls mu() init() offset() exposure() lnoffset() cluster() scale() from() level()
scalar imu_empty_b1 = _b[x1]
glm y_pois x1 x2, family(poisson) irls lnoff(expv)
scalar ilnoff_b1 = _b[x1]
scalar ilnoff_off_ok = (`"`e(offset)'"' == "ln(expv)")
glm y_pois x1 x2, family(poisson) irls init()
scalar iinit_empty_b1 = _b[x1]
gen double mu_abbrev_init = 2.5
glm y_pois x1 x2, family(poisson) irls ini(mu_abbrev)
scalar iini_abb_b1 = _b[x1]
gen double mu_part = cond(_n <= 5, ., cond(_n == 6, -1.0, 2.0))
glm y_pois x1 x2, family(poisson) irls mu(mu_part)
scalar imup_N = e(N)
scalar imup_b1 = _b[x1]
glm y_pois x1 x2, family(poisson) mu(mu_part) iterate(0)
scalar imup0_b1 = _b[x1]
gen double mu_one = cond(_n < _N, ., 3.0)
glm y_pois x1 x2, family(poisson) mu(mu_one) iterate(0)
scalar imu1_b1 = _b[x1]
scalar imu1_b0 = _b[_cons]
glm y_nb x1 x1dup i.f, family(nbinomial 0.5) irls ef
matrix ief = r(table)
scalar ief_b1 = _b[x1]
scalar ief_bdup = _b[x1dup]
scalar ief_rtab_b1 = ief[1,1]
scalar ief_rtab_ef = ief[9,1]
glm, eform
scalar irep_opt_ok = (`"`e(opt)'"' == "irls")

* @OBSERVE
"#;
    run(&DiffCase::new("wave2c_m11_glm_irls_parity", script)
        .require_scalars(counted(133, script_scalars(script)))
        .tolerances(1e-4, 1e-4));
}

#[test]
fn wave2c_m11_glm_errors_and_boundaries_parity() {
    let _guard = engine_lock();
    let script = r#"
clear all
set seed 11103
set obs 80
gen double x1 = rnormal()
gen double x2 = rnormal()
gen byte g = 1 + mod(_n, 10)
gen double pw = 0.5 + runiform()
gen double y = floor(exp(1.1 + 0.3*x1 + 0.7*rnormal()) + runiform())
gen double y_neg = y - 1
gen byte y_zero = 0
gen byte y_bin = (0.3 + 0.8*x1 - 0.5*x2 + rnormal() > 0)

capture glm y x1 x2, family(poisson) ml irls
scalar rc_ml_irls = _rc
capture glm y x1 x2, family(poisson) scale(dev)
scalar rc_ml_sdev = _rc
capture glm y x1 x2, family(nbinomial 0.5) IRLS
scalar rc_upper_irls = _rc
matrix b0 = (0.1, -0.1, 0.2)
capture glm y x1 x2, family(poisson) irls from(b0, copy)
scalar rc_irls_from = _rc
capture glm y x1 x2, family(poisson) irls iterate(0)
scalar rc_irls_it0 = _rc
capture glm y_bin x1 x2, family(binomial) irls iterate(1)
scalar rc_irls_it1 = _rc
capture glm y x1 x2, family(poisson) irls vce(robust) scale(dev)
scalar rc_rob_sdev = _rc
capture glm y x1 x2, family(poisson) irls vce(cluster g) scale(2)
scalar rc_cl_s2 = _rc
capture glm y x1 x2, family(poisson) irls vce(opg) scale(2)
scalar rc_opg_s2 = _rc
capture glm y x1 x2 [pw=pw], family(poisson) irls vce(opg)
scalar rc_pw_opg = _rc
capture glm y x1 x2 [aw=pw], family(nbinomial 0.5) vce(opg)
scalar rc_aw_opg = _rc
capture glm y x1 x2 [iw=pw], family(nbinomial 0.5) irls vce(opg)
scalar rc_iw_opg = _rc
capture glm y x1 x2 [aw=pw], family(nbinomial ml)
scalar rc_aw_nbml = _rc
capture glm y x1 x2 [aw=pw], family(nbinomial ml) irls
scalar rc_aw_nbml_irls = _rc
capture glm y x1 x2, family(nbinomial 0)
scalar rc_nb_0 = _rc
capture glm y x1 x2, family(nbinomial -0.5)
scalar rc_nb_neg = _rc
capture glm y x1 x2, family(nbinomial 1 2)
scalar rc_nb_extra = _rc
capture glm y x1 x2, family(nbinomial ml 1)
scalar rc_nb_mlextra = _rc
capture glm y x1 x2, family(nbinomial foo)
scalar rc_nb_foo = _rc
capture glm y x1 x2, family(nbinomial ML)
scalar rc_nb_upperml = _rc
capture glm y x1 x2, family(nbinomial m)
scalar rc_nb_m = _rc
capture glm y x1 x2, family(n)
scalar rc_fam_n = _rc
scalar fam_n_is_gaus = (`"`e(varfunc)'"' == "glim_v1")
capture glm y_neg x1 x2, family(nbinomial 0.5)
scalar rc_yneg_k = _rc
capture glm y_neg x1 x2, family(nbinomial ml)
scalar rc_yneg_ml = _rc
capture glm y_zero x1 x2, family(nbinomial 1)
scalar rc_yzero_k = _rc
capture glm y_zero x1 x2, family(nbinomial ml)
scalar rc_yzero_ml = _rc
capture glm y x1 x2, family(nbinomial 0.5) link(logit)
scalar rc_nb_logit = _rc
capture glm y x1 x2, family(nbinomial ml) link(probit)
scalar rc_nb_probit = _rc
capture glm y x1 x2, family(nbinomial 0.5) link(cloglog)
scalar rc_nb_cloglog = _rc
capture glm y x1 x2, family(poisson) irls scale(0)
scalar rc_sc0 = _rc
capture glm y x1 x2, family(poisson) irls scale(-1)
scalar rc_scneg = _rc
capture glm y x1 x2, family(poisson) irls ltol(foo)
scalar rc_ltol_foo = _rc
capture glm y x1 x2, family(nbinomial 0.5) eform(IRR)
scalar rc_eform_arg = _rc
capture glm y x1 x2, family(nb 0.5) irls irls
scalar rc_dup_irls = _rc
capture glm y x1 x2, family(nb 0.5) ml ml
scalar rc_dup_ml = _rc
capture glm y x1 x2, f(p) f(nb 0.5)
scalar rc_dup_fam = _rc
capture glm y x1 x2, f(nb 0.5) irls scale(x2) scale(dev)
scalar rc_dup_scale = _rc
capture glm y x1 x2, family(poisson) irls mu(no_such_mu)
scalar rc_mu_notfound = _rc
gen double mu_bad = -1
capture glm y x1 x2, family(poisson) irls mu(mu_bad)
scalar rc_mu_domain = _rc
gen double mu_allmiss = .
capture glm y x1 x2, family(poisson) irls mu(mu_allmiss)
scalar rc_mu_allmiss = _rc
gen double mu_ok = 2
gen double mu_ok2 = 2
gen str4 mu_str = "abcd"
capture glm y x1 x2, family(poisson) irls mu(mu_str)
scalar rc_mu_str = _rc
capture glm y x1 x2, family(poisson) irls mu(0.5)
scalar rc_mu_num = _rc
capture glm y x1 x2, family(poisson) irls mu(mu_ok x1)
scalar rc_mu_two = _rc
capture glm y x1 x2, family(poisson) irls mu(mu_ok) init(mu_ok)
scalar rc_mu_and_init_same = _rc
capture glm y x1 x2, family(poisson) irls mu(mu_ok) init(mu_ok2)
scalar rc_mu_and_init = _rc
capture glm y x1 x2, family(poisson) irls mu() mu()
scalar rc_mu_dup = _rc
capture glm y x1 x2, family(poisson) irls mu(mu_ok) init()
scalar rc_mu_empty_init = _rc
capture glm y x1 x2, family(poisson) irls mu
scalar rc_mu_noparen = _rc
capture glm y x1 x2, family(poisson) irls MU(mu_ok)
scalar rc_mu_upper = _rc
capture glm y x1 x2, family(poisson) irls NOCON
scalar rc_nocon_upper = _rc
capture glm y x1 x2, family(poisson) irls gradient
scalar rc_irls_grad = _rc
capture glm y x1 x2, family(poisson) irls difficult
scalar rc_irls_diff = _rc
capture glm y x1 x2, family(poisson) irls ltol()
scalar rc_ltol_empty = _rc
gen double ev = exp(0.2*x1)
capture glm y x1 x2, family(poisson) irls exposure(ev) lnoffset(ev)
scalar rc_exp_lnoff = _rc
capture glm y x1 x2, family(poisson) irls offset(ev) lnoffset(ev)
scalar rc_off_lnoff = _rc
capture glm y x1 x2, family(poisson) irls lno(ev)
scalar rc_lno_abbrev = _rc
qui glm y x1 x2, family(poisson)
capture glm, ef
scalar rc_rep_ef = _rc
capture predict double p_err1, stdp noc
scalar rc_pred_stdp_noc = _rc
capture predict double p_err2, noc noc
scalar rc_pred_dup_noc = _rc
capture predict double p_err3, nooff nooff
scalar rc_pred_dup_nooff = _rc
capture predict double p_err4, ANSC
scalar rc_pred_upper_ansc = _rc
capture predict double p_err5, NOC
scalar rc_pred_upper_noc = _rc
regress y x1 x2
capture glm
scalar rc_rep_reg = _rc

* @OBSERVE
"#;
    run(
        &DiffCase::new("wave2c_m11_glm_errors_and_boundaries_parity", script)
            .require_scalars(counted(64, script_scalars(script)))
            .tolerances(1e-9, 1e-9),
    );
}

#[test]
fn wave2c_m11_glm_fail_closed_unit() {
    let mut s = StataSession::new(".");
    let setup = s
        .run_script(
            "clear all\nset seed 11104\nset obs 40\ngen double x1 = rnormal()\n\
             gen double y = floor(exp(0.5 + 0.3*x1 + 0.5*rnormal()) + runiform())",
        )
        .expect("setup runs");
    assert_eq!(setup.rc, 0);
    for cmd in [
        "glm y x1, family(nbinomial 1) link(nbinomial)",
        "glm y x1, family(nbinomial 1) irls vce(unbiased)",
        "glm y x1, family(poisson) irls vce(hac nw 2)",
        "glm y x1, family(poisson) irls disp(2)",
    ] {
        let err = s
            .eval(cmd)
            .expect_err(&format!("expected r(199) for `{cmd}`"));
        assert_eq!(err.rc(), 199, "`{cmd}` must fail closed r(199), got: {err}");
    }
    s.eval("qui glm y x1, family(poisson)").expect("fit runs");
    let err = s
        .eval("predict double p_da, deviance adjusted")
        .expect_err("expected r(199) for deviance adjusted");
    assert_eq!(err.rc(), 199);
}

#[test]
fn wave2c_m11_r2_fable_regressions_parity() {
    let _guard = engine_lock();
    let script = r#"
clear all
set seed 4242
set obs 300
generate double x1 = rnormal()
generate double x2 = runiform()
generate byte d = runiform() < .4
generate byte cl = 1 + mod(_n, 20)
generate double pw = 1 + 4 * runiform()
generate double yig = exp(.3 + .2 * x1 + .1 * d + .4 * rnormal())
generate double ygam = exp(.5 + .3 * x1 - .2 * x2 + .2 * d + .6 * rnormal())
generate int ynb = floor(1.5 * exp(.5 + .4 * x1 - .3 * x2 + .25 * d) * (-ln(runiform())))
generate byte ybin = runiform() < invlogit(-.2 + .7 * x1 - .5 * x2 + .4 * d)
generate double ygau = 1 + .5 * x1 - .7 * x2 + .3 * d + rnormal()
generate double exp_longvar = exp(0.2 * x2)
generate double off_longvar = 0.15 * x1

* === P1-1: [pw] + scale() across continuous (unscaled) vs discrete (scaled) families ===
glm ygau x1 x2 d [pw=pw], scale(x2)
scalar p11_gau_sx2_v11 = _se[x1]^2
scalar p11_gau_sx2_chi2 = e(chi2)
scalar p11_gau_sx2_phi = e(phi)

glm ygam x1 x2 d [pw=pw], family(gamma) link(log) scale(3)
scalar p11_gam_s3_v11 = _se[x1]^2
scalar p11_gam_s3_chi2 = e(chi2)

glm yig x1 x2 d [pw=pw], family(igaussian) link(log) vce(oim) scale(.5)
scalar p11_ig_s05_v11 = _se[x1]^2
scalar p11_ig_s05_chi2 = e(chi2)

glm ygau x1 x2 d [pw=pw], irls scale(dev)
scalar p11_gau_isd_v11 = _se[x1]^2

glm ynb x1 x2 d [pw=pw], family(poisson) scale(3)
scalar p11_poi_s3_v11 = _se[x1]^2
scalar p11_poi_s3_chi2 = e(chi2)

glm ynb x1 x2 d [pw=pw], family(nbinomial) vce(oim) scale(x2)
scalar p11_nb_sx2_v11 = _se[x1]^2
scalar p11_nb_sx2_chi2 = e(chi2)

glm ynb x1 x2 d [pw=pw], family(poisson) irls scale(3)
scalar p11_poi_is3_v11 = _se[x1]^2

* === P1-2: [pw] + vce(eim) across all 6 families ===
glm ynb x1 x2 d [pw=pw], family(poisson) vce(eim)
scalar p12_poi_v11 = _se[x1]^2
scalar p12_poi_chi2 = e(chi2)
scalar p12_poi_p = e(p)
scalar p12_poi_crit_ok = (`"`e(crittype)'"' == "log pseudolikelihood" & `"`e(vce)'"' == "eim" & `"`e(vcetype)'"' == "EIM")

glm ynb x1 x2 d [pw=pw], family(nbinomial) vce(eim)
scalar p12_nb_v11 = _se[x1]^2
scalar p12_nb_chi2 = e(chi2)
scalar p12_nb_p = e(p)
scalar p12_nb_crit_ok = (`"`e(crittype)'"' == "log pseudolikelihood")

glm ygau x1 x2 d [pw=pw], family(gaussian) vce(eim) scale(3)
scalar p12_gau_s3_v11 = _se[x1]^2
scalar p12_gau_s3_chi2 = e(chi2)

glm ygam x1 x2 d [pw=pw], family(gamma) link(log) vce(eim)
scalar p12_gam_chi2 = e(chi2)
scalar p12_gam_crit_ok = (`"`e(crittype)'"' == "log pseudolikelihood")

glm yig x1 x2 d [pw=pw], family(igaussian) link(log) vce(eim)
scalar p12_ig_chi2 = e(chi2)

glm ybin x1 x2 d [pw=pw], family(binomial) vce(eim)
scalar p12_bin_chi2 = e(chi2)

* === P1-3: glm, irls out-of-domain clamping & skipping ===
glm ynb x1 x2 d, family(poisson) link(identity) irls
scalar p13_pid_ic = e(ic)
scalar p13_pid_b1 = _b[x1]
scalar p13_pid_v11 = _se[x1]^2
scalar p13_pid_dev = e(deviance)
scalar p13_pid_devp = e(deviance_p)

glm ynb x1 x2 d, family(poisson) link(identity) irls vce(robust)
scalar p13_pid_rob_v11 = _se[x1]^2

glm ynb x1 x2 d, family(poisson) link(identity) irls vce(oim)
scalar p13_pid_oim_v11 = _se[x1]^2

glm ynb x1 x2 d, family(poisson) link(identity) irls vce(cluster cl)
scalar p13_pid_cl_v11 = _se[x1]^2

* === P1-4: glm, irls unstriped e(b)/e(V)/r(table) ===
glm ynb x1 x2 d, family(poisson) irls
local cfn_irls : colfullnames e(b)
scalar p14_irls_cfn_ok = ("`cfn_irls'" == "x1 x2 d _cons")
capture scalar _tmp1 = [ynb]_b[x1]
scalar p14_eq_b_rejected = (_rc != 0)
capture scalar _tmp2 = _b[ynb:x1]
scalar p14_rc_col_b = _rc
capture test [ynb]x1
scalar p14_test_eq_rejected = (_rc != 0)
test x1
scalar p14_test_chi2 = r(chi2)
estimates store m_irls1
glm ynb x1 x2 d, family(poisson)
local cfn_ml : colfullnames e(b)
scalar p14_ml_cfn_ok = ("`cfn_ml'" == "ynb:x1 ynb:x2 ynb:d ynb:_cons")
estimates store m_ml1
glm ynb x1 x2 d, family(nbinomial) irls
estimates store m_irls2
estimates table m_irls1 m_ml1
matrix et_im = r(coef)
scalar p14_et_im_rows = rowsof(et_im)
estimates table m_irls1 m_irls2
matrix et_ii = r(coef)
scalar p14_et_ii_rows = rowsof(et_ii)

* === P1-5: glm, irls exact iterate for e(V), e(deviance_p), e(ic) ===
glm ynb x1 x2 d, family(poisson) irls ltolerance(1e-3)
scalar p15_pl_ic = e(ic)
scalar p15_pl_v11 = _se[x1]^2
scalar p15_pl_dev = e(deviance)
scalar p15_pl_devp = e(deviance_p)

glm ynb x1 x2 d, family(poisson) irls ltolerance(1e-3) vce(oim)
scalar p15_pl_oim_v11 = _se[x1]^2

glm ynb x1 x2 d, family(poisson) irls ltolerance(1e-3) vce(robust)
scalar p15_pl_rob_v11 = _se[x1]^2

glm ynb x1 x2 d, family(poisson) irls ltolerance(1e-3) vce(opg)
scalar p15_pl_opg_v11 = _se[x1]^2

glm ygam x1 x2 d, family(gamma) irls
scalar p15_gam_ic = e(ic)
scalar p15_gam_b1 = _b[x1]
scalar p15_gam_v11 = _se[x1]^2
scalar p15_gam_devp = e(deviance_p)

glm ybin x1 x2 d, family(binomial) link(probit) irls
scalar p15_bp_ic = e(ic)
scalar p15_bp_v12 = el(e(V), 1, 2)
scalar p15_bp_devp = e(deviance_p)

glm ybin x1 x2 d, family(nbinomial) link(logit) irls
scalar p15_nbl_ic = e(ic)
scalar p15_nbl_v12 = el(e(V), 1, 2)
scalar p15_nbl_devp = e(deviance_p)

glm ygau x1 x2 d, family(gaussian) link(identity) irls iterate(0)
scalar p15_gid0_ic = e(ic)
scalar p15_gid0_b1 = _b[x1]

* === P2/P3 quick wins ===
* P2-1: set level 90
set level 90
glm ynb x1 x2 d, family(nbinomial)
matrix t90 = r(table)
scalar p21_lvl = r(level)
scalar p21_ll = t90[5,1]
scalar p21_ul = t90[6,1]
glm
matrix t90r = r(table)
scalar p21_rlvl = r(level)
scalar p21_rll = t90r[5,1]
set level 95

* P2-4: family(nbinomial) link(cloglog) on binary outcome
glm ybin x1 x2 d, family(nbinomial) link(cloglog)
scalar p24_ml_b1 = _b[x1]
scalar p24_ml_dev = e(deviance)
glm ybin x1 x2 d, family(nbinomial) link(cloglog) irls
scalar p24_ir_b1 = _b[x1]
scalar p24_ir_ic = e(ic)

* P2-5 & P3 errors
capture glm ynb x1 x2 d, family(poisson) irls ltolerance(1)
scalar p25_rc_ltol1 = _rc
capture glm ynb x1 x2 d, family(poisson) irls ltolerance(0.999)
scalar p25_rc_ltol999 = _rc
capture glm ynb x1 x2 d, family(poisson) irls technique(bfgs)
scalar p25_rc_tech = _rc
capture glm ynb x1 x2 d, family(poisson) irls tolerance(1e-5)
scalar p25_rc_tol = _rc
capture glm ynb x1 x2 d, family(poisson) irls nrtolerance(1e-5)
scalar p25_rc_nrtol = _rc
qui glm ynb x1 x2 d, family(poisson)
capture glm, nodisplay
scalar p3_rc_rep_nodisp = _rc

* P2-8: lnoffset/offset variable abbreviation
glm ynb x1 x2 d, family(poisson) irls lnoffset(exp_long)
scalar p28_lnoff_b1 = _b[x1]
scalar p28_lnoff_ok = (`"`e(offset)'"' == "ln(exp_longvar)")
glm ynb x1 x2 d, family(poisson) irls offset(off_long)
scalar p28_off_b1 = _b[x1]
scalar p28_off_ok = (`"`e(offset)'"' == "off_longvar")

* Binomial log non-convergence -> r(430) (P1-3)
clear
set seed 777
set obs 200
gen double x1 = rnormal()
gen byte ybin2 = (0.6 + 1.2 * x1 + rnormal() > 0)
capture glm ybin2 x1, family(binomial) link(log) irls
scalar p13_binlog_rc = _rc

* @OBSERVE
"#;
    // _tmp* only probe a return code.
    let mut keys = script_scalars(script);
    keys.retain(|k| !k.starts_with("scalar(_tmp"));
    run(
        &DiffCase::new("wave2c_m11_r2_fable_regressions_parity", script)
            .require_scalars(counted(82, keys))
            .tolerances(1e-5, 1e-5),
    );
}

#[test]
fn wave2c_m11_r3_fable_regressions_parity() {
    let _guard = engine_lock();
    let script = r#"
clear all
set seed 77001
set obs 400
generate double x1 = rnormal()
generate double x2 = runiform()
generate byte d = runiform() < .4
generate double pw = 1 + 4 * runiform()
forvalues k = 1/10 {
    generate double yl`k' = exp(.5 + .3 * x1 - .2 * x2 + .2 * d + .6 * rnormal())
}
generate int ynb = floor(1.5 * exp(.5 + .4 * x1 - .3 * x2 + .25 * d) * (-ln(runiform())))
generate int ntr = 2 + mod(_n, 6)
generate int ybin5 = min(5, max(0, floor(5 * invlogit(-.2 + .5 * x1 - .3 * x2 + .4 * d + .5 * rnormal()) + runiform())))
generate int ybinv = min(ntr, max(0, floor(ntr * invlogit(-.2 + .5 * x1 - .3 * x2 + .4 * d + .5 * rnormal()) + runiform())))
generate double yig = exp(.2 + .6 * x1 - .5 * x2 + .7 * rnormal())
generate double ygau = 1 + .5 * x1 - .7 * x2 + .3 * d + rnormal()
generate double long_off_var = 0.1 * x1
generate double long_exp_var = exp(0.1 * x1)
generate int long_ntr_var = ntr

* === Blocker 1: IRLS power links with negative eta ===
glm yl10 x1 x2 d, family(gamma) irls
scalar b1_gam_unw_ic = e(ic)
scalar b1_gam_unw_b1 = _b[x1]
scalar b1_gam_unw_dev = e(deviance)

glm yl10 x1 x2 d [pw=pw], family(gamma) irls
scalar b1_gam_pw_ic = e(ic)
scalar b1_gam_pw_b1 = _b[x1]
scalar b1_gam_pw_dev = e(deviance)
scalar b1_gam_pw_devp = e(deviance_p)
scalar b1_gam_pw_v11 = _se[x1]^2

glm ynb x1 x2 d, family(poisson) link(power -1) irls
scalar b1_pm1_ic = e(ic)
scalar b1_pm1_b1 = _b[x1]
scalar b1_pm1_dev = e(deviance)
scalar b1_pm1_devp = e(deviance_p)

glm ynb x1 x2 d, family(poisson) link(power 0.5) irls
scalar b1_p05_ic = e(ic)
scalar b1_p05_b1 = _b[x1]
scalar b1_p05_dev = e(deviance)
scalar b1_p05_devp = e(deviance_p)

glm ynb x1 x2 d, family(poisson) link(power -0.5) irls
scalar b1_pm05_ic = e(ic)
scalar b1_pm05_b1 = _b[x1]
scalar b1_pm05_dev = e(deviance)

glm ynb x1 x2 d, family(nbinomial) link(power 0.5) irls
scalar b1_nb05_ic = e(ic)
scalar b1_nb05_b1 = _b[x1]
scalar b1_nb05_dev = e(deviance)

glm yig x1 x2, family(igaussian) link(power -1) irls
scalar b1_igm1_ic = e(ic)
scalar b1_igm1_b1 = _b[x1]
scalar b1_igm1_dev = e(deviance)

glm ygau x1 x2 d, family(gaussian) link(power -1) irls
scalar b1_gm1_b1 = _b[x1]
scalar b1_gm1_dev = e(deviance)

glm ygau x1 x2 d, family(gaussian) link(power 0.5) irls
scalar b1_g05_b1 = _b[x1]
scalar b1_g05_dev = e(deviance)

glm ygau x1 x2 d, family(gaussian) link(log) irls
scalar b1_glg_ic = e(ic)
scalar b1_glg_b1 = _b[x1]
scalar b1_glg_dev = e(deviance)

* === Blocker 2: family(binomial N != 1) proportion scale (ML & IRLS + predict) ===
glm ybin5 x1 x2 d, family(binomial 5) link(identity)
scalar b2_b5_id_ml_b1 = _b[x1]
scalar b2_b5_id_ml_bc = _b[_cons]
scalar b2_b5_id_ml_ll = e(ll)
scalar b2_b5_id_ml_lf = (`"`e(linkf)'"' == "u/5")
predict double p_b5id_mu, mu
predict double p_b5id_xb, xb
predict double p_b5id_an, anscombe
scalar b2_b5_id_mu1 = p_b5id_mu[1]
scalar b2_b5_id_xb1 = p_b5id_xb[1]
scalar b2_b5_id_an1 = p_b5id_an[1]

glm ybin5 x1 x2 d, family(binomial 5) link(identity) irls
scalar b2_b5_id_ir_ic = e(ic)
scalar b2_b5_id_ir_b1 = _b[x1]
scalar b2_b5_id_ir_v11 = _se[x1]^2
scalar b2_b5_id_ir_devp = e(deviance_p)

glm ybinv x1 x2 d, family(binomial ntr) link(identity)
scalar b2_bv_id_ml_b1 = _b[x1]
scalar b2_bv_id_ml_lf = (`"`e(linkf)'"' == "u/ntr")
glm ybinv x1 x2 d, family(binomial ntr) link(identity) irls
scalar b2_bv_id_ir_ic = e(ic)
scalar b2_bv_id_ir_b1 = _b[x1]
scalar b2_bv_id_ir_v11 = _se[x1]^2

glm ybin5 x1 x2 d, family(binomial 5) link(log)
scalar b2_b5_lg_ml_b1 = _b[x1]
scalar b2_b5_lg_ml_bc = _b[_cons]
scalar b2_b5_lg_ml_lf = (`"`e(linkf)'"' == "ln(u/5)")
glm ybin5 x1 x2 d, family(binomial 5) link(log) irls
scalar b2_b5_lg_ir_ic = e(ic)
scalar b2_b5_lg_ir_b1 = _b[x1]
scalar b2_b5_lg_ir_bc = _b[_cons]
scalar b2_b5_lg_ir_v11 = _se[x1]^2

glm ybinv x1 x2 d, family(binomial ntr) link(log)
scalar b2_bv_lg_ml_b1 = _b[x1]
scalar b2_bv_lg_ml_lf = (`"`e(linkf)'"' == "ln(u/ntr)")
glm ybinv x1 x2 d, family(binomial ntr) link(log) irls
scalar b2_bv_lg_ir_ic = e(ic)
scalar b2_bv_lg_ir_b1 = _b[x1]
scalar b2_bv_lg_ir_v11 = _se[x1]^2

glm ybin5 x1 x2 d, family(binomial 5) link(power 0.5)
scalar b2_b5_p05_ml_b1 = _b[x1]
scalar b2_b5_p05_ml_lf = (`"`e(linkf)'"' == "(u/5)^(0.5)")
glm ybin5 x1 x2 d, family(binomial 5) link(power 0.5) irls
scalar b2_b5_p05_ir_ic = e(ic)
scalar b2_b5_p05_ir_b1 = _b[x1]
scalar b2_b5_p05_ir_v11 = _se[x1]^2

glm ybinv x1 x2 d, family(binomial ntr) link(power 0.5) irls
scalar b2_bv_p05_ir_ic = e(ic)
scalar b2_bv_p05_ir_b1 = _b[x1]
scalar b2_bv_p05_ir_lf = (`"`e(linkf)'"' == "(u/ntr)^(0.5)")

glm ybin5 x1 x2 d, family(binomial 5) link(power -1) irls
scalar b2_b5_pm1_ir_ic = e(ic)
scalar b2_b5_pm1_ir_b1 = _b[x1]
scalar b2_b5_pm1_ir_lf = (`"`e(linkf)'"' == "5/u")

* === Blocker 3 + ML/IRLS option grammar, ltolerance, replay, predict adjusted ===
capture glm ynb x1 x2 d, family(poisson) nonrtolerance(3)
scalar b3_rc_nonrtol3 = _rc
capture glm ynb x1 x2 d, family(poisson) gradient(3)
scalar b3_rc_grad3 = _rc
capture glm ynb x1 x2 d, family(poisson) tolerance(abc)
scalar b3_rc_tolabc = _rc
capture glm ynb x1 x2 d, family(poisson) technique(junk)
scalar b3_rc_techjunk = _rc
capture glm ynb x1 x2 d, family(poisson) nonrtol showtol dif grad hess gtol(1e-5) tech(bfgs) tr
scalar b3_rc_ml_valid = _rc
capture glm ynb x1 x2 d, family(poisson) shownrtolerance qtol(1e-5)
scalar b3_rc_ml_valid2 = _rc
capture glm ynb x1 x2 d, family(poisson) irls nonrtol
scalar b3_rc_ir_nonrtol = _rc
capture glm ynb x1 x2 d, family(poisson) irls dif
scalar b3_rc_ir_dif = _rc
capture glm ynb x1 x2 d, family(poisson) irls grad
scalar b3_rc_ir_grad = _rc
capture glm ynb x1 x2 d, family(poisson) irls gtol(1e-5)
scalar b3_rc_ir_gtol = _rc
capture glm ynb x1 x2 d, family(poisson) irls tr
scalar b3_rc_ir_tr = _rc
capture glm ynb x1 x2 d, family(poisson) irls tra
scalar b3_rc_ir_tra = _rc
capture glm ynb x1 x2 d, family(poisson) irls ltolerance(-0.5)
scalar b3_rc_ltol_m05 = _rc
capture glm ynb x1 x2 d, family(poisson) irls ltolerance(-2)
scalar b3_rc_ltol_m2 = _rc
capture glm ynb x1 x2 d, family(poisson) irls ltolerance(-1)
scalar b3_rc_ltol_m1 = _rc

qui glm ynb x1 x2 d, family(poisson)
capture glm, nocoef
scalar b3_rc_rep_nocoef = _rc
capture glm, nolog
scalar b3_rc_rep_nolog = _rc
capture predict double p_adj1, mu adjusted
scalar b3_rc_pred_mu_adj = _rc
capture predict double p_adj2, pearson adjusted
scalar b3_rc_pred_pea_adj = _rc
capture predict double p_adj3, anscombe adjusted
scalar b3_rc_pred_ans_adj = _rc

* === Quick wins: IRLS robust/OPG n_valid on skipped rows + wildcard offset/exposure/binomial ===
glm yig x1 x2, family(igaussian) irls vce(robust)
scalar qw_ig_rob_v11 = _se[x1]^2
glm yig x1 x2, family(igaussian) irls vce(opg)
scalar qw_ig_opg_v11 = _se[x1]^2

glm ynb x1 x2 d, family(poisson) offset(long_off*)
scalar qw_wc_off_ok = (`"`e(offset)'"' == "long_off_var")
glm ynb x1 x2 d, family(poisson) lnoffset(long_exp*)
scalar qw_wc_lnoff_ok = (`"`e(offset)'"' == "ln(long_exp_var)")
glm ybinv x1 x2 d, family(binomial long_ntr*)
scalar qw_wc_bin_ok = (`"`e(m)'"' == "long_ntr_var")

* @OBSERVE
"#;
    run(
        &DiffCase::new("wave2c_m11_r3_fable_regressions_parity", script)
            .require_scalars(counted(96, script_scalars(script)))
            .tolerances(1e-5, 1e-5),
    );
}

#[test]
fn wave2c_m11_r4_fable_regressions_parity() {
    let _guard = engine_lock();
    let script = r#"
clear all
set seed 77001
set obs 400
generate double x1 = rnormal()
generate double x2 = runiform()
generate byte d = runiform() < .4
generate byte cl = 1 + mod(_n - 1, 20)
generate double pw = 1 + 4 * runiform()
generate int fw = 1 + mod(_n, 3)
generate int ntr = 3 + mod(_n, 5)
generate int ybin5 = min(5, max(0, floor(5 * invlogit(-0.1 + 0.3*x1 - 0.2*x2 + 0.15*d + 0.2*rnormal()))))
generate int ybinv = min(ntr, max(0, floor(ntr * invlogit(-0.1 + 0.3*x1 - 0.2*x2 + 0.15*d + 0.2*rnormal()))))
generate int ybin2 = min(ntr - 1, max(1, round(ntr * (0.5 + 0.08*x1 - 0.05*x2 + 0.05*d))))
generate int ynb = max(0, floor(exp(0.5 + 0.3*x1 - 0.2*x2 + 0.2*d + 0.4*rnormal())))
generate int ynb_gt2 = max(0, floor(exp(1.2 + 0.3*x1 - 0.1*x2)))
generate double yneg = -exp(0.2 + 0.3*x1 + 0.2*rnormal())
generate double ygt1 = 3 + 0.2*x1
generate double y_above = -1
replace y_above = 1.5 in 1
generate double y_below = -1
replace y_below = 0.8 in 1
generate double yg_zero = 0
generate double mpos = 1.0
matrix b0 = (0, 0, 0, 0)

* === Finding 1 + #11: Gaussian domain checks & safe Probit link ===
capture glm yneg x1 x2 d, family(gaussian) link(log)
scalar f1_yneg_log_ml = _rc
capture glm yneg x1 x2 d, family(gaussian) link(log) irls
scalar f1_yneg_log_ir = _rc
capture glm yneg x1 x2 d, family(gaussian) link(power 0.5)
scalar f1_yneg_p05_ml = _rc
capture glm yneg x1 x2 d, family(gaussian) link(power 0.5) irls
scalar f1_yneg_p05_ir = _rc
capture glm yneg x1 x2 d, family(gaussian) link(logit)
scalar f1_yneg_lgt_ml = _rc
capture glm yneg x1 x2 d, family(gaussian) link(logit) irls
scalar f1_yneg_lgt_ir = _rc
capture glm yneg x1 x2 d, family(gaussian) link(probit)
scalar f1_yneg_prb_ml = _rc
capture glm yneg x1 x2 d, family(gaussian) link(probit) irls
scalar f1_yneg_prb_ir = _rc
capture glm yneg x1 x2 d, family(gaussian) link(cloglog)
scalar f1_yneg_cll_ml = _rc
capture glm yneg x1 x2 d, family(gaussian) link(cloglog) irls
scalar f1_yneg_cll_ir = _rc

glm yneg x1 x2 d, family(gaussian) link(power -1)
scalar f1_yneg_pm1_ml_b1 = _b[x1]
scalar f1_yneg_pm1_ml_se1 = _se[x1]
scalar f1_yneg_pm1_ml_dev = e(deviance)
glm yneg x1 x2 d, family(gaussian) link(power -1) irls
scalar f1_yneg_pm1_ir_b1 = _b[x1]
scalar f1_yneg_pm1_ir_dev = e(deviance)

glm yneg x1 x2 d, family(gaussian) link(log) mu(mpos)
scalar f1_yneg_mupos_dev = e(deviance)
glm yneg x1 x2 d, family(gaussian) link(log) from(b0, copy)
scalar f1_yneg_from_dev = e(deviance)

capture glm ygt1 x1 x2 d, family(gaussian) link(logit)
scalar f1_ygt1_lgt_ml = _rc
capture glm ygt1 x1 x2 d, family(gaussian) link(probit)
scalar f1_ygt1_prb_ml = _rc
capture glm ygt1 x1 x2 d, family(gaussian) link(cloglog)
scalar f1_ygt1_cll_ml = _rc

glm y_above x1 x2 d, family(gaussian) link(log)
scalar f1_yabove_dev = e(deviance)
capture glm y_below x1 x2 d, family(gaussian) link(log)
scalar f1_ybelow_ml = _rc
capture glm y_below x1 x2 d, family(gaussian) link(log) irls
scalar f1_ybelow_ir = _rc

capture glm yg_zero x1 x2 d, family(gaussian) link(log)
scalar f1_yzero_glog_ml = _rc
capture glm yg_zero x1 x2 d, family(gaussian) link(log) irls
scalar f1_yzero_glog_ir = _rc
capture glm yneg x1 x2 d, family(gaussian) link(identity)
scalar f1_yneg_gid_ml = _rc
capture glm yneg x1 x2 d, family(gaussian) link(identity) irls
scalar f1_yneg_gid_ir = _rc
capture glm yg_zero x1 x2 d, family(poisson)
scalar f1_yzero_pois_ml = _rc
capture glm yg_zero x1 x2 d, family(poisson) irls
scalar f1_yzero_pois_ir = _rc
capture glm ynb_gt2 x1 x2 d, family(poisson) link(logit)
scalar f1_pois_lgt_ml = _rc
capture glm ynb_gt2 x1 x2 d, family(poisson) link(logit) irls
scalar f1_pois_lgt_ir = _rc

* === Finding 2: family(binomial N) + link(power a) OIM VCE & chi2 parity ===
glm ybin5 x1 x2 d, family(binomial 5) link(power 0.5)
scalar f2_b5_p05_b1 = _b[x1]
scalar f2_b5_p05_se1 = _se[x1]
scalar f2_b5_p05_chi2 = e(chi2)
glm ybin5 x1 x2 d, family(binomial 5) link(power 0.5) vce(eim)
scalar f2_b5_p05_eim_se1 = _se[x1]
scalar f2_b5_p05_eim_chi2 = e(chi2)
glm ybin5 x1 x2 d, family(binomial 5) link(power 0.5) vce(robust)
scalar f2_b5_p05_rob_se1 = _se[x1]
scalar f2_b5_p05_rob_chi2 = e(chi2)
glm ybin5 x1 x2 d, family(binomial 5) link(power 0.5) vce(cluster cl)
scalar f2_b5_p05_cl_se1 = _se[x1]
scalar f2_b5_p05_cl_chi2 = e(chi2)
glm ybin5 x1 x2 d, family(binomial 5) link(power 0.5) vce(opg)
scalar f2_b5_p05_opg_se1 = _se[x1]
scalar f2_b5_p05_opg_chi2 = e(chi2)
glm ybin5 x1 x2 d, family(binomial 5) link(power 0.5) irls vce(oim)
scalar f2_b5_p05_iroim_b1 = _b[x1]
scalar f2_b5_p05_iroim_se1 = _se[x1]

glm ybinv x1 x2 d, family(binomial ntr) link(power 0.5)
scalar f2_bv_p05_b1 = _b[x1]
scalar f2_bv_p05_se1 = _se[x1]
scalar f2_bv_p05_chi2 = e(chi2)
glm ybinv x1 x2 d, family(binomial ntr) link(power 0.5) vce(robust)
scalar f2_bv_p05_rob_se1 = _se[x1]
scalar f2_bv_p05_rob_chi2 = e(chi2)
glm ybinv x1 x2 d, family(binomial ntr) link(power 0.5) vce(cluster cl)
scalar f2_bv_p05_cl_se1 = _se[x1]
glm ybinv x1 x2 d [fw=fw], family(binomial ntr) link(power 0.5)
scalar f2_bv_p05_fw_b1 = _b[x1]
scalar f2_bv_p05_fw_se1 = _se[x1]
glm ybinv x1 x2 d [pw=pw], family(binomial ntr) link(power 0.5)
scalar f2_bv_p05_pw_b1 = _b[x1]
scalar f2_bv_p05_pw_se1 = _se[x1]
glm ybinv x1 x2 d, family(binomial ntr) link(power 0.5) irls vce(oim)
scalar f2_bv_p05_iroim_se1 = _se[x1]

glm ybinv x1 x2 d, family(binomial ntr) link(power 0.25)
scalar f2_bv_p25_se1 = _se[x1]
scalar f2_bv_p25_chi2 = e(chi2)
glm ybinv x1 x2 d, family(binomial ntr) link(power 0.25) irls vce(oim)
scalar f2_bv_p25_iroim_se1 = _se[x1]

glm ybinv x1 x2 d, family(binomial ntr) link(power -0.5)
scalar f2_bv_pm05_se1 = _se[x1]
scalar f2_bv_pm05_chi2 = e(chi2)
glm ybinv x1 x2 d, family(binomial ntr) link(power -0.5) tol(1e-10) ltol(1e-10) nrtol(1e-10)
scalar f2_bv_pm05_t_se1 = _se[x1]
scalar f2_bv_pm05_t_chi2 = e(chi2)
glm ybinv x1 x2 d, family(binomial ntr) link(power -0.5) vce(robust)
scalar f2_bv_pm05_rob_se1 = _se[x1]
glm ybinv x1 x2 d, family(binomial ntr) link(power -0.5) irls vce(oim)
scalar f2_bv_pm05_iroim_se1 = _se[x1]

glm ybinv x1 x2 d, family(binomial ntr) link(power 0.75)
scalar f2_bv_p75_se1 = _se[x1]
scalar f2_bv_p75_chi2 = e(chi2)

glm ybin2 x1 x2 d, family(binomial ntr) link(power 1.5)
scalar f2_bv_p15_se1 = _se[x1]
glm ybin2 x1 x2 d, family(binomial ntr) link(power 2)
scalar f2_bv_p2_se1 = _se[x1]
glm ybin2 x1 x2 d, family(binomial ntr) link(power -1.5)
scalar f2_bv_pm15_se1 = _se[x1]

* Control links (glim_l09 power -1 and glim_l10 power -2: NO m^(-a) scaling)
glm ybin2 x1 x2 d, family(binomial ntr) link(power -1)
scalar f2_bv_pm1_b1 = _b[x1]
scalar f2_bv_pm1_se1 = _se[x1]
glm ybin2 x1 x2 d, family(binomial ntr) link(power -1) vce(robust)
scalar f2_bv_pm1_rob_se1 = _se[x1]
glm ybin2 x1 x2 d, family(binomial ntr) link(power -1) irls vce(oim)
scalar f2_bv_pm1_iroim_se1 = _se[x1]

glm ybin2 x1 x2 d, family(binomial ntr) link(power -2)
scalar f2_bv_pm2_b1 = _b[x1]
scalar f2_bv_pm2_se1 = _se[x1]
glm ybin2 x1 x2 d, family(binomial ntr) link(power -2) vce(robust)
scalar f2_bv_pm2_rob_se1 = _se[x1]
glm ybin2 x1 x2 d, family(binomial ntr) link(power -2) irls vce(oim)
scalar f2_bv_pm2_iroim_se1 = _se[x1]

* === Finding 3 + #7: Option validators (D-exponents, technique, repeats, -1 sentinels, nbml) ===
capture glm ynb x1 x2 d, family(poisson) tolerance(1d-3)
scalar f3_tol_d_ml = _rc
capture glm ynb x1 x2 d, family(poisson) nrtolerance(1d-3)
scalar f3_nrtol_d_ml = _rc
capture glm ynb x1 x2 d, family(poisson) ltolerance(1d-3)
scalar f3_ltol_d_ml = _rc
capture glm ynb x1 x2 d, family(poisson) irls ltolerance(1D-3)
scalar f3_ltol_D_ir = _rc
capture glm ynb x1 x2 d, family(poisson) gtolerance(1d-3)
scalar f3_gtol_d_ml = _rc
capture glm ynb x1 x2 d, family(poisson) qtolerance(1d-3)
scalar f3_qtol_d_ml = _rc

capture glm ynb x1 x2 d, family(poisson) technique(nr 0)
scalar f3_tech_nr0_ml = _rc
capture glm ynb x1 x2 d, family(poisson) technique(NR)
scalar f3_tech_NR_ml = _rc
capture glm ynb x1 x2 d, family(poisson) technique(BFGS 5 NR 0)
scalar f3_tech_mix_ml = _rc
capture glm ynb x1 x2 d, family(poisson) irls technique(nr 0)
scalar f3_tech_nr0_ir = _rc
capture glm ynb x1 x2 d, family(poisson) technique(nr -1)
scalar f3_tech_neg_ml = _rc
capture glm ynb x1 x2 d, family(poisson) irls technique(nr -1)
scalar f3_tech_neg_ir = _rc
capture glm ynb x1 x2 d, family(poisson) technique()
scalar f3_tech_emp_ml = _rc
capture glm ynb x1 x2 d, family(poisson) irls technique()
scalar f3_tech_emp_ir = _rc
capture glm ynb x1 x2 d, family(poisson) technique(nr) technique(bfgs)
scalar f3_tech_dup_ml = _rc

capture glm ynb x1 x2 d, family(poisson) ltolerance(1e-4) ltolerance(1e-5)
scalar f3_ltol_dup_ml = _rc
capture glm ynb x1 x2 d, family(poisson) irls ltolerance(1e-4) ltolerance(1e-5)
scalar f3_ltol_dup_ir = _rc
capture glm ynb x1 x2 d, family(poisson) iterate(50) iterate(60)
scalar f3_iter_dup_ml = _rc
capture glm ynb x1 x2 d, family(poisson) irls iterate(50) iterate(60)
scalar f3_iter_dup_ir = _rc
capture glm ynb x1 x2 d, family(poisson) tolerance(1e-4) tolerance(1e-5)
scalar f3_tol_dup_ml = _rc
capture glm ynb x1 x2 d, family(poisson) gtolerance(1e-4) gtolerance(1e-5)
scalar f3_gtol_dup_ml = _rc

capture glm ynb x1 x2 d, family(poisson) irls tolerance(-1) nrtolerance(-1) gtolerance(-1) qtolerance(-1)
scalar f3_sent_m1_ir = _rc
capture glm ynb x1 x2 d, family(poisson) tolerance(-0.5)
scalar f3_tol_neg_ml = _rc
capture glm ynb x1 x2 d, family(poisson) irls tolerance(-0.5)
scalar f3_tol_neg_ir = _rc
capture glm ynb x1 x2 d, family(poisson) gtolerance(-0.5)
scalar f3_gtol_neg_ml = _rc
capture glm ynb x1 x2 d, family(poisson) qtolerance(-0.5)
scalar f3_qtol_neg_ml = _rc

capture glm ynb x1 x2 d, family(nbinomial ml) showtol
scalar f3_nbml_showtol = _rc
capture glm ynb x1 x2 d, family(nbinomial ml) qtol(1e-5)
scalar f3_nbml_qtol = _rc
capture glm ynb x1 x2 d, family(nbinomial ml) qtol(-1)
scalar f3_nbml_qtol_m1 = _rc
capture glm ynb x1 x2 d, family(nbinomial ml) tol(1e-5)
scalar f3_nbml_tol = _rc

* === Finding 4 + #8: predict out-of-domain residuals & adjusted ordering ===
generate int y_p0 = max(0, floor(exp(0.5 + 0.8*x1 - 0.5*x2 + 0.3*d)))
replace y_p0 = 0 if x1 > 1.8
glm y_p0 x1 x2 d, family(poisson) link(power -1) irls
predict double p4_mu, mu
predict double p4_res, response
predict double p4_pea, pearson
predict double p4_dev, deviance
predict double p4_ans, anscombe
qui count if !missing(p4_mu)
scalar f4_pm1_mu_nm = r(N)
qui count if !missing(p4_res)
scalar f4_pm1_res_nm = r(N)
qui count if !missing(p4_pea)
scalar f4_pm1_pea_nm = r(N)
qui count if !missing(p4_dev)
scalar f4_pm1_dev_nm = r(N)
qui count if !missing(p4_ans)
scalar f4_pm1_ans_nm = r(N)
qui sum p4_dev
scalar f4_pm1_dev_min = r(min)
scalar f4_pm1_dev_max = r(max)

* #8: unimplemented stats + adjusted -> r(198)
capture predict double p8_1, working adjusted
scalar f8_wrk_adj = _rc
capture predict double p8_2, score adjusted
scalar f8_scr_adj = _rc
capture predict double p8_3, hat adjusted
scalar f8_hat_adj = _rc
capture predict double p8_4, cooksd adjusted
scalar f8_ckd_adj = _rc
capture predict double p8_5, likelihood adjusted
scalar f8_lik_adj = _rc

* Out-of-sample predict across all 5 non-Gaussian families with out-of-domain mu & y
clear
set seed 77001
set obs 205
generate byte in_tr = (_n <= 200)
generate double x1 = rnormal() if in_tr
generate double x2 = runiform() if in_tr
replace x1 = -100 in 201/202
replace x1 = 100 in 203/204
replace x1 = 0 in 205
replace x2 = 0 in 201/205
generate int y_p = floor(exp(1 + 0.3*x1 - 0.1*x2)) if in_tr
replace y_p = 0 in 201
replace y_p = 3 in 202
replace y_p = 0 in 203
replace y_p = 3 in 204
replace y_p = -1 in 205
generate double y_g = exp(1 + 0.3*x1 - 0.1*x2) if in_tr
replace y_g = 2 in 201
replace y_g = 0 in 202
replace y_g = 2 in 203
replace y_g = -1 in 204
replace y_g = 2 in 205
generate int y_b = min(5, max(0, round(5 * (0.5 + 0.1*x1)))) if in_tr
replace y_b = 0 in 201
replace y_b = 2 in 202
replace y_b = 5 in 203
replace y_b = 2 in 204
replace y_b = 6 in 205

qui glm y_p x1 x2 if in_tr, family(poisson) link(identity)
predict double op_pea, pearson
predict double op_dev, deviance
scalar f4_op_pea201_m = missing(op_pea[201])
scalar f4_op_pea205 = op_pea[205]
scalar f4_op_dev201_m = missing(op_dev[201])
scalar f4_op_dev202_m = missing(op_dev[202])
scalar f4_op_dev205_m = missing(op_dev[205])

qui glm y_g x1 x2 if in_tr, family(gamma) link(identity)
predict double og_pea, pearson
predict double og_dev, deviance
scalar f4_og_pea201 = og_pea[201]
scalar f4_og_dev201_m = missing(og_dev[201])
scalar f4_og_dev204_m = missing(og_dev[204])

qui glm y_g x1 x2 if in_tr, family(igaussian) link(identity)
predict double oig_pea, pearson
predict double oig_dev, deviance
scalar f4_oig_pea201_m = missing(oig_pea[201])
scalar f4_oig_dev201 = oig_dev[201]
scalar f4_oig_dev202_m = missing(oig_dev[202])
scalar f4_oig_dev204_m = missing(oig_dev[204])

qui glm y_p x1 x2 if in_tr, family(nbinomial 1) link(identity)
predict double onb_pea, pearson
predict double onb_dev, deviance
scalar f4_onb_pea201 = onb_pea[201]
scalar f4_onb_dev201_m = missing(onb_dev[201])
scalar f4_onb_dev205_m = missing(onb_dev[205])

qui glm y_b x1 x2 if in_tr, family(binomial 5) link(identity)
predict double ob_pea, pearson
predict double ob_dev, deviance
scalar f4_ob_pea201_m = missing(ob_pea[201])
scalar f4_ob_pea203_m = missing(ob_pea[203])
scalar f4_ob_dev201_m = missing(ob_dev[201])
scalar f4_ob_dev203_m = missing(ob_dev[203])
scalar f4_ob_dev205 = ob_dev[205]

* @OBSERVE
"#;
    run(
        &DiffCase::new("wave2c_m11_r4_fable_regressions_parity", script)
            .require_scalars(counted(139, script_scalars(script)))
            .tolerances(1e-5, 5e-5),
    );
}

#[test]
fn wave2c_m11_r5_carbon_regressions_parity() {
    let _guard = engine_lock();
    let script = r#"
clear all
set obs 100
gen double x1 = sin(_n * 0.7)
gen double x2 = cos(_n * 1.1)
gen double y_mix = cond(_n <= 40, -0.3, 1.8 + 0.3 * x1)
gen double y_above = -1
replace y_above = 1.5 in 1
gen double y_above5 = -1
replace y_above5 = 1.5 in 1/5
gen double ygt1 = 2.5 + 0.3 * x1
gen double yneg = -2.0 + 0.3 * x1
gen double y_01 = 0.5 + 0.2 * x1
gen double mpos = 0.5
matrix bf_mix = (1.588383, 0, 2.643022)

* === P1-1: Gaussian domain checks, Probit saturation, and constant-only WLS start ===
capture glm y_mix x1 x2, family(gaussian) link(power 2)
scalar p11_mix_p2 = _rc
capture glm y_mix x1 x2, family(gaussian) link(power 4)
scalar p11_mix_p4 = _rc
capture glm y_mix x1 x2, family(gaussian) link(power -4)
scalar p11_mix_pm4 = _rc
capture glm y_mix x1 x2, family(gaussian) link(power 3)
scalar p11_mix_p3 = _rc
capture glm y_above x1 x2, family(gaussian) link(probit)
scalar p11_abv_prb = _rc
capture glm y_above5 x1 x2, family(gaussian) link(probit)
scalar p11_abv5_prb = _rc
capture glm ygt1 x1 x2, family(gaussian) link(probit) mu(mpos)
scalar p11_gt1_prb_mu = _rc
capture glm ygt1 x1 x2, family(gaussian) link(power -2) mu(mpos)
scalar p11_gt1_pm2_mu = _rc
capture glm yneg x1 x2, family(gaussian) link(power 2) mu(mpos)
scalar p11_neg_p2_mu = _rc

glm y_mix x1 x2, family(gaussian) link(probit) iterate(0)
scalar p11_mix_prb0_bc = _b[_cons]
scalar p11_mix_prb0_dev = e(deviance)

glm y_mix x1 x2, family(gaussian) link(probit) from(bf_mix, copy)
scalar p11_mix_prbf_b1 = _b[x1]
scalar p11_mix_prbf_bc = _b[_cons]
scalar p11_mix_prbf_se1 = _se[x1]
scalar p11_mix_prbf_dev = e(deviance)

glm y_above x1 x2, family(gaussian) link(power 0.5) iterate(0)
scalar p11_abv_p050_bc = _b[_cons]
scalar p11_abv_p050_dev = e(deviance)
capture glm y_above x1 x2, family(gaussian) link(power 0.5)
scalar p11_abv_p05_rc = _rc
capture glm y_above5 x1 x2, family(gaussian) link(power 0.5)
scalar p11_abv5_p05_rc = _rc

glm y_01 x1 x2, family(gaussian) link(probit)
scalar p11_y01_prb_b1 = _b[x1]
scalar p11_y01_prb_se1 = _se[x1]
glm y_01 x1 x2, family(gaussian) link(power 2)
scalar p11_y01_p2_b1 = _b[x1]
scalar p11_y01_p2_se1 = _se[x1]
glm ygt1 x1 x2, family(gaussian) link(power -2)
scalar p11_gt1_pm2_b1 = _b[x1]
scalar p11_gt1_pm2_se1 = _se[x1]

* === P1-2: Indefinite H_oim (binomial 20, power -1.5) -> Stata invsym & r(507) ===
clear
set obs 200
gen double x1 = 0.4 * sin(_n * 0.7)
gen double x2 = 0.4 * cos(_n * 1.1)
gen int yb20 = min(18, max(2, round(20 * (0.5 + 0.12*x1 - 0.10*x2 + 0.12*sin(_n*2.3)))))
gen byte cl = 1 + mod(_n, 20)

glm yb20 x1 x2, family(binomial 20) link(power -1.5)
matrix V_oim = e(V)
scalar p12_oim_b1 = _b[x1]
scalar p12_oim_rank = e(rank)
scalar p12_oim_dfm = e(df_m)
scalar p12_oim_df = e(df)
scalar p12_oim_chi2m = missing(e(chi2))
scalar p12_oim_aic = e(aic)
scalar p12_oim_bic = e(bic)
scalar p12_oim_v11 = V_oim[1,1]
scalar p12_oim_v22 = V_oim[2,2]
scalar p12_oim_v33 = V_oim[3,3]

glm yb20 x1 x2, family(binomial 20) link(power -1.5) vce(robust)
matrix V_rob = e(V)
scalar p12_rob_rank = e(rank)
scalar p12_rob_dfm = e(df_m)
scalar p12_rob_chi2m = missing(e(chi2))
scalar p12_rob_se1 = _se[x1]
scalar p12_rob_se2 = _se[x2]
scalar p12_rob_v33 = V_rob[3,3]

glm yb20 x1 x2, family(binomial 20) link(power -1.5) vce(cluster cl)
matrix V_cl = e(V)
scalar p12_cl_rank = e(rank)
scalar p12_cl_chi2m = missing(e(chi2))
scalar p12_cl_v11 = V_cl[1,1]
scalar p12_cl_v22 = V_cl[2,2]
scalar p12_cl_v33 = V_cl[3,3]

glm yb20 x1 x2, family(binomial 20) link(power -1.5) vce(eim)
scalar p12_eim_rank = e(rank)
scalar p12_eim_dfm = e(df_m)
scalar p12_eim_df = e(df)
scalar p12_eim_chi2m = missing(e(chi2))
scalar p12_eim_se1 = _se[x1]
scalar p12_eim_se2 = _se[x2]

glm yb20 x1 x2, family(binomial 20) link(power -1.5) vce(opg)
scalar p12_opg_rank = e(rank)
scalar p12_opg_df = e(df)
scalar p12_opg_chi2m = missing(e(chi2))
scalar p12_opg_se1 = _se[x1]

capture glm yb20 x1 x2, family(binomial 20) link(power -1.5) irls vce(oim)
scalar p12_irls_oim_rc = _rc

* === P1-3 + P2-2: predict deviance & anscombe support boundaries ===
clear
set obs 16
gen byte in_tr = (_n <= 8)
gen double x1 = 1 + 0.2 * mod(_n, 3) if in_tr
gen int yp = 1 + mod(_n, 4) if in_tr
gen double yg = 1 + mod(_n, 4) if in_tr
gen int yb5 = 1 + mod(_n, 4) if in_tr

qui glm yp x1 if in_tr, family(poisson) link(identity) noconstant
replace x1 = 0 in 9
replace yp = 0 in 9
qui predict double pd, deviance
qui predict double pa, anscombe
scalar p13_poi_00_dev = pd[9]
scalar p13_poi_00_ansm = missing(pa[9])

qui glm yp x1 if in_tr, family(nbinomial 1) link(identity) noconstant
replace x1 = 0 in 9
qui predict double nbd, deviance
scalar p13_nb_00_dev = nbd[9]

qui glm yb5 x1 if in_tr, family(binomial 5) link(identity) noconstant
scalar bb = _b[x1]
replace x1 = 0 in 9
replace yb5 = 0 in 9
replace x1 = 1.0/bb in 10
replace yb5 = 5 in 10
replace x1 = 0.5/bb in 11
replace yb5 = -1 in 11
replace x1 = -0.5/bb in 12
replace yb5 = -1 in 12
replace x1 = 1.0/bb in 16
replace yb5 = 6 in 16
qui predict double bd, deviance
scalar p13_bn5_00_dev = bd[9]
scalar p13_bn5_55_ok = (!missing(bd[10]) & abs(bd[10]) < 1e-6)
scalar p13_bn5_m1p_m = missing(bd[11])
scalar p13_bn5_m1m_dev = bd[12]
scalar p13_bn5_65_dev = bd[16]

qui glm yg x1 if in_tr, family(gamma) link(identity) noconstant
scalar bg = _b[x1]
replace x1 = 0 in 9
replace yg = 0 in 9
replace x1 = -2.5/bg in 12
replace yg = -1 in 12
replace x1 = 2.5/bg in 13
replace yg = 0 in 13
qui predict double gd, deviance
qui predict double ga, anscombe
scalar p22_gam_00_m = missing(gd[9])
scalar p22_gam_m1m_dev = gd[12]
scalar p22_gam_0p_devm = missing(gd[13])
scalar p22_gam_0p_ans = ga[13]

* === P2-1 + P3-1: Option validator edge cases ===
clear
set seed 77001
set obs 200
gen double x1 = rnormal()
gen int ynb = max(0, floor(exp(0.5 + 0.3*x1 + 0.4*rnormal())))
capture glm ynb x1, family(nbinomial ml) ltolerance(1e-4) ltolerance(1e-5)
scalar p21_nbml_ltol_dup = _rc
capture glm ynb x1, family(nbinomial ml) iterate(50) iterate(60)
scalar p21_nbml_iter_dup = _rc
capture glm ynb x1, family(nbinomial ml) qtol(-0.5)
scalar p31_nbml_qtol_neg = _rc
capture glm ynb x1, family(nbinomial ml) gtol(-0.5)
scalar p31_nbml_gtol_neg = _rc
capture glm ynb x1, family(nbinomial ml) tol(-0.5)
scalar p31_nbml_tol_neg = _rc
capture glm ynb x1, family(nbinomial ml) nrtol(-0.5)
scalar p31_nbml_nrtol_neg = _rc
capture glm ynb x1, family(poisson) technique(0)
scalar p31_tech_0 = _rc
capture glm ynb x1, family(poisson) technique(nr 5 10)
scalar p31_tech_510 = _rc
capture glm ynb x1, family(poisson) technique(nr 1.5)
scalar p31_tech_15 = _rc
capture glm ynb x1, family(poisson) tolerance(1d500)
scalar p31_tol_ovf = _rc
capture glm ynb x1, family(poisson) ltolerance(1d500)
scalar p31_ltol_ovf = _rc

* @OBSERVE
"#;
    // bb and bg only feed other scalars.
    let mut keys = script_scalars(script);
    keys.retain(|k| k != "scalar(bb)" && k != "scalar(bg)");
    run(
        &DiffCase::new("wave2c_m11_r5_carbon_regressions_parity", script)
            .require_scalars(counted(80, keys))
            .tolerances(1e-5, 1e-5),
    );
}

#[test]
fn wave2c_m11_r6_glm_option_abbrevs_parity() {
    let _guard = engine_lock();
    let script = r#"
clear all
set obs 40
gen double x = sin(_n)
gen int yp = max(0, round(exp(0.5 + 0.3 * x)))

capture glm yp x, family(poisson) nolo
scalar r6_ml_nolo = _rc
capture glm yp x, family(poisson) nol
scalar r6_ml_nol = _rc
capture glm yp x, family(poisson) lo
scalar r6_ml_lo = _rc
capture glm yp x, family(poisson) l
scalar r6_ml_l = _rc
capture glm yp x, family(poisson) NOLO
scalar r6_ml_upper_nolo = _rc
capture glm yp x, family(poisson) nolo(1)
scalar r6_ml_nolo_arg = _rc
capture glm yp x, family(poisson) lo(1)
scalar r6_ml_lo_arg = _rc

capture glm yp x, family(poisson) irls nolo
scalar r6_ir_nolo = _rc
capture glm yp x, family(poisson) irls lo
scalar r6_ir_lo = _rc
capture glm yp x, family(poisson) irls nol
scalar r6_ir_nol = _rc

capture glm yp x, family(nbinomial ml) nolo
scalar r6_nbml_nolo = _rc
capture glm yp x, family(nbinomial ml) lo
scalar r6_nbml_lo = _rc

capture glm yp x, family(poisson) base nopv coefl noomit noempty nocnsr allbase nofvlab
scalar r6_ml_disp_abbrevs = _rc
capture glm yp x, family(poisson) irls base nopv coefl noomit noempty nocnsr allbase nofvlab
scalar r6_ir_disp_abbrevs = _rc
capture glm yp x, family(poisson) noom
scalar r6_ml_noom_short = _rc
capture glm yp x, family(poisson) noem
scalar r6_ml_noem_short = _rc
capture glm yp x, family(poisson) allb
scalar r6_ml_allb_short = _rc
capture glm yp x, family(poisson) nofv
scalar r6_ml_nofv_short = _rc

qui glm yp x, family(poisson)
capture glm, nolo
scalar r6_rp_nolo = _rc
capture glm, lo
scalar r6_rp_lo = _rc
capture glm, base nopv coefl noomit noempty nocnsr allbase nofvlab
scalar r6_rp_disp_abbrevs = _rc

* @OBSERVE
"#;
    run(
        &DiffCase::new("wave2c_m11_r6_glm_option_abbrevs_parity", script)
            .require_scalars(counted(21, script_scalars(script)))
            .tolerances(1e-9, 1e-9),
    );
}
