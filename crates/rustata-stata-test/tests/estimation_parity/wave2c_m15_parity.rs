//! Clean-room synthetic differential parity tests:
//! - Latent-variable linear `sem` (`method(ml)` & `method(mlmv)`) and `latent(varlist)` option:
//!   - Uppercase latent convention, explicit `latent(...)` / `lat(...)` (including overriding
//!     existing/all-missing dataset variables, multiple `latent()` options, duplicates, empty
//!     `latent()`, `nocapslatent` + `latent()`, `c.L`, unparenthesized paths).
//!   - Automatic `@1` scaling constraints (first observed indicator in `oyvars` order, else first
//!     latent target in `lyvars` order; released by fixed/symbolic variance or nonzero/symbolic
//!     outgoing path constraints; skipping `@0` paths).
//!   - Structural vs measurement equation ordering, `e(oyvars)`/`e(lyvars)`/`e(oxvars)`/`e(lxvars)`/
//!     `e(ivars)`/`e(mvars)`/`e(covariates)`/`e(k_oy)`/`e(k_ly)`/`e(k_ox)`/`e(k_lx)`, 1-factor CFA,
//!     2-factor correlated CFA, structural latent `F1 -> F2`, 2nd-order CFA, MIMIC, mixed observed +
//!     latent exogenous (`xconditional` vs `noxconditional`), `mean(L)`, `(L <- _cons)`,
//!     `cov(e.L*e.y)`, `var(e.x@0)` single-indicator/fixed-zero error variance, `covstructure()`
//!     with `_LEx`/`_OEx`/`_Ex`/`e._OEn`/`e._LEn`/`e._En`, `nomeans`.
//!   - `vce(oim|robust|cluster|sbentler)`, `[fw]`/`[pw]`/`[iw]`, `standardized` (`e(b_std)`,
//!     `e(V_std)`, `r(table)` replay), `method(mlmv)` with missing indicators/covariates,
//!     `predict ..., xb | latent | xblatent`, extreme scale/location invariance, and exact Stata
//!     error codes (`r(198)`, `r(498)`, `r(111)`, `r(503)`, `r(430)`) + fail-closed `r(199)`.

use std::sync::{Mutex, MutexGuard};

use rustata_kernel::session::StataSession;
use rustata_stata_test::{DiffCase, GoldenStore, live_engine_lock, run_case_from_env, scalar_key};

static ENGINE_LOCK: Mutex<()> = Mutex::new(());

fn engine_lock() -> Option<MutexGuard<'static, ()>> {
    live_engine_lock(&ENGINE_LOCK)
}

fn run(case: &DiffCase) {
    run_case_from_env(case, &GoldenStore::workspace_default())
        .unwrap_or_else(|e| panic!("wave2c_m15 parity failed for {}: {e:?}", case.case_id));
}

fn scalars(names: &[&str]) -> Vec<String> {
    names.iter().map(|n| scalar_key::scalar(n)).collect()
}

