//! Differential coverage against StataNow/SE 19.5 for Mata built-ins
//! unblocking Crater Dev deposits and unmodified SSC `estout.ado`:
//!
//! 1. `date()`, `clock()`, `Clock()`, periodic parsers (`monthly()`, `quarterly()`, `weekly()`,
//!    `halfyearly()`, `yearly()`), and calendar/time helpers (`mdy()`, `year()`, `month()`,
//!    `day()`, `dow()`, `doy()`, `week()`, `quarter()`, `halfyear()`, `cofd()`, `dofc()`,
//!    `ym()`, `yq()`, `yh()`, `yw()`, `*ofd()`, `dof*()`, `hms()`, `dhms()`, `mdyhms()`,
//!    `hh()`, `mm()`, `ss()`, `hours()`, `minutes()`, `seconds()`);
//! 2. `stataversion()`, `callersversion()`, `more()`, and `setmore()`;
//! 3. value-label host bridge (`st_vlexists()`, `st_vldir()`, `st_vlmap()`, `st_vlload()`,
//!    `st_vlsearch()`, `st_vlmodify()`, `st_vldrop()`);
//! 4. elementwise string matrix conformability (`substr()`, `usubstr()`, `udsubstr()`,
//!    `strpos()`, `ustrpos()`, `strrpos()`, `ustrrpos()`, `indexnot()`, `strmatch()`,
//!    `subinstr()`, `usubinstr()`, `subinword()`) and Unicode `printf`/`sprintf` (`%us`/`%uds`);
//! 5. path & directory built-ins (`pathsplit()`, `pathbasename()`, `pathsuffix()`,
//!    `pathrmsuffix()`, `pathisabs()`, `pathisurl()`, `pathlist()`, `pathresolve()`,
//!    `pathasciisuffix()`, `pathstatasuffix()`, `mkdir()`/`_mkdir()`, `rmdir()`/`_rmdir()`,
//!    `chdir()`/`_chdir()`).
//!
//! Every script is a clean-room synthetic black-box probe observing only scalars, matrices, and
//! return codes; no StataCorp source or third-party corpus payload is read or embedded.

use std::sync::{Mutex, MutexGuard};

use rustata_stata_test::{DiffCase, GoldenStore, live_engine_lock, run_case_from_env, scalar_key};

use crate::common::{counted, script_scalars};

static ENGINE_LOCK: Mutex<()> = Mutex::new(());

fn engine_lock() -> Option<MutexGuard<'static, ()>> {
    live_engine_lock(&ENGINE_LOCK)
}

fn run(case: &DiffCase) {
    run_case_from_env(case, &GoldenStore::workspace_default())
        .unwrap_or_else(|e| panic!("parity failed for {}: {e:?}", case.case_id));
}

/// [`script_scalars`] plus every name Mata stores with `st_numscalar("NAME", ...)` or
/// `st_strscalar("NAME", ...)`.
fn mata_scalars(script: &str) -> Vec<String> {
    let mut keys = script_scalars(script);
    for call in ["st_numscalar(\"", "st_strscalar(\""] {
        for rest in script.split(call).skip(1) {
            let key = rest
                .split_once("\",")
                .map(|(name, _)| scalar_key::scalar(name));
            keys.extend(key.filter(|k| !keys.contains(k)));
        }
    }
    keys
}

fn matrices(names: &[&str]) -> Vec<String> {
    names.iter().map(|n| (*n).to_string()).collect()
}

// =============================================================================================
// 1. Date, clock, and calendar built-ins
// =============================================================================================

