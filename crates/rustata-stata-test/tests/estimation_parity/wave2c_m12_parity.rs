//! Clean-room synthetic differential parity tests (`margins.rs`):
//! 1. `margins, at(var1 var2 = val ...)` bare-covariate default `(mean)` & stat persistence across
//!    `var=val`, factor covariates, empty `at()`/`at((mean))`, `ologit`/`mlogit`, and `r(198)`/`r(322)`.
//! 2. Level-specific factor terms in `marginlist`: `1.g`, `0.g`, `1bn.g`, `i1.g`, `i(1 2).g`,
//!    `i(0/2).g`, term merging (`1.g 2.g`, `2.g 1.g`, `1.g g`, `1.g h 2.g`, `1.g#0.h 2.g#1.h`),
//!    interactions (`1.g#h`, `1.g##h`), `dydx()`/`over()`/`at()`/`grand`, `if g==0`, non-existent
//!    level non-estimability (`99.g`), and `ologit`/`mlogit`.
//! 3. Time-series factor variables in `marginlist`: `L.f`, `L1.f`, `l.f`, `i.L.f`, `1.L.f`, `1L.f`,
//!    `i(1 2).L.f`, `r.L.f`, `rb1.L.f`, `L.f#h`, `L.f##h`, `L2.f#F.h`, `L.f` alongside `i.f`,
//!    `ologit`/`mlogit`, and exact TS stripe formatting (`0bnL.f`, `1L.f`, `r1vs0L.f`).
//! 4. Legacy `mfx` after `oprobit` and `ologit`: default `#1`, `predict(p|pr|outcome(#|val)|xb|nooffset)`,
//!    `at(...)`, `dydx`/`dyex`/`eydx`/`eyex`, discrete 0/1 dummy vs `nodiscrete`, `nose`, `varlist()`,
//!    `if`/`in`, `[fw]`/`[pw]`/`nowght`, `offset()`, negative outcomes, collinearity, replay, `r(119)`/`r(111)`/`r(198)`.
//! 5. `margins, contrast` & `margins, contrast(subopts)`: `effects`/`nowald`/`cieffects`/`pveffects`/
//!    `wald`/`noeffects`/`lincom`/`overall`/`marginswithin`/`atjoint`/`overjoint`/`predictjoint`/
//!    `atcontrast(r|rb#|ar|a)`/`predictcontrast(r|rb#|ar|a)`, `r(b)`/`r(V)`/`r(table)`/`r(L)`/`r(F)`/
//!    `r(chi2)`/`r(df)`/`r(df2)`/`r(p)`/`r(_N)`/`r(error)`, `post`, `saving()`, `vce(unconditional)`,
//!    `ib2.g` vs `fvset base 2 g`, `logit`/`ologit`/`mlogit`, fallback to plain `margins`, and exact
//!    error / fail-closed `r(199)` boundaries.

use std::sync::{Mutex, MutexGuard};

use rustata_kernel::session::StataSession;
use rustata_stata_test::{DiffCase, GoldenStore, live_engine_lock, run_case_from_env, scalar_key};

static ENGINE_LOCK: Mutex<()> = Mutex::new(());

fn engine_lock() -> Option<MutexGuard<'static, ()>> {
    live_engine_lock(&ENGINE_LOCK)
}

fn run(case: &DiffCase) {
    run_case_from_env(case, &GoldenStore::workspace_default())
        .unwrap_or_else(|e| panic!("wave2c_m12 parity failed for {}: {e:?}", case.case_id));
}

fn scalars(names: &[&str]) -> Vec<String> {
    names.iter().map(|n| scalar_key::scalar(n)).collect()
}