#[test]
fn wave2c_m15_sem_latent_cfa_struct_parity() {
    let _guard = engine_lock();
    let script = r#"
clear all
set seed 15101
set obs 360
gen double g_t = rnormal()
gen double f1_t = 0.7*g_t + rnormal()
gen double f2_t = 0.6*f1_t + 0.5*g_t + rnormal()
gen double f3_t = 0.5*g_t + rnormal()
gen double w1 = 0.7*f1_t + 0.6*rnormal()
gen double x1 = 1.0 + 1.0*f1_t + 0.7*rnormal()
gen double x2 = 2.0 + 0.8*f1_t + 0.8*rnormal()
gen double x3 = -0.5 + 1.2*f1_t + 0.6*rnormal()
gen double y1 = 0.5 + 1.0*f2_t + 0.7*rnormal()
gen double y2 = 1.5 + 0.9*f2_t + 0.8*rnormal()
gen double y3 = -1.0 + 1.1*f2_t + 0.6*rnormal()
gen double z1 = 0.3 + 1.0*f3_t + 0.7*rnormal()
gen double z2 = 0.6 + 0.85*f3_t + 0.7*rnormal()
gen double z3 = -0.2 + 1.15*f3_t + 0.65*rnormal()
gen double yobs = 0.4 + 0.7*f1_t + 0.4*w1 + 0.25*x1 + 0.7*rnormal()
gen double l1 = .

* 1. 1-factor CFA (auto @1 on x1:F1)
sem (F1 -> x1 x2 x3)
scalar c1_N = e(N)
scalar c1_ll = e(ll)
scalar c1_dfm = e(df_m)
scalar c1_dfs = e(df_s)
scalar c1_dfb = e(df_b)
scalar c1_dfms = e(df_ms)
scalar c1_dfbs = e(df_bs)
scalar c1_c2ms = e(chi2_ms)
scalar c1_c2bs = e(chi2_bs)
scalar c1_koy = e(k_oy)
scalar c1_kly = e(k_ly)
scalar c1_kox = e(k_ox)
scalar c1_klx = e(k_lx)
scalar c1_meta_ok = (`"`e(oyvars)'"' == "x1 x2 x3") & (`"`e(lxvars)'"' == "F1") & (`"`e(mvars)'"' == "x1 x2 x3") & (`"`e(xconditional)'"' == "") & (`"`e(covariates)'"' == "_NONE")
scalar c1_b_x1 = _b[x1:F1]
scalar c1_se_x1 = _se[x1:F1]
scalar c1_b_x2 = _b[x2:F1]
scalar c1_se_x2 = _se[x2:F1]
scalar c1_b_x3 = _b[x3:F1]
scalar c1_se_x3 = _se[x3:F1]
scalar c1_b_vf = _b[/var(F1)]
scalar c1_se_vf = _se[/var(F1)]
scalar c1_b_ve1 = _b[/var(e.x1)]
scalar c1_se_ve1 = _se[/var(e.x1)]
matrix B1 = e(b)
scalar c1_k = colsof(B1)
scalar c1_col1_ok = (colnumb(B1, "x1:F1") == 1) & (colnumb(B1, "x3:_cons") == 6) & (colnumb(B1, "/var(F1)") == 10)
test _b[x2:F1] = _b[x3:F1]
scalar c1_test_chi2 = r(chi2)

* 2. var(F1@2) releases auto @1; (F1 -> x1 x2@1 x3) releases x1; both fixed
sem (F1 -> x1 x2 x3), var(F1@2)
scalar c2_ll = e(ll)
scalar c2_b_x1 = _b[x1:F1]
scalar c2_se_x1 = _se[x1:F1]
scalar c2_b_vf = _b[/var(F1)]
scalar c2_se_vf = _se[/var(F1)]

sem (F1 -> x1 x2@1 x3)
scalar c3_ll = e(ll)
scalar c3_b_x1 = _b[x1:F1]
scalar c3_se_x1 = _se[x1:F1]
scalar c3_b_x2 = _b[x2:F1]
scalar c3_b_vf = _b[/var(F1)]

sem (F1 -> x1@1 x2 x3), var(F1@1)
scalar c4_ll = e(ll)
scalar c4_dfm = e(df_m)
scalar c4_dfms = e(df_ms)
scalar c4_c2ms = e(chi2_ms)
scalar c4_b_x2 = _b[x2:F1]
scalar c4_se_x2 = _se[x2:F1]

* Target-side @ constraints and precedence (target @ overrides source @)
sem (F1@2 -> x1@1 x2 x3)
scalar c4b_b_x1 = _b[x1:F1]
scalar c4b_b_x2 = _b[x2:F1]
scalar c4b_b_vf = _b[/var(F1)]
sem (x2@1 x3 <- x1)
scalar c4c_b_x2 = _b[x2:x1]
scalar c4c_b_x3 = _b[x3:x1]
sem (x1 -> x2@1)
scalar c4d_b_x2 = _b[x2:x1]
scalar c4d_ve = _b[/var(e.x2)]

* 3. latent() option: overrides all-missing dataset var l1, lat() abbrev, nocapslatent+latent, multiple/dup/empty, c.F1, unparen
sem (l1 -> x1 x2 x3), lat(l1)
scalar c5_N = e(N)
scalar c5_ll = e(ll)
scalar c5_lx_ok = (`"`e(lxvars)'"' == "l1")
scalar c5_b_x2 = _b[x2:l1]

sem (F1 -> x1 x2 x3), nocapslatent latent(F1)
scalar c6_ll = e(ll)
scalar c6_b_x2 = _b[x2:F1]

sem (l1 -> x1 x2 x3) (l2 -> y1 y2 y3), latent(l1 l1) latent(l2)
scalar c7_ll = e(ll)
scalar c7_b_cov = _b[/cov(l1,l2)]
scalar c7_se_cov = _se[/cov(l1,l2)]

sem (c.F1 -> x1 x2 x3), latent()
scalar c8_ll = e(ll)

sem F1 -> x1 x2 x3
scalar c9_ll = e(ll)

* 4. Structural latent SEM (F1 -> F2) with reversed path order, var(e.F2@1), cov(e.F2*e.x1), F2:F1@1
sem (F1 -> F2) (F1 -> x1 x2 x3) (F2 -> y1 y2 y3)
scalar s1_ll = e(ll)
scalar s1_dfm = e(df_m)
scalar s1_dfms = e(df_ms)
scalar s1_c2ms = e(chi2_ms)
scalar s1_meta_ok = (`"`e(lyvars)'"' == "F2") & (`"`e(lxvars)'"' == "F1") & (`"`e(ivars)'"' == "F2") & (`"`e(mvars)'"' == "x1 x2 x3 y1 y2 y3")
matrix BS1 = e(b)
scalar s1_ord_ok = (colnumb(BS1, "F2:F1") == 1) & (colnumb(BS1, "x1:F1") == 2) & (colnumb(BS1, "/var(e.F2)") == 20) & (colnumb(BS1, "/var(F1)") == 21)
scalar s1_b_f2f1 = _b[F2:F1]
scalar s1_se_f2f1 = _se[F2:F1]
scalar s1_b_x1 = _b[x1:F1]
scalar s1_b_vef2 = _b[/var(e.F2)]
scalar s1_se_vef2 = _se[/var(e.F2)]

sem (F1 -> x1 x2 x3) (F2 -> y1 y2 y3) (F1 -> F2), var(e.F2@1)
scalar s2_ll = e(ll)
scalar s2_b_y1 = _b[y1:F2]
scalar s2_se_y1 = _se[y1:F2]
scalar s2_b_vef2 = _b[/var(e.F2)]

sem (F1 -> x1 x2 x3) (F2 -> y1 y2 y3) (F1 -> F2), cov(e.F2*e.x1)
scalar s3_ll = e(ll)
scalar s3_dfms = e(df_ms)
scalar s3_b_cov = _b[/cov(e.x1,e.F2)]
scalar s3_se_cov = _se[/cov(e.x1,e.F2)]

sem (F1 -> F2@1) (F1 -> x1 x2 x3) (F2 -> y1 y2 y3)
scalar s4_ll = e(ll)
scalar s4_b_x1 = _b[x1:F1]
scalar s4_se_x1 = _se[x1:F1]
scalar s4_b_f2f1 = _b[F2:F1]

* 5. 2nd-order CFA (3 first-order factors under G)
sem (G -> F1 F2 F3) (F1 -> x1 x2 x3) (F2 -> y1 y2 y3) (F3 -> z1 z2 z3)
scalar s5_ll = e(ll)
scalar s5_dfm = e(df_m)
scalar s5_dfms = e(df_ms)
scalar s5_c2ms = e(chi2_ms)
scalar s5_b_f1g = _b[F1:G]
scalar s5_b_f2g = _b[F2:G]
scalar s5_se_f2g = _se[F2:G]
scalar s5_b_f3g = _b[F3:G]
scalar s5_b_vg = _b[/var(G)]
scalar s5_se_vg = _se[/var(G)]
scalar s5_meta_ok = (`"`e(lyvars)'"' == "F1 F2 F3") & (`"`e(lxvars)'"' == "G") & (`"`e(ivars)'"' == "F1 F2 F3")

* 6. Structural vs Measurement ordering + auto-ID oyvars-order rules
sem (F1 -> x1 x2 x3) (F2 -> y1 y2 y3) (y1 <- x1 F2 w1 F1) (F2 <- F1 w1 x1)
matrix BA4 = e(b)
scalar o1_ll = e(ll)
scalar o1_dfm = e(df_m)
scalar o1_meta_ok = (`"`e(ivars)'"' == "F2 x1") & (`"`e(mvars)'"' == "x2 x3 y2 y3") & (`"`e(covariates)'"' == "x1 w1")
scalar o1_ord_ok = (colnumb(BA4, "x1:F1") == 1) & (colnumb(BA4, "y1:x1") == 3) & (colnumb(BA4, "y1:F2") == 4) & (colnumb(BA4, "y1:w1") == 5) & (colnumb(BA4, "y1:F1") == 6) & (colnumb(BA4, "F2:x1") == 8) & (colnumb(BA4, "F2:w1") == 9) & (colnumb(BA4, "F2:F1") == 10) & (colnumb(BA4, "x2:F1") == 11)
scalar o1_b_y1f1 = _b[y1:F1]
scalar o1_se_y1f1 = _se[y1:F1]

sem (yobs <- x2) (F1 -> x1 x2 x3)
scalar o2_ll = e(ll)
scalar o2_b_x2 = _b[x2:F1]
scalar o2_se_x2 = _se[x2:F1]
scalar o2_b_x1 = _b[x1:F1]
scalar o2_se_x1 = _se[x1:F1]

sem (yobs <- F1 w1) (F1 -> x1 x2 x3)
scalar o3_ll = e(ll)
scalar o3_b_yobs = _b[yobs:F1]
scalar o3_se_yobs = _se[yobs:F1]
scalar o3_b_x1 = _b[x1:F1]
scalar o3_se_x1 = _se[x1:F1]
"#;

    let case = DiffCase::new("wave2c_m15_sem_latent_cfa_struct", script)
        .require_scalars(scalars(&[
            "c1_N",
            "c1_ll",
            "c1_dfm",
            "c1_dfs",
            "c1_dfb",
            "c1_dfms",
            "c1_dfbs",
            "c1_c2ms",
            "c1_c2bs",
            "c1_koy",
            "c1_kly",
            "c1_kox",
            "c1_klx",
            "c1_meta_ok",
            "c1_b_x1",
            "c1_se_x1",
            "c1_b_x2",
            "c1_se_x2",
            "c1_b_x3",
            "c1_se_x3",
            "c1_b_vf",
            "c1_se_vf",
            "c1_b_ve1",
            "c1_se_ve1",
            "c1_k",
            "c1_col1_ok",
            "c1_test_chi2",
            "c2_ll",
            "c2_b_x1",
            "c2_se_x1",
            "c2_b_vf",
            "c2_se_vf",
            "c3_ll",
            "c3_b_x1",
            "c3_se_x1",
            "c3_b_x2",
            "c3_b_vf",
            "c4_ll",
            "c4_dfm",
            "c4_dfms",
            "c4_c2ms",
            "c4_b_x2",
            "c4_se_x2",
            "c4b_b_x1",
            "c4b_b_x2",
            "c4b_b_vf",
            "c4c_b_x2",
            "c4c_b_x3",
            "c4d_b_x2",
            "c4d_ve",
            "c5_N",
            "c5_ll",
            "c5_lx_ok",
            "c5_b_x2",
            "c6_ll",
            "c6_b_x2",
            "c7_ll",
            "c7_b_cov",
            "c7_se_cov",
            "c8_ll",
            "c9_ll",
            "s1_ll",
            "s1_dfm",
            "s1_dfms",
            "s1_c2ms",
            "s1_meta_ok",
            "s1_ord_ok",
            "s1_b_f2f1",
            "s1_se_f2f1",
            "s1_b_x1",
            "s1_b_vef2",
            "s1_se_vef2",
            "s2_ll",
            "s2_b_y1",
            "s2_se_y1",
            "s2_b_vef2",
            "s3_ll",
            "s3_dfms",
            "s3_b_cov",
            "s3_se_cov",
            "s4_ll",
            "s4_b_x1",
            "s4_se_x1",
            "s4_b_f2f1",
            "s5_ll",
            "s5_dfm",
            "s5_dfms",
            "s5_c2ms",
            "s5_b_f1g",
            "s5_b_f2g",
            "s5_se_f2g",
            "s5_b_f3g",
            "s5_b_vg",
            "s5_se_vg",
            "s5_meta_ok",
            "o1_ll",
            "o1_dfm",
            "o1_meta_ok",
            "o1_ord_ok",
            "o1_b_y1f1",
            "o1_se_y1f1",
            "o2_ll",
            "o2_b_x2",
            "o2_se_x2",
            "o2_b_x1",
            "o2_se_x1",
            "o3_ll",
            "o3_b_yobs",
            "o3_se_yobs",
            "o3_b_x1",
            "o3_se_x1",
        ]))
        .tolerances(1e-5, 1e-5);
    run(&case);
}

