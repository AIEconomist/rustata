//! Clean-room synthetic differential parity tests:
//! 1. `margins.rs` TS-before-FV syntax in `marginlist` and `dydx()` (`L.i.f`, `l.i.f`, `L1.i.f`,
//!    `L2.i.f`, `Li.f`, `iL.f`, `L1i.f`, `L2i.f`, `L.1.f`, `L.0bn.f`, `L.i1.f`, `L.i(1 2).f`,
//!    `L.i(1 2)bn.f`, `L.r.f`, `L.rb1.f`, `L.ib2.f`, `Lib2.f`, `ib2L.f`, `L.i.f#h`, `L.i.f##h`,
//!    `dydx(L.i.f)`, `dydx(Li.f)`, `dydx(iL.f)`, `dydx(L.c.x)`, `dydx(Lc.x)`, `dydx(cL.x)`,
//!    across `regress`, `ologit`, and `mlogit`).
//! 2. `margins.rs` standalone `margins` after `stcox` (`e(cmd) == "cox"`): default / `predict(hr)` /
//!    `predict(nohr)`, `predict(xb)`, `predict(... nooffset)`, `r(predict_label)`, `dydx`/`eydx`/
//!    `dyex`/`eyex`, `at()`, `over()`, `contrast`, `strata()`, `offset()`, `vce(robust|cluster)`,
//!    `[fw]`/`[pw]`/`[iw]`, and `_st == 0` sample exclusion.
//! 3. `margins.rs` backlog closure (`P2-R2-1` inline `ib#.g`/`b#.g`/`ib(last)`/
//!    `ib(first)`/`ib(freq)`/`ib99.g` contrast base + strict `r(198)` on any `bn` under contrast;
//!    `P3-R2-1` leading `rb#.g` followed by explicit levels vs `1.g rb0.g` -> `r(175)`).
//! 4. `sem.rs` Full-Information Maximum Likelihood (`sem ..., method(mlmv)`): partial missingness
//!    in endogenous & exogenous variables, all-missing row exclusion, pattern-grouped EM saturated
//!    moments (`e(means)`, `e(S)`, `e(moments_type) = "saturated"`), `e(N_missing)` cell counts,
//!    `e(N_cc)`, `e(N_mvpat)`, exact `chi2_ms`/`chi2_bs`, `vce(robust|cluster)`, `[fw]`/`[pw]`/
//!    `[iw]`, `nomeans`, `nocons`, `cov()`, `var()`, `means()`, fixed & equality constraints,
//!    non-recursive cycles, `standardized`, `allmissing`, automatic `noxconditional` iff any
//!    `oxvar` has missing values, `predict, xb` conditional-Gaussian imputation, and scale/shift
//!    invariance.

use std::sync::{Mutex, MutexGuard};

use rustata_kernel::session::{StataScalar, StataSession};
use rustata_stata_test::{DiffCase, GoldenStore, live_engine_lock, run_case_from_env, scalar_key};

static ENGINE_LOCK: Mutex<()> = Mutex::new(());

fn engine_lock() -> Option<MutexGuard<'static, ()>> {
    live_engine_lock(&ENGINE_LOCK)
}

fn run(case: &DiffCase) {
    run_case_from_env(case, &GoldenStore::workspace_default())
        .unwrap_or_else(|e| panic!("wave2c_m13 parity failed for {}: {e:?}", case.case_id));
}

fn scalars(names: &[&str]) -> Vec<String> {
    names.iter().map(|n| scalar_key::scalar(n)).collect()
}

