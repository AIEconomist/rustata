//! Clean-room synthetic differential parity tests:
//! `estat residuals [, normalized standardized sample nm1 format(%fmt)]` after `sem`:
//! - Observed & latent models (path, 2-factor CFA, 2nd-order CFA, latent mediation, MIMIC,
//!   mixed observed+latent with `cov(w1*F1)`, correlated errors `cov(e.y1*e.y2)`, non-recursive
//!   feedback cycles, `nomeans`, `noconstant`, `means(w1@0)`, fixed `@const`, equality `@a`,
//!   `var(e.*@0)`, `var(F1@0)`, extreme `1e-5`/`1e+5`/mixed scales, `estimates store`/`clear`/`restore`).
//! - Exact raw, normalized, and standardized mean & covariance residuals (`xconditional`
//!   unit-variance-rescaled augmented OIM minus `Sig_xx` block with positive-pivot `invsym`,
//!   and `noxconditional` direct `e(V)`), `sample`, `nm1`, `format()`, `vce(oim|sbentler|robust|cluster)`,
//!   `[fw]`/`[pw]`/`[iw]`, `method(ml|mlmv)`, and exact `r()` & error contracts.

use std::sync::{Mutex, MutexGuard};

use rustata_kernel::session::StataSession;
use rustata_stata_test::{DiffCase, GoldenStore, live_engine_lock, run_case_from_env, scalar_key};

static ENGINE_LOCK: Mutex<()> = Mutex::new(());

fn engine_lock() -> Option<MutexGuard<'static, ()>> {
    live_engine_lock(&ENGINE_LOCK)
}

fn run(case: &DiffCase) {
    run_case_from_env(case, &GoldenStore::workspace_default())
        .unwrap_or_else(|e| panic!("wave2c_m17 parity failed for {}: {e:?}", case.case_id));
}

fn scalars(list: &str) -> Vec<String> {
    list.split_whitespace().map(scalar_key::scalar).collect()
}