#[test]
fn wave2c_m15_sem_latent_mimic_xcond_covstr_parity() {
    let _guard = engine_lock();
    let script = r#"
clear all
set seed 15202
set obs 360
gen double f1_t = rnormal()
gen double f2_t = 0.6*f1_t + rnormal()
gen double w1 = 0.8*f1_t + 0.5*rnormal()
gen double w2 = 0.4*w1 + 0.6*rnormal()
gen double x1 = 1.0 + 1.0*f1_t + 0.7*rnormal()
gen double x2 = 2.0 + 0.8*f1_t + 0.8*rnormal()
gen double x3 = -0.5 + 1.2*f1_t + 0.6*rnormal()
gen double y1 = 0.5 + 1.0*f2_t + 0.7*rnormal()
gen double y2 = 1.5 + 0.9*f2_t + 0.8*rnormal()
gen double y3 = -1.0 + 1.1*f2_t + 0.6*rnormal()
gen double yobs = 0.2 + 0.7*f1_t + 0.5*w1 + 0.7*rnormal()

* 1. MIMIC: xconditional vs noxconditional
sem (F1 -> x1 x2 x3) (w1 w2 -> F1)
scalar m1_ll = e(ll)
scalar m1_dfm = e(df_m)
scalar m1_dfms = e(df_ms)
scalar m1_c2ms = e(chi2_ms)
scalar m1_xcond = (`"`e(xconditional)'"' == "xconditional")
scalar m1_b_w1 = _b[F1:w1]
scalar m1_se_w1 = _se[F1:w1]
scalar m1_b_vef = _b[/var(e.F1)]
scalar m1_se_vef = _se[/var(e.F1)]

sem (F1 -> x1 x2 x3) (w1 w2 -> F1), noxconditional
scalar m2_ll = e(ll)
scalar m2_dfm = e(df_m)
scalar m2_dfms = e(df_ms)
scalar m2_noxcond = (`"`e(xconditional)'"' == "")
scalar m2_b_w1 = _b[F1:w1]
scalar m2_se_w1 = _se[F1:w1]
scalar m2_b_cw = _b[/cov(w1,w2)]
scalar m2_se_cw = _se[/cov(w1,w2)]

* 2. Strongly correlated observed + latent exogenous: xcond vs noxcond (OIM and robust)
sem (F1 -> x1 x2 x3) (yobs <- F1 w1)
scalar x1_ll = e(ll)
scalar x1_dfm = e(df_m)
scalar x1_dfms = e(df_ms)
scalar x1_xcond = (`"`e(xconditional)'"' == "xconditional")
scalar x1_b_yobsf = _b[yobs:F1]
scalar x1_se_yobsf = _se[yobs:F1]
scalar x1_se_yobsc = _se[yobs:_cons]
scalar x1_se_x1c = _se[x1:_cons]
scalar x1_b_vf = _b[/var(F1)]
scalar x1_se_vf = _se[/var(F1)]
scalar x1_b_cov = _b[/cov(w1,F1)]
scalar x1_se_cov = _se[/cov(w1,F1)]

sem (F1 -> x1 x2 x3) (yobs <- F1 w1), noxconditional
scalar x2_ll = e(ll)
scalar x2_dfm = e(df_m)
scalar x2_noxcond = (`"`e(xconditional)'"' == "")
scalar x2_se_yobsc = _se[yobs:_cons]
scalar x2_se_x1c = _se[x1:_cons]
scalar x2_se_vf = _se[/var(F1)]
scalar x2_se_cov = _se[/cov(w1,F1)]

sem (F1 -> x1 x2 x3) (yobs <- F1 w1), vce(robust)
scalar x3_se_yobsc = _se[yobs:_cons]
scalar x3_se_vf = _se[/var(F1)]
scalar x3_se_cov = _se[/cov(w1,F1)]

sem (F1 -> x1 x2 x3) (yobs <- F1 w1), noxconditional vce(robust)
scalar x4_se_yobsc = _se[yobs:_cons]
scalar x4_se_vf = _se[/var(F1)]
scalar x4_se_cov = _se[/cov(w1,F1)]

* 3. cov(w1*F1@0) stays xconditional; mean(F1) with x1:_cons@0; mean(F1@0) omitted; latent _cons
sem (F1 -> x1 x2 x3) (yobs <- F1 w1), cov(w1*F1@0)
scalar k1_ll = e(ll)
scalar k1_dfm = e(df_m)
scalar k1_xcond = (`"`e(xconditional)'"' == "xconditional")
scalar k1_b_yobsf = _b[yobs:F1]
scalar k1_se_yobsf = _se[yobs:F1]

sem (F1 -> x1@1 x2 x3) (x1 <- _cons@0) (yobs <- F1 w1), mean(F1)
scalar k2_ll = e(ll)
scalar k2_xcond = (`"`e(xconditional)'"' == "xconditional")
scalar k2_b_mf = _b[/mean(F1)]
scalar k2_se_mf = _se[/mean(F1)]
scalar k2_b_x2c = _b[x2:_cons]

sem (F1 -> x1@1 x2 x3) (x1 <- _cons@0) (yobs <- F1 w1), mean(F1) noxconditional
scalar k3_ll = e(ll)
scalar k3_b_mf = _b[/mean(F1)]
scalar k3_se_mf = _se[/mean(F1)]
scalar k3_b_mw = _b[/mean(w1)]

sem (F1 -> x1 x2 x3) (yobs <- F1 w1), mean(F1@0)
matrix K4 = e(b)
scalar k4_dfm = e(df_m)
scalar k4_k = colsof(K4)

sem (F1 -> x1 x2 x3) (F2 -> y1 y2 y3) (F1 -> F2) (F2 <- _cons) (y1 <- _cons@0)
scalar k5_ll = e(ll)
scalar k5_b_f2c = _b[F2:_cons]
scalar k5_se_f2c = _se[F2:_cons]

* 4. covstructure with _LEx, _OEx, _Ex, e._OEn
sem (F1 -> x1 x2 x3) (F2 -> y1 y2 y3) (yobs <- F1 F2 w1 w2), covstructure(_LEx, diagonal)
scalar v1_ll = e(ll)
scalar v1_dfm = e(df_m)
scalar v1_dfms = e(df_ms)
scalar v1_xcond = (`"`e(xconditional)'"' == "xconditional")
scalar v1_b_cw1f1 = _b[/cov(w1,F1)]

sem (F1 -> x1 x2 x3) (F2 -> y1 y2 y3) (yobs <- F1 F2 w1 w2), covstructure(_OEx, diagonal)
scalar v2_ll = e(ll)
scalar v2_dfm = e(df_m)
scalar v2_noxcond = (`"`e(xconditional)'"' == "")
scalar v2_b_cf1f2 = _b[/cov(F1,F2)]

sem (F1 -> x1 x2 x3) (F2 -> y1 y2 y3) (yobs <- F1 F2 w1 w2), covstructure(_Ex, diagonal)
scalar v3_ll = e(ll)
scalar v3_dfm = e(df_m)
scalar v3_noxcond = (`"`e(xconditional)'"' == "")
scalar v3_b_yobsf1 = _b[yobs:F1]

* 5. nomeans + fixed var(e.x1@0) single-indicator and 3-indicator latent
sem (F1 -> x1 x2 x3), nomeans
scalar n1_ll = e(ll)
scalar n1_dfm = e(df_m)
scalar n1_dfs = e(df_s)
scalar n1_b_x2 = _b[x2:F1]
scalar n1_se_x2 = _se[x2:F1]

sem (F1 -> x1) (w1 -> F1), var(e.x1@0)
scalar n2_ll = e(ll)
scalar n2_b_fw = _b[F1:w1]
scalar n2_se_fw = _se[F1:w1]
scalar n2_b_vef = _b[/var(e.F1)]
scalar n2_se_vef = _se[/var(e.F1)]

sem (F1 -> x1 x2 x3), var(e.x1@0)
scalar n3_ll = e(ll)
scalar n3_dfm = e(df_m)
scalar n3_dfms = e(df_ms)
scalar n3_b_vf = _b[/var(F1)]
scalar n3_se_vf = _se[/var(F1)]
"#;

    let case = DiffCase::new("wave2c_m15_sem_latent_mimic_xcond_covstr", script)
        .require_scalars(scalars(&[
            "m1_ll",
            "m1_dfm",
            "m1_dfms",
            "m1_c2ms",
            "m1_xcond",
            "m1_b_w1",
            "m1_se_w1",
            "m1_b_vef",
            "m1_se_vef",
            "m2_ll",
            "m2_dfm",
            "m2_dfms",
            "m2_noxcond",
            "m2_b_w1",
            "m2_se_w1",
            "m2_b_cw",
            "m2_se_cw",
            "x1_ll",
            "x1_dfm",
            "x1_dfms",
            "x1_xcond",
            "x1_b_yobsf",
            "x1_se_yobsf",
            "x1_se_yobsc",
            "x1_se_x1c",
            "x1_b_vf",
            "x1_se_vf",
            "x1_b_cov",
            "x1_se_cov",
            "x2_ll",
            "x2_dfm",
            "x2_noxcond",
            "x2_se_yobsc",
            "x2_se_x1c",
            "x2_se_vf",
            "x2_se_cov",
            "x3_se_yobsc",
            "x3_se_vf",
            "x3_se_cov",
            "x4_se_yobsc",
            "x4_se_vf",
            "x4_se_cov",
            "k1_ll",
            "k1_dfm",
            "k1_xcond",
            "k1_b_yobsf",
            "k1_se_yobsf",
            "k2_ll",
            "k2_xcond",
            "k2_b_mf",
            "k2_se_mf",
            "k2_b_x2c",
            "k3_ll",
            "k3_b_mf",
            "k3_se_mf",
            "k3_b_mw",
            "k4_dfm",
            "k4_k",
            "k5_ll",
            "k5_b_f2c",
            "k5_se_f2c",
            "v1_ll",
            "v1_dfm",
            "v1_dfms",
            "v1_xcond",
            "v1_b_cw1f1",
            "v2_ll",
            "v2_dfm",
            "v2_noxcond",
            "v2_b_cf1f2",
            "v3_ll",
            "v3_dfm",
            "v3_noxcond",
            "v3_b_yobsf1",
            "n1_ll",
            "n1_dfm",
            "n1_dfs",
            "n1_b_x2",
            "n1_se_x2",
            "n2_ll",
            "n2_b_fw",
            "n2_se_fw",
            "n2_b_vef",
            "n2_se_vef",
            "n3_ll",
            "n3_dfm",
            "n3_dfms",
            "n3_b_vf",
            "n3_se_vf",
        ]))
        .tolerances(1e-5, 1e-5);
    run(&case);
}