#[test]
fn mata_aie199_date_and_clock_parity() {
    let _guard = engine_lock();
    let script = r##"
clear all
mata:
// Core date() scalar, matrices, broadcasts, masks, topyear, boundaries
st_numscalar("d_scalar", date("2020-01-15", "YMD"))
st_matrix("d_2x2", date(("2020-01-15", "15jan1960" \ "bad", "2020-02-29"), "YMD"))
st_matrix("d_vec_mask", date(("2020-01-15", "15jan2020"), ("YMD", "DMY")))
st_matrix("d_mask_vec", date("01/02/20", ("MDY", "DMY"), 2050))
st_matrix("d_ty_vec", date("01/02/20", "MDY", (2019, 2050)))
st_matrix("d_outer", date(("01/02/20" \ "03/04/20"), ("MDY", "DMY"), 2050))

st_numscalar("d_low_mask", date("2020-01-15", "ymd"))
st_numscalar("d_skip1", date("2020-01-15 junk", "YMD#"))
st_numscalar("d_skip2", date("2020-01-15 foo bar", "YMD#"))
st_numscalar("d_skip_mid", date("2020-01-15T10:20:30", "YMD#hms"))
st_numscalar("d_hms", date("2020-01-15 10:20:30", "YMDhms"))
st_numscalar("d_ampm", date("2020-01-15 3pm", "YMDh"))
st_numscalar("d_20y", date("20-01-15", "20YMD"))
st_numscalar("d_19y", date("15-01-95", "DM19Y"))
st_numscalar("d_sp_mask", date("2020-01-15", " Y M D "))
st_numscalar("d_compact", date("20200115", "YMD"))
st_numscalar("d_mon_up", date("15JAN2020", "DMY"))
st_numscalar("d_mon_lo", date("15jan2020", "DMY"))
st_numscalar("d_mon_full", date("September 1, 2020", "MDY"))
st_numscalar("d_epoch0", date("1960-01-01", "YMD"))
st_numscalar("d_epochm1", date("1959-12-31", "YMD"))
st_numscalar("d_min_ok", date("0100-01-01", "YMD"))
st_numscalar("d_min_bad", date("0099-12-31", "YMD"))
st_numscalar("d_max_ok", date("9999-12-31", "YMD"))
st_numscalar("d_max_bad", date("10000-01-01", "YMD"))
st_numscalar("d_leap_no", date("1900-02-29", "YMD"))
st_numscalar("d_leap_yes", date("2000-02-29", "YMD"))
st_numscalar("d_2dig_noty", date("15-01-20", "DMY"))
st_numscalar("d_1dig_yr", date("01/02/5", "MDY", 2050))
st_numscalar("d_3dig_yr", date("01/02/500", "MDY"))
st_numscalar("d_both_ty_c", date("01/02/20", "MD20Y", 2050))
st_numscalar("d_ty_miss", date("2020-01-15", "YMD", .))
st_numscalar("d_ty_extm", date("2020-01-15", "YMD", .a))
st_numscalar("d_ty_999", date("2020-01-15", "YMD", 999))
st_numscalar("d_ty_1000", date("15-01-20", "DMY", 1000.9))
st_numscalar("d_ty_9999", date("15-01-20", "DMY", 9999))
st_numscalar("d_ty_9999p1", date("2020-01-15", "YMD", 9999.1))
st_numscalar("d_empty_ok_r", rows(date(J(0, 2, ""), J(0, 2, ""))))
st_numscalar("d_empty_ok_c", cols(date(J(0, 2, ""), J(0, 2, ""))))
st_numscalar("d_empty_b_c", cols(date(J(0, 2, ""), J(0, 1, ""))))

// clock() & Clock() (including leap second 1972-06-30 23:59:60)
st_numscalar("c_plain", clock("2020-01-15 10:20:30", "YMDhms"))
st_numscalar("c_frac", clock("2020-01-15 10:20:30.25", "YMDhms"))
st_numscalar("c_neg", clock("1959-12-31 23:59:59.999", "YMDhms"))
st_numscalar("C_leap_pre", Clock("1972-06-30 23:59:59", "YMDhms"))
st_numscalar("C_leap_sec", Clock("1972-06-30 23:59:60", "YMDhms"))
st_numscalar("C_leap_post", Clock("1972-07-01 00:00:00", "YMDhms"))
st_numscalar("C_nonleap_60", Clock("2020-01-15 23:59:60", "YMDhms"))
st_numscalar("C_2020", Clock("2020-01-15 10:20:30", "YMDhms"))

// Calendar extractors, converters, and periodic parsers
st_matrix("mdy_outer", mdy((1 \ 2), (15, 29), 2020))
st_numscalar("p_year", year(21929.9))
st_numscalar("p_month", month(21929))
st_numscalar("p_day", day(21929.9))
st_numscalar("p_dow0", dow(0))
st_numscalar("p_dow_max1", dow(2936550))
st_numscalar("p_dow_max2", dow(2936551))
st_numscalar("p_doy", doy(365))
st_numscalar("p_week", week(365))
st_numscalar("p_quarter", quarter(date("2020-04-01", "YMD")))
st_numscalar("p_halfyear", halfyear(date("2020-07-01", "YMD")))
st_numscalar("p_cofd", cofd(21929))
st_numscalar("p_cofd_frac", cofd(0.5))
st_numscalar("p_dofc_pos", dofc(86399999))
st_numscalar("p_dofc_neg", dofc(-86400001))
st_numscalar("p_ym", ym(2020, 3))
st_numscalar("p_ym_frac", ym(2020.5, 3.5))
st_numscalar("p_ym_bad", ym(100, 1))
st_numscalar("p_yq", yq(2020, 2))
st_numscalar("p_yh", yh(2020, 2))
st_numscalar("p_yw", yw(2020, 52))
st_numscalar("p_mofd", mofd(21929))
st_numscalar("p_dofm", dofm(-1))
st_numscalar("p_qofd", qofd(21929))
st_numscalar("p_dofq", dofq(-1))
st_numscalar("p_hofd", hofd(21929))
st_numscalar("p_dofh", dofh(-1))
st_numscalar("p_wofd", wofd(365))
st_numscalar("p_dofw_m1", dofw(-1))
st_numscalar("p_dofw_52", dofw(52))
st_numscalar("p_yofd", yofd(21929))
st_numscalar("p_dofy", dofy(1960))
st_numscalar("p_monthly1", monthly("2020m3", "ym"))
st_numscalar("p_monthly2", monthly("Mar 2020", "MY"))
st_numscalar("p_monthly3", monthly("20-03", "YM", 2050))
st_numscalar("p_quarterly", quarterly("2020q2", "yq"))
st_numscalar("p_weekly", weekly("2020w5", "YW"))
st_numscalar("p_halfyearly", halfyearly("2020h2", "YH"))
st_numscalar("p_yearly1", yearly("2020", "y"))
st_numscalar("p_yearly2", yearly("20", "Y", 2050))
st_numscalar("p_hms", hms(1, 2, 3.5))
st_numscalar("p_dhms", dhms(0, 1, 2, 3.5))
st_numscalar("p_mdyhms", mdyhms(2, 29, 2020, 23, 59, 59.5))
st_numscalar("p_hh_neg", hh(-1))
st_numscalar("p_mm_neg", mm(-1))
st_numscalar("p_ss_neg", ss(-1))
st_numscalar("p_hours", hours(3600000))
st_numscalar("p_minutes", minutes(60000))
st_numscalar("p_seconds", seconds(1000))

// Round 2 parity: partial masks, fractional timestamps, compact times, AM/PM, century/digit checks
st_numscalar("r2_d_y", date("2020", "Y"))
st_numscalar("r2_d_my", date("jan2020", "MY"))
st_numscalar("r2_d_ym", date("202003", "YM"))
st_numscalar("r2_d_md", date("3/15", "MD"))
st_numscalar("r2_d_md29", date("2/29", "MD"))
st_numscalar("r2_d_md30", date("2/30", "MD"))
st_numscalar("r2_d_d31", date("31", "D"))
st_numscalar("r2_d_d32", date("32", "D"))
st_numscalar("r2_d_hms", date("10:20:30", "hms"))
st_numscalar("r2_d_emp", date("2020", ""))
st_numscalar("r2_d_hsh", date("2020", "#"))
st_numscalar("r2_c_hm", clock("14:23", "hm"))
st_numscalar("r2_c_hms", clock("12:34:56", "hms"))
st_numscalar("r2_c_ymhm", clock("2020-03 14:23", "YMhm"))
st_numscalar("r2_C_y", Clock("2020", "Y"))
st_numscalar("r2_c_pmnoh", clock("2020-01-15 pm", "YMD"))
st_numscalar("r2_c_aml", clock("am 2020-01-15 8:30", "YMDhm"))
st_numscalar("r2_c_13pm", clock("2020-01-15 13:30 pm", "YMDhm"))
st_numscalar("r2_c_0am", clock("2020-01-15 0:30 am", "YMDhm"))
st_numscalar("r2_c_cmpf", clock("1960-01-01 113045.123", "YMDhms"))
st_numscalar("r2_c_cmpp", clock("1960-01-01 113045pm", "YMDhms"))
st_numscalar("r2_c_cmpfp", clock("1960-01-01 113045.5pm", "YMDhms"))
st_numscalar("r2_c_dotsp", clock("10:20:30. 5", "hms"))
st_numscalar("r2_d_17y", date("1/2/95", "MD17Y"))
st_numscalar("r2_d_21y", date("1/2/95", "MD21Y"))
st_numscalar("r2_d_5dy", date("1/2/02020", "MDY"))
st_numscalar("r2_d_3dm", date("1960-002-29", "YMD"))
st_numscalar("r2_hms_nh", hms(-0.2, 0, 0))
st_numscalar("r2_hms_nm", hms(0, -0.5, 0))
st_numscalar("r2_hms_fr", hms(0, 0, 1.2345))
st_numscalar("r2_hms_1001", hms(0, 0, 1.001))
st_numscalar("r2_dhms_nf", dhms(-0.5, 0, 0, 0))
st_numscalar("r2_dhms_ob", dhms(2936549.001, 0, 0, 0))
st_numscalar("r2_ss_nf", ss(-0.5))
st_numscalar("r2_ss_pf", ss(1500.9))
st_numscalar("r2_dofc_hi", dofc(253717919999999.5))
st_numscalar("r2_ym_9999p1", ym(9999.1, 1))
st_numscalar("r2_per_mq", monthly("2020q3", "YM"))
st_numscalar("r2_per_msp", monthly("2020 m 3", "YM"))
st_numscalar("r2_per_yneg", yearly("-2020", "Y"))
end

capture mata: x = hours()
scalar rc_hours_0 = _rc
capture mata: x = minutes()
scalar rc_minutes_0 = _rc
capture mata: x = seconds()
scalar rc_seconds_0 = _rc

capture mata: x = date("2020-01-15")
scalar rc_d_1arg = _rc
capture mata: x = date("2020-01-15", "YMD", 2050, 1)
scalar rc_d_4arg = _rc
capture mata: x = date(123, "YMD")
scalar rc_d_num0 = _rc
capture mata: x = date("2020-01-15", 123)
scalar rc_d_num1 = _rc
capture mata: x = date("2020-01-15", "YMD", "2050")
scalar rc_d_str2 = _rc
capture mata: x = date(("a", "b"), ("YMD", "DMY", "MDY"))
scalar rc_d_conf = _rc
capture mata: x = date(J(0, 2, ""), "YMD")
scalar rc_d_empty_conf = _rc
capture mata: x = daily("2020-01-15", "YMD")
scalar rc_daily_absent = _rc
* @OBSERVE
"##;
    let case = DiffCase::new("mata_aie199_date_and_clock_parity", script)
        .require_scalars(counted(142, mata_scalars(script)))
        .require_matrices(matrices(&[
            "d_2x2",
            "d_vec_mask",
            "d_mask_vec",
            "d_ty_vec",
            "d_outer",
            "mdy_outer",
        ]));
    run(&case);
}