#[test]
fn wave2c_m17_sem_estat_residuals_core_and_options_parity() {
    let _guard = engine_lock();
    let script = r#"
clear all
set seed 424242
set obs 150
gen double w1 = rnormal() + 1.5
gen double w2 = 0.4*w1 + rnormal() - 0.8
gen double w3 = 0.3*w1 - 0.2*w2 + rnormal() + 0.5
gen double y1 = 1.0 + 0.8*w1 - 0.4*w2 + 0.5*rnormal()
gen double y2 = -0.5 + 0.6*y1 + 0.5*w2 + 0.2*w3 + 0.5*rnormal()
gen double y3 = 0.3 + 0.5*y1 - 0.3*y2 + 0.5*rnormal()
gen double sw1 = w1 * 1e-5
gen double sw2 = w2 * 1e-5
gen double sy1 = y1 * 1e-5
gen double sy2 = y2 * 1e-5
gen double bw1 = w1 * 1e5
gen double bw2 = w2 * 1e5
gen double by1 = y1 * 1e5
gen double by2 = y2 * 1e5

* 1. Overidentified path model (xconditional): default, normalized, standardized, sample, nm1, abbrevs, restore
sem (y1 <- w1) (y2 <- y1 w2 w3)
estimates store path_est
estat residuals
scalar p1_ng = r(N_groups)
matrix NOBS1 = r(nobs)
local rn1 : rowfullnames NOBS1
local cn1 : colfullnames NOBS1
scalar p1_nobs_ok = (rowsof(NOBS1) == 1) & (colsof(NOBS1) == 1) & (`"`rn1'"' == "N") & (`"`cn1'"' == "c1") & (NOBS1[1,1] == 150)
scalar p1_mac_empty = (`"`r(nm1)'"' == "") & (`"`r(sample)'"' == "")
capture confirm matrix r(sres_cov)
scalar p1_no_sres_cov = (_rc != 0)
capture confirm matrix r(sres_mean)
scalar p1_no_sres_mean = (_rc != 0)
matrix RC1 = r(res_cov)
matrix NRC1 = r(nres_cov)
matrix RM1 = r(res_mean)
matrix NRM1 = r(nres_mean)
local rrn1 : rowfullnames RM1
local nrn1 : rowfullnames NRM1
local rcn1 : colfullnames RC1
scalar p1_stripes_ok = (`"`rrn1'"' == "raw") & (`"`nrn1'"' == "normalized") & (`"`rcn1'"' == "y1 y2 w1 w2 w3")
scalar p1_rc21 = RC1[2,1]
scalar p1_rc22 = RC1[2,2]
scalar p1_rc41 = RC1[4,1]
scalar p1_rc52 = RC1[5,2]
scalar p1_nrc21 = NRC1[2,1]
scalar p1_nrc41 = NRC1[4,1]
scalar p1_nrc42 = NRC1[4,2]
scalar p1_nrc51 = NRC1[5,1]

estat res, norm stand sam nm for(%10.4f)
scalar p1s_mac_ok = (`"`r(nm1)'"' == "nm1") & (`"`r(sample)'"' == "sample")
matrix SRN1 = r(sres_mean)
local srn1 : rowfullnames SRN1
scalar p1s_stripe_ok = (`"`srn1'"' == "standardized")
matrix SC1s = r(sres_cov)
matrix NRC1s = r(nres_cov)
scalar p1s_nrc21 = NRC1s[2,1]
scalar p1s_nrc41 = NRC1s[4,1]
scalar p1s_sc21 = SC1s[2,1]
scalar p1s_sc22 = SC1s[2,2]
scalar p1s_sc41 = SC1s[4,1]
scalar p1s_sc42 = SC1s[4,2]
scalar p1s_sc51 = SC1s[5,1]
scalar p1s_sc52 = SC1s[5,2]
scalar p1s_sc33 = SC1s[3,3]

* Default standardized (model-implied C, N divisor) and noxconditional contrast
estat residuals, standardized
matrix SC1d = r(sres_cov)
scalar p1d_sc21 = SC1d[2,1]
scalar p1d_sc22 = SC1d[2,2]
scalar p1d_sc32 = SC1d[3,2]
scalar p1d_sc41 = SC1d[4,1]
scalar p1d_sc42 = SC1d[4,2]
scalar p1d_sc51 = SC1d[5,1]
scalar p1d_sc52 = SC1d[5,2]

sem (y1 <- w1) (y2 <- y1 w2 w3), noxconditional
estat residuals, standardized
matrix SC1nx = r(sres_cov)
scalar p1nx_sc21 = SC1nx[2,1]
scalar p1nx_sc32 = SC1nx[3,2]
scalar p1nx_sc41 = SC1nx[4,1]
scalar p1nx_sc42 = SC1nx[4,2]
scalar p1nx_sc51 = SC1nx[5,1]
scalar p1nx_sc52 = SC1nx[5,2]

* 2. nomeans: omits *_mean matrices completely
sem (y1 <- w1) (y2 <- y1 w2 w3), nomeans
estat residuals, standardized
capture confirm matrix r(res_mean)
scalar p2_no_rm = (_rc != 0)
capture confirm matrix r(nres_mean)
scalar p2_no_nrm = (_rc != 0)
capture confirm matrix r(sres_mean)
scalar p2_no_srm = (_rc != 0)
matrix SC2 = r(sres_cov)
scalar p2_sc21 = SC2[2,1]
scalar p2_sc41 = SC2[4,1]

* 3. noconstant (xconditional & noxconditional): genuine non-zero mean & covariance standardized residuals
sem (y1 <- w1 w2) (y2 <- y1 w2 w3), noconstant
estat residuals, standardized
matrix RM3 = r(res_mean)
matrix NRM3 = r(nres_mean)
matrix SRM3 = r(sres_mean)
matrix SC3 = r(sres_cov)
scalar p3_rm1 = RM3[1,1]
scalar p3_rm2 = RM3[1,2]
scalar p3_nrm1 = NRM3[1,1]
scalar p3_nrm2 = NRM3[1,2]
scalar p3_srm1 = SRM3[1,1]
scalar p3_srm2 = SRM3[1,2]
scalar p3_sc11 = SC3[1,1]
scalar p3_sc21 = SC3[2,1]
scalar p3_sc31 = SC3[3,1]

sem (y1 <- w1 w2) (y2 <- y1 w2 w3), noconstant noxconditional
estat residuals, standardized
matrix SRM3nx = r(sres_mean)
matrix SC3nx = r(sres_cov)
scalar p3nx_srm1 = SRM3nx[1,1]
scalar p3nx_srm2 = SRM3nx[1,2]
scalar p3nx_sc21 = SC3nx[2,1]

* 4. Fixed constraint w1@0.5 under xconditional (H_full - Q(D0,D0) & positive-pivot invsym)
sem (y1 <- w1@0.5 w2) (y2 <- y1 w2 w3)
estat residuals, standardized
matrix SC4 = r(sres_cov)
scalar p4_sc11 = SC4[1,1]
scalar p4_sc21 = SC4[2,1]
scalar p4_sc22 = SC4[2,2]
scalar p4_sc31 = SC4[3,1]
scalar p4_sc32_miss = missing(SC4[3,2])
scalar p4_sc51_miss = missing(SC4[5,1])
scalar p4_sc53_miss = missing(SC4[5,3])
scalar p4_sc33 = SC4[3,3]

* 5. Equality @a (3-way and 2-way) & correlated errors cov(e.y1*e.y3)
sem (y1 <- w1@a w2@a) (y2 <- y1@a w2 w3)
estat residuals, standardized
matrix SC5 = r(sres_cov)
scalar p5_sc11 = SC5[1,1]
scalar p5_sc31 = SC5[3,1]
scalar p5_sc32 = SC5[3,2]
scalar p5_sc41 = SC5[4,1]
scalar p5_sc42 = SC5[4,2]
scalar p5_sc51 = SC5[5,1]
scalar p5_sc52 = SC5[5,2]
scalar p5_sc33_miss = missing(SC5[3,3])
scalar p5_sc44 = SC5[4,4]

sem (y1 <- w1@a w2@a) (y2 <- y1 w2 w3)
estat residuals, standardized
matrix SC6 = r(sres_cov)
scalar p6_sc21 = SC6[2,1]
scalar p6_sc22 = SC6[2,2]
scalar p6_sc31_miss = missing(SC6[3,1])
scalar p6_sc33_miss = missing(SC6[3,3])
scalar p6_sc41 = SC6[4,1]
scalar p6_sc42 = SC6[4,2]
scalar p6_sc52 = SC6[5,2]
scalar p6_sc53_miss = missing(SC6[5,3])

sem (y1 <- w1) (y2 <- y1 w2) (y3 <- y2 w1), cov(e.y1*e.y3)
estat residuals, standardized
matrix SC6e = r(sres_cov)
scalar p6e_sc21 = SC6e[2,1]
scalar p6e_sc53 = SC6e[5,3]

* 6. Extreme 1e-5 & 1e+5 scale invariance + means(w1@0) + estimates restore after clear
sem (sy1 <- sw1@0.5 sw2) (sy2 <- sy1 sw2)
estat residuals, standardized
matrix SC7a = r(sres_cov)
scalar p7a_sc11 = SC7a[1,1]
scalar p7a_sc21 = SC7a[2,1]
scalar p7a_sc31 = SC7a[3,1]

sem (by1 <- bw1@0.5 bw2) (by2 <- by1 bw2)
estat residuals, standardized
matrix SC7b = r(sres_cov)
scalar p7b_sc11 = SC7b[1,1]
scalar p7b_sc21 = SC7b[2,1]
scalar p7b_sc31 = SC7b[3,1]

sem (y1 <- w1 w2) (y2 <- y1 w2), means(w1@0)
estat residuals, standardized
matrix SRM7 = r(sres_mean)
scalar p7_srm1 = SRM7[1,1]
scalar p7_srm3 = SRM7[1,3]

clear
estimates restore path_est
estat residuals, standardized
matrix SC8 = r(sres_cov)
scalar p8_diff = abs(SC8[2,1] - scalar(p1d_sc21)) + abs(SC8[4,1] - scalar(p1d_sc41))
"#;
    let case = DiffCase::new("wave2c_m17_sem_estat_residuals_core_and_options", script)
        .require_scalars(scalars(
            "p1_ng p1_nobs_ok p1_mac_empty p1_no_sres_cov p1_no_sres_mean p1_stripes_ok \
             p1_rc21 p1_rc22 p1_rc41 p1_rc52 p1_nrc21 p1_nrc41 p1_nrc42 p1_nrc51 \
             p1s_mac_ok p1s_stripe_ok p1s_nrc21 p1s_nrc41 p1s_sc21 p1s_sc22 p1s_sc41 \
             p1s_sc42 p1s_sc51 p1s_sc52 p1s_sc33 p1d_sc21 p1d_sc22 p1d_sc32 p1d_sc41 \
             p1d_sc42 p1d_sc51 p1d_sc52 p1nx_sc21 p1nx_sc32 p1nx_sc41 p1nx_sc42 p1nx_sc51 \
             p1nx_sc52 p2_no_rm p2_no_nrm p2_no_srm p2_sc21 p2_sc41 p3_rm1 p3_rm2 p3_nrm1 \
             p3_nrm2 p3_srm1 p3_srm2 p3_sc11 p3_sc21 p3_sc31 p3nx_srm1 p3nx_srm2 p3nx_sc21 \
             p4_sc11 p4_sc21 p4_sc22 p4_sc31 p4_sc32_miss p4_sc51_miss p4_sc53_miss p4_sc33 \
             p5_sc11 p5_sc31 p5_sc32 p5_sc41 p5_sc42 p5_sc51 p5_sc52 p5_sc33_miss p5_sc44 \
             p6_sc21 p6_sc22 p6_sc31_miss p6_sc33_miss p6_sc41 p6_sc42 p6_sc52 p6_sc53_miss \
             p6e_sc21 p6e_sc53 p7a_sc11 p7a_sc21 p7a_sc31 p7b_sc11 p7b_sc21 p7b_sc31 \
             p7_srm1 p7_srm3 p8_diff",
        ))
        .tolerances(1e-4, 1e-4);
    run(&case);
}