#[test]
fn wave2c_m15_sem_latent_vce_weights_mlmv_predict_scale_parity() {
    let _guard = engine_lock();
    let script = r#"
clear all
set seed 15303
set obs 360
gen double f1_t = rnormal() + 0.35*(rnormal()^2 - 1)
gen double f2_t = 0.6*f1_t + rnormal() + 0.3*(rnormal()^2 - 1)
gen double w1 = 0.7*f1_t + 0.6*rnormal()
gen double w2 = 0.4*w1 + 0.7*rnormal()
gen double x1 = 1.0 + 1.0*f1_t + 0.7*rnormal()
gen double x2 = 2.0 + 0.8*f1_t + 0.8*rnormal()
gen double x3 = -0.5 + 1.2*f1_t + 0.6*rnormal()
gen double y1 = 0.5 + 1.0*f2_t + 0.7*rnormal()
gen double y2 = 1.5 + 0.9*f2_t + 0.8*rnormal()
gen double y3 = -1.0 + 1.1*f2_t + 0.6*rnormal()
gen double yobs = 0.3 + 0.7*f1_t + 0.45*w1 + 0.25*x1 + 0.75*rnormal()
gen int cl = mod(_n - 1, 20) + 1
gen int fw = mod(_n, 3) + 1
gen double pw = 0.5 + runiform()

* 1. vce(robust), vce(cluster), vce(sbentler) on CFA and mixed obslat
sem (F1 -> x1 x2 x3), vce(robust)
scalar v1_se_x2 = _se[x2:F1]
scalar v1_se_vf = _se[/var(F1)]
scalar v1_no_gof = missing(e(chi2_ms))

sem (F1 -> x1 x2 x3), vce(cluster cl)
scalar v2_se_x2 = _se[x2:F1]
scalar v2_se_vf = _se[/var(F1)]
scalar v2_ncl = e(N_clust)

sem (F1 -> x1 x2 x3) (yobs <- F1 w1), vce(sbentler)
scalar v3_ll = e(ll)
scalar v3_sbcms = e(sbc_ms)
scalar v3_c2sbms = e(chi2sb_ms)
scalar v3_psbms = e(psb_ms)
scalar v3_sbcbs = e(sbc_bs)
scalar v3_c2sbbs = e(chi2sb_bs)
scalar v3_se_yobsf = _se[yobs:F1]
scalar v3_se_vf = _se[/var(F1)]
scalar v3_se_cov = _se[/cov(w1,F1)]

* 2. Weights [fw], [pw], [iw]
sem (F1 -> x1 x2 x3) [fw=fw]
scalar w1_N = e(N)
scalar w1_ll = e(ll)
scalar w1_b_x2 = _b[x2:F1]
scalar w1_se_x2 = _se[x2:F1]

sem (F1 -> x1 x2 x3) [pw=pw]
scalar w2_N = e(N)
scalar w2_ll = e(ll)
scalar w2_b_x2 = _b[x2:F1]
scalar w2_se_x2 = _se[x2:F1]

sem (F1 -> x1 x2 x3) [iw=pw]
scalar w3_N = e(N)
scalar w3_ll = e(ll)
scalar w3_se_x2 = _se[x2:F1]

* 3. standardized & replay on structural latent SEM & mixed obslat_xcond
sem (F1 -> x1 x2 x3) (F2 -> y1 y2 y3) (F1 -> F2), standardized
matrix Bst = e(b_std)
matrix Vst = e(V_std)
scalar st1_b_f2f1 = Bst[1, colnumb(Bst, "F2:F1")]
scalar st1_se_f2f1 = sqrt(Vst[rownumb(Vst, "F2:F1"), colnumb(Vst, "F2:F1")])
scalar st1_b_x1f1 = Bst[1, colnumb(Bst, "x1:F1")]
scalar st1_se_x1f1 = sqrt(Vst[rownumb(Vst, "x1:F1"), colnumb(Vst, "x1:F1")])
scalar st1_b_y1f2 = Bst[1, colnumb(Bst, "y1:F2")]
scalar st1_se_y1f2 = sqrt(Vst[rownumb(Vst, "y1:F2"), colnumb(Vst, "y1:F2")])
scalar st1_b_vef2 = Bst[1, colnumb(Bst, "/var(e.F2)")]
scalar st1_se_vef2 = sqrt(Vst[rownumb(Vst, "/var(e.F2)"), colnumb(Vst, "/var(e.F2)")])
sem, standardized level(90)
matrix Tst = r(table)
scalar st1_t_ll1 = Tst[5, 1]

sem (F1 -> x1 x2 x3) (yobs <- F1 w1), standardized
matrix Bst2 = e(b_std)
matrix Vst2 = e(V_std)
scalar st2_b_cov = Bst2[1, colnumb(Bst2, "/cov(w1,F1)")]
scalar st2_se_cov = sqrt(Vst2[rownumb(Vst2, "/cov(w1,F1)"), colnumb(Vst2, "/cov(w1,F1)")])
scalar st2_b_yobsf = Bst2[1, colnumb(Bst2, "yobs:F1")]
scalar st2_se_yobsf = sqrt(Vst2[rownumb(Vst2, "yobs:F1"), colnumb(Vst2, "yobs:F1")])

* 4. predict: xb, latent, latent(F2), xblatent, mixed+missing, nomeans
sem (F1 -> x1 x2 x3) (F2 -> y1 y2 y3) (F1 -> F2)
predict double pxb*, xb
predict double plat*, latent
predict double platF2, latent(F2)
predict double pxbl*, xblatent
scalar p1_xb1 = pxb1[1]
scalar p1_xb4 = pxb4[1]
scalar p1_lat1 = plat1[1]
scalar p1_lat2 = plat2[1]
scalar p1_latF2 = platF2[1]
scalar p1_xbl1 = pxbl1[1]

sem (F1 -> x1 x2 x3) (yobs <- x1 F1 w1)
predict double pm_xb*, xb
predict double pm_lat, latent
scalar p2_yobs = pm_xb4[1]
scalar p2_lat = pm_lat[1]
preserve
replace x1 = . in 1
predict double pmm_xb*, xb
predict double pmm_lat, latent
scalar p2_miss_x1 = pmm_xb1[1]
scalar p2_miss_yobs = pmm_xb4[1]
scalar p2_miss_lat = pmm_lat[1]
restore

sem (F1 -> x1 x2 x3), nomeans
predict double pnm_lat, latent
predict double pnm_xb*, xb
scalar p3_nm_lat = pnm_lat[1]
scalar p3_nm_xb1 = pnm_xb1[1]

* 5. method(mlmv) with missing values (CFA, robust, cluster, MIMIC, predict latent)
preserve
replace x1 = . in 1/20
replace x2 = . in 15/35
replace w1 = . in 30/50
sem (F1 -> x1 x2 x3), method(mlmv)
scalar ml1_N = e(N)
scalar ml1_Nmiss = e(N_missing)
scalar ml1_Ncc = e(N_cc)
scalar ml1_Npat = e(N_mvpat)
scalar ml1_ll = e(ll)
scalar ml1_b_x2 = _b[x2:F1]
scalar ml1_se_x2 = _se[x2:F1]
scalar ml1_b_vf = _b[/var(F1)]
scalar ml1_se_vf = _se[/var(F1)]
predict double mlat, latent
scalar ml1_lat1 = mlat[1]
scalar ml1_lat40 = mlat[40]

sem (F1 -> x1 x2 x3), method(mlmv) vce(robust)
scalar ml2_se_x2 = _se[x2:F1]
scalar ml2_se_vf = _se[/var(F1)]

sem (F1 -> x1 x2 x3) (w1 w2 -> F1), method(mlmv)
scalar ml3_ll = e(ll)
scalar ml3_dfm = e(df_m)
scalar ml3_dfms = e(df_ms)
scalar ml3_c2ms = e(chi2_ms)
scalar ml3_b_w1 = _b[F1:w1]
scalar ml3_se_w1 = _se[F1:w1]
restore

* 6. Scale (1e-8) and location (+1e6) invariance
gen double ux1 = 1e-8*x1
gen double ux2 = 1e-8*x2
gen double ux3 = 1e-8*x3
sem (F1 -> ux1 ux2 ux3)
scalar sc1_b_x2 = _b[ux2:F1]
scalar sc1_se_x2 = _se[ux2:F1]
scalar sc1_b_vf = _b[/var(F1)] * 1e16
scalar sc1_se_vf = _se[/var(F1)] * 1e16

sem (F1 -> ux1 ux2 ux3), var(F1@1)
scalar sc2_b_x1 = _b[ux1:F1] * 1e8
scalar sc2_se_x1 = _se[ux1:F1] * 1e8
scalar sc2_b_x2 = _b[ux2:F1] * 1e8

gen double sx1 = 1e4 + 1e-6*x1
gen double sx2 = 2e4 + 1e-6*x2
gen double sx3 = -1e4 + 1e-6*x3
sem (F1 -> sx1 sx2 sx3)
scalar sc3_b_x2 = _b[sx2:F1]
scalar sc3_se_x2 = _se[sx2:F1]
scalar sc3_b_vf = _b[/var(F1)] * 1e12
scalar sc3_se_vf = _se[/var(F1)] * 1e12
"#;

    let case = DiffCase::new(
        "wave2c_m15_sem_latent_vce_weights_mlmv_predict_scale",
        script,
    )
    .require_scalars(scalars(&[
        "v1_se_x2",
        "v1_se_vf",
        "v1_no_gof",
        "v2_se_x2",
        "v2_se_vf",
        "v2_ncl",
        "v3_ll",
        "v3_sbcms",
        "v3_c2sbms",
        "v3_psbms",
        "v3_sbcbs",
        "v3_c2sbbs",
        "v3_se_yobsf",
        "v3_se_vf",
        "v3_se_cov",
        "w1_N",
        "w1_ll",
        "w1_b_x2",
        "w1_se_x2",
        "w2_N",
        "w2_ll",
        "w2_b_x2",
        "w2_se_x2",
        "w3_N",
        "w3_ll",
        "w3_se_x2",
        "st1_b_f2f1",
        "st1_se_f2f1",
        "st1_b_x1f1",
        "st1_se_x1f1",
        "st1_b_y1f2",
        "st1_se_y1f2",
        "st1_b_vef2",
        "st1_se_vef2",
        "st1_t_ll1",
        "st2_b_cov",
        "st2_se_cov",
        "st2_b_yobsf",
        "st2_se_yobsf",
        "p1_xb1",
        "p1_xb4",
        "p1_lat1",
        "p1_lat2",
        "p1_latF2",
        "p1_xbl1",
        "p2_yobs",
        "p2_lat",
        "p2_miss_x1",
        "p2_miss_yobs",
        "p2_miss_lat",
        "p3_nm_lat",
        "p3_nm_xb1",
        "ml1_N",
        "ml1_Nmiss",
        "ml1_Ncc",
        "ml1_Npat",
        "ml1_ll",
        "ml1_b_x2",
        "ml1_se_x2",
        "ml1_b_vf",
        "ml1_se_vf",
        "ml1_lat1",
        "ml1_lat40",
        "ml2_se_x2",
        "ml2_se_vf",
        "ml3_ll",
        "ml3_dfm",
        "ml3_dfms",
        "ml3_c2ms",
        "ml3_b_w1",
        "ml3_se_w1",
        "sc1_b_x2",
        "sc1_se_x2",
        "sc1_b_vf",
        "sc1_se_vf",
        "sc2_b_x1",
        "sc2_se_x1",
        "sc2_b_x2",
        "sc3_b_x2",
        "sc3_se_x2",
        "sc3_b_vf",
        "sc3_se_vf",
    ]))
    .tolerances(1e-5, 1e-5);
    run(&case);
}