// =============================================================================================
// 2. stataversion(), callersversion(), more(), setmore()
// =============================================================================================

#[test]
fn mata_aie199_more_setmore_and_version_parity() {
    let _guard = engine_lock();
    let script = r##"
clear all
mata:
st_numscalar("sv_init", stataversion())
st_numscalar("cv_init", callersversion())
end

version 14.2
mata:
st_numscalar("sv_v14", stataversion())
st_numscalar("cv_v14", callersversion())
end

capture program drop aie199_prog_v12
program define aie199_prog_v12
    version 12.1
    mata: st_numscalar("sv_p12", stataversion())
    mata: st_numscalar("cv_p12", callersversion())
end
aie199_prog_v12

version 19.5
mata:
st_numscalar("sm_init", setmore())
more()
xm = more()
st_numscalar("more_r", rows(xm))
st_numscalar("more_c", cols(xm))
st_strscalar("more_t", eltype(xm))

xs = setmore(1)
st_numscalar("sm_after1", setmore())
st_numscalar("sm_ret_r", rows(xs))
st_numscalar("sm_ret_c", cols(xs))
setmore(0)
st_numscalar("sm_after0", setmore())
setmore(5)
st_numscalar("sm_after5", setmore())
setmore(0)
setmore(.)
st_numscalar("sm_after_dot", setmore())
setmore(0)
setmore(-1)
st_numscalar("sm_after_neg", setmore())
setmore(0)
st_numscalar("sm_final", setmore())
end

capture mata: x = stataversion(1)
scalar rc_sv_arg = _rc
capture mata: x = callersversion(1)
scalar rc_cv_arg = _rc
capture mata: more(1)
scalar rc_more_arg = _rc
capture mata: setmore("off")
scalar rc_sm_str = _rc
capture mata: setmore((0, 1))
scalar rc_sm_vec = _rc
capture mata: setmore(0, 1)
scalar rc_sm_2arg = _rc
* @OBSERVE
"##;
    let case = DiffCase::new("mata_aie199_more_setmore_and_version_parity", script)
        .require_scalars(counted(24, mata_scalars(script)));
    run(&case);
}

// =============================================================================================
// 3. Value-label host bridge (st_vl*)
// =============================================================================================