#[test]
fn wave2c_m12_at_bare_and_level_ts_marginlist_parity() {
    let _guard = engine_lock();
    let script = r#"
clear all
set seed 12101
set obs 240
gen double x1 = rnormal()
gen double x2 = rnormal()
gen double x3 = rnormal()
gen byte g1 = floor(runiform() * 3)
gen byte g2 = floor(runiform() * 2)
gen byte ov = floor(runiform() * 2)
gen int xi = floor(runiform() * 3)
gen double y = 1.2 + 0.6*x1 - 0.35*x2 + 0.75*x3 + 0.5*g1 - 0.7*g2 + 0.4*g1*g2 + 0.25*x1*x2 + 0.2*xi + rnormal()
gen byte yord = cond(y < 0.8, 1, cond(y < 2.0, 2, 3))

* === PART 1: margins, at(var1 var2 = val ...) ===
quietly regress y x1 x2 x3 c.x1#c.x2 i.g1##i.g2 xi

margins, at(x1 x2 = 0)
matrix at1_b = r(b)
matrix at1_V = r(V)
matrix at1_at = r(at)

margins, at(x1 x2 = (0 1))
matrix at2_b = r(b)
matrix at2_at = r(at)

margins, at(x1 = (0,1,2))
matrix at2c_b = r(b)
matrix at2c_at = r(at)

margins, at(c.x1 = 0 c.x2 = 1)
matrix at2d_b = r(b)

margins, at(x1 x2)
matrix at3_b = r(b)
matrix at3_at = r(at)

margins, at(x1 = 0 x2)
matrix at4_b = r(b)
matrix at4_at = r(at)

margins, at((median) x1 x2 = 0 x3)
matrix at5_b = r(b)
matrix at5_at = r(at)

margins, at((zero) x1 x2 = 2 x3)
matrix at6_b = r(b)
matrix at6_at = r(at)

margins, at(g1 g2 = 1)
matrix at7_b = r(b)
matrix at7_at = r(at)

margins, at(x1 = 0 x1 x2 = 1)
matrix at8_b = r(b)
matrix at8_at = r(at)

margins, at(_continuous)
matrix at9_b = r(b)

margins, at(_factor)
matrix at10_b = r(b)

margins, at()
matrix at11_b = r(b)

margins, at((mean))
matrix at12_b = r(b)

capture margins, at((x1 x2) = 0)
scalar rc_at_paren = _rc
capture margins, at(bogus)
scalar rc_at_bogus = _rc
capture margins, at(x1 = 0, x2 = 1)
scalar rc_at_comma = _rc
capture margins, at((median) x1 g1)
scalar rc_at_medfac = _rc

quietly ologit yord x1 x2 x3 i.g1##i.g2
margins, at(x1 x2 = 0) predict(outcome(2))
matrix at_ol_b = r(b)
matrix at_ol_V = r(V)

quietly mlogit yord x1 x2 x3 i.g1##i.g2
margins, at(x1 x2 = 0) predict(outcome(2))
matrix at_ml_b = r(b)
matrix at_ml_V = r(V)

* === PART 2: level-specific marginlist ===
quietly regress y i.g1##i.g2 c.x1 xi

margins 1.g1
matrix lv1_b = r(b)
matrix lv1_V = r(V)
matrix lv1_N = r(_N)

margins 0.g1
matrix lv2_b = r(b)

margins 1bn.g1
matrix lv3_b = r(b)

margins i1.g1
matrix lv4_b = r(b)

margins i(1 2).g1
matrix lv5_b = r(b)
matrix lv5_V = r(V)

margins i(0/2).g1
matrix lv6_b = r(b)

margins 2.g1 1.g1
matrix lv7_b = r(b)
matrix lv7_V = r(V)

margins 1.g1 g1
matrix lv8_b = r(b)

margins g1 1.g1
matrix lv9_b = r(b)

margins 1.g1 g2 2.g1
matrix lv10_b = r(b)

margins 1.g1#0.g2
matrix lv11_b = r(b)

margins 1.g1#g2
matrix lv12_b = r(b)
matrix lv12_V = r(V)

margins g1#1.g2
matrix lv13_b = r(b)

margins 1.g1##g2
matrix lv14_b = r(b)

margins 1.g1##1.g2
matrix lv15_b = r(b)

margins 1.g1#0.g2 2.g1#1.g2
matrix lv16_b = r(b)
matrix lv16_V = r(V)

margins i(1 2).g1#g2
matrix lv17_b = r(b)

margins 1.g1, dydx(x1)
matrix lv18_b = r(b)
matrix lv18_V = r(V)

margins 1.g1, over(ov)
matrix lv19_b = r(b)

margins 1.g1, at(x1=(0 1))
matrix lv20_b = r(b)

margins 1.g1, grand
matrix lv21_b = r(b)

margins 1.g1 if g1 == 0
matrix lv22_b = r(b)
matrix lv22_V = r(V)

margins 99.g1
matrix lv23_b = r(b)
matrix lv23_err = r(error)
matrix lv23_tab = r(table)

margins 1.g1 99.g1
matrix lv24_b = r(b)
matrix lv24_err = r(error)

capture margins (1 2).g1
scalar rc_lv_bareparen = _rc
capture margins -1.g1
scalar rc_lv_neg = _rc
capture margins 1.xi
scalar rc_lv_nonfac = _rc

quietly ologit yord i.g1##i.g2 c.x1
margins 1.g1, predict(outcome(2))
matrix lv_ol1_b = r(b)
margins i(1 2).g1#g2, predict(outcome(2))
matrix lv_ol2_b = r(b)
margins 99.g1, predict(outcome(2))
matrix lv_ol99_b = r(b)
matrix lv_ol99_err = r(error)

quietly mlogit yord i.g1##i.g2 c.x1
margins 1.g1, predict(outcome(2))
matrix lv_ml1_b = r(b)
margins i(1 2).g1, predict(outcome(2))
matrix lv_ml2_b = r(b)
margins 99.g1, predict(outcome(2))
matrix lv_ml99_b = r(b)
matrix lv_ml99_err = r(error)

* === PART 3: time-series factor variables in marginlist ===
clear
set seed 12102
set obs 200
gen int id = ceil(_n / 10)
bysort id: gen int t = _n
tsset id t
gen byte f = floor(runiform() * 3)
gen byte h = floor(runiform() * 2)
gen double x = rnormal()
gen double y = 1.0 + 0.65*L.f - 0.55*h + 0.45*L.f*h + 0.8*x + rnormal()
gen byte yord = cond(y < 1.1, 1, cond(y < 2.2, 2, 3))

quietly regress y i.L.f##i.h c.x
margins L.f
matrix ts1_b = r(b)
matrix ts1_V = r(V)

margins L1.f
matrix ts2_b = r(b)

margins l.f
matrix ts3_b = r(b)

margins i.L.f
matrix ts4_b = r(b)

margins 1.L.f
matrix ts5_b = r(b)
matrix ts5_V = r(V)

margins 1L.f
matrix ts6_b = r(b)

margins i(1 2).L.f
matrix ts7_b = r(b)

margins r.L.f
matrix ts8_b = r(b)
matrix ts8_V = r(V)
matrix ts8_F = r(F)

margins rb1.L.f
matrix ts9_b = r(b)

margins L.f#h
matrix ts10_b = r(b)

margins L.f##h
matrix ts11_b = r(b)

margins L.f, dydx(x)
matrix ts12_b = r(b)

margins L.f, at(x=0)
matrix ts13_b = r(b)

margins L.f, over(h)
matrix ts14_b = r(b)

margins L.f, contrast
matrix ts15_b = r(b)
matrix ts15_V = r(V)
matrix ts15_F = r(F)

* L.f alongside i.f in the same model (L.f does NOT couple back to f)
quietly regress y i.f i.L.f c.x
margins L.f
matrix tsc1_b = r(b)
matrix tsc1_V = r(V)
margins 1.L.f
matrix tsc2_b = r(b)
margins L.f, at(f=0)
matrix tsc3_b = r(b)

* c.L.x in at() and dydx() + dydx(L.f)
quietly regress y i.L.f##c.L.x
margins L.f, at(c.L.x=(0,1))
matrix ts_clx_b = r(b)
margins L.f, dydx(c.L.x)
matrix ts_dclx_b = r(b)
margins, at(c.L.x=(0,1)) dydx(L.f)
matrix ts_dlf_b = r(b)

* L2.f and F.h
quietly regress y i.L2.f i.F.h c.x
margins L2.f
matrix ts_l2_b = r(b)
margins F.h
matrix ts_f_b = r(b)
margins 1.L2.f#1.F.h
matrix ts_l2f_b = r(b)

* ologit & mlogit with TS factor marginlist
quietly ologit yord i.L.f c.x
margins L.f, predict(outcome(2))
matrix ts_ol_b = r(b)
matrix ts_ol_V = r(V)

quietly mlogit yord i.L.f c.x
margins L.f, predict(outcome(2))
matrix ts_ml_b = r(b)
matrix ts_ml_V = r(V)
"#;

    let case = DiffCase::new("wave2c_m12_at_bare_and_level_ts_marginlist", script)
        .require_scalars(scalars(&[
            "rc_at_paren",
            "rc_at_bogus",
            "rc_at_comma",
            "rc_at_medfac",
            "rc_lv_bareparen",
            "rc_lv_neg",
            "rc_lv_nonfac",
        ]))
        .require_matrices([
            "at1_b",
            "at1_V",
            "at1_at",
            "at2_b",
            "at2_at",
            "at2c_b",
            "at2c_at",
            "at2d_b",
            "at3_b",
            "at3_at",
            "at4_b",
            "at4_at",
            "at5_b",
            "at5_at",
            "at6_b",
            "at6_at",
            "at7_b",
            "at7_at",
            "at8_b",
            "at8_at",
            "at9_b",
            "at10_b",
            "at11_b",
            "at12_b",
            "at_ol_b",
            "at_ol_V",
            "at_ml_b",
            "at_ml_V",
            "lv1_b",
            "lv1_V",
            "lv1_N",
            "lv2_b",
            "lv3_b",
            "lv4_b",
            "lv5_b",
            "lv5_V",
            "lv6_b",
            "lv7_b",
            "lv7_V",
            "lv8_b",
            "lv9_b",
            "lv10_b",
            "lv11_b",
            "lv12_b",
            "lv12_V",
            "lv13_b",
            "lv14_b",
            "lv15_b",
            "lv16_b",
            "lv16_V",
            "lv17_b",
            "lv18_b",
            "lv18_V",
            "lv19_b",
            "lv20_b",
            "lv21_b",
            "lv22_b",
            "lv22_V",
            "lv23_b",
            "lv23_err",
            "lv23_tab",
            "lv24_b",
            "lv24_err",
            "lv_ol1_b",
            "lv_ol2_b",
            "lv_ol99_b",
            "lv_ol99_err",
            "lv_ml1_b",
            "lv_ml2_b",
            "lv_ml99_b",
            "lv_ml99_err",
            "ts1_b",
            "ts1_V",
            "ts2_b",
            "ts3_b",
            "ts4_b",
            "ts5_b",
            "ts5_V",
            "ts6_b",
            "ts7_b",
            "ts8_b",
            "ts8_V",
            "ts8_F",
            "ts9_b",
            "ts10_b",
            "ts11_b",
            "ts12_b",
            "ts13_b",
            "ts14_b",
            "ts15_b",
            "ts15_V",
            "ts15_F",
            "tsc1_b",
            "tsc1_V",
            "tsc2_b",
            "tsc3_b",
            "ts_clx_b",
            "ts_dclx_b",
            "ts_dlf_b",
            "ts_l2_b",
            "ts_f_b",
            "ts_l2f_b",
            "ts_ol_b",
            "ts_ol_V",
            "ts_ml_b",
            "ts_ml_V",
        ])
        .tolerances(1e-4, 1e-4);
    run(&case);
}