#[test]
fn wave2c_m15_sem_latent_r2_carbon_fixes_parity() {
    let _guard = engine_lock();
    let script = r#"
clear all
set seed 15505
set obs 360
gen double f1_t = rnormal() + 0.25*(rnormal()^2 - 1)
gen double f2_t = 0.55*f1_t + rnormal() + 0.25*(rnormal()^2 - 1)
gen double w1 = 0.5 + 0.7*f1_t + 0.6*rnormal()
gen double w2 = -0.3 + 0.4*w1 + 0.7*rnormal()
gen double x1 = 1.2 + 1.0*f1_t + 0.7*rnormal()
gen double x2 = 2.1 + 0.8*f1_t + 0.75*rnormal()
gen double x3 = -0.6 + 1.15*f1_t + 0.65*rnormal()
gen double y1 = 0.4 + 1.0*f2_t + 0.7*rnormal()
gen double y2 = 1.3 + 0.9*f2_t + 0.8*rnormal()
gen double y3 = -0.9 + 1.1*f2_t + 0.6*rnormal()
gen double yobs = 0.3 + 0.65*f1_t + 0.45*w1 + 0.2*w2 + 0.7*rnormal()
gen double mx1 = x1
gen double mx2 = x2
gen double mx3 = x3
gen double myobs = yobs
replace mx1 = . in 1/25
replace mx2 = . in 18/40
replace myobs = . in 35/50

* 1. [P1-1] Symbolic @label auto-@1 rules (non-anchor ties, singletons, first-indicator non-fallthrough, var ties)
sem (F1 -> x1 x2@a x3) (yobs <- w1@a F1)
scalar a1_ll = e(ll)
scalar a1_dfm = e(df_m)
scalar a1_dfms = e(df_ms)
scalar a1_b_x1 = _b[x1:F1]
scalar a1_se_x1 = _se[x1:F1]
scalar a1_b_x2 = _b[x2:F1]
scalar a1_se_x2 = _se[x2:F1]
scalar a1_b_vf = _b[/var(F1)]
scalar a1_se_vf = _se[/var(F1)]

sem (F1 -> x1 x2@a x3) (F2 -> y1 y2@a y3)
scalar a2_ll = e(ll)
scalar a2_dfm = e(df_m)
scalar a2_dfms = e(df_ms)
scalar a2_b_x1 = _b[x1:F1]
scalar a2_se_x1 = _se[x1:F1]
scalar a2_b_y1 = _b[y1:F2]
scalar a2_se_y1 = _se[y1:F2]
scalar a2_b_x2 = _b[x2:F1]
scalar a2_se_x2 = _se[x2:F1]
scalar a2_b_cov = _b[/cov(F1,F2)]

sem (F1 -> x1 x2 x3), var(F1@v)
scalar a3_ll = e(ll)
scalar a3_dfm = e(df_m)
scalar a3_dfms = e(df_ms)
scalar a3_b_x1 = _b[x1:F1]
scalar a3_se_x1 = _se[x1:F1]
scalar a3_b_vf = _b[/var(F1)]

sem (F1 -> x1 x2@a x3)
scalar a4_ll = e(ll)
scalar a4_dfm = e(df_m)
scalar a4_b_x1 = _b[x1:F1]
scalar a4_se_x1 = _se[x1:F1]
scalar a4_b_x2 = _b[x2:F1]

sem (F1 -> x1 x2@a x3@a)
scalar a5_ll = e(ll)
scalar a5_dfm = e(df_m)
scalar a5_dfms = e(df_ms)
scalar a5_b_x1 = _b[x1:F1]
scalar a5_b_x2 = _b[x2:F1]
scalar a5_se_x2 = _se[x2:F1]

sem (F1 -> x1@a x2 x3) (F2 -> y1 y2@a y3)
scalar a6_ll = e(ll)
scalar a6_dfm = e(df_m)
scalar a6_dfms = e(df_ms)
scalar a6_b_x1 = _b[x1:F1]
scalar a6_se_x1 = _se[x1:F1]
scalar a6_b_y1 = _b[y1:F2]
scalar a6_se_y1 = _se[y1:F2]

sem (F1 -> x1@0 x2@a x3) (F2 -> y1 y2@a y3)
scalar a7_ll = e(ll)
scalar a7_dfm = e(df_m)
scalar a7_dfms = e(df_ms)
scalar a7_b_x2 = _b[x2:F1]
scalar a7_se_x2 = _se[x2:F1]
scalar a7_b_y1 = _b[y1:F2]

sem (F1 -> x1 x2 x3), var(F1@a e.x1@a)
scalar a8_ll = e(ll)
scalar a8_dfm = e(df_m)
scalar a8_b_x1 = _b[x1:F1]
scalar a8_se_x1 = _se[x1:F1]
scalar a8_b_vf = _b[/var(F1)]

sem (F1 -> x1 x2 x3) (F2 -> y1@1 y2 y3), var(F1@a F2@a)
scalar a9_ll = e(ll)
scalar a9_dfm = e(df_m)
scalar a9_b_x1 = _b[x1:F1]
scalar a9_se_x1 = _se[x1:F1]
scalar a9_b_y1 = _b[y1:F2]
scalar a9_b_vf1 = _b[/var(F1)]

sem (F1 -> x1 x2@a x3), var(F1@a)
scalar a10_ll = e(ll)
scalar a10_dfm = e(df_m)
scalar a10_b_x1 = _b[x1:F1]
scalar a10_se_x1 = _se[x1:F1]
scalar a10_b_vf = _b[/var(F1)]

* 2. [P1-2] method(mlmv) forces noxconditional when k_ox>0 & k_lx>0 (and keeps xconditional for MIMIC k_lx==0)
sem (F1 -> mx1 mx2 mx3) (myobs <- F1 w1 w2), method(mlmv)
scalar m1_ll = e(ll)
scalar m1_dfm = e(df_m)
scalar m1_dfms = e(df_ms)
scalar m1_noxcond = (`"`e(xconditional)'"' == "")
scalar m1_se_mx1c = _se[mx1:_cons]
scalar m1_b_mw1 = _b[/mean(w1)]
scalar m1_b_vw1 = _b[/var(w1)]
scalar m1_b_cw12 = _b[/cov(w1,w2)]

sem (F1 -> x1 x2 x3) (yobs <- F1 w1), method(mlmv) xconditional
scalar m2_ll = e(ll)
scalar m2_dfm = e(df_m)
scalar m2_dfms = e(df_ms)
scalar m2_noxcond = (`"`e(xconditional)'"' == "")
scalar m2_se_x1c = _se[x1:_cons]

sem (F1 -> x1 x2 x3) (yobs <- F1 w1), method(mlmv) cov(w1*F1@0)
scalar m3_ll = e(ll)
scalar m3_dfm = e(df_m)
scalar m3_noxcond = (`"`e(xconditional)'"' == "")

sem (F1 -> mx1 mx2 mx3) (w1 w2 -> F1), method(mlmv)
scalar m4_ll = e(ll)
scalar m4_dfm = e(df_m)
scalar m4_dfms = e(df_ms)
scalar m4_xcond = (`"`e(xconditional)'"' == "xconditional")
scalar m4_se_mx1c = _se[mx1:_cons]

* 3. [P1-3] Target-side @ constraints on explicit _cons sources
sem (x1@2 x2 <- _cons)
scalar t1_ll = e(ll)
scalar t1_dfm = e(df_m)
scalar t1_b1 = _b[x1:_cons]
scalar t1_se1 = _se[x1:_cons]
scalar t1_b2 = _b[x2:_cons]
scalar t1_cov_ok = (`"`e(covariates)'"' == "_NONE")

sem (x1@2 x2 <- _cons@3)
scalar t2_ll = e(ll)
scalar t2_dfm = e(df_m)
scalar t2_b1 = _b[x1:_cons]
scalar t2_b2 = _b[x2:_cons]

sem (y1@2 y2 <- w1 _cons)
scalar t3_ll = e(ll)
scalar t3_dfm = e(df_m)
scalar t3_bw = _b[y1:w1]
scalar t3_bc = _b[y1:_cons]
scalar t3_sec = _se[y1:_cons]
scalar t3_b2c = _b[y2:_cons]

sem (x1@1 x2 x3 <- F1 _cons)
scalar t4_ll = e(ll)
scalar t4_dfm = e(df_m)
scalar t4_dfms = e(df_ms)
scalar t4_bf = _b[x1:F1]
scalar t4_bc = _b[x1:_cons]
scalar t4_sec = _se[x1:_cons]

sem (F1 -> x1 x2 x3) (F2 -> y1 y2 y3) (F1 -> F2) (F2@2 <- _cons) (y1 <- _cons@0)
scalar t5_ll = e(ll)
scalar t5_dfm = e(df_m)
scalar t5_bf2c = _b[F2:_cons]
scalar t5_sef2c = _se[F2:_cons]

* 4. [P1-4] + [P2-1] Rank-deficient fixed-@0 models, GoF suppression, sbentler, b_std, auto-omitted covs
sem (F1 -> x1 x2 x3), var(F1@0)
scalar z1_ll = e(ll)
scalar z1_rank = e(rank)
scalar z1_dfm = e(df_m)
scalar z1_ms_miss = missing(e(df_ms)) & missing(e(chi2_ms)) & missing(e(p_ms))
scalar z1_dfbs = e(df_bs)
scalar z1_c2bs = e(chi2_bs)
scalar z1_b_x1 = _b[x1:F1]
scalar z1_se_x1 = _se[x1:F1]
scalar z1_se_x2 = _se[x2:F1]
scalar z1_se_x3 = _se[x3:F1]
scalar z1_b_vf = _b[/var(F1)]
scalar z1_b_ve1 = _b[/var(e.x1)]
scalar z1_se_ve1 = _se[/var(e.x1)]
matrix Z1BS = e(b_std)
scalar z1_bstd_x1 = Z1BS[1, colnumb(Z1BS, "x1:F1")]
scalar z1_bstd_x2 = Z1BS[1, colnumb(Z1BS, "x2:F1")]
scalar z1_bstd_ve1 = Z1BS[1, colnumb(Z1BS, "/var(e.x1)")]
scalar z1_bstd_vf_miss = missing(Z1BS[1, colnumb(Z1BS, "/var(F1)")])

sem (F1 -> x1 x2 x3), var(F1@0) vce(sbentler)
scalar z2_rank = e(rank)
scalar z2_ms_miss = missing(e(df_ms)) & missing(e(chi2_ms)) & missing(e(p_ms))
scalar z2_sbcms = e(sbc_ms)
scalar z2_c2sbms = e(chi2sb_ms)
scalar z2_dfbs = e(df_bs)
scalar z2_sbcbs = e(sbc_bs)
scalar z2_c2sbbs = e(chi2sb_bs)

sem (F1 -> x1@0 x2@0 x3@0)
matrix Z3B = e(b)
scalar z3_ll = e(ll)
scalar z3_rank = e(rank)
scalar z3_dfm = e(df_m)
scalar z3_k = colsof(Z3B)
scalar z3_ms_miss = missing(e(df_ms)) & missing(e(chi2_ms))
scalar z3_dfbs = e(df_bs)
scalar z3_c2bs = e(chi2_bs)

sem (F1@0 -> x1 x2 x3)
scalar z4_ll = e(ll)
scalar z4_rank = e(rank)
scalar z4_ms_miss = missing(e(df_ms))

sem (F1 -> x1 x2 x3) (F2 -> y1 y2 y3), var(F1@0)
matrix Z5B = e(b)
scalar z5_ll = e(ll)
scalar z5_rank = e(rank)
scalar z5_dfm = e(df_m)
scalar z5_k = colsof(Z5B)
scalar z5_ms_miss = missing(e(df_ms)) & missing(e(chi2_ms))
scalar z5_dfbs = e(df_bs)
scalar z5_c2bs = e(chi2_bs)

sem (F1 -> x1 x2 x3) (F2 -> y1 y2 y3), var(F1@0) vce(sbentler)
scalar z6_rank = e(rank)
scalar z6_ms_miss = missing(e(df_ms)) & missing(e(chi2_ms))
scalar z6_sbcms = e(sbc_ms)
scalar z6_c2sbms = e(chi2sb_ms)
scalar z6_sbcbs = e(sbc_bs)

sem (F1 -> x1 x2 x3), var(e.x1@0) cov(e.x1*e.x2)
matrix Z7B = e(b)
scalar z7_ll = e(ll)
scalar z7_rank = e(rank)
scalar z7_dfm = e(df_m)
scalar z7_dfms = e(df_ms)
scalar z7_k = colsof(Z7B)
scalar z7_c2ms = e(chi2_ms)

sem (F1 -> x1 x2 x3) (F2 -> y1@1 y2 y3) (F1 -> F2), var(e.F2@0)
scalar z8_ll = e(ll)
scalar z8_rank = e(rank)
scalar z8_dfm = e(df_m)
scalar z8_dfms = e(df_ms)
scalar z8_c2ms = e(chi2_ms)

* 5. [P3-1] e(covariates) on @0-only predictors
sem (F1 -> x1 x2 x3) (x1 <- w1@0)
scalar p3_c1_ok = (`"`e(covariates)'"' == "_NONE") & (`"`e(oxvars)'"' == "w1") & (`"`e(mvars)'"' == "x2 x3")

sem (y1 <- w1@0 w2)
scalar p3_c2_ok = (`"`e(covariates)'"' == "w2") & (`"`e(oxvars)'"' == "w1 w2")

sem (F1 -> x1 x2 x3) (yobs <- x1@0 F1)
scalar p3_c3_ok = (`"`e(covariates)'"' == "_NONE") & (`"`e(ivars)'"' == "x1") & (`"`e(mvars)'"' == "x2 x3")
"#;

    let case = DiffCase::new("wave2c_m15_sem_latent_r2_carbon_fixes", script)
        .require_scalars(scalars(&[
            "a1_ll",
            "a1_dfm",
            "a1_dfms",
            "a1_b_x1",
            "a1_se_x1",
            "a1_b_x2",
            "a1_se_x2",
            "a1_b_vf",
            "a1_se_vf",
            "a2_ll",
            "a2_dfm",
            "a2_dfms",
            "a2_b_x1",
            "a2_se_x1",
            "a2_b_y1",
            "a2_se_y1",
            "a2_b_x2",
            "a2_se_x2",
            "a2_b_cov",
            "a3_ll",
            "a3_dfm",
            "a3_dfms",
            "a3_b_x1",
            "a3_se_x1",
            "a3_b_vf",
            "a4_ll",
            "a4_dfm",
            "a4_b_x1",
            "a4_se_x1",
            "a4_b_x2",
            "a5_ll",
            "a5_dfm",
            "a5_dfms",
            "a5_b_x1",
            "a5_b_x2",
            "a5_se_x2",
            "a6_ll",
            "a6_dfm",
            "a6_dfms",
            "a6_b_x1",
            "a6_se_x1",
            "a6_b_y1",
            "a6_se_y1",
            "a7_ll",
            "a7_dfm",
            "a7_dfms",
            "a7_b_x2",
            "a7_se_x2",
            "a7_b_y1",
            "a8_ll",
            "a8_dfm",
            "a8_b_x1",
            "a8_se_x1",
            "a8_b_vf",
            "a9_ll",
            "a9_dfm",
            "a9_b_x1",
            "a9_se_x1",
            "a9_b_y1",
            "a9_b_vf1",
            "a10_ll",
            "a10_dfm",
            "a10_b_x1",
            "a10_se_x1",
            "a10_b_vf",
            "m1_ll",
            "m1_dfm",
            "m1_dfms",
            "m1_noxcond",
            "m1_se_mx1c",
            "m1_b_mw1",
            "m1_b_vw1",
            "m1_b_cw12",
            "m2_ll",
            "m2_dfm",
            "m2_dfms",
            "m2_noxcond",
            "m2_se_x1c",
            "m3_ll",
            "m3_dfm",
            "m3_noxcond",
            "m4_ll",
            "m4_dfm",
            "m4_dfms",
            "m4_xcond",
            "m4_se_mx1c",
            "t1_ll",
            "t1_dfm",
            "t1_b1",
            "t1_se1",
            "t1_b2",
            "t1_cov_ok",
            "t2_ll",
            "t2_dfm",
            "t2_b1",
            "t2_b2",
            "t3_ll",
            "t3_dfm",
            "t3_bw",
            "t3_bc",
            "t3_sec",
            "t3_b2c",
            "t4_ll",
            "t4_dfm",
            "t4_dfms",
            "t4_bf",
            "t4_bc",
            "t4_sec",
            "t5_ll",
            "t5_dfm",
            "t5_bf2c",
            "t5_sef2c",
            "z1_ll",
            "z1_rank",
            "z1_dfm",
            "z1_ms_miss",
            "z1_dfbs",
            "z1_c2bs",
            "z1_b_x1",
            "z1_se_x1",
            "z1_se_x2",
            "z1_se_x3",
            "z1_b_vf",
            "z1_b_ve1",
            "z1_se_ve1",
            "z1_bstd_x1",
            "z1_bstd_x2",
            "z1_bstd_ve1",
            "z1_bstd_vf_miss",
            "z2_rank",
            "z2_ms_miss",
            "z2_sbcms",
            "z2_c2sbms",
            "z2_dfbs",
            "z2_sbcbs",
            "z2_c2sbbs",
            "z3_ll",
            "z3_rank",
            "z3_dfm",
            "z3_k",
            "z3_ms_miss",
            "z3_dfbs",
            "z3_c2bs",
            "z4_ll",
            "z4_rank",
            "z4_ms_miss",
            "z5_ll",
            "z5_rank",
            "z5_dfm",
            "z5_k",
            "z5_ms_miss",
            "z5_dfbs",
            "z5_c2bs",
            "z6_rank",
            "z6_ms_miss",
            "z6_sbcms",
            "z6_c2sbms",
            "z6_sbcbs",
            "z7_ll",
            "z7_rank",
            "z7_dfm",
            "z7_dfms",
            "z7_k",
            "z7_c2ms",
            "z8_ll",
            "z8_rank",
            "z8_dfm",
            "z8_dfms",
            "z8_c2ms",
            "p3_c1_ok",
            "p3_c2_ok",
            "p3_c3_ok",
        ]))
        .tolerances(1e-5, 1e-5);
    run(&case);
}