#[test]
fn wave2c_m17_sem_estat_residuals_latent_vce_weights_parity() {
    let _guard = engine_lock();
    let script = r#"
clear all
set seed 17102
set obs 220
gen double g = rnormal()
gen double f1 = 0.6*g + rnormal()
gen double f2 = 0.55*f1 + 0.5*g + rnormal()
gen double w1 = 0.8 + 0.5*f1 + 0.7*rnormal()
gen double w2 = -0.4 + 0.3*w1 + 0.8*rnormal()
gen double x1 = 1.0 + 1.0*f1 + 0.6*rnormal()
gen double x2 = 0.5 + 0.85*f1 + 0.65*rnormal()
gen double x3 = -0.3 + 1.1*f1 + 0.55*rnormal()
gen double y1 = 0.4 + 1.0*f2 + 0.6*rnormal()
gen double y2 = 1.1 + 0.9*f2 + 0.7*rnormal()
gen double y3 = -0.7 + 1.05*f2 + 0.6*rnormal()
gen double yobs = 0.2 + 0.7*f1 + 0.9*w1 + 0.5*rnormal()
gen double e1 = rnormal()
gen double e2 = rnormal()
gen double cy1 = (0.5*w1 + 0.3*0.4*w2 + e1 + 0.3*e2) / (1 - 0.3*0.25)
gen double cy2 = 0.25*cy1 + 0.4*w2 + e2
gen double uf = (runiform() - 0.5)*3.4
gen double u1 = 1.0*uf + (runiform() - 0.5)*1.5
gen double u2 = 0.9*uf + (runiform() - 0.5)*1.5
gen double u3 = 1.1*uf + (runiform() - 0.5)*1.5
gen double u4 = 0.8*uf + (runiform() - 0.5)*1.5
gen int fw = 1 + mod(_n, 3)
gen double pw = 0.5 + 0.1*mod(_n, 5)
gen int cl = ceil(_n / 10)

* 1. 2-factor CFA, latent mediation, 2nd-order CFA, MIMIC noconstant
sem (F1 -> x1 x2 x3) (F2 -> y1 y2 y3)
estat residuals, standardized
matrix SC_cfa = r(sres_cov)
matrix RC_cfa = r(res_cov)
scalar l1_rc41 = RC_cfa[4,1]
scalar l1_sc41 = SC_cfa[4,1]
scalar l1_sc52 = SC_cfa[5,2]
scalar l1_sc63 = SC_cfa[6,3]

sem (F1 -> x1 x2 x3) (F2 -> y1 y2 y3) (F2 <- F1)
estat residuals, standardized sample nm1
matrix SC_med = r(sres_cov)
scalar l2_sc41 = SC_med[4,1]
scalar l2_sc62 = SC_med[6,2]

sem (G -> F1@1 F2) (F1 -> x1 x2 x3) (F2 -> y1 y2 y3), var(e.F1@0.2 e.F2@0.2)
estat residuals, standardized
matrix SC_2nd = r(sres_cov)
scalar l2b_sc41 = SC_2nd[4,1]
scalar l2b_sc52 = SC_2nd[5,2]

sem (F1 <- w1 w2) (F1 -> x1 x2 x3), noconstant
estat residuals, standardized
matrix SM_mim = r(sres_mean)
matrix SC_mim = r(sres_cov)
scalar l2c_sm1 = SM_mim[1,1]
scalar l2c_sc41 = SC_mim[4,1]
scalar l2c_sc52 = SC_mim[5,2]

* 2. Mixed oxvars + lxvars with cov(w1*F1), non-recursive cycle, var(e.*@0), var(F1@0)
sem (F1 -> x1 x2 x3) (yobs <- F1 w1@0.5), cov(w1*F1)
estat residuals, standardized
matrix SC_ox = r(sres_cov)
scalar l3_sc41 = SC_ox[4,1]
scalar l3_sc44 = SC_ox[4,4]
scalar l3_sc51 = SC_ox[5,1]
scalar l3_sc54 = SC_ox[5,4]

sem (cy1 <- cy2 w1) (cy2 <- cy1 w2)
estat residuals, standardized
matrix RC_cy = r(res_cov)
matrix SC_cy = r(sres_cov)
scalar l4_rc21 = RC_cy[2,1]
scalar l4_sc32 = SC_cy[3,2]
scalar l4_sc41 = SC_cy[4,1]

sem (F1 -> x1 x2 x3), var(e.x1@0)
estat residuals, standardized
matrix SC_e0 = r(sres_cov)
scalar l4b_sc32 = SC_e0[3,2]

sem (F1 -> x1 x2 x3), var(F1@0)
estat residuals, standardized
matrix SC_f0 = r(sres_cov)
scalar l4c_sc21 = SC_f0[2,1]
scalar l4c_sc31 = SC_f0[3,1]

* 3. Satorra-Bentler, robust, cluster VCE (!xconditional -> standardized ok; xconditional -> r(322))
sem (U -> u1 u2 u3 u4), vce(sbentler)
estat residuals, standardized
matrix SC_sb = r(sres_cov)
scalar l5_sc21 = SC_sb[2,1]
scalar l5_sc31 = SC_sb[3,1]
scalar l5_sc42 = SC_sb[4,2]
scalar l5_sc43 = SC_sb[4,3]

sem (F1 -> x1 x2 x3) (F2 -> y1 y2 y3), vce(robust)
estat residuals, normalized standardized nm1 sample
matrix NRC_rob = r(nres_cov)
matrix SC_rob = r(sres_cov)
scalar l6_nrc41 = NRC_rob[4,1]
scalar l6_rob_sc41 = SC_rob[4,1]
scalar l6_rob_sc52 = SC_rob[5,2]

sem (F1 -> x1 x2 x3) (F2 -> y1 y2 y3), vce(cluster cl)
estat residuals, normalized standardized
matrix NRC_cl = r(nres_cov)
matrix SC_cl = r(sres_cov)
scalar l6_cl_nrc41 = NRC_cl[4,1]
scalar l6_cl_sc41 = SC_cl[4,1]

sem (y1 <- w1) (y2 <- y1 w2), vce(robust)
capture estat residuals, standardized
scalar l6_xc_rob_rc = _rc
sem (y1 <- w1) (y2 <- y1 w2), vce(cluster cl)
capture estat residuals, standardized
scalar l6_xc_cl_rc = _rc

* 4. Weights [fw], [iw], [pw], method(mlmv), and format() valid variants
sem (F1 -> x1 x2 x3) (F2 -> y1 y2 y3) [fw=fw]
estat residuals, standardized nm1
matrix SC_fw = r(sres_cov)
matrix N_fw = r(nobs)
scalar l7_fw_n = N_fw[1,1]
scalar l7_fw_sc41 = SC_fw[4,1]
scalar l7_fw_sc52 = SC_fw[5,2]

sem (F1 -> x1 x2 x3) (F2 -> y1 y2 y3) [iw=pw]
estat residuals, standardized
matrix SC_iw = r(sres_cov)
scalar l7_iw_sc41 = SC_iw[4,1]

sem (F1 -> x1 x2 x3) (F2 -> y1 y2 y3) [pw=pw]
estat residuals, normalized standardized
matrix NRC_pw = r(nres_cov)
matrix SC_pw = r(sres_cov)
scalar l7_pw_nrc41 = NRC_pw[4,1]
scalar l7_pw_sc41 = SC_pw[4,1]

sem (y1 <- w1) (y2 <- y1 w2) [pw=pw]
capture estat residuals, standardized
scalar l7_xc_pw_rc = _rc

sem (F1 -> x1 x2 x3) (F2 -> y1 y2 y3), method(mlmv)
estat residuals, standardized
matrix SC_mlmv = r(sres_cov)
scalar l8_mlmv_sc41 = SC_mlmv[4,1]

gen double x1m = x1
replace x1m = . in 1/10
sem (F1 -> x1m x2 x3) (F2 -> y1 y2 y3), method(mlmv)
capture estat residuals
scalar l8_miss_rc = _rc

sem (F1 -> x1 x2 x3) (F2 -> y1 y2 y3)
estat residuals,
scalar l9_comma = _rc
estat residuals, format()
scalar l9_fmt_empty = _rc
estat residuals, format(%-10.4g)
scalar l9_fmt_g = _rc
estat residuals, format(%12.0fc)
scalar l9_fmt_fc = _rc
estat residuals, format(%08.2e)
scalar l9_fmt_e = _rc
estat residuals, format(x1 x2)
scalar l9_fmt_var = _rc
"#;
    let case = DiffCase::new("wave2c_m17_sem_estat_residuals_latent_vce_weights", script)
        .require_scalars(scalars(
            "l1_rc41 l1_sc41 l1_sc52 l1_sc63 l2_sc41 l2_sc62 l2b_sc41 l2b_sc52 \
             l2c_sm1 l2c_sc41 l2c_sc52 l3_sc41 l3_sc44 l3_sc51 l3_sc54 \
             l4_rc21 l4_sc32 l4_sc41 l4b_sc32 l4c_sc21 l4c_sc31 \
             l5_sc21 l5_sc31 l5_sc42 l5_sc43 l6_nrc41 l6_rob_sc41 l6_rob_sc52 \
             l6_cl_nrc41 l6_cl_sc41 l6_xc_rob_rc l6_xc_cl_rc l7_fw_n l7_fw_sc41 \
             l7_fw_sc52 l7_iw_sc41 l7_pw_nrc41 l7_pw_sc41 l7_xc_pw_rc \
             l8_mlmv_sc41 l8_miss_rc l9_comma l9_fmt_empty l9_fmt_g l9_fmt_fc l9_fmt_e l9_fmt_var",
        ))
        .tolerances(1e-4, 1e-4);
    run(&case);
}