// Good test, 2026-12-23: a margins change made a lagged-factor margins command fail with r(198); an
// earlier one also mislabelled base levels in column names.
#[test]
fn wave2c_m13_margins_lif_stcox_r2_parity() {
    let _guard = engine_lock();
    let script = r#"
clear all
set seed 13101

* === PART 1: TS-before-FV marginlist & dydx() ===
set obs 240
gen int id = ceil(_n / 8)
bysort id: gen int t = _n
xtset id t
gen byte f = floor(runiform() * 3)
gen byte h = floor(runiform() * 2)
gen double x = rnormal()
gen double y = 1.1 + 0.7*(L.f == 1) - 0.5*(L.f == 2) + 0.4*(L2.f == 1) - 0.3*(L2.f == 2) ///
    + 0.45*h + 0.3*(L.f == 1)*h + 0.65*L.x + rnormal()
quietly summ y
gen byte yord = cond(y < r(mean) - 0.5, 1, cond(y < r(mean) + 0.5, 2, 3))

quietly regress y L.i.f##i.h L2.i.f c.L.x

margins L.i.f
matrix ts1_b = r(b)
matrix ts1_V = r(V)

margins l.i.f
matrix ts2_b = r(b)

margins L1.i.f
matrix ts3_b = r(b)

margins L2.i.f
matrix ts4_b = r(b)
matrix ts4_V = r(V)

margins Li.f
matrix ts5_b = r(b)

margins iL.f
matrix ts6_b = r(b)

margins L1i.f
matrix ts7_b = r(b)

margins L2i.f
matrix ts8_b = r(b)

margins L.1.f
matrix ts9_b = r(b)

margins L.0bn.f
matrix ts10_b = r(b)

margins L.i1.f
matrix ts11_b = r(b)

margins L.i(1 2).f
matrix ts12_b = r(b)

margins L.i(1 2)bn.f
matrix ts13_b = r(b)

margins L.r.f
matrix ts14_b = r(b)
matrix ts14_V = r(V)

margins L.rb1.f
matrix ts15_b = r(b)

margins L.i.f, contrast
matrix ts16_b = r(b)
matrix ts16_V = r(V)

margins L.ib2.f, contrast
matrix ts17_b = r(b)

margins Lib2.f, contrast
matrix ts18_b = r(b)

margins ib2L.f, contrast
matrix ts19_b = r(b)

margins L.i.f#h
matrix ts20_b = r(b)

margins L.i.f##h
matrix ts21_b = r(b)

margins, dydx(L.i.f)
matrix tsd1_b = r(b)
matrix tsd1_V = r(V)

margins, dydx(Li.f)
matrix tsd2_b = r(b)

margins, dydx(iL.f)
matrix tsd3_b = r(b)

margins, dydx(L.c.x)
matrix tsd4_b = r(b)
matrix tsd4_V = r(V)

margins, dydx(Lc.x)
matrix tsd5_b = r(b)

margins, dydx(cL.x)
matrix tsd6_b = r(b)

* R2 P1-3 + P2-3: rb1L/rL/Lr/Lrb1/i.L.i.f and dydx() TS+level/base forms
margins rb1L.f
matrix ts22_b = r(b)
margins rL.f
matrix ts23_b = r(b)
margins Lr.f
matrix ts24_b = r(b)
margins Lrb1.f
matrix ts25_b = r(b)
margins i.L.i.f
matrix ts26_b = r(b)

margins, dydx(L.1.f)
matrix tsd7_b = r(b)
margins, dydx(L.i1.f)
matrix tsd8_b = r(b)
margins, dydx(L.0bn.f)
matrix tsd9_b = r(b)
margins, dydx(L.i(1 2).f)
matrix tsd10_b = r(b)
margins, dydx(L.ib2.f)
matrix tsd11_b = r(b)
margins, dydx(Lib2.f)
matrix tsd12_b = r(b)
margins, dydx(ib2L.f)
matrix tsd13_b = r(b)
margins, dydx(1L.f)
matrix tsd14_b = r(b)
margins, dydx(i1.L.f)
matrix tsd15_b = r(b)
margins, dydx(i(1 2).L.f)
matrix tsd16_b = r(b)

quietly ologit yord L.i.f i.h c.L.x
margins L.i.f, predict(outcome(2))
matrix tsol1_b = r(b)
matrix tsol1_V = r(V)

margins L.ib2.f, contrast predict(outcome(2))
matrix tsol2_b = r(b)

margins, dydx(L.1.f) predict(outcome(2))
matrix tsol3_b = r(b)

margins rb1L.f, predict(outcome(2))
matrix tsol4_b = r(b)

quietly mlogit yord L.i.f i.h c.L.x
margins L.i.f, predict(outcome(2))
matrix tsml1_b = r(b)
matrix tsml1_V = r(V)

margins, dydx(L.1.f) predict(outcome(2))
matrix tsml2_b = r(b)

margins rb1L.f, predict(outcome(2))
matrix tsml3_b = r(b)

* R4 P1-R3-1: single-indicator TS factor `1.L.f` in dydx()/eydx() across regress/logit/ologit/mlogit
quietly regress y 1.L.f c.x
margins, dydx(L.1.f)
matrix ts1i_b = r(b)
matrix ts1i_V = r(V)
margins, dydx(1L.f)
matrix ts1i_1L_b = r(b)
margins, dydx(1.L.f)
matrix ts1i_1dL_b = r(b)
margins, dydx(L.f)
matrix ts1i_Lf_b = r(b)
margins, dydx(x L.1.f)
matrix ts1i_ord_b = r(b)
margins, dydx(L.f L.1.f)
matrix ts1i_ded_b = r(b)
margins, eydx(L.1.f)
matrix ts1i_ey_b = r(b)

gen byte yb_ts = (y > 1.2)
quietly logit yb_ts 1.L.f c.x
margins, dydx(L.1.f)
matrix ts1i_lg_b = r(b)
matrix ts1i_lg_V = r(V)

quietly ologit yord 1.L.f c.x
margins, dydx(L.1.f) predict(outcome(2))
matrix ts1i_ol_b = r(b)
matrix ts1i_ol_V = r(V)

quietly mlogit yord 1.L.f c.x
margins, dydx(L.1.f) predict(outcome(2))
matrix ts1i_ml_b = r(b)
matrix ts1i_ml_V = r(V)

* === PART 2: Standalone margins after stcox ===
clear
set seed 13102
set obs 220
gen double x = rnormal()
gen byte g = mod(_n, 3)
gen byte st = mod(_n, 2)
gen int cl = ceil(_n / 11)
gen int fw = 1 + mod(_n, 3)
gen double pw = 0.5 + mod(_n, 4) * 0.5
gen double iw = 0.75 + mod(_n, 3) * 0.25
gen double off = 0.15 * rnormal()
gen double t = -ln(runiform()) / exp(0.45*x + 0.35*(g == 1) - 0.4*(g == 2) + off)
replace t = 0 in 1/10
gen byte d = (runiform() < 0.72)
stset t, failure(d)

quietly stcox x i.g, strata(st) offset(off)

margins
matrix cx1_b = r(b)
matrix cx1_V = r(V)
matrix cx1_t = r(table)
scalar cx1_N = r(N)
scalar cx1_pl_ok = (`"`r(predict_label)'"' == "Predicted hazard ratio")

margins, predict(hr)
matrix cx2_b = r(b)
matrix cx2_V = r(V)

margins, predict(nohr)
matrix cx3_b = r(b)

margins, predict(xb)
matrix cx4_b = r(b)
matrix cx4_V = r(V)
scalar cx4_pl_ok = (`"`r(predict_label)'"' == "Linear prediction")

margins, predict(xb nooffset)
matrix cx5_b = r(b)

margins, predict(hr nooffset)
matrix cx6_b = r(b)

margins, predict(nohr nooffset)
matrix cx7_b = r(b)

margins, predict(nooffset)
matrix cx8_b = r(b)

margins g
matrix cx9_b = r(b)
matrix cx9_V = r(V)

margins, dydx(x g)
matrix cx10_b = r(b)
matrix cx10_V = r(V)

margins, eydx(x)
matrix cx11_b = r(b)

margins, dyex(x)
matrix cx12_b = r(b)

margins, eyex(x)
matrix cx13_b = r(b)

margins, at(x=(0 1))
matrix cx14_b = r(b)
matrix cx14_V = r(V)

margins, over(st)
matrix cx15_b = r(b)
matrix cx15_V = r(V)

margins g, contrast
matrix cx16_b = r(b)
matrix cx16_V = r(V)

margins, at(x=(0 1)) contrast(atcontrast(r))
matrix cx17_b = r(b)

quietly stcox x i.g, vce(robust)
margins g
matrix cx18_b = r(b)
matrix cx18_V = r(V)

quietly stcox x i.g, vce(cluster cl)
margins g
matrix cx19_b = r(b)
matrix cx19_V = r(V)

stset t [fw=fw], failure(d)
quietly stcox x i.g
margins g
matrix cx20_b = r(b)
matrix cx20_V = r(V)
scalar cx20_N = r(N)

stset t [pw=pw], failure(d)
quietly stcox x i.g
margins g
matrix cx21_b = r(b)
matrix cx21_V = r(V)
scalar cx21_N = r(N)

stset t [iw=iw], failure(d)
quietly stcox x i.g
margins g
matrix cx22_b = r(b)
matrix cx22_V = r(V)
scalar cx22_N = r(N)

* === PART 3: Gemini Carbon M12 R2 Backlog (P2-R2-1 & P3-R2-1) ===
clear
set seed 13103
set obs 200
gen byte g = cond(_n <= 40, 0, cond(_n <= 130, 1, 2))
gen byte h = mod(_n, 2)
gen double x = rnormal()
gen double y = 1.0 + 0.6*(g == 1) - 0.5*(g == 2) + 0.4*h + 0.35*(g == 1)*h + 0.5*x + rnormal()
quietly summ y
gen byte yord = cond(y < r(mean) - 0.4, 1, cond(y < r(mean) + 0.4, 2, 3))

quietly regress y i.g##i.h c.x

* Plain margins ib2.g stays unchanged ([0bn.g 1.g 2.g])
margins ib2.g
matrix r2_plain_b = r(b)

* Inline base override under `, contrast`
margins ib2.g, contrast
matrix r2_ib2_b = r(b)
matrix r2_ib2_V = r(V)

margins b2.g, contrast
matrix r2_b2_b = r(b)

margins ib(last).g, contrast
matrix r2_last_b = r(b)

margins ib(first).g, contrast
matrix r2_first_b = r(b)

margins ib(freq).g, contrast
matrix r2_freq_b = r(b)

margins ib2.g#h, contrast
matrix r2_int_b = r(b)
matrix r2_int_V = r(V)

margins ib99.g, contrast
matrix r2_ib99_b = r(b)
matrix r2_ib99_e = r(error)

* Leading rb#.g + explicit levels (P3-R2-1)
margins rb0.g 1.g
matrix r3_rb0_1_b = r(b)
matrix r3_rb0_1_V = r(V)

margins rb2.g 1.g
matrix r3_rb2_1_b = r(b)
matrix r3_rb2_1_V = r(V)

margins rb99.g 1.g
matrix r3_rb99_1_b = r(b)
matrix r3_rb99_1_e = r(error)

margins rb0.g 1.g 2.g
matrix r3_rb0_12_b = r(b)

margins rb1.g 0.g 2.g
matrix r3_rb1_02_b = r(b)

margins r.g 1.g 2.g
matrix r3_r_12_b = r(b)

margins 1.g 2.g rb1.g
matrix r3_12_rb1_b = r(b)

* R2 P1-2: bn without active contrast axis, leading ib#. + explicit levels, interactions
margins 1bn.g, at(x=(0 1)) contrast(marginswithin)
matrix r2_bn_mw_b = r(b)

margins ibn.g r.h
matrix r2_bn_rh_b = r(b)

margins 1bn.g r.h
matrix r2_1bn_rh_b = r(b)

margins ibn.g#r.h
matrix r2_bn_irh_b = r(b)

margins ibn.g r.h, contrast(marginswithin)
matrix r2_bn_rhmw_b = r(b)

margins ib2.g 0.g 1.g, contrast
matrix r2_ib2_01_b = r(b)

margins ib2.g 1.g, contrast
matrix r2_ib2_1_b = r(b)

margins ib2.g 1.g
matrix r2_ib2_1p_b = r(b)

margins 0.g 2.g ib2.g, contrast
matrix r2_02_ib2_b = r(b)

margins 0.g 1.g ib(last).g, contrast
matrix r2_01_last_b = r(b)

margins 1.g 2.g ib(first).g, contrast
matrix r2_12_first_b = r(b)

margins ib2.g#h 1.g#h, contrast
matrix r2_ib2h_1h_b = r(b)

margins rb0.g#h 1.g#h
matrix r3_rb0h_1h_b = r(b)

margins rb2.g#h 1.g#h
matrix r3_rb2h_1h_b = r(b)

margins rb99.g#h 1.g#h
matrix r3_rb99h_1h_b = r(b)
matrix r3_rb99h_1h_e = r(error)

* R3 P1-R2-1 & P1-R2-2: partial-grid interaction contrasts + singleton-axis bn + base-only dydx
gen byte h1_const = 0
gen byte h_hole = h
replace h_hole = 0 if g == 2
margins rb0.g#rb0.h 1.g#1.h
matrix r3_pg_rb00_b = r(b)
matrix r3_pg_rb00_V = r(V)
matrix r3_pg_rb00_e = r(error)
matrix r3_pg_rb00_L = r(L)

margins ib2.g#ib1.h 1.g#0.h, contrast
matrix r3_pg_ib21_b = r(b)
matrix r3_pg_ib21_V = r(V)
matrix r3_pg_ib21_e = r(error)
matrix r3_pg_ib21_L = r(L)

margins 1.g#0.h 2.g#1.h, contrast
matrix r3_pg_1021_b = r(b)
matrix r3_pg_1021_e = r(error)

margins 1.g#0.h 1.g#1.h 2.g#0.h, contrast
matrix r3_pg_3cell_b = r(b)
matrix r3_pg_3cell_L = r(L)

margins, over(r.g r.h_hole)
matrix r3_pg_ovh_b = r(b)
matrix r3_pg_ovh_L = r(L)

* R4 P2-R3-1: >=3x3 sparse over() grid with all-absent Kronecker contrast rows (err=0, valid joint Wald)
gen byte g4 = mod(_n, 4)
gen byte h4_b = cond(g4 == 0, cond(_n <= 100, 0, 1), cond(g4 == 1, 0, g4))
margins, over(rb1.g4 rb1.h4_b)
matrix r4_sp_b = r(b)
matrix r4_sp_e = r(error)
matrix r4_sp_L = r(L)
matrix r4_sp_F = r(F)
matrix r4_sp_df = r(df)

margins 1bn.g, contrast(atjoint marginswithin)
matrix r3_bn_at0_b = r(b)

margins 1bn.g, at(x=0) contrast(atjoint marginswithin)
matrix r3_bn_at1_b = r(b)

margins 1bn.g, contrast(overjoint marginswithin)
matrix r3_bn_ov0_b = r(b)

margins 1bn.g, over(h1_const) contrast(overjoint marginswithin)
matrix r3_bn_ov1_b = r(b)

margins 1bn.g, contrast(predictjoint marginswithin)
matrix r3_bn_pr0_b = r(b)

gen byte ybin = (y > 1.2)
quietly logit ybin i.g##i.h c.x
margins rb0.g#rb0.h 1.g#1.h
matrix r3_lg_rb00_b = r(b)
matrix r3_lg_rb00_V = r(V)
margins ib2.g#ib1.h 1.g#0.h, contrast
matrix r3_lg_ib21_b = r(b)

* Ordered & multinomial parity for P2-R2-1, P3-R2-1, R2 P1-2, R3 P1-R2-1/P1-R2-2/P2-R2-1
quietly ologit yord i.g i.h c.x
margins ib2.g, contrast predict(outcome(2))
matrix r2_ol_b = r(b)
margins rb2.g 1.g, predict(outcome(2))
matrix r3_ol_b = r(b)
margins 1bn.g, contrast(marginswithin)
matrix r2_ol_bnmw_b = r(b)
margins 1bn.g, predict(outcome(2)) contrast(predictjoint marginswithin)
matrix r3_ol_bnpj1_b = r(b)
margins ibn.g r.h, predict(outcome(2))
matrix r2_ol_bnrh_b = r(b)
margins ib2.g 1.g, contrast predict(outcome(2))
matrix r2_ol_ib21_b = r(b)
margins rb0.g#h 1.g#h, predict(outcome(2))
matrix r3_ol_rb0h_b = r(b)
margins rb0.g#rb0.h 1.g#1.h, predict(outcome(2))
matrix r3_ol_rb00_b = r(b)
margins ib2.g#ib1.h 1.g#0.h, contrast predict(outcome(2))
matrix r3_ol_ib21_b = r(b)
margins, dydx(0bn.g) predict(outcome(2))
matrix r3_ol_d0bn_b = r(b)

quietly mlogit yord i.g i.h c.x
margins ib2.g, contrast predict(outcome(2))
matrix r2_ml_b = r(b)
margins rb2.g 1.g, predict(outcome(2))
matrix r3_ml_b = r(b)
margins 1bn.g, contrast(marginswithin)
matrix r2_ml_bnmw_b = r(b)
margins 1bn.g, predict(outcome(2)) contrast(predictjoint marginswithin)
matrix r3_ml_bnpj1_b = r(b)
margins ib2.g 1.g, contrast predict(outcome(2))
matrix r2_ml_ib21_b = r(b)
margins rb0.g#h 1.g#h, predict(outcome(2))
matrix r3_ml_rb0h_b = r(b)
margins rb0.g#rb0.h 1.g#1.h, predict(outcome(2))
matrix r3_ml_rb00_b = r(b)
margins ib2.g#ib1.h 1.g#0.h, contrast predict(outcome(2))
matrix r3_ml_ib21_b = r(b)
margins, dydx(0bn.g) predict(outcome(2))
matrix r3_ml_d0bn_b = r(b)
"#;

    let case = DiffCase::new("wave2c_m13_margins_lif_stcox_r2", script)
        .require_scalars(scalars(&[
            "cx1_N",
            "cx1_pl_ok",
            "cx4_pl_ok",
            "cx20_N",
            "cx21_N",
            "cx22_N",
        ]))
        .require_matrices([
            "ts1_b",
            "ts1_V",
            "ts2_b",
            "ts3_b",
            "ts4_b",
            "ts4_V",
            "ts5_b",
            "ts6_b",
            "ts7_b",
            "ts8_b",
            "ts9_b",
            "ts10_b",
            "ts11_b",
            "ts12_b",
            "ts13_b",
            "ts14_b",
            "ts14_V",
            "ts15_b",
            "ts16_b",
            "ts16_V",
            "ts17_b",
            "ts18_b",
            "ts19_b",
            "ts20_b",
            "ts21_b",
            "ts22_b",
            "ts23_b",
            "ts24_b",
            "ts25_b",
            "ts26_b",
            "tsd1_b",
            "tsd1_V",
            "tsd2_b",
            "tsd3_b",
            "tsd4_b",
            "tsd4_V",
            "tsd5_b",
            "tsd6_b",
            "tsd7_b",
            "tsd8_b",
            "tsd9_b",
            "tsd10_b",
            "tsd11_b",
            "tsd12_b",
            "tsd13_b",
            "tsd14_b",
            "tsd15_b",
            "tsd16_b",
            "tsol1_b",
            "tsol1_V",
            "tsol2_b",
            "tsol3_b",
            "tsol4_b",
            "tsml1_b",
            "tsml1_V",
            "tsml2_b",
            "tsml3_b",
            "ts1i_b",
            "ts1i_V",
            "ts1i_1L_b",
            "ts1i_1dL_b",
            "ts1i_Lf_b",
            "ts1i_ord_b",
            "ts1i_ded_b",
            "ts1i_ey_b",
            "ts1i_lg_b",
            "ts1i_lg_V",
            "ts1i_ol_b",
            "ts1i_ol_V",
            "ts1i_ml_b",
            "ts1i_ml_V",
            "cx1_b",
            "cx1_V",
            "cx1_t",
            "cx2_b",
            "cx2_V",
            "cx3_b",
            "cx4_b",
            "cx4_V",
            "cx5_b",
            "cx6_b",
            "cx7_b",
            "cx8_b",
            "cx9_b",
            "cx9_V",
            "cx10_b",
            "cx10_V",
            "cx11_b",
            "cx12_b",
            "cx13_b",
            "cx14_b",
            "cx14_V",
            "cx15_b",
            "cx15_V",
            "cx16_b",
            "cx16_V",
            "cx17_b",
            "cx18_b",
            "cx18_V",
            "cx19_b",
            "cx19_V",
            "cx20_b",
            "cx20_V",
            "cx21_b",
            "cx21_V",
            "cx22_b",
            "cx22_V",
            "r2_plain_b",
            "r2_ib2_b",
            "r2_ib2_V",
            "r2_b2_b",
            "r2_last_b",
            "r2_first_b",
            "r2_freq_b",
            "r2_int_b",
            "r2_int_V",
            "r2_ib99_b",
            "r2_ib99_e",
            "r3_rb0_1_b",
            "r3_rb0_1_V",
            "r3_rb2_1_b",
            "r3_rb2_1_V",
            "r3_rb99_1_b",
            "r3_rb99_1_e",
            "r3_rb0_12_b",
            "r3_rb1_02_b",
            "r3_r_12_b",
            "r3_12_rb1_b",
            "r2_bn_mw_b",
            "r2_bn_rh_b",
            "r2_1bn_rh_b",
            "r2_bn_irh_b",
            "r2_bn_rhmw_b",
            "r2_ib2_01_b",
            "r2_ib2_1_b",
            "r2_ib2_1p_b",
            "r2_02_ib2_b",
            "r2_01_last_b",
            "r2_12_first_b",
            "r2_ib2h_1h_b",
            "r3_rb0h_1h_b",
            "r3_rb2h_1h_b",
            "r3_rb99h_1h_b",
            "r3_rb99h_1h_e",
            "r3_pg_rb00_b",
            "r3_pg_rb00_V",
            "r3_pg_rb00_e",
            "r3_pg_rb00_L",
            "r3_pg_ib21_b",
            "r3_pg_ib21_V",
            "r3_pg_ib21_e",
            "r3_pg_ib21_L",
            "r3_pg_1021_b",
            "r3_pg_1021_e",
            "r3_pg_3cell_b",
            "r3_pg_3cell_L",
            "r3_pg_ovh_b",
            "r3_pg_ovh_L",
            "r4_sp_b",
            "r4_sp_e",
            "r4_sp_L",
            "r4_sp_F",
            "r4_sp_df",
            "r3_bn_at0_b",
            "r3_bn_at1_b",
            "r3_bn_ov0_b",
            "r3_bn_ov1_b",
            "r3_bn_pr0_b",
            "r3_lg_rb00_b",
            "r3_lg_rb00_V",
            "r3_lg_ib21_b",
            "r2_ol_b",
            "r3_ol_b",
            "r2_ol_bnmw_b",
            "r3_ol_bnpj1_b",
            "r2_ol_bnrh_b",
            "r2_ol_ib21_b",
            "r3_ol_rb0h_b",
            "r3_ol_rb00_b",
            "r3_ol_ib21_b",
            "r3_ol_d0bn_b",
            "r2_ml_b",
            "r3_ml_b",
            "r2_ml_bnmw_b",
            "r3_ml_bnpj1_b",
            "r2_ml_ib21_b",
            "r3_ml_rb0h_b",
            "r3_ml_rb00_b",
            "r3_ml_ib21_b",
            "r3_ml_d0bn_b",
        ])
        .tolerances(1e-4, 1e-4);
    run(&case);
}