#[test]
fn wave2c_m15_sem_latent_errors_and_fail_closed_unit() {
    let mut session = StataSession::new(std::env::temp_dir());
    let setup = r#"
clear all
set seed 15404
set obs 120
gen double f1 = rnormal()
gen double x1 = 1.0*f1 + 0.7*rnormal()
gen double x2 = 0.8*f1 + 0.7*rnormal()
gen double x3 = 1.2*f1 + 0.7*rnormal()
gen double y1 = 0.6*f1 + 0.7*rnormal()
gen double y2 = 0.9*f1 + 0.7*rnormal()
gen double y3 = 1.1*f1 + 0.7*rnormal()
gen double w1 = rnormal()
gen double yobs = 0.5*w1 + rnormal()
gen double UpY = yobs
"#;
    session.run_script(setup).expect("setup failed");

    let expected_rcs: &[(&str, i32)] = &[
        ("sem (yobs <- w1), latent(Unused)", 198),
        ("sem (F1 -> x1 x2 x3), latent(F1) latent(F2)", 198),
        ("sem (F1 -> x1 x2 x3), nocapslatent", 111),
        ("sem (l1 -> x1 x2 x3), la(l1)", 198),
        ("sem (UpY <- x1)", 503),
        ("sem (yobs <- w1) (UpY <- x1)", 503),
        ("sem (yobs <- w1) (UpY <- x1), var(e.UpY@1)", 503),
        // Disconnected latent cycles / chains not reaching any observed endogenous variable.
        (
            "sem (yobs <- w1) (F1 -> F2@0.5) (F2 -> F1@0.5), var(e.F1@1 e.F2@1)",
            503,
        ),
        ("sem (yobs <- w1) (F1 -> F2) (F2 -> F1)", 503),
        ("sem (yobs <- w1) (F1 -> F2@0.5) (F2 -> F1@0.5)", 503),
        ("sem (yobs <- w1) (G -> F1) (F1 -> F2)", 503),
        ("sem (F1 -> x1 x2 x3), cov(F1*e.x1)", 498),
        (
            "sem (F1 -> x1 x2 x3) (F2 -> y1 y2 y3) (F1 -> F2), var(F2@1)",
            498,
        ),
        ("sem (F1 -> x1 x2 x3), cov(e.F1*e.x1)", 198),
        (
            "sem (F1 -> x1 x2 x3) (F2 -> y1 y2 y3) (F1 -> F2), cov(F1*e.F2)",
            498,
        ),
        ("sem (F1 -> x1 x2 x3), var(F2@1)", 111),
        // Locally underidentified latent models fail closed with r(430).
        ("sem (F1 -> x1) (w1 -> F1)", 430),
        ("sem (F1 -> x1@0 x2@0 x3)", 430),
        // Nonzero fixed or symbolic covariances on zero-variance endpoints fail with r(430).
        ("sem (F1 -> x1 x2 x3), var(e.x1@0) cov(e.x1*e.x2@0.1)", 430),
        (
            "sem (F1 -> x1 x2 x3) (F2 -> y1 y2 y3), var(F1@0) cov(F1*F2@0.1)",
            430,
        ),
        (
            "sem (F1 -> x1 x2 x3), var(e.x1@0) cov(e.x1*e.x2@a e.x2*e.x3@a)",
            430,
        ),
        (
            "sem (F1 -> x1 x2 x3) (F2 -> y1 y2 y3), covstructure(_LEx, exchangeable)",
            199,
        ),
        ("sem (F1 -> x1 x2 x3), covstructure(_lEx, diagonal)", 111),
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

    // Predict errors & fail-closed scores after latent sem.
    session
        .run_script("sem (F1 -> x1 x2 x3)")
        .expect("cfa should succeed");
    let pred_rcs: &[(&str, i32)] = &[
        ("predict pl_bad, latent(w1)", 111),
        ("predict pxbl_bad, xblatent", 198),
        ("predict psc*, scores", 199),
    ];
    for &(cmd, want_rc) in pred_rcs {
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

    // Runaway boundary iterate when auto-@1 anchors a near-zero cross-loading must fail
    // closed with r(430) rather than accepting a flat-LL plateau before Newton convergence.
    let runaway_setup = r#"
clear all
set seed 202605
set obs 300
gen double f1_t = rnormal()
gen double f2_t = 0.55*f1_t + rnormal()
gen double x1 = 1.2 + 1.0*f1_t + 0.7*rnormal()
gen double x2 = 2.1 + 0.8*f1_t + 0.75*rnormal()
gen double x3 = -0.6 + 1.15*f1_t + 0.65*rnormal()
gen double y1 = 0.4 + 1.0*f2_t + 0.7*rnormal()
gen double y2 = 1.3 + 0.9*f2_t + 0.8*rnormal()
gen double y3 = -0.9 + 1.1*f2_t + 0.6*rnormal()
"#;
    session
        .run_script(runaway_setup)
        .expect("runaway setup failed");
    let err = session
        .run_script("sem (F1 -> x1 x2 x3 y1) (F2 -> y1 y2 y3 x3)")
        .expect_err("expected r(430) on runaway cross-loaded boundary");
    assert_eq!(err.rc(), 430, "expected r(430), got r({}): {err}", err.rc());
}