#[test]
fn wave2c_m17_estat_residuals_errors_unit() {
    let mut s = StataSession::new(std::env::temp_dir());
    let rc_of = |sess: &mut StataSession, cmd: &str| match sess.run_script(cmd) {
        Ok(_) => 0,
        Err(e) => e.rc(),
    };
    assert_eq!(rc_of(&mut s, "estat residuals"), 301);
    s.run_script(
        "set obs 60\nset seed 1717\n\
         gen double w1 = rnormal()\ngen double w2 = rnormal()\n\
         gen double y1 = 0.5 + 0.7*w1 - 0.3*w2 + 0.5*rnormal()\n\
         gen double y2 = -0.2 + 0.6*y1 + 0.4*w2 + 0.5*rnormal()",
    )
    .unwrap();
    s.run_script("regress y1 w1 w2").unwrap();
    assert_eq!(rc_of(&mut s, "estat residuals"), 321);
    s.run_script("sem (y1 <- w1) (y2 <- y1 w2)").unwrap();
    for (cmd, want) in [
        ("estat re", 321),
        ("estat RES", 321),
        ("estat Residuals", 321),
        ("estat residuals y1", 101),
        ("estat residuals if y1 > 0", 101),
        ("estat residuals in 1/20", 101),
        ("estat residuals, nor", 198),
        ("estat residuals, stan", 198),
        ("estat residuals, std", 198),
        ("estat residuals, sa", 198),
        ("estat residuals, n", 198),
        ("estat residuals, fo(%9.3f)", 198),
        ("estat residuals, NORMALIZED", 198),
        ("estat residuals, STANDARDIZED", 198),
        ("estat residuals, SAMPLE", 198),
        ("estat residuals, NM1", 198),
        ("estat residuals, FORMAT(%9.3f)", 198),
        ("estat residuals, norm normalized", 198),
        ("estat residuals, stand standardized", 198),
        ("estat residuals, sam sample", 198),
        ("estat residuals, nm nm1", 198),
        ("estat residuals, format(%9.3f) format(%8.2f)", 198),
        ("estat residuals, format", 198),
        ("estat residuals, format(9.3f)", 198),
        ("estat residuals, meanonly", 198),
        ("estat residuals, covonly", 198),
        ("estat residuals, zero", 198),
        ("estat residuals, notitle", 198),
        ("estat residuals, bogus", 198),
        ("estat residuals, format(%bad)", 120),
        ("estat residuals, format(%9.3z)", 120),
        ("estat residuals, format(%9.3x)", 120),
        ("estat residuals, format(notavar)", 111),
        ("estat residuals, format(%9.3f extra)", 111),
    ] {
        assert_eq!(rc_of(&mut s, cmd), want, "expected r({want}) for `{cmd}`");
    }
}