#[test]
fn wave2c_m13_sem_mlmv_parity() {
    let _guard = engine_lock();
    let script = r#"
clear all
set seed 13201
set obs 140
gen int cl = ceil(_n / 7)
gen int fw = 1 + mod(_n, 3)
gen double pw = 0.5 + mod(_n, 4) * 0.5
gen double iw = 0.8 + mod(_n, 3) * 0.2
gen double x1 = 0.5 + rnormal()
gen double x2 = -0.3 + 0.45*x1 + rnormal()
gen double y1 = 0.8 + 0.65*x1 - 0.35*x2 + rnormal()
gen double y2 = -0.2 + 0.55*y1 + 0.40*x2 + rnormal()
gen double x1_full = x1
gen double x2_full = x2
gen double y1_full = y1
gen double y2_full = y2

* Introduce rich missingness patterns:
* Rows 1..4: ALL 4 variables missing (must be dropped from e(sample))
replace x1 = . in 1/4
replace x2 = . in 1/4
replace y1 = . in 1/4
replace y2 = . in 1/4
* Rows 5..14: both y1 and y2 missing (10 rows, 20 missing cells)
replace y1 = . in 5/14
replace y2 = . in 5/14
* Rows 15..24: y1 only missing
replace y1 = . in 15/24
* Rows 25..34: y2 only missing
replace y2 = . in 25/34
* Rows 35..44: x1 only missing
replace x1 = . in 35/44
* Rows 45..50: x2 and y1 missing
replace x2 = . in 45/50
replace y1 = . in 45/50

* 1. Core FIML (both y and x missing -> automatic noxconditional)
sem (y1 <- x1 x2) (y2 <- y1 x2), method(mlmv)
matrix m1_b = e(b)
matrix m1_V = e(V)
matrix m1_bs = e(b_std)
matrix m1_Vs = e(V_std)
matrix m1_means = e(means)
matrix m1_S = e(S)
matrix m1_tbl = r(table)
scalar m1_N = e(N)
scalar m1_Nmiss = e(N_missing)
scalar m1_Ncc = e(N_cc)
scalar m1_Npat = e(N_mvpat)
scalar m1_ll = e(ll)
scalar m1_dfm = e(df_m)
scalar m1_dfs = e(df_s)
scalar m1_dfb = e(df_b)
scalar m1_rank = e(rank)
scalar m1_c2ms = e(chi2_ms)
scalar m1_dfms = e(df_ms)
scalar m1_pms = e(p_ms)
scalar m1_c2bs = e(chi2_bs)
scalar m1_dfbs = e(df_bs)
scalar m1_pbs = e(p_bs)
scalar m1_meth_ok = (`"`e(method)'"' == "mlmv")
scalar m1_mom_ok = (`"`e(moments_type)'"' == "saturated")
scalar m1_noxc_ok = (`"`e(xconditional)'"' == "")
quietly count if e(sample)
scalar m1_esamp = r(N)

* predict, xb after method(mlmv) (including partial & all-y-missing rows)
predict double p1_y1 p1_y2, xb
quietly summ p1_y1
scalar m1_py1_n = r(N)
scalar m1_py1_m = r(mean)
scalar m1_py1_r5 = p1_y1[5]
scalar m1_py1_r35 = p1_y1[35]
scalar m1_py1_r45 = p1_y1[45]
scalar m1_py2_r5 = p1_y2[5]
scalar m1_py2_r15 = p1_y2[15]
scalar m1_py2_r35 = p1_y2[35]
scalar m1_py1_r1_miss = missing(p1_y1[1])

* test and lincom after method(mlmv)
test [y1]x1 = [y2]y1
scalar m1_test_c2 = r(chi2)
scalar m1_test_p = r(p)
lincom [y1]x1 + [y2]y1
scalar m1_lc_est = r(estimate)
scalar m1_lc_se = r(se)

* 2. vce(robust)
sem (y1 <- x1 x2) (y2 <- y1 x2), method(mlmv) vce(robust)
matrix m2_b = e(b)
matrix m2_V = e(V)
matrix m2_Vm = e(V_modelbased)
scalar m2_ll = e(ll)
scalar m2_no_c2ms = missing(e(chi2_ms))

* 3. vce(cluster cl) with missing cluster values on rows 51..54
gen int cl_miss = cl
replace cl_miss = . in 51/54
sem (y1 <- x1 x2) (y2 <- y1 x2), method(mlmv) vce(cluster cl_miss)
matrix m3_b = e(b)
matrix m3_V = e(V)
scalar m3_N = e(N)
scalar m3_Ncl = e(N_clust)
scalar m3_Nmiss = e(N_missing)
scalar m3_Ncc = e(N_cc)

* 4. Frequency, probability, and importance weights
sem (y1 <- x1 x2) (y2 <- y1 x2) [fw=fw], method(mlmv)
matrix m4_b = e(b)
matrix m4_V = e(V)
scalar m4_N = e(N)
scalar m4_Nmiss = e(N_missing)
scalar m4_Ncc = e(N_cc)
scalar m4_ll = e(ll)
scalar m4_c2ms = e(chi2_ms)
scalar m4_c2bs = e(chi2_bs)

sem (y1 <- x1 x2) (y2 <- y1 x2) [pw=pw], method(mlmv)
matrix m5_b = e(b)
matrix m5_V = e(V)
matrix m5_Vm = e(V_modelbased)
scalar m5_N = e(N)
scalar m5_ll = e(ll)
scalar m5_no_c2ms = missing(e(chi2_ms))

sem (y1 <- x1 x2) (y2 <- y1 x2) [iw=iw], method(mlmv)
matrix m6_b = e(b)
matrix m6_V = e(V)
scalar m6_N = e(N)
scalar m6_ll = e(ll)
scalar m6_c2ms = e(chi2_ms)

* 5. nomeans (pattern-demeaned FIML, GOF omitted) & nocons
sem (y1 <- x1 x2) (y2 <- y1 x2), method(mlmv) nomeans
matrix m7_b = e(b)
matrix m7_V = e(V)
scalar m7_ll = e(ll)
scalar m7_dfs = e(df_s)
scalar m7_dims = e(dim_s)
scalar m7_no_c2ms = missing(e(chi2_ms))
scalar m7_no_c2bs = missing(e(chi2_bs))

sem (y1 <- x1 x2) (y2 <- y1 x2), method(mlmv) nocons
matrix m8_b = e(b)
matrix m8_V = e(V)
scalar m8_ll = e(ll)
scalar m8_c2ms = e(chi2_ms)
scalar m8_dfms = e(df_ms)

* 6. Saturated cov(e.y1*e.y2), constrained cov/slope/equality, standardized, allmissing
sem (y1 <- x1 x2) (y2 <- x1 x2), method(mlmv) cov(e.y1*e.y2) allmissing
matrix m9_b = e(b)
matrix m9_V = e(V)
scalar m9_ll = e(ll)
scalar m9_dfms = e(df_ms)
scalar m9_c2ms = e(chi2_ms)

sem (y1 <- x1@0.5 x2@a) (y2 <- y1 x2@a), method(mlmv) cov(x1*x2@0) standardized
matrix m10_b = e(b)
matrix m10_V = e(V)
matrix m10_bs = e(b_std)
matrix m10_Vs = e(V_std)
matrix m10_tbl = r(table)
scalar m10_ll = e(ll)
scalar m10_c2ms = e(chi2_ms)
scalar m10_dfms = e(df_ms)

* 7. Non-recursive cycle with method(mlmv)
sem (y1 <- y2 x1) (y2 <- y1 x2), method(mlmv)
matrix m11_b = e(b)
matrix m11_V = e(V)
scalar m11_ll = e(ll)
scalar m11_c2ms = e(chi2_ms)

* 8. Complete oxvars with y-only missingness (including all-y-missing rows): stays xconditional!
gen double y1_yo = y1_full
gen double y2_yo = y2_full
replace y1_yo = . in 1/20
replace y2_yo = . in 1/10
replace y2_yo = . in 21/30

sem (y1_yo <- x1_full x2_full) (y2_yo <- y1_yo x2_full), method(mlmv)
matrix m12_b = e(b)
matrix m12_V = e(V)
scalar m12_N = e(N)
scalar m12_Nmiss = e(N_missing)
scalar m12_Ncc = e(N_cc)
scalar m12_ll = e(ll)
scalar m12_c2ms = e(chi2_ms)
scalar m12_c2bs = e(chi2_bs)
scalar m12_xc_ok = (`"`e(xconditional)'"' == "xconditional")

sem (y1_yo <- x1_full x2_full) (y2_yo <- y1_yo x2_full), method(mlmv) vce(robust)
matrix m13_b = e(b)
matrix m13_V = e(V)
scalar m13_xc_ok = (`"`e(xconditional)'"' == "xconditional")

sem (y1_yo <- x1_full x2_full) (y2_yo <- y1_yo x2_full), method(mlmv) noxconditional
matrix m14_b = e(b)
matrix m14_V = e(V)
scalar m14_noxc_ok = (`"`e(xconditional)'"' == "")

* 9. Zero missing values with method(mlmv) (N_missing == 0, N_mvpat == 1, xconditional)
sem (y1_full <- x1_full x2_full) (y2_full <- y1_full x2_full), method(mlmv)
matrix m15_b = e(b)
matrix m15_V = e(V)
scalar m15_N = e(N)
scalar m15_Nmiss = e(N_missing)
scalar m15_Ncc = e(N_cc)
scalar m15_Npat = e(N_mvpat)
scalar m15_ll = e(ll)
scalar m15_c2ms = e(chi2_ms)
scalar m15_xc_ok = (`"`e(xconditional)'"' == "xconditional")
scalar m15_mom_ok = (`"`e(moments_type)'"' == "sample")

* 10. Scale + location-shift invariance under method(mlmv)
gen double x1_sc = 0.1 * x1
gen double y1_sc = 20 + 10 * y1
sem (y1_sc <- x1_sc x2) (y2 <- y1_sc x2), method(mlmv)
matrix m16_b = e(b)
matrix m16_V = e(V)
scalar m16_c2ms = e(chi2_ms)
scalar m16_c2bs = e(chi2_bs)

* 11. R2 P1-1: Extended missing values (.a/.b) excluded without allmissing, included with allmissing
gen double y1_ext = y1_full
gen double y2_ext = y2_full
gen double x1_ext = x1_full
gen double x2_ext = x2_full
replace y1_ext = . in 1/10
replace x1_ext = . in 11/18
replace y1_ext = .a in 19/26
replace x2_ext = .b in 27/34

sem (y1_ext <- x1_ext x2_ext) (y2_ext <- y1_ext x2_ext), method(mlmv)
matrix m17_b = e(b)
matrix m17_V = e(V)
scalar m17_N = e(N)
scalar m17_Nmiss = e(N_missing)
scalar m17_Ncc = e(N_cc)
scalar m17_Npat = e(N_mvpat)
scalar m17_ll = e(ll)
scalar m17_c2ms = e(chi2_ms)
scalar m17_c2bs = e(chi2_bs)
quietly count if e(sample)
scalar m17_esamp = r(N)

sem (y1_ext <- x1_ext x2_ext) (y2_ext <- y1_ext x2_ext), method(mlmv) allmissing
matrix m18_b = e(b)
matrix m18_V = e(V)
scalar m18_N = e(N)
scalar m18_Nmiss = e(N_missing)
scalar m18_Ncc = e(N_cc)
scalar m18_Npat = e(N_mvpat)
scalar m18_ll = e(ll)
scalar m18_c2ms = e(chi2_ms)
scalar m18_c2bs = e(chi2_bs)
quietly count if e(sample)
scalar m18_esamp = r(N)

* 12. R2 P3-1: n_free == 0 -> e(converged) == 0, complete cov(x1*x2@0) -> moments_type == "sample"
sem (y1_full <- x1_full@0.6 x2_full@-0.2) (y1_full <- _cons@0.5), var(e.y1_full@1) method(mlmv)
scalar m19_conv = e(converged)
scalar m19_mom_ok = (`"`e(moments_type)'"' == "sample")
sem (y1_full <- x1_full x2_full), method(mlmv) cov(x1_full*x2_full@0)
scalar m20_mom_ok = (`"`e(moments_type)'"' == "sample")
* R3 P3-R2-1: complete-data method(mlmv) nomeans posts GOF
sem (y1_full <- x1_full x2_full) (y2_full <- y1_full x2_full), method(mlmv) nomeans
scalar m21_c2ms = e(chi2_ms)
scalar m21_c2bs = e(chi2_bs)
scalar m21_dfs = e(df_s)
scalar m21_dims = e(dim_s)
"#;

    let case = DiffCase::new("wave2c_m13_sem_mlmv", script)
        .require_scalars(scalars(&[
            "m1_N",
            "m1_Nmiss",
            "m1_Ncc",
            "m1_Npat",
            "m1_ll",
            "m1_dfm",
            "m1_dfs",
            "m1_dfb",
            "m1_rank",
            "m1_c2ms",
            "m1_dfms",
            "m1_pms",
            "m1_c2bs",
            "m1_dfbs",
            "m1_pbs",
            "m1_meth_ok",
            "m1_mom_ok",
            "m1_noxc_ok",
            "m1_esamp",
            "m1_py1_n",
            "m1_py1_m",
            "m1_py1_r5",
            "m1_py1_r35",
            "m1_py1_r45",
            "m1_py2_r5",
            "m1_py2_r15",
            "m1_py2_r35",
            "m1_py1_r1_miss",
            "m1_test_c2",
            "m1_test_p",
            "m1_lc_est",
            "m1_lc_se",
            "m2_ll",
            "m2_no_c2ms",
            "m3_N",
            "m3_Ncl",
            "m3_Nmiss",
            "m3_Ncc",
            "m4_N",
            "m4_Nmiss",
            "m4_Ncc",
            "m4_ll",
            "m4_c2ms",
            "m4_c2bs",
            "m5_N",
            "m5_ll",
            "m5_no_c2ms",
            "m6_N",
            "m6_ll",
            "m6_c2ms",
            "m7_ll",
            "m7_dfs",
            "m7_dims",
            "m7_no_c2ms",
            "m7_no_c2bs",
            "m8_ll",
            "m8_c2ms",
            "m8_dfms",
            "m9_ll",
            "m9_dfms",
            "m9_c2ms",
            "m10_ll",
            "m10_c2ms",
            "m10_dfms",
            "m11_ll",
            "m11_c2ms",
            "m12_N",
            "m12_Nmiss",
            "m12_Ncc",
            "m12_ll",
            "m12_c2ms",
            "m12_c2bs",
            "m12_xc_ok",
            "m13_xc_ok",
            "m14_noxc_ok",
            "m15_N",
            "m15_Nmiss",
            "m15_Ncc",
            "m15_Npat",
            "m15_ll",
            "m15_c2ms",
            "m15_xc_ok",
            "m15_mom_ok",
            "m16_c2ms",
            "m16_c2bs",
            "m17_N",
            "m17_Nmiss",
            "m17_Ncc",
            "m17_Npat",
            "m17_ll",
            "m17_c2ms",
            "m17_c2bs",
            "m17_esamp",
            "m18_N",
            "m18_Nmiss",
            "m18_Ncc",
            "m18_Npat",
            "m18_ll",
            "m18_c2ms",
            "m18_c2bs",
            "m18_esamp",
            "m19_conv",
            "m19_mom_ok",
            "m20_mom_ok",
            "m21_c2ms",
            "m21_c2bs",
            "m21_dfs",
            "m21_dims",
        ]))
        .require_matrices([
            "m1_b", "m1_V", "m1_bs", "m1_Vs", "m1_means", "m1_S", "m1_tbl", "m2_b", "m2_V",
            "m2_Vm", "m3_b", "m3_V", "m4_b", "m4_V", "m5_b", "m5_V", "m5_Vm", "m6_b", "m6_V",
            "m7_b", "m7_V", "m8_b", "m8_V", "m9_b", "m9_V", "m10_b", "m10_V", "m10_bs", "m10_Vs",
            "m10_tbl", "m11_b", "m11_V", "m12_b", "m12_V", "m13_b", "m13_V", "m14_b", "m14_V",
            "m15_b", "m15_V", "m16_b", "m16_V", "m17_b", "m17_V", "m18_b", "m18_V",
        ])
        .tolerances(1e-4, 1e-4);
    run(&case);
}