#[test]
fn mata_aie199_value_labels_parity() {
    let _guard = engine_lock();
    let script = r##"
clear all
set obs 2
gen x = _n
mata:
vd0 = st_vldir()
st_numscalar("vldir0_r", rows(vd0))
st_numscalar("vldir0_c", cols(vd0))
st_strscalar("vldir0_v", vd0[1, 1])
end

label define mylbl 1 "One" 2 "Two" -5 "NegFive" .a "MissA" .z "MissZ"
label define dup 1 "Same" 2 "Same" 3 "Other"
label values x dup

mata:
st_numscalar("ex_yes", st_vlexists("mylbl"))
st_numscalar("ex_no", st_vlexists("nope"))
st_numscalar("ex_res", st_vlexists("if"))
st_numscalar("ex_us", st_vlexists("_ok1"))

vd = sort(st_vldir()', 1)'
st_strscalar("vldir_sorted", invtokens(vd, "|"))

st_strscalar("map_sc", st_vlmap("mylbl", 1))
m2 = st_vlmap("mylbl", (1, 2, 3, -5 \ ., .a, .b, .z))
st_strscalar("map_r1", invtokens(m2[1, .], "|"))
st_strscalar("map_r2", invtokens(m2[2, .], "|"))
m_fl = st_vlmap("mylbl", (1.4, 1.6, -5.0, -5.1, 2147483647, -2147483648, 1e20))
st_strscalar("map_fl", invtokens(m_fl, "|"))
m_emp = st_vlmap("mylbl", J(0, 2, .))
st_numscalar("map_emp_r", rows(m_emp))
st_numscalar("map_emp_c", cols(m_emp))
m_no = st_vlmap("nope", (1, 2))
st_strscalar("map_no", invtokens(m_no, "|"))

values = .
text = ""
st_vlload("mylbl", values, text)
st_matrix("load_v", values)
st_strscalar("load_t", invtokens(text', "|"))

v2 = 99
t2 = "xx"
st_vlload("nope", v2, t2)
st_numscalar("load_no_vr", rows(v2))
st_numscalar("load_no_vc", cols(v2))
st_numscalar("load_no_tr", rows(t2))
st_numscalar("load_no_tc", cols(t2))
st_strscalar("load_no_et", eltype(v2) + "," + eltype(t2))

// rvalue output slots are ignored without error
st_vlload("mylbl", 1, "abc")

st_numscalar("srch_one", st_vlsearch("mylbl", "One"))
st_numscalar("srch_missa", st_vlsearch("mylbl", "MissA"))
st_numscalar("srch_none", st_vlsearch("mylbl", "Nope"))
st_numscalar("srch_nolbl", st_vlsearch("nope", "One"))
st_numscalar("srch_dup", st_vlsearch("dup", "Same"))
st_matrix("srch_mat", st_vlsearch("mylbl", ("One", "MissZ", "Nope" \ "Two", "NegFive", "")))

st_vlmodify("newlbl", (1 \ 2 \ .a), ("Alpha" \ "Beta" \ "ExtA"))
st_strscalar("mod_1", invtokens(st_vlmap("newlbl", (1, 2, .a)), "|"))
st_vlmodify("newlbl", (2 \ 3), ("" \ "Gamma"))
st_strscalar("mod_2", invtokens(st_vlmap("newlbl", (1, 2, 3, .a)), "|"))
st_vlmodify("newlbl", (1 \ 3 \ .a), ("" \ "" \ ""))
st_numscalar("mod_del_all", st_vlexists("newlbl"))

// Truncation, negative zero, system missing dot, bounds, duplicate keys
st_vlmodify("tmod", (1.9 \ -1.9 \ 0.0 \ 1.0), ("pos" \ "neg" \ "zero" \ "pos2"))
st_vlload("tmod", values, text)
st_matrix("tmod_v", values)
st_strscalar("tmod_t", invtokens(text', "|"))
st_strscalar("tmod_nz", st_vlmap("tmod", -0.0))

st_vlmodify("dotlbl", (1 \ . \ 2), ("A" \ "DOT" \ "B"))
st_vlload("dotlbl", values, text)
st_matrix("dotlbl_v", values)
st_strscalar("dotlbl_t", invtokens(text', "|"))
st_strscalar("dotlbl_map_dot", st_vlmap("dotlbl", .))

st_vlmodify("ghost", 1, "")
st_numscalar("ghost_ex", st_vlexists("ghost"))
st_vlmodify("newempty", J(0, 1, .), J(0, 1, ""))
st_numscalar("newempty_ex", st_vlexists("newempty"))

st_vldrop("dup")
st_numscalar("dup_after_drop", st_vlexists("dup"))
st_strscalar("varvl_after_drop", st_varvaluelabel("x"))
st_vldrop("never_existed")
end

capture mata: x = st_vlexists("")
scalar rc_ex_empty = _rc
capture mata: x = st_vlexists("bad name!")
scalar rc_ex_bad = _rc
capture mata: x = st_vlexists(" mylbl ")
scalar rc_ex_sp = _rc
capture mata: x = st_vlexists("1bad")
scalar rc_ex_dig = _rc
capture mata: x = st_vlexists("a23456789012345678901234567890123")
scalar rc_ex_long = _rc
capture mata: x = st_vlexists(("mylbl", "nope"))
scalar rc_ex_vec = _rc
capture mata: x = st_vlexists(1)
scalar rc_ex_num = _rc
capture mata: x = st_vlmap(1, 1)
scalar rc_map_num0 = _rc
capture mata: x = st_vlmap(("mylbl", "mylbl"), (1, 2))
scalar rc_map_vec0 = _rc
capture mata: x = st_vlmap("mylbl", "1")
scalar rc_map_str1 = _rc
capture mata: x = st_vlmap("", 1)
scalar rc_map_empty = _rc
capture mata: st_vlload("", v2, t2)
scalar rc_load_empty = _rc
capture mata: x = st_vlsearch("mylbl", 1)
scalar rc_srch_num1 = _rc
capture mata: st_vlmodify("mylbl", (1, 2), ("a", "b"))
scalar rc_mod_row = _rc
capture mata: st_vlmodify("mylbl", (1 \ 2), ("a", "b"))
scalar rc_mod_colrow = _rc
capture mata: st_vlmodify("mylbl", (1 \ 2), "same")
scalar rc_mod_conf = _rc
capture mata: st_vlmodify("mylbl", J(0, 0, .), J(0, 0, ""))
scalar rc_mod_00 = _rc
capture mata: st_vldrop("")
scalar rc_drop_empty = _rc

// Round 2 parity: aliased st_vlload (r(3002)), Unicode vlname, text normalization, 2147483621 key
mata:
st_vlmodify("r2vl", (1 \ . \ 2 \ 3 \ 4 \ 5), ("one" \ "dotkey" \ "   " \ "A" + char(0) + "B" \ 32005 * "x" \ char(9)))
st_strscalar("r2_vl_2147", st_vlmap("r2vl", 2147483621))
st_strscalar("r2_vl_dot", st_vlmap("r2vl", .))
st_strscalar("r2_vl_sp", st_vlmap("r2vl", 2))
st_strscalar("r2_vl_nul", st_vlmap("r2vl", 3))
st_numscalar("r2_vl_long", strlen(st_vlmap("r2vl", 4)))
st_numscalar("r2_vl_tab", strlen(st_vlmap("r2vl", 5)))
st_vlmodify("café", 1, "yes")
st_strscalar("r2_vl_uni", st_vlmap("café", 1))
st_vlmodify(32 * "é", 1, "max32")
st_strscalar("r2_vl_uni32", st_vlmap(32 * "é", 1))
struct R2VlS {
    transmorphic a
    transmorphic b
}
r2s = R2VlS()
r2s.a = 77; r2s.b = 88
v_al = 123
v_al2 = 456
end
capture mata: st_vlload("r2vl", v_al, v_al)
scalar rc_vll_alias_ex = _rc
capture mata: st_vlload("nosuch", v_al2, v_al2)
scalar rc_vll_alias_no = _rc
capture mata: st_vlload("r2vl", r2s.a, r2s.a)
scalar rc_vll_alias_mem = _rc
capture mata: st_vlmodify(33 * "é", 1, "too_long")
scalar rc_vl_uni33 = _rc
mata:
st_numscalar("r2_vll_al1", v_al)
st_numscalar("r2_vll_al2", v_al2)
st_numscalar("r2_vll_alm", r2s.a)
st_vlload("r2vl", r2s.a, r2s.b)
st_numscalar("r2_vll_ok_r", rows(r2s.a))
end
* @OBSERVE
"##;
    let case = DiffCase::new("mata_aie199_value_labels_parity", script)
        .require_scalars(counted(71, mata_scalars(script)))
        .require_matrices(matrices(&["load_v", "srch_mat", "tmod_v", "dotlbl_v"]));
    run(&case);
}

// =============================================================================================
// 4. String matrix conformability, Unicode string functions, and %us/%uds sprintf
// =============================================================================================

#[test]
fn mata_aie199_string_conformability_and_unicode_parity() {
    let _guard = engine_lock();
    let script = r##"
clear all
mata:
// substr() full matrix / outer-product / 2-arg / empty broadcasting
st_strscalar("sub_vec", invtokens(substr(("abcd", "wxyz"), (1, 2), (2, 3)), "|"))
m = substr("abcdef", (1, 2 \ 3, 4), 2)
st_strscalar("sub_sc_mat", m[1,1] + "|" + m[1,2] + ";" + m[2,1] + "|" + m[2,2])
m = substr(("abc" \ "def"), (1, 2), (1, 2))
st_strscalar("sub_outer", m[1,1] + "|" + m[1,2] + ";" + m[2,1] + "|" + m[2,2])
st_strscalar("sub_2arg", invtokens(substr(("abcd", "wxyz"), (2, -2)), "|"))
e1 = substr(J(0, 2, ""), J(0, 1, 1), J(0, 1, 1))
st_numscalar("sub_e1_r", rows(e1))
st_numscalar("sub_e1_c", cols(e1))
e2 = substr(J(2, 0, ""), J(1, 0, 1), J(1, 0, 1))
st_numscalar("sub_e2_r", rows(e2))
st_numscalar("sub_e2_c", cols(e2))

// usubstr() / udsubstr()
st_strscalar("usub_vec", invtokens(usubstr(("αβγδ", "wxyz"), (1, 2), (2, 3)), "|"))
st_strscalar("usub_sc", invtokens(usubstr(("αβγδ", "wxyz"), 2, 2), "|"))
st_strscalar("udsub_vec", invtokens(udsubstr(("αβγδ", "wxyz"), (1, 2), (2, 3)), "|"))
ue = usubstr(J(0, 2, ""), 1, 2)
st_numscalar("usub_e_r", rows(ue))
st_numscalar("usub_e_c", cols(ue))

// strpos / strrpos / indexnot / strmatch matrix broadcasting
st_matrix("pos_vec", strpos(("abc", "def"), ("b", "f")))
st_matrix("pos_sc_mat", strpos("abcdef", ("a", "d" \ "z", "ef")))
st_numscalar("pos_emp1", strpos("abc", ""))
st_numscalar("pos_emp2", strpos("", ""))
st_matrix("rpos_outer", strrpos(("aba" \ "cdc"), ("a", "c")))
st_numscalar("rpos_emp1", strrpos("abc", ""))
st_numscalar("rpos_emp2", strrpos("", ""))
st_matrix("idx_outer", indexnot(("ab" \ "cd"), ("a", "c")))
st_matrix("mat_outer", strmatch(("foo" \ "bar"), ("f*", "b*")))

// ustrpos / ustrrpos Unicode char indexing + optional 3rd start arg
st_matrix("upos_v", ustrpos(("αβγ", "δβζ"), "β"))
st_matrix("upos_v3", ustrpos(("αβγβ", "βγβ"), "β", 2))
st_numscalar("upos_0", ustrpos("αβγβ", "β", 0))
st_numscalar("upos_neg", ustrpos("αβγβ", "β", -1))
st_numscalar("upos_dot", ustrpos("αβγβ", "β", .))
st_numscalar("upos_emp", ustrpos("αβγβ", ""))
st_numscalar("upos_mc2", ustrpos("αβγδ", "βγ", 2))
st_numscalar("upos_mc3", ustrpos("αβγδ", "βγ", 3))
st_matrix("urpos_v", ustrrpos(("αβαβ", "αβγ"), "α"))
st_numscalar("urpos_3", ustrrpos("αβγβ", "β", 3))
st_numscalar("urpos_0", ustrrpos("αβγβ", "β", 0))
st_numscalar("urpos_dot", ustrrpos("αβγβ", "β", .))
st_numscalar("urpos_emp", ustrrpos("αβγβ", ""))
st_numscalar("urpos_mc2", ustrrpos("αβγδ", "βγ", 2))
st_numscalar("urpos_mc3", ustrrpos("αβγδ", "βγ", 3))

// subinstr / usubinstr / subinword
st_strscalar("si_3arg", subinstr("aaa", "a", "b"))
st_strscalar("si_vec", invtokens(subinstr(("aaa", "bbb"), ("a", "b"), ("x", "y"), (1, 2)), "|"))
m = subinstr(("aaa" \ "bbb"), ("a", "b"), ("X", "Y"), 1)
st_strscalar("si_outer", m[1,1] + "|" + m[1,2] + ";" + m[2,1] + "|" + m[2,2])
st_strscalar("si_zero", subinstr("aaa", "a", "b", 0))
st_strscalar("si_neg", subinstr("aaa", "a", "b", -1))
st_strscalar("usi_vec", invtokens(usubinstr(("ααα", "βββ"), ("α", "β"), ("x", "y"), (1, .)), "|"))
st_strscalar("sw_3arg", subinword("a b a b", "a", "X"))
st_strscalar("sw_1", subinword("a b a b", "a", "X", 1))
st_strscalar("sw_0", subinword("a b a b", "a", "X", 0))
st_strscalar("sw_neg", subinword("a b a b", "a", "X", -1))
st_strscalar("sw_dot", subinword("a b a b", "a", "X", .))
st_strscalar("sw_empty", subinword("a  b", "", "X", .))
m = subinword(("a b" \ "c d"), ("a", "c"), ("X", "Y"), 1)
st_strscalar("sw_outer", m[1,1] + "|" + m[1,2] + ";" + m[2,1] + "|" + m[2,2])

// sprintf() %us and %uds
st_strscalar("sp_us", sprintf("%us", "αβγ"))
st_strscalar("sp_10us", sprintf("%10us", "αβγ"))
st_strscalar("sp_l10us", sprintf("%-10us", "αβγ"))
st_strscalar("sp_c10us", sprintf("%~10us", "αβγ"))
st_strscalar("sp_010us", sprintf("%010us", "hi"))
st_strscalar("sp_2us", sprintf("%2us", "αβγδ"))
st_strscalar("sp_10uds", sprintf("%10uds", "hello"))
st_strscalar("sp_l10uds", sprintf("%-10uds", "hello"))
st_strscalar("sp_c10uds", sprintf("%~10uds", "hello"))
end

capture mata: x = substr(("a", "b"), (1, 2, 3), 1)
scalar rc_sub_conf = _rc
capture mata: x = substr(J(0, 2, ""), 1, 1)
scalar rc_sub_emp = _rc
capture mata: x = usubstr("abcd", (1, 2), 2)
scalar rc_usub_1m = _rc
capture mata: x = usubstr(("a" \ "b"), (1, 2), (1, 2))
scalar rc_usub_outer = _rc
capture mata: x = usubstr(("a", "b"), (1, 2))
scalar rc_usub_2arg = _rc
capture mata: x = ustrpos(("a", "b"), ("a", "b"))
scalar rc_upos_vec = _rc
capture mata: x = ustrpos(("a", "b"), "a", (1, 2))
scalar rc_upos_nvec = _rc
capture mata: x = usubinstr("aaa", "a", "b")
scalar rc_usi_3arg = _rc
capture mata: x = usubinstr("aaa", ("a", "aa"), "x", 1)
scalar rc_usi_1m = _rc
capture mata: x = sprintf("%5.3us", "hello")
scalar rc_sp_us_prec = _rc
capture mata: x = sprintf("%+10us", "hello")
scalar rc_sp_us_plus = _rc

// Round 2 parity: display-width udstrlen/udsubstr/%uds, raw invalid UTF-8 preservation vs
// usubinstr normalization, multi-word subinword, 32-bit vs Unicode counts, Unicode strmatch `?`
mata:
st_numscalar("r2_udlen", udstrlen("ab日本cd"))
st_strscalar("r2_udsub1", udsubstr("中文A", 1, 2))
st_strscalar("r2_udsub2", udsubstr("中文A", 1, 1))
st_strscalar("r2_udsub3", udsubstr("日本語abc", 2, 4))
st_strscalar("r2_udsub4", udsubstr("a日本語", 2, 3))
st_strscalar("r2_udsub5", udsubstr("日本語", -2, 2))
st_strscalar("r2_fmt_4uds", "[" + sprintf("%4uds", "中") + "]")
st_strscalar("r2_fmt_4us", "[" + sprintf("%4us", "中") + "]")
st_strscalar("r2_fmt_t5uds", "[" + sprintf("%~5uds", "中") + "]")
st_numscalar("r2_inv_usub_l", strlen(usubstr(char(255), 1, 1)))
st_numscalar("r2_inv_usub_b", ascii(usubstr(char(255), 1, 1)))
st_numscalar("r2_inv_udsub_b", ascii(udsubstr(char(255), 1, 1)))
st_numscalar("r2_inv_fus_l", strlen(sprintf("%us", char(255))))
st_numscalar("r2_inv_fuds_l", strlen(sprintf("%uds", char(255))))
st_numscalar("r2_inv_usi0", strlen(usubinstr(char(255), "a", "b", 0)))
st_numscalar("r2_inv_usie", strlen(usubinstr(char(255), "", "b", .)))
st_strscalar("r2_sw_mw1", subinword("new york new york", "new york", "NY", 1))
st_strscalar("r2_sw_mw2", subinword("a b a b", "a b", "X", .))
st_strscalar("r2_sw_mw3", subinword("a  b a b", "a b", "X", .))
st_strscalar("r2_si_big", subinstr("a a", "a", "b", 2147483648))
st_strscalar("r2_sw_big", subinword("a a", "a", "b", 2147483648))
st_strscalar("r2_usi_big", usubinstr("a a", "a", "b", 2147483648))
st_numscalar("r2_sm_q1", strmatch("α", "?"))
st_numscalar("r2_sm_q2", strmatch("α", "??"))
st_numscalar("r2_sm_q3", strmatch("αβ", "?β"))
end
* @OBSERVE
"##;
    let case = DiffCase::new(
        "mata_aie199_string_conformability_and_unicode_parity",
        script,
    )
    .require_scalars(counted(87, mata_scalars(script)))
    .require_matrices(matrices(&[
        "pos_vec",
        "pos_sc_mat",
        "rpos_outer",
        "idx_outer",
        "mat_outer",
        "upos_v",
        "upos_v3",
        "urpos_v",
    ]));
    run(&case);
}

// =============================================================================================
// 5. Path and directory utilities (pathsplit*, mkdir/rmdir/chdir)
// =============================================================================================

#[test]
fn mata_aie199_path_and_dir_ops_parity() {
    let _guard = engine_lock();
    let script = r##"
clear all
mata:
p1 = ""; p2 = ""
pathsplit("a/b/c.txt", p1, p2)
st_strscalar("ps_abc", p1 + "|" + p2)
pathsplit("a/b/", p1, p2)
st_strscalar("ps_tr", p1 + "|" + p2)
pathsplit("/a", p1, p2)
st_strscalar("ps_ra", p1 + "|" + p2)
pathsplit("/", p1, p2)
st_strscalar("ps_root", p1 + "|" + p2)
pathsplit("///", p1, p2)
st_strscalar("ps_3sl", p1 + "|" + p2)
pathsplit("abc.txt", p1, p2)
st_strscalar("ps_bare", p1 + "|" + p2)
pathsplit("", p1, p2)
st_strscalar("ps_emp", p1 + "|" + p2)
pathsplit("a/b//c.txt", p1, p2)
st_strscalar("ps_dbl", p1 + "|" + p2)
pathsplit("a" + char(92) + "b" + char(92) + "c.txt", p1, p2)
st_strscalar("ps_bs", p1 + "|" + p2)
pathsplit("a/b", 1, 2)

st_strscalar("pb_1", pathbasename("a/b/c.txt"))
st_strscalar("pb_2", pathbasename("a/b/"))
st_strscalar("pb_3", pathbasename("abc.txt"))
st_strscalar("pb_4", pathbasename("/"))

st_strscalar("sf_1", pathsuffix("a/b/c.txt"))
st_strscalar("sf_2", pathsuffix("a.b/c"))
st_strscalar("sf_3", pathsuffix(".hidden"))
st_strscalar("sf_4", pathsuffix("a/b/.hidden"))
st_strscalar("sf_5", pathsuffix("a/b/c.tar.gz"))
st_strscalar("sf_6", pathsuffix("a/b/c."))
st_strscalar("rm_1", pathrmsuffix("a/b/c.txt"))
st_strscalar("rm_2", pathrmsuffix("a.b/c"))
st_strscalar("rm_3", pathrmsuffix(".hidden"))
st_strscalar("rm_4", pathrmsuffix("a/b/.hidden"))
st_strscalar("rm_5", pathrmsuffix("a/b/c.tar.gz"))

st_numscalar("abs_y", pathisabs("/a/b"))
st_numscalar("abs_n", pathisabs("a/b"))
st_numscalar("url_h", pathisurl("http://example.com"))
st_numscalar("url_s", pathisurl("https://example.com"))
st_numscalar("url_n", pathisurl("a/b"))

st_strscalar("pl_1", invtokens(pathlist("a;b;c"), "|"))
st_strscalar("pl_2", invtokens(pathlist("a;;b"), "|"))
st_numscalar("pl_emp_c", cols(pathlist("")))
st_strscalar("pr_1", pathresolve("/a/b", "c/d"))
st_strscalar("pr_2", pathresolve("/a/b", "../c"))
st_strscalar("pr_3", pathresolve("/a/b", "/x/y"))
st_strscalar("pr_4", pathresolve("a/b", "../c"))
st_strscalar("pr_5", pathresolve("a/b", "./c"))

st_numscalar("asc_do", pathasciisuffix("a.do"))
st_numscalar("asc_dta", pathasciisuffix("a.dta"))
st_numscalar("st_ado", pathstatasuffix("a.ado"))
st_numscalar("st_mlib", pathstatasuffix("a.mlib"))
st_numscalar("st_do", pathstatasuffix("a.do"))

// mkdir / _mkdir / rmdir / _rmdir / chdir / _chdir
mkdir("aie199_d1")
st_numscalar("mk_ex1", direxists("aie199_d1"))
st_numscalar("mk_dup", _mkdir("aie199_d1"))
st_numscalar("mk_nest", _mkdir("aie199_no/nest"))
mk_pub_rc = _mkdir("aie199_d2", 1)
st_numscalar("mk_pub", mk_pub_rc)
st_numscalar("mk_ex2", direxists("aie199_d2"))
end

mata: chdir("aie199_d1")
mata: st_numscalar("ch_sub_ok", fileexists("../aie199_d1") == 0 & direxists("../aie199_d2"))
mata: chdir("..")
mata: st_numscalar("ch_bad", _chdir("aie199_nosuch"))

mata:
rmdir("aie199_d2")
st_numscalar("rm_gone", direxists("aie199_d2"))
st_numscalar("rm_bad", _rmdir("aie199_nosuch"))
st_numscalar("rm_ok", _rmdir("aie199_d1"))
end

capture mata: pathsplit(1, p1, p2)
scalar rc_ps_num = _rc
capture mata: pathsplit(("a", "b"), p1, p2)
scalar rc_ps_vec = _rc
capture mata: mkdir("aie199_no/nest")
scalar rc_mk_nest = _rc
capture mata: rmdir("aie199_nosuch")
scalar rc_rm_bad = _rc
capture mata: chdir("aie199_nosuch")
scalar rc_ch_bad = _rc

// Round 2 parity: exact case-sensitive suffix tables, row-vector exact-codeword pathsubsysdir,
// URL/drive/alias pathsplit, pathisurl/pathisabs/pathlist/pathresolve, and _rmdir(".")/""
mata:
sufs = ("ado", "class", "csv", "dct", "dlg", "do", "hlp", "idlg", "ihlp", "json", "key", "log", "maint", "mata", "md", "mlib", "mnu", "mo", "plugin", "png", "py", "raw", "scheme", "smcl", "stbcal", "sthlp", "stjson", "style", "tex", "txt", "xml", "dta", "DO", "ADO", "MATA")
asc_bits = ""; sta_bits = ""
for (i = 1; i <= cols(sufs); i++) {
    asc_bits = asc_bits + strofreal(pathasciisuffix("x." + sufs[i]))
    sta_bits = sta_bits + strofreal(pathstatasuffix("x." + sufs[i]))
}
st_strscalar("r2_asc_bits", asc_bits)
st_strscalar("r2_sta_bits", sta_bits)

pathsplit("http://www.x.com", p1, p2)
st_strscalar("r2_ps_url1", p1 + "|" + p2)
pathsplit("http://www.x.com/", p1, p2)
st_strscalar("r2_ps_url2", p1 + "|" + p2)
pathsplit("http://www.x.com/a/b", p1, p2)
st_strscalar("r2_ps_url3", p1 + "|" + p2)
pathsplit("C:/a", p1, p2)
st_strscalar("r2_ps_drv1", p1 + "|" + p2)
pathsplit("C:/", p1, p2)
st_strscalar("r2_ps_drv2", p1 + "|" + p2)
p_al = "init"
pathsplit("dir/file", p_al, p_al)
st_strscalar("r2_ps_alias", p_al)

st_numscalar("r2_url_file", pathisurl("file://a"))
st_numscalar("r2_url_sftp", pathisurl("sftp://a"))
st_numscalar("r2_url_dash", pathisurl("a-b://c"))
st_numscalar("r2_url_plus", pathisurl("a+b://c"))
st_numscalar("r2_abs_tilde", pathisabs("~/a"))
st_numscalar("r2_abs_url", pathisabs("http://a"))
st_numscalar("r2_abs_bare_t", pathisabs("~"))
st_strscalar("r2_pl_sp", invtokens(pathlist("  a ;  b ; c  "), "|"))
st_strscalar("r2_pr_bs", pathresolve("a/b", "x" + char(92) + "y"))

st_strscalar("r2_pss_pref", pathsubsysdir("PLUS/x"))
st_strscalar("r2_pss_sl", pathsubsysdir("PLUS/"))
st_numscalar("r2_pss_upd_ch", pathsubsysdir("UPDATES") != "UPDATES")
st_numscalar("r2_pss_emp_r", rows(pathsubsysdir(J(1, 0, ""))))
st_numscalar("r2_pss_emp_c", cols(pathsubsysdir(J(1, 0, ""))))
pss_pl = pathsubsysdir(pathlist())
st_numscalar("r2_pss_pl_r", rows(pss_pl))
st_numscalar("r2_pss_pl_eq", cols(pss_pl) == cols(pathlist()))

mkdir("aie199_r2_empty")
end
mata: chdir("aie199_r2_empty")
mata: st_numscalar("r2_rm_dot", _rmdir("."))
mata: st_numscalar("r2_rm_emp", _rmdir(""))
mata: chdir("..")
mata: st_numscalar("r2_rm_kept", direxists("aie199_r2_empty"))
mata: rmdir("aie199_r2_empty")

capture mata: x = pathsubsysdir(("BASE" \ "PLUS"))
scalar rc_pss_col = _rc
* @OBSERVE
"##;
    let case = DiffCase::new("mata_aie199_path_and_dir_ops_parity", script)
        .require_scalars(counted(85, mata_scalars(script)));
    run(&case);
}

// =============================================================================================
// 6. AST vs Bytecode & Auto-Parallel Safety for new built-ins
// =============================================================================================

#[test]
fn mata_aie199_ast_bytecode_and_parallel_safety() {
    use rustata_kernel::{StataScalar, StataSession};
    use rustata_mata::MataEngineMode;

    let script = r##"
clear all
label define vl 1 "alpha" 2 "beta" .a "ext_a"
mata:
real scalar run_pure_parallel_loop() {
    real colvector out
    real scalar i
    out = J(64, 1, 0)
    for (i = 1; i <= 64; i++) {
        out[i] = date("2020-01-15", "YMD") + strlen(substr("abcdef", 1 + mod(i, 3), 2))
    }
    return(sum(out))
}

real scalar run_host_disallowed_loop() {
    real colvector out
    real scalar i
    out = J(16, 1, 0)
    for (i = 1; i <= 16; i++) {
        setmore(mod(i, 2))
        more()
        out[i] = stataversion() + strlen(st_vlmap("vl", 1 + mod(i, 2))) + setmore()
    }
    setmore(0)
    return(sum(out))
}

struct AieOut {
    transmorphic a
    transmorphic b
}

string scalar run_out_slots() {
    string scalar p1, p2, pal
    real colvector v
    string colvector t
    struct AieOut scalar s
    pathsplit("dir/sub/file.txt", p1, p2)
    pal = "init"
    pathsplit("dir/file", pal, pal)
    st_vlload("vl", v, t)
    s.a = 10; s.b = 20
    st_vlload("vl", s.a, s.b)
    return(p1 + "|" + p2 + "|" + pal + "|" + strofreal(rows(v)) + "|" + t[1] + "|" + s.b[2])
}

st_numscalar("p_pure", run_pure_parallel_loop())
st_numscalar("p_host", run_host_disallowed_loop())
st_strscalar("p_out", run_out_slots())
end
"##;

    let mut results = Vec::new();
    for (engine, procs) in [
        (MataEngineMode::Ast, 1usize),
        (MataEngineMode::Bytecode, 1),
        (MataEngineMode::Bytecode, 4),
    ] {
        let mut s = StataSession::new(std::env::temp_dir());
        s.set_processors(procs).expect("set_processors");
        s.mata_vm_mut().set_engine_mode(engine);
        s.run_script(script)
            .unwrap_or_else(|e| panic!("failed ({engine:?}, p={procs}): {e}"));
        let pure = s.scalar("p_pure").cloned();
        let host = s.scalar("p_host").cloned();
        let out = s.scalar("p_out").cloned();
        results.push((engine, procs, pure, host, out));
    }

    assert_eq!(results[0].2, Some(StataScalar::Float(64.0 * 21931.0)));
    assert_eq!(results[0].2, results[1].2);
    assert_eq!(results[0].2, results[2].2);
    assert_eq!(results[0].3, results[1].3);
    assert_eq!(results[0].3, results[2].3);
    assert_eq!(
        results[0].4,
        Some(StataScalar::String(
            "dir/sub|file.txt|dir|3|alpha|beta".to_string()
        ))
    );
    assert_eq!(results[0].4, results[1].4);
    assert_eq!(results[0].4, results[2].4);

    // Verify aliased `st_vlload` (local var & struct member) returns `r(3002)` and leaves target
    // unchanged across both AST and bytecode engines.
    let alias_script = r##"
clear all
label define vl 1 "alpha"
mata:
struct AlS {
    transmorphic a
}
void bad_local() {
    transmorphic v
    v = 99
    st_vlload("vl", v, v)
}
void bad_member() {
    struct AlS scalar s
    s.a = 77
    st_vlload("vl", s.a, s.a)
}
end
capture mata: bad_local()
scalar rc_al_loc = _rc
capture mata: bad_member()
scalar rc_al_mem = _rc
"##;
    for engine in [MataEngineMode::Ast, MataEngineMode::Bytecode] {
        let mut s = StataSession::new(std::env::temp_dir());
        s.mata_vm_mut().set_engine_mode(engine);
        s.run_script(alias_script).expect("alias script");
        assert_eq!(
            s.scalar("rc_al_loc"),
            Some(&StataScalar::Float(3002.0)),
            "engine={engine:?}"
        );
        assert_eq!(
            s.scalar("rc_al_mem"),
            Some(&StataScalar::Float(3002.0)),
            "engine={engine:?}"
        );
    }
}