#[test]
fn wave2c_m12_mfx_ordered_parity() {
    let _guard = engine_lock();
    let script = r#"
clear all
set seed 12201
set obs 360
gen double x1 = rnormal()
gen double x2 = rnormal() * 1.8 + 0.7
gen double xdup = 2 * x1
gen byte d = (runiform() < 0.42)
gen double off = 0.25 * rnormal()
gen int fw = 1 + floor(runiform() * 3)
gen double pw = 0.5 + 2.0 * runiform()
gen double lat = 0.85*x1 - 0.5*x2 + 0.9*d + rnormal()
gen byte yord = cond(lat < -0.4, 10, cond(lat < 0.7, 20, 30))
gen byte yneg = cond(lat < -0.4, -1, cond(lat < 0.7, 0, 1))

* === OPROBIT mfx ===
quietly oprobit yord x1 x2 d
mfx
scalar op1_y = e(Xmfx_y)
scalar op1_lbl_ok = ("`e(Xmfx_label_p)'" == "Pr(yord==10)")
scalar op1_dum_ok = ("`e(Xmfx_dummy)'" == " 0 0 1")
scalar op1_disc_ok = ("`e(Xmfx_discrete)'" == "discrete")
matrix op1_fx = e(Xmfx_dydx)
matrix op1_se = e(Xmfx_se_dydx)
matrix op1_X = e(Xmfx_X)

mfx, predict(p outcome(#2))
scalar op2_y = e(Xmfx_y)
scalar op2_lbl_ok = ("`e(Xmfx_label_p)'" == "Pr(yord==20)")
matrix op2_fx = e(Xmfx_dydx)
matrix op2_se = e(Xmfx_se_dydx)

mfx, predict(outcome(30))
scalar op3_y = e(Xmfx_y)
scalar op3_lbl_ok = ("`e(Xmfx_label_p)'" == "Pr(yord==30)")
matrix op3_fx = e(Xmfx_dydx)
matrix op3_se = e(Xmfx_se_dydx)

mfx, predict(pr outcome(#2))
matrix op4_fx = e(Xmfx_dydx)

mfx, predict(p outcome())
scalar op5_y = e(Xmfx_y)
matrix op5_fx = e(Xmfx_dydx)

mfx, predict(xb)
scalar op_xb_y = e(Xmfx_y)
scalar op_xb_lbl_ok = ("`e(Xmfx_label_p)'" == "Linear prediction (cutpoints excluded)")
matrix op_xb_fx = e(Xmfx_dydx)
matrix op_xb_se = e(Xmfx_se_dydx)

mfx, predict(p outcome(#2)) at(median)
scalar op_med_y = e(Xmfx_y)
matrix op_med_fx = e(Xmfx_dydx)
matrix op_med_se = e(Xmfx_se_dydx)
matrix op_med_X = e(Xmfx_X)

mfx, predict(p outcome(#2)) at(zero)
scalar op_zero_y = e(Xmfx_y)
matrix op_zero_fx = e(Xmfx_dydx)
matrix op_zero_se = e(Xmfx_se_dydx)

mfx, predict(p outcome(#2)) at(x1=0.5 d=1)
scalar op_at_y = e(Xmfx_y)
matrix op_at_fx = e(Xmfx_dydx)
matrix op_at_se = e(Xmfx_se_dydx)

matrix M_AT = (0.25, 1.0, 0.0)
mfx, predict(p outcome(#2)) at(M_AT)
matrix op_mat_fx = e(Xmfx_dydx)
matrix op_mat_se = e(Xmfx_se_dydx)

mfx, predict(p outcome(#2)) dyex
scalar op_dyex_disc_ok = ("`e(Xmfx_discrete)'" == "nodiscrete")
scalar op_dyex_dum_ok = ("`e(Xmfx_dummy)'" == " 0 0 1")
matrix op_dyex_fx = e(Xmfx_dyex)
matrix op_dyex_se = e(Xmfx_se_dyex)

mfx, predict(p outcome(#2)) eydx
matrix op_eydx_fx = e(Xmfx_eydx)
matrix op_eydx_se = e(Xmfx_se_eydx)

mfx, predict(p outcome(#2)) eyex
matrix op_eyex_fx = e(Xmfx_eyex)
matrix op_eyex_se = e(Xmfx_se_eyex)

mfx, predict(p outcome(#2)) nodiscrete
scalar op_nodisc_ok = ("`e(Xmfx_discrete)'" == "nodiscrete")
matrix op_nodisc_fx = e(Xmfx_dydx)
matrix op_nodisc_se = e(Xmfx_se_dydx)

mfx, predict(p outcome(#2)) nose
matrix op_nose_fx = e(Xmfx_dydx)
capture matrix __check = e(Xmfx_se_dydx)
scalar op_nose_no_se = (_rc != 0)

mfx, predict(p outcome(#2)) varlist(x1 d)
scalar op_vl_ok = ("`e(Xmfx_variables)'" == "1 0 1")
matrix op_vl_fx = e(Xmfx_dydx)
matrix op_vl_se = e(Xmfx_se_dydx)

mfx if x1 > 0, predict(p outcome(#2))
scalar op_if_y = e(Xmfx_y)
matrix op_if_fx = e(Xmfx_dydx)
matrix op_if_se = e(Xmfx_se_dydx)

mfx replay
scalar op_rep_rc = _rc

* Weights, offset, nooffset, negative outcomes, collinearity
quietly oprobit yord x1 x2 d [fw=fw]
mfx, predict(p outcome(#2))
scalar op_fw_y = e(Xmfx_y)
matrix op_fw_fx = e(Xmfx_dydx)
matrix op_fw_se = e(Xmfx_se_dydx)

quietly oprobit yord x1 x2 d [pw=pw]
mfx, predict(p outcome(#2))
scalar op_pw_y = e(Xmfx_y)
matrix op_pw_fx = e(Xmfx_dydx)
matrix op_pw_se = e(Xmfx_se_dydx)

quietly oprobit yneg x1 x2 d, offset(off)
mfx, predict(p outcome(-1))
scalar op_off_y = e(Xmfx_y)
scalar op_neg_lbl_ok = ("`e(Xmfx_label_p)'" == "Pr(yneg==-1)")
matrix op_off_fx = e(Xmfx_dydx)
matrix op_off_se = e(Xmfx_se_dydx)

mfx, predict(p outcome(#2) nooffset)
scalar op_nooff_y = e(Xmfx_y)
matrix op_nooff_fx = e(Xmfx_dydx)

mfx, predict(xb nooffset)
scalar op_xbnooff_y = e(Xmfx_y)
matrix op_xbnooff_fx = e(Xmfx_dydx)

quietly oprobit yord x1 xdup x2 d
mfx, predict(p outcome(#2))
matrix op_coll_fx = e(Xmfx_dydx)
matrix op_coll_se = e(Xmfx_se_dydx)

* === OLOGIT mfx ===
quietly ologit yord x1 x2 d
mfx
scalar ol1_y = e(Xmfx_y)
matrix ol1_fx = e(Xmfx_dydx)
matrix ol1_se = e(Xmfx_se_dydx)

mfx, predict(p outcome(#2))
scalar ol2_y = e(Xmfx_y)
matrix ol2_fx = e(Xmfx_dydx)
matrix ol2_se = e(Xmfx_se_dydx)

mfx, predict(p outcome(#3))
scalar ol3_y = e(Xmfx_y)
matrix ol3_fx = e(Xmfx_dydx)
matrix ol3_se = e(Xmfx_se_dydx)

mfx, predict(xb)
matrix ol_xb_fx = e(Xmfx_dydx)
matrix ol_xb_se = e(Xmfx_se_dydx)

mfx, predict(p outcome(#2)) eyex
matrix ol_eyex_fx = e(Xmfx_eyex)
matrix ol_eyex_se = e(Xmfx_se_eyex)

mfx, predict(p outcome(#2)) nodiscrete
matrix ol_nodisc_fx = e(Xmfx_dydx)
matrix ol_nodisc_se = e(Xmfx_se_dydx)

* Error codes
capture mfx, predict(p outcome(#9))
scalar rc_ord_out9 = _rc
capture mfx, predict(p outcome(999))
scalar rc_ord_out999 = _rc
capture mfx, predict(bogus)
scalar rc_ord_bogus = _rc
capture mfx, predict(xb outcome(#2))
scalar rc_ord_xbout = _rc

quietly oprobit yord x1 i.d
capture mfx
scalar rc_ord_fv = _rc
"#;

    let case = DiffCase::new("wave2c_m12_mfx_ordered", script)
        .require_scalars(scalars(&[
            "op1_y",
            "op1_lbl_ok",
            "op1_dum_ok",
            "op1_disc_ok",
            "op2_y",
            "op2_lbl_ok",
            "op3_y",
            "op3_lbl_ok",
            "op5_y",
            "op_xb_y",
            "op_xb_lbl_ok",
            "op_med_y",
            "op_zero_y",
            "op_at_y",
            "op_dyex_disc_ok",
            "op_dyex_dum_ok",
            "op_nodisc_ok",
            "op_nose_no_se",
            "op_vl_ok",
            "op_if_y",
            "op_rep_rc",
            "op_fw_y",
            "op_pw_y",
            "op_off_y",
            "op_neg_lbl_ok",
            "op_nooff_y",
            "op_xbnooff_y",
            "ol1_y",
            "ol2_y",
            "ol3_y",
            "rc_ord_out9",
            "rc_ord_out999",
            "rc_ord_bogus",
            "rc_ord_xbout",
            "rc_ord_fv",
        ]))
        .require_matrices([
            "op1_fx",
            "op1_se",
            "op1_X",
            "op2_fx",
            "op2_se",
            "op3_fx",
            "op3_se",
            "op4_fx",
            "op5_fx",
            "op_xb_fx",
            "op_xb_se",
            "op_med_fx",
            "op_med_se",
            "op_med_X",
            "op_zero_fx",
            "op_zero_se",
            "op_at_fx",
            "op_at_se",
            "op_mat_fx",
            "op_mat_se",
            "op_dyex_fx",
            "op_dyex_se",
            "op_eydx_fx",
            "op_eydx_se",
            "op_eyex_fx",
            "op_eyex_se",
            "op_nodisc_fx",
            "op_nodisc_se",
            "op_nose_fx",
            "op_vl_fx",
            "op_vl_se",
            "op_if_fx",
            "op_if_se",
            "op_fw_fx",
            "op_fw_se",
            "op_pw_fx",
            "op_pw_se",
            "op_off_fx",
            "op_off_se",
            "op_nooff_fx",
            "op_xbnooff_fx",
            "op_coll_fx",
            "op_coll_se",
            "ol1_fx",
            "ol1_se",
            "ol2_fx",
            "ol2_se",
            "ol3_fx",
            "ol3_se",
            "ol_xb_fx",
            "ol_xb_se",
            "ol_eyex_fx",
            "ol_eyex_se",
            "ol_nodisc_fx",
            "ol_nodisc_se",
        ])
        .tolerances(1e-4, 1e-4);
    run(&case);
}

#[test]
fn wave2c_m12_margins_contrast_parity() {
    let _guard = engine_lock();
    let script = r#"
clear all
set seed 12301
set obs 360
gen byte g = floor(runiform() * 3)
gen byte h = floor(runiform() * 2)
gen byte ov = floor(runiform() * 2)
gen double x = rnormal()
gen double y = 1.0 + 0.55*g - 0.8*h + 0.65*g*h + 0.7*x + 0.45*g*x + rnormal()
gen byte yb = (y > 1.4)
gen byte yord = cond(y < 0.8, 1, cond(y < 2.1, 2, 3))

quietly regress y i.g##i.h c.x##i.g

* 1. Core contrast & suboptions
margins g, contrast
scalar c1_cmd_ok = ("`r(cmd)'" == "contrast" & "`r(cmd2)'" == "margins")
scalar c1_kterms = r(k_terms)
matrix c1_b = r(b)
matrix c1_V = r(V)
matrix c1_F = r(F)
matrix c1_df = r(df)
matrix c1_df2 = r(df2)
matrix c1_p = r(p)
matrix c1_L = r(L)
matrix c1_N = r(_N)
matrix c1_tab = r(table)

margins g, contr(effects nowald cieffects pveffects)
matrix c1b_b = r(b)
matrix c1b_F = r(F)

margins g, contrast(wald noeffects lincom)
matrix c1c_b = r(b)
matrix c1c_F = r(F)

* 2. Interactions, multiple terms, overall, level-specific
margins g#h, contrast
matrix c2_b = r(b)
matrix c2_V = r(V)
matrix c2_F = r(F)
matrix c2_df = r(df)
matrix c2_p = r(p)

margins g##h, contrast
matrix c3_b = r(b)
matrix c3_F = r(F)
matrix c3_df = r(df)
matrix c3_p = r(p)
matrix c3_L = r(L)

margins g h, contrast(overall)
matrix c4_b = r(b)
matrix c4_F = r(F)
matrix c4_df = r(df)
matrix c4_p = r(p)

margins g##h, contrast(overall)
matrix c5_F = r(F)
matrix c5_df = r(df)
matrix c5_p = r(p)

margins 1.g 2.g, contrast
matrix c6_b = r(b)
matrix c6_F = r(F)

margins i(1 2).g, contrast
matrix c6b_b = r(b)

* 3. at() & over() with within, joint, atcontrast(r|rb2|ar|a), marginswithin
margins g, at(x=(0 1)) contrast
matrix c7_b = r(b)
matrix c7_F = r(F)
matrix c7_df = r(df)
matrix c7_p = r(p)

margins g, at(x=(0 1)) contrast(atjoint)
matrix c8_b = r(b)
matrix c8_F = r(F)

margins g, at(x=(0 1)) contrast(atcontrast(r))
matrix c9_b = r(b)
matrix c9_F = r(F)

margins g, at(x=(0 1 2)) contrast(atcontrast(r))
matrix at3g_b = r(b)
matrix at3g_F = r(F)
matrix at3g_df = r(df)

margins g, at(x=(0 1)) contrast(at(r._at) marginswithin)
matrix c10_b = r(b)
matrix c10_F = r(F)
matrix c10_df = r(df)

margins 1.g, at(x=(0 1)) contrast(atcontrast(r) marginswithin)
matrix c10b_b = r(b)
matrix c10b_F = r(F)

margins rb99.g
matrix c19b_b = r(b)
matrix c19b_err = r(error)

margins, at(x=(0 1 2)) contrast(atcontrast(r))
matrix c11_b = r(b)
matrix c11_F = r(F)
matrix c11_df = r(df)

margins, at(x=(0 1 2)) contrast(atcontrast(rb2))
matrix c12_b = r(b)
matrix c12_F = r(F)

margins, at(x=(0 1 2)) contrast(atcontrast(ar))
matrix c13_b = r(b)
matrix c13_F = r(F)

margins, at(x=(0 1 2)) contrast(atcontrast(a))
matrix c14_b = r(b)
matrix c14_F = r(F)

margins g, over(ov) contrast
matrix c15_b = r(b)
matrix c15_F = r(F)
matrix c15_df = r(df)

margins g, over(ov) contrast(overjoint)
matrix c16_b = r(b)
matrix c16_F = r(F)

* 4. dydx() + contrast, explicit r.g / r.g#h / r.g#r.h / r.g h
margins g, dydx(x) contrast
matrix c17_b = r(b)
matrix c17_F = r(F)

margins g, dydx(h) contrast
matrix c18_b = r(b)
matrix c18_F = r(F)

margins r.g, contrast
matrix c19_b = r(b)
matrix c19_F = r(F)
matrix c19_df = r(df)

margins r.g#h
matrix c20_b = r(b)
matrix c20_F = r(F)

margins r.g#r.h
matrix c21_b = r(b)
matrix c21_F = r(F)

margins r.g h, contrast
matrix c22_b = r(b)
matrix c22_F = r(F)

* 5. Nothing-to-contrast fallback to plain margins
margins, contrast
scalar fb1_cmd_ok = ("`r(cmd)'" == "margins")
matrix fb1_b = r(b)

margins, at(x=(0 1 2)) contrast
scalar fb2_cmd_ok = ("`r(cmd)'" == "margins")
matrix fb2_b = r(b)

margins, over(ov) contrast
scalar fb3_cmd_ok = ("`r(cmd)'" == "margins")
matrix fb3_b = r(b)

margins g#h, contrast(marginswithin)
scalar fb4_cmd_ok = ("`r(cmd)'" == "margins")
matrix fb4_b = r(b)

margins, dydx(g) contrast
scalar fb5_cmd_ok = ("`r(cmd)'" == "margins")
matrix fb5_b = r(b)

* 6. ib2.g vs fvset base 2 g, nose, df(), level(), mcompare(), grand
quietly regress y ib2.g##i.h c.x
margins g, contrast
matrix ib2_b = r(b)
matrix ib2_F = r(F)

fvset base 2 g
quietly regress y i.g##i.h c.x
margins g, contrast
matrix fvs_b = r(b)
matrix fvs_F = r(F)
fvset base default g

quietly regress y i.g##i.h c.x
margins g, contrast nose
matrix nose_b = r(b)
matrix nose_F = r(F)
matrix nose_df = r(df)

margins g, contrast df(100) level(90)
scalar df100_dfr = r(df_r)
scalar df100_lvl = r(level)
matrix df100_tab = r(table)
matrix df100_p = r(p)

margins g, contrast(effects) df(100) level(90)
matrix df100e_tab = r(table)

margins g h, contrast mcompare(bonferroni)
matrix mc_tab = r(table)
matrix mc_p = r(p)

margins g, grand contrast
matrix gr_b = r(b)

* 7. vce(unconditional) after robust OLS
quietly regress y i.g##i.h c.x, vce(robust)
margins g, contrast vce(unconditional)
matrix unc_b = r(b)
matrix unc_V = r(V)
matrix unc_F = r(F)

* 8. logit, ologit, mlogit (chi2 Wald tests + predictcontrast(r))
quietly logit yb i.g##i.h c.x
margins g, contrast
scalar lg_cmd_ok = ("`r(cmd)'" == "contrast")
matrix lg_b = r(b)
matrix lg_V = r(V)
matrix lg_chi2 = r(chi2)
matrix lg_df = r(df)
matrix lg_p = r(p)

quietly ologit yord i.g##i.h c.x
margins g, contrast predict(outcome(2))
matrix ol1_b = r(b)
matrix ol1_chi2 = r(chi2)
matrix ol1_p = r(p)

margins g, contrast
matrix ol2_b = r(b)
matrix ol2_chi2 = r(chi2)
matrix ol2_df = r(df)

margins, contrast(predictcontrast(r))
matrix ol3_b = r(b)
matrix ol3_chi2 = r(chi2)

margins g, contrast(predictcontrast(r))
matrix ol4_b = r(b)
matrix ol4_chi2 = r(chi2)

quietly mlogit yord i.g##i.h c.x
margins g, contrast predict(outcome(2))
matrix ml1_b = r(b)
matrix ml1_chi2 = r(chi2)

margins g, contrast(predictcontrast(r))
matrix ml2_b = r(b)
matrix ml2_chi2 = r(chi2)

* 9. post + replay + esample=0
quietly regress y i.g##i.h c.x
margins g, contrast(effects) post
scalar post_cmd_ok = ("`e(cmd)'" == "contrast" & "`e(cmd2)'" == "margins")
quietly count if e(sample)
scalar post_esamp = r(N)
matrix post_eb = e(b)
matrix post_eF = e(F)
matrix post_eL = e(L)
margins, coeflegend
matrix rep_tab = r(table)

* 10. Non-estimable empty cell with contrast
preserve
replace h = 0 if g == 2
quietly regress y i.g##i.h c.x
margins g, contrast
matrix ne_b = r(b)
matrix ne_err = r(error)
matrix ne_F = r(F)
matrix ne_df = r(df)
restore

* 11. saving() with contrast
quietly regress y i.g##i.h c.x
quietly margins g, contrast(effects) saving("m12_con.dta", replace)
preserve
use "m12_con.dta", clear
scalar sv_N = _N
scalar sv_m1 = _margin[1]
scalar sv_m2 = _margin[2]
scalar sv_se1 = _se_margin[1]
scalar sv_se2 = _se_margin[2]
restore

* 12. Exact error codes
quietly regress y i.g##i.h c.x
capture margins 1.g, contrast
scalar rc_c_1lvl = _rc
capture margins 1.g#h, contrast
scalar rc_c_1lvl_int = _rc
capture margins g, contrast(bogus)
scalar rc_c_bogus = _rc
capture margins g, contrast pwcompare
scalar rc_c_pwc = _rc
capture margins g, contrast(noatlegend)
scalar rc_c_noatleg = _rc
capture margins g, contrast(overcontrast(r))
scalar rc_c_overcon = _rc
capture margins g, contrast contrast
scalar rc_c_dup = _rc
capture margins g, contrast vce(unconditional)
scalar rc_c_uncond_ols = _rc
capture margins, at(x=(0 1 2)) contrast(atcontrast(rb99))
scalar rc_c_atrb99 = _rc
capture margins, at(x=(0 1 2)) contrast(atcontrast(rb0))
scalar rc_c_atrb0 = _rc
capture margins 1.g, at(x=(0 1)) contrast(atcontrast(r))
scalar rc_c_1gat = _rc
"#;

    let case = DiffCase::new("wave2c_m12_margins_contrast", script)
        .require_scalars(scalars(&[
            "c1_cmd_ok",
            "c1_kterms",
            "fb1_cmd_ok",
            "fb2_cmd_ok",
            "fb3_cmd_ok",
            "fb4_cmd_ok",
            "fb5_cmd_ok",
            "df100_dfr",
            "df100_lvl",
            "lg_cmd_ok",
            "post_cmd_ok",
            "post_esamp",
            "sv_N",
            "sv_m1",
            "sv_m2",
            "sv_se1",
            "sv_se2",
            "rc_c_1lvl",
            "rc_c_1lvl_int",
            "rc_c_bogus",
            "rc_c_pwc",
            "rc_c_noatleg",
            "rc_c_overcon",
            "rc_c_dup",
            "rc_c_uncond_ols",
            "rc_c_atrb99",
            "rc_c_atrb0",
            "rc_c_1gat",
        ]))
        .require_matrices([
            "c1_b",
            "c1_V",
            "c1_F",
            "c1_df",
            "c1_df2",
            "c1_p",
            "c1_L",
            "c1_N",
            "c1_tab",
            "c1b_b",
            "c1b_F",
            "c1c_b",
            "c1c_F",
            "c2_b",
            "c2_V",
            "c2_F",
            "c2_df",
            "c2_p",
            "c3_b",
            "c3_F",
            "c3_df",
            "c3_p",
            "c3_L",
            "c4_b",
            "c4_F",
            "c4_df",
            "c4_p",
            "c5_F",
            "c5_df",
            "c5_p",
            "c6_b",
            "c6_F",
            "c6b_b",
            "c7_b",
            "c7_F",
            "c7_df",
            "c7_p",
            "c8_b",
            "c8_F",
            "c9_b",
            "c9_F",
            "c10_b",
            "c10_F",
            "c10_df",
            "c10b_b",
            "c10b_F",
            "c11_b",
            "c11_F",
            "c11_df",
            "c12_b",
            "c12_F",
            "c13_b",
            "c13_F",
            "c14_b",
            "c14_F",
            "c15_b",
            "c15_F",
            "c15_df",
            "c16_b",
            "c16_F",
            "c17_b",
            "c17_F",
            "c18_b",
            "c18_F",
            "c19_b",
            "c19_F",
            "c19_df",
            "c19b_b",
            "c19b_err",
            "c20_b",
            "c20_F",
            "c21_b",
            "c21_F",
            "c22_b",
            "c22_F",
            "fb1_b",
            "fb2_b",
            "fb3_b",
            "fb4_b",
            "fb5_b",
            "ib2_b",
            "ib2_F",
            "fvs_b",
            "fvs_F",
            "nose_b",
            "nose_F",
            "nose_df",
            "df100_tab",
            "df100_p",
            "df100e_tab",
            "at3g_b",
            "at3g_F",
            "at3g_df",
            "mc_tab",
            "mc_p",
            "gr_b",
            "unc_b",
            "unc_V",
            "unc_F",
            "lg_b",
            "lg_V",
            "lg_chi2",
            "lg_df",
            "lg_p",
            "ol1_b",
            "ol1_chi2",
            "ol1_p",
            "ol2_b",
            "ol2_chi2",
            "ol2_df",
            "ol3_b",
            "ol3_chi2",
            "ol4_b",
            "ol4_chi2",
            "ml1_b",
            "ml1_chi2",
            "ml2_b",
            "ml2_chi2",
            "post_eb",
            "post_eF",
            "post_eL",
            "rep_tab",
            "ne_b",
            "ne_err",
            "ne_F",
            "ne_df",
        ])
        .tolerances(1e-4, 1e-4);
    run(&case);
}

// Good test, 2026-12-23: a margins rework for another feature changed numbers in an at() result
// matrix so they no longer matched Stata.
#[test]
fn wave2c_m12_r2_carbon_fixes_parity() {
    let script = r#"
clear
set seed 20261220
set obs 180
gen byte g = mod(_n, 3)
gen byte h = mod(_n, 2)
gen byte k = mod(floor((_n - 1) / 6), 3)
gen byte ov = (runiform() > 0.5)
gen double x = rnormal()
gen double y = 1.0 + 0.6*g - 0.8*h + 0.3*k + 0.5*ov + 0.45*g*h + 0.7*x + 0.35*ov*x + rnormal()
quietly summ y
gen byte yord = cond(y < r(mean) - 0.5, 1, cond(y < r(mean) + 0.5, 2, 3))

quietly regress y i.g##i.h i.k i.ov##c.x

* --- P1-1: atjoint / overjoint / predictjoint without contrasted marginlist + abbrevs ---
margins, at(x=(0 1 2)) contrast(atjoint)
matrix p11_at_b = r(b)
matrix p11_at_V = r(V)
matrix p11_at_F = r(F)
matrix p11_at_L = r(L)
matrix p11_at_t = r(table)
scalar p11_at_is_c = (r(cmd) == "contrast")

margins, at(x=(0 1 2)) contrast(at) level(90)
matrix p11_at2_b = r(b)
matrix p11_at2_t = r(table)
matrix p11_at2_F = r(F)

margins, over(ov) contrast(overjoint)
matrix p11_ov_b = r(b)
matrix p11_ov_F = r(F)
matrix p11_ov_L = r(L)

margins 1.g, at(x=(0 1 2)) contrast(atjoint marginswithin)
matrix p11_1g_at_b = r(b)
matrix p11_1g_at_F = r(F)
matrix p11_1g_at_L = r(L)

margins g, at(x=(0 1 2)) contrast(atjoint marginswithin)
matrix p11_g_at_mw_b = r(b)
matrix p11_g_at_mw_F = r(F)

margins 1.g, over(ov) contrast(overjoint marginswithin)
matrix p11_1g_ov_b = r(b)
matrix p11_1g_ov_F = r(F)

margins, at(x=(0 1 2)) over(ov) contrast(atjoint)
matrix p11_at_w_ov_b = r(b)
matrix p11_at_w_ov_F = r(F)

margins, at(x=(0 1 2)) over(ov) contrast(overjoint)
matrix p11_ov_w_at_b = r(b)
matrix p11_ov_w_at_F = r(F)

margins, at(x=(0 1 2)) over(ov) contrast(atjoint overjoint)
matrix p11_at_ov_b = r(b)
matrix p11_at_ov_F = r(F)
matrix p11_at_ov_L = r(L)

margins, dydx(x) at(g=(0 1 2)) contrast(atjoint)
matrix p11_dx_at_b = r(b)
matrix p11_dx_at_F = r(F)

margins, dydx(g) over(ov) contrast(overjoint)
matrix p11_dg_ov_b = r(b)
matrix p11_dg_ov_F = r(F)
matrix p11_dg_ov_L = r(L)

margins, at(x=0) contrast(atjoint)
scalar p11_at1_fb = (r(cmd) == "margins")
margins, contrast(overjoint)
scalar p11_noov_fb = (r(cmd) == "margins")
margins, contrast(predictjoint)
scalar p11_regpred_fb = (r(cmd) == "margins")

* --- P1-2: contrast(over) -> overjoint (min 4 chars) vs exact overall ---
quietly regress y i.g##i.ov i.h c.x
margins g, over(ov) contrast(over)
matrix p12_gov_b = r(b)
matrix p12_gov_V = r(V)
matrix p12_gov_F = r(F)
matrix p12_gov_df = r(df)

margins g h, contrast(over)
matrix p12_gh_F = r(F)

margins g h, contrast(overall)
matrix p12_gh_all_F = r(F)

* --- P2-2: contrast(sort) + i(1 2)bn.g ---
margins g, contrast(sort)
matrix p22_sort_b = r(b)
matrix p22_sort_F = r(F)

margins, at(x=(0 1 2)) contrast(atjoint sort)
matrix p22_atsort_b = r(b)

margins i(1 2)bn.g
matrix p22_i12bn_b = r(b)

* --- P1-3: level-specific marginlist merging, commuted order, cross-term bn ---
quietly regress y i.g##i.h i.k c.x
margins 1.g#0.h 1.g#h
matrix p13_m1_b = r(b)
matrix p13_m1_V = r(V)

margins 1.g#h g#0.h
matrix p13_m2_b = r(b)
matrix p13_m2_V = r(V)

margins 1.g#h g#1.h
matrix p13_m3_b = r(b)

margins 1.g#0.h 0.h#1.g
matrix p13_m4_b = r(b)
matrix p13_m4_V = r(V)

margins g#h h#g
matrix p13_m5_b = r(b)
margins h#g g#h
matrix p13_m6_b = r(b)

margins 1.g#2.k 0.k#1.g
matrix p13_m7_b = r(b)

margins 1.g##h 2.g
matrix p13_m8_b = r(b)
margins 2.g 1.g##h
matrix p13_m9_b = r(b)

margins 2.g 1.g#0.h
matrix p13_m10_b = r(b)

margins g h 1.g#0.h
matrix p13_m11_b = r(b)

margins g#h#k k#g#h
matrix p13_m12_b = r(b)

* --- P2-3: non-estimable contrast o. stripes & rb99.g pre-contrast L / _N ---
margins rb99.g
matrix p23_rb99_b = r(b)
matrix p23_rb99_t = r(table)
matrix p23_rb99_L = r(L)
matrix p23_rb99_N = r(_N)
matrix p23_rb99_e = r(error)

margins rb99.g, over(ov)
matrix p23_rb99ov_L = r(L)
matrix p23_rb99ov_N = r(_N)

margins rb99.g, post
matrix p23_rb99_eb = e(b)

quietly regress y i.g##i.h c.x if !(g==2 & h==1)
margins g#h, contrast
matrix p23_negh_b = r(b)
matrix p23_negh_t = r(table)
matrix p23_negh_L = r(L)
matrix p23_negh_N = r(_N)
matrix p23_negh_e = r(error)

margins g, over(h) contrast
matrix p23_neg_ov_b = r(b)
matrix p23_neg_ov_t = r(table)
matrix p23_neg_ov_L = r(L)
matrix p23_neg_ov_N = r(_N)
matrix p23_neg_ov_e = r(error)

margins g#h, contrast post
matrix p23_negh_eb = e(b)

* --- P1-1 & P2-3 on ologit and mlogit ---
quietly ologit yord i.g##i.h i.ov c.x
margins, contrast(predictjoint)
matrix p11_ol_pj_b = r(b)
matrix p11_ol_pj_c2 = r(chi2)
matrix p11_ol_pj_L = r(L)

margins, contrast(pred) level(90)
matrix p11_ol_p_b = r(b)
matrix p11_ol_p_t = r(table)

margins 1.g, contrast(predictjoint marginswithin)
matrix p11_ol_1g_b = r(b)
matrix p11_ol_1g_c2 = r(chi2)

margins, at(x=(0 1)) contrast(predictjoint atjoint)
matrix p11_ol_pa_b = r(b)
matrix p11_ol_pa_c2 = r(chi2)

margins rb99.g, over(ov)
matrix p23_ol_rb99_L = r(L)
matrix p23_ol_rb99_N = r(_N)
matrix p23_ol_rb99_t = r(table)

quietly mlogit yord i.g i.h i.ov c.x
margins, contrast(predictjoint)
matrix p11_ml_pj_b = r(b)
matrix p11_ml_pj_c2 = r(chi2)
margins rb99.g, over(ov)
matrix p23_ml_rb99_L = r(L)
matrix p23_ml_rb99_N = r(_N)
matrix p23_ml_rb99_t = r(table)
"#;

    let case = DiffCase::new("wave2c_m12_r2_carbon_fixes", script)
        .require_scalars(scalars(&[
            "p11_at_is_c",
            "p11_at1_fb",
            "p11_noov_fb",
            "p11_regpred_fb",
        ]))
        .require_matrices([
            "p11_at_b",
            "p11_at_V",
            "p11_at_F",
            "p11_at_L",
            "p11_at_t",
            "p11_at2_b",
            "p11_at2_t",
            "p11_at2_F",
            "p11_ov_b",
            "p11_ov_F",
            "p11_ov_L",
            "p11_1g_at_b",
            "p11_1g_at_F",
            "p11_1g_at_L",
            "p11_g_at_mw_b",
            "p11_g_at_mw_F",
            "p11_1g_ov_b",
            "p11_1g_ov_F",
            "p11_at_w_ov_b",
            "p11_at_w_ov_F",
            "p11_ov_w_at_b",
            "p11_ov_w_at_F",
            "p11_at_ov_b",
            "p11_at_ov_F",
            "p11_at_ov_L",
            "p11_dx_at_b",
            "p11_dx_at_F",
            "p11_dg_ov_b",
            "p11_dg_ov_F",
            "p11_dg_ov_L",
            "p12_gov_b",
            "p12_gov_V",
            "p12_gov_F",
            "p12_gov_df",
            "p12_gh_F",
            "p12_gh_all_F",
            "p22_sort_b",
            "p22_sort_F",
            "p22_atsort_b",
            "p22_i12bn_b",
            "p13_m1_b",
            "p13_m1_V",
            "p13_m2_b",
            "p13_m2_V",
            "p13_m3_b",
            "p13_m4_b",
            "p13_m4_V",
            "p13_m5_b",
            "p13_m6_b",
            "p13_m7_b",
            "p13_m8_b",
            "p13_m9_b",
            "p13_m10_b",
            "p13_m11_b",
            "p13_m12_b",
            "p23_rb99_b",
            "p23_rb99_t",
            "p23_rb99_L",
            "p23_rb99_N",
            "p23_rb99_e",
            "p23_rb99ov_L",
            "p23_rb99ov_N",
            "p23_rb99_eb",
            "p23_negh_b",
            "p23_negh_t",
            "p23_negh_L",
            "p23_negh_N",
            "p23_negh_e",
            "p23_neg_ov_b",
            "p23_neg_ov_t",
            "p23_neg_ov_L",
            "p23_neg_ov_N",
            "p23_neg_ov_e",
            "p23_negh_eb",
            "p11_ol_pj_b",
            "p11_ol_pj_c2",
            "p11_ol_pj_L",
            "p11_ol_p_b",
            "p11_ol_p_t",
            "p11_ol_1g_b",
            "p11_ol_1g_c2",
            "p11_ol_pa_b",
            "p11_ol_pa_c2",
            "p23_ol_rb99_L",
            "p23_ol_rb99_N",
            "p23_ol_rb99_t",
            "p11_ml_pj_b",
            "p11_ml_pj_c2",
            "p23_ml_rb99_L",
            "p23_ml_rb99_N",
            "p23_ml_rb99_t",
        ])
        .tolerances(1e-4, 1e-4);
    run(&case);
}

#[test]
fn wave2c_m12_fail_closed_guards() {
    let mut session = StataSession::new(".");
    let setup = session
        .run_script(
            r#"
clear
set seed 12401
set obs 120
gen byte g = mod(_n, 3)
gen byte h = mod(_n, 2)
gen byte ov = mod(_n + 1, 2)
gen double x = rnormal()
gen double y = 1 + 0.5*g + 0.4*h + 0.3*ov + 0.7*x + rnormal()
quietly summ y
gen byte yord = cond(y < r(mean) - 0.5, 1, cond(y < r(mean) + 0.5, 2, 3))
quietly regress y i.g##i.h i.ov c.x
"#,
        )
        .expect("setup must succeed");
    assert_eq!(setup.rc, 0);

    for (cmd, expected_rc) in [
        ("margins e.g", 198),
        ("margins, at(x=(0 1 2)) contrast(atcontrast(e))", 198),
        ("margins, at(x=(0 1 2)) contrast(atcontrast(zzz))", 198),
        ("margins, at(x=(0 1 2)) contrast(atcontrast())", 198),
        ("margins g, contrast(effects(1))", 198),
        ("margins g h, contrast(overa)", 198),
        ("margins g h, contrast(overal)", 198),
        ("margins g, contrast(sor)", 198),
        ("margins, contrast(sort)", 198),
        ("margins, at(x=(0 1)) contrast(sort)", 198),
        ("margins, at(i.g=1)", 198),
        ("margins, at(i.g)", 198),
        ("margins, at((mean) i.g)", 198),
        ("margins, at((asobserved) i.g)", 198),
        ("margins, at(i.x=0)", 198),
        ("margins i(1 2)b.g", 198),
        ("margins i(1 2)n.g", 198),
        ("margins 1.g, at(x=(0 1 2)) contrast(atjoint)", 322),
        ("margins 1.g, over(ov) contrast(overjoint)", 322),
        ("margins rb99.g#h", 175),
        ("margins, over(rb99.g)", 175),
        ("margins 1.5.g", 198),
        ("margins c.x", 198),
    ] {
        let err = session
            .eval(cmd)
            .expect_err(&format!("expected error for `{cmd}`"));
        assert_eq!(err.rc(), expected_rc, "unexpected rc for `{cmd}`: {err:?}");
    }

    session
        .eval("quietly ologit yord i.g i.h c.x")
        .expect("ologit setup must succeed");
    let err = session
        .eval("margins 1.g, contrast(predictjoint)")
        .expect_err("single-level 1.g without marginswithin must fail r(322)");
    assert_eq!(err.rc(), 322);
}