#[test]
fn wave2c_m13_fail_closed_and_error_guards() {
    let mut session = StataSession::new(".");
    // 1. TS-before-FV & backlog guards
    session
        .run_script(
            r#"
clear
set seed 13301
set obs 120
gen int id = ceil(_n / 6)
bysort id: gen int t = _n
xtset id t
gen byte f = mod(_n * 5 + id * 2, 3)
gen byte g = mod(_n, 3)
gen byte h = mod(_n, 2)
gen double x = rnormal()
gen double y = 1 + 0.5*L.f + 0.4*g + 0.3*h + 0.6*L.x + 0.2*x + rnormal()
quietly regress y L.i.f i.g##i.h c.L.x c.x
"#,
        )
        .expect("ts/r2 setup must succeed");

    for (cmd, expected_rc) in [
        ("margins L.c.x", 198),
        ("margins L.e.f", 198),
        ("margins D.i.f", 198),
        ("margins L.D.i.f", 198),
        ("margins S.i.f", 198),
        ("margins Di.f", 198),
        ("margins iD.f", 198),
        ("margins ibfirst.g, contrast", 198),
        ("margins iblast.g, contrast", 198),
        ("margins ibfreq.g, contrast", 198),
        ("margins, over(L.f)", 101),
        ("margins, over(L.i.f)", 101),
        ("margins, over(Li.f)", 101),
        ("margins, over(iL.f)", 101),
        ("margins, over(i.L.f)", 101),
        ("margins, over(r.L.f)", 101),
        ("margins, over(rb1.L.f)", 101),
        ("margins, over(1L.f)", 101),
        ("margins, over(i(1 2)L.f)", 101),
        ("margins L.i.L.f", 322),
        ("margins ibn.g, contrast", 198),
        ("margins r.h ibn.g", 198),
        ("margins r.h 1bn.g", 198),
        ("margins r.h#ibn.g", 198),
        ("margins rb0.h ibn.g", 198),
        ("margins L.ibn.f, contrast", 198),
        ("margins i(1 2)bn.g, contrast", 198),
        ("margins 1bn.g, contrast", 198),
        ("margins ibn.g, over(r.h)", 198),
        ("margins 1bn.g, over(r.h)", 198),
        (
            "margins ibn.g, over(h) contrast(overjoint marginswithin)",
            198,
        ),
        (
            "margins 1bn.g, at(x=(0 1)) contrast(atjoint marginswithin)",
            198,
        ),
        ("margins 1.g rb0.g", 175),
        ("margins 1.g rb99.g", 175),
        ("margins 1.g 2.g rb0.g", 175),
        ("margins 1.g ib2.g, contrast", 175),
        ("margins 0.g 1.g ib2.g, contrast", 175),
        ("margins ib2.g 2.g, contrast", 322),
        ("margins 1.g ib(last).g, contrast", 322),
        ("margins ib(last).g 1.g, contrast", 322),
        ("margins rb1.g 1.g", 322),
        ("margins 1.g rb1.g", 322),
        ("margins 1.g r.g", 322),
        ("margins r.g 1.g", 322),
    ] {
        let err = session
            .eval(cmd)
            .expect_err(&format!("expected r({expected_rc}) for `{cmd}`"));
        assert_eq!(err.rc(), expected_rc, "unexpected rc for `{cmd}`: {err:?}");
    }

    // Single-indicator TS-factor r(xvars) formatting and eyex()/dyex() rejection (P1-R3-1)
    session
        .eval("quietly regress y 1.L.f c.x")
        .expect("single-indicator TS regress setup");
    session
        .eval("margins, dydx(L.1.f)")
        .expect("margins dydx(L.1.f) must succeed");
    assert_eq!(session.r_returns().get_macro("xvars"), Some("1L.f"));
    for cmd in ["margins, eyex(L.1.f)", "margins, dyex(L.1.f)"] {
        let err = session
            .eval(cmd)
            .expect_err(&format!("expected r(198) for `{cmd}`"));
        assert_eq!(err.rc(), 198, "unexpected rc for `{cmd}`: {err:?}");
    }

    // 2. stcox margins error & fail-closed guards
    session
        .run_script(
            r#"
clear
set seed 13302
set obs 120
gen double x = rnormal()
gen byte g = mod(_n, 3)
gen int cl = ceil(_n / 10)
gen double pw = 1 + mod(_n, 3)
gen double t = -ln(runiform()) / exp(0.4*x + 0.2*g)
gen byte d = (runiform() < 0.7)
stset t, failure(d)
quietly stcox x i.g
"#,
        )
        .expect("stcox setup must succeed");

    for (cmd, expected_rc) in [
        ("margins, predict(stdp)", 498),
        ("margins, predict(basesurv)", 498),
        ("margins, predict(basechazard)", 498),
        ("margins, predict(basehc)", 322),
        ("margins, predict(mgale)", 322),
        ("margins, predict(csnell)", 322),
        ("margins, predict(deviance)", 322),
        ("margins, predict(scores)", 322),
        ("margins, predict(esr)", 322),
        ("margins, predict(outcome(#1))", 198),
        ("margins, predict(xb outcome(#1))", 198),
        ("margins, predict(hr outcome(#1))", 198),
        ("margins, nooffset", 198),
        ("margins, vce(unconditional)", 322),
    ] {
        let err = session
            .eval(cmd)
            .expect_err(&format!("expected r({expected_rc}) for `{cmd}`"));
        assert_eq!(err.rc(), expected_rc, "unexpected rc for `{cmd}`: {err:?}");
    }

    // vce(unconditional) after robust/cluster stcox -> fail-closed r(199); after [pw] -> r(322)
    session
        .eval("quietly stcox x i.g, vce(robust)")
        .expect("stcox robust setup");
    assert_eq!(
        session
            .eval("margins, vce(unconditional)")
            .expect_err("unconditional after robust stcox must fail closed")
            .rc(),
        199
    );
    session
        .eval("quietly stcox x i.g, vce(cluster cl)")
        .expect("stcox cluster setup");
    assert_eq!(
        session
            .eval("margins, vce(unconditional)")
            .expect_err("unconditional after cluster stcox must fail closed")
            .rc(),
        199
    );
    session
        .run_script("stset t [pw=pw], failure(d)\nquietly stcox x i.g")
        .expect("stcox pw setup");
    assert_eq!(
        session
            .eval("margins, vce(unconditional)")
            .expect_err("unconditional after pw stcox must return r(322)")
            .rc(),
        322
    );
    session
        .run_script("stset t, failure(d)\nquietly stcox x i.g, tvc(x)")
        .expect("stcox tvc setup");
    assert_eq!(
        session
            .eval("margins")
            .expect_err("margins after stcox, tvc() must fail closed")
            .rc(),
        199
    );

    // 3. sem method(mlmv) error & fail-closed guards + extreme scale invariance
    session
        .run_script(
            r#"
clear
set seed 13303
set obs 100
gen double x1 = rnormal()
gen double x2 = 0.3*x1 + rnormal()
gen double y1 = 0.5 + 0.6*x1 - 0.2*x2 + rnormal()
gen double y2 = 0.2 + 0.5*y1 + 0.3*x2 + rnormal()
gen double pw = 1 + mod(_n, 3)
gen double allm = .
gen double zvar = 5.0
replace x1 = . in 1/10
replace y1 = . in 11/20
"#,
        )
        .expect("sem mlmv setup must succeed");

    for (cmd, expected_rc) in [
        ("sem (y1 <- x1 x2), method(mlmv) vce(sbentler)", 198),
        ("sem (y1 <- x1 x2), method(mlmv) vce(robust) nomeans", 198),
        ("sem (y1 <- x1 x2) [pw=pw], method(mlmv) nomeans", 198),
        ("sem (y1 <- x1 x2) [aw=pw], method(mlmv)", 101),
        ("sem (y1 <- x1 x2), method(ml) allmissing", 198),
        ("sem (y1 <- x1 x2), method(mlmv) vce(eim)", 199),
        ("sem (y1 <- x1 x2), method(adf)", 199),
        ("sem (y1 <- allm x2), method(mlmv)", 199),
        ("sem (y1 <- x1 x2) if 0, method(mlmv)", 2000),
        ("sem (y1 <- zvar x2), method(mlmv)", 430),
        (
            "sem (y1 <- x1 x2), method(mlmv) var(x1@1 x2@1) cov(x1*x2@5)",
            1400,
        ),
    ] {
        let err = session
            .eval(cmd)
            .expect_err(&format!("expected r({expected_rc}) for `{cmd}`"));
        assert_eq!(err.rc(), expected_rc, "unexpected rc for `{cmd}`: {err:?}");
    }

    // Extreme scale invariance (sd = 1e-10) under method(mlmv)
    session
        .run_script(
            r#"
gen double x1_tiny = 1e-10 * x1
sem (y1 <- x1 x2) (y2 <- y1 x2), method(mlmv)
scalar inv0_b = _b[y1:x1]
scalar inv0_se = _se[y1:x1]
scalar inv0_c2ms = e(chi2_ms)
scalar inv0_c2bs = e(chi2_bs)
sem (y1 <- x1_tiny x2) (y2 <- y1 x2), method(mlmv)
scalar inv10_b = _b[y1:x1_tiny] * 1e-10
scalar inv10_se = _se[y1:x1_tiny] * 1e-10
scalar inv10_c2ms = e(chi2_ms)
scalar inv10_c2bs = e(chi2_bs)
"#,
        )
        .expect("extreme scale mlmv invariance must converge");
    for (a, b) in [
        ("inv0_b", "inv10_b"),
        ("inv0_se", "inv10_se"),
        ("inv0_c2ms", "inv10_c2ms"),
        ("inv0_c2bs", "inv10_c2bs"),
    ] {
        let va = match session.scalars().get(a) {
            Some(StataScalar::Float(v)) => *v,
            other => panic!("expected finite {a}, got {other:?}"),
        };
        let vb = match session.scalars().get(b) {
            Some(StataScalar::Float(v)) => *v,
            other => panic!("expected finite {b}, got {other:?}"),
        };
        let rel = (va - vb).abs() / va.abs().max(1.0);
        assert!(
            rel < 1e-6,
            "mlmv scale invariance mismatch {a}={va} vs {b}={vb} (rel={rel})"
        );
    }
}
