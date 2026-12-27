//! Clean-room synthetic differential parity tests:
//! - M1 program `syntax` parser (`[,]` + required options, multi-bracket option groups,
//!   glued brackets, `= exp` / `if /`, `pass`/`rea`/`str`/`int` option type abbreviations,
//!   `cilevel` defaulting to `c(level)`, `syntax[...]` without blank, `confirm format`)
//! - M1 ado helpers (`_fv_check_depvar`, `mlopts`, `opts_exclusive`, `xt_iis`, `about`,
//!   `unabcmd`)
//! - M1 graphics & schemes (`set curscm`, `set maxiter`, `set prefix`, `set emptycells`,
//!   `set memo`, `set type ..., permanently`, `graph box`/`hbox`, `graph copy`,
//!   `graph bar` no-varlist/weights/percentages/3-over, `tsline`/`tsrline`, `marginsplot`
//!   `by()`/`byopts()`/`addplot()`/`recastci()`/`recast()`, `twoway` extended plottypes)
//! - M1 core commands, expressions & macros (`mvdecode`, `mvencode`, `pwmean` across all
//!   multiple-comparison methods, `collapse (sem|seb|sep)`, `: pwd`, `exit, clear`,
//!   `xttest0`, `aorder`, `macro define`, `token`, `float()`, `monthly()`, `quarterly()`).

use rustata_stata_test::{DiffCase, GoldenStore, run_case_from_env};

use crate::common::{counted, script_scalars};

#[test]
fn wave2b_m1_syntax_and_ado_helpers_parity() {
    let script = r#"
clear all
set obs 12
gen double x = _n * 1.5
gen double y = _n * 2.0 + 1.0
gen str4 s = "abc"

* 1. syntax: [,] followed by required options + multi-bracket groups + glued brackets
program define _w2b_med, rclass
    syntax [varlist] [if] [in] [,] MEDiate(varname) [Treat(varname)]
    return local v "`varlist'"
    return local m "`mediate'"
    return local t "`treat'"
end
capture _w2b_med x, med(y)
scalar rc_med_ok = _rc
scalar med_m_ok = ("`r(m)'" == "y")
scalar med_v_ok = ("`r(v)'" == "x")
capture _w2b_med x
scalar rc_med_missing = _rc

program define _w2b_multi, rclass
    syntax [varlist] [, Opt1(str)] Opt2(varname) [Opt3(pass)] [, Opt4(rea 2.5)]
    return local o1 "`opt1'"
    return local o2 "`opt2'"
    return local o3 "`opt3'"
    return local o4 "`opt4'"
end
capture _w2b_multi x, opt2(y) opt3(hello world)
scalar rc_multi_ok = _rc
scalar multi_o2_ok = ("`r(o2)'" == "y")
scalar multi_o3_ok = ("`r(o3)'" == "opt3(hello world)")
scalar multi_o4_val = real("`r(o4)'")
capture _w2b_multi x, opt1(a)
scalar rc_multi_missing = _rc

* 2. syntax: glued brackets, = exp, if /, syntax[...], cilevel default = c(level)
program define _w2b_glued, rclass
    syntax[varlist][if /][in /], Opt1(varname)[Opt2(strin)]
    return local v "`varlist'"
    return local i "`if'"
    return local o1 "`opt1'"
    return local o2 "`opt2'"
end
capture _w2b_glued x if x > 3 in 1/8, opt1(y) opt2(hi)
scalar rc_glued_ok = _rc
scalar glued_o2_ok = ("`r(o2)'" == "hi")

program define _w2b_eqspace, rclass
    syntax newvarname = exp
    return local v "`varlist'"
    return local e "`exp'"
end
capture _w2b_eqspace z = x + 1
scalar rc_eqspace = _rc
scalar eqspace_v_ok = ("`r(v)'" == "z")

program define _w2b_lvl, rclass
    syntax [, Level(cilevel)]
    return scalar lvl = `level'
end
set level 90
_w2b_lvl
scalar cilevel_90 = r(lvl)
set level 95

* 3. confirm format
capture confirm format %9.2f
scalar rc_cfmt_num = _rc
capture confirm numeric format %12.4g
scalar rc_cfmt_num2 = _rc
capture confirm string format %10s
scalar rc_cfmt_str = _rc
capture confirm date format %td
scalar rc_cfmt_date = _rc
capture confirm format bogusfmt
scalar rc_cfmt_bad = _rc

* 4. _fv_check_depvar
capture _fv_check_depvar x
scalar rc_fv_plain = _rc
capture _fv_check_depvar i.x
scalar rc_fv_factor = _rc
capture _fv_check_depvar c.x#c.y
scalar rc_fv_inter = _rc
capture _fv_check_depvar L.y
scalar rc_fv_ts_unset = _rc
gen int t = _n
tsset t
capture _fv_check_depvar L.y
scalar rc_fv_ts_ok = _rc
capture _fv_check_depvar c.y
scalar rc_fv_cont = _rc

* 5. opts_exclusive
capture opts_exclusive "a"
scalar rc_oe_one = _rc
capture opts_exclusive ""
scalar rc_oe_empty = _rc
capture opts_exclusive "a b"
scalar rc_oe_two = _rc
capture opts_exclusive "a b" "" 184
scalar rc_oe_184 = _rc

* 6. mlopts
mlopts ml rest, diff tech(bhhh) iter(25) coll const(1 2) vce(robust) extra(abc)
scalar mlopts_has_iter = (strpos("`ml'", "iterate(25)") > 0)
scalar mlopts_has_coll = (strpos("`ml'", "collinear") > 0)
scalar mlopts_rest_ok = ("`rest'" == "extra(abc)")
scalar mlopts_s_coll = ("`s(collinear)'" == "collinear")
scalar mlopts_s_const = ("`s(constraints)'" == "1 2")
scalar mlopts_s_tech = ("`s(technique)'" == "technique(bhhh)")
scalar mlopts_s_vce = ("`s(vce)'" == "vce(robust)")

* 7. xt_iis
clear
set obs 10
gen int id = ceil(_n / 2)
gen int tm = 1 + mod(_n - 1, 2)
gen str2 sid = "aa"
capture xt_iis
scalar rc_xtiis_unset = _rc
xtset id tm
capture xt_iis
scalar rc_xtiis_set = _rc
scalar xtiis_ivar_ok = ("`s(ivar)'" == "id")
capture xt_iis tm
scalar rc_xtiis_arg = _rc
scalar xtiis_arg_ok = ("`s(ivar)'" == "tm")
capture xt_iis sid
scalar rc_xtiis_str = _rc

* 8. about (silenced so no Stata license banner ever enters golden stdout) & unabcmd
summarize id
local prev_n = r(N)
quietly about
scalar about_keeps_r = (r(N) == `prev_n')
unabcmd reg
scalar unab_reg_ok = ("`r(cmd)'" == "regress")
unabcmd summ
scalar unab_summ_ok = ("`r(cmd)'" == "summarize")
unabcmd xtlogit
scalar unab_xtlogit_ok = ("`r(cmd)'" == "xtlogit")
unabcmd mixed
scalar unab_mixed_ok = ("`r(cmd)'" == "mixed")
unabcmd gmm
scalar unab_gmm_ok = ("`r(cmd)'" == "gmm")
unabcmd levelsof
scalar unab_levelsof_ok = ("`r(cmd)'" == "levelsof")
unabcmd foreach
scalar unab_foreach_ok = ("`r(cmd)'" == "foreach")
unabcmd use
scalar unab_use_ok = ("`r(cmd)'" == "use")
unabcmd save
scalar unab_save_ok = ("`r(cmd)'" == "save")
capture unabcmd totally_unknown_cmd_xyz
scalar rc_unab_bad = _rc
capture checkestimator regress
scalar rc_checkest = _rc
* @OBSERVE
"#;

    let case = DiffCase::new("wave2b_m1_syntax_and_ado_helpers", script)
        .require_scalars(counted(54, script_scalars(script)))
        .tolerances(1e-9, 1e-9);

    run_case_from_env(&case, &GoldenStore::workspace_default())
        .expect("Wave 2B M1 syntax & ado helpers parity must match StataNow/SE 19.5");
}

#[test]
fn wave2b_m1_graphics_and_schemes_parity() {
    let script = r#"
clear all
set obs 48
gen int t = _n
gen int g1 = 1 + mod(_n - 1, 2)
gen int g2 = 1 + mod(floor((_n - 1) / 2), 2)
gen int g3 = 1 + mod(floor((_n - 1) / 4), 2)
gen double w = 1.0 + mod(_n, 3)
gen double x = _n * 0.25
gen double y = 2.0 + 1.5 * x + 0.8 * g1 + sin(_n)
gen double ylo = y - 0.5
gen double yhi = y + 0.5

* 1. Settings: set curscm, set maxiter, set prefix, set emptycells, set memo, set type perm
capture set curscm s2color
scalar rc_curscm_s2 = _rc
capture set curscm
scalar rc_curscm_empty = _rc
set maxiter 450
scalar c_maxiter_450 = c(maxiter)
capture set maxiter 16001
scalar rc_maxiter_hi = _rc
capture set maxiter -1
scalar rc_maxiter_lo = _rc
set maxiter 300

capture set prefix mypref
scalar rc_prefix_ok = _rc
capture set prefix
scalar rc_prefix_empty = _rc
capture set prefix mypref, permanently
scalar rc_prefix_perm = _rc

set emptycells drop
scalar c_emptycells_drop = (c(emptycells) == "drop")
set emptycells keep
scalar c_emptycells_keep = (c(emptycells) == "keep")

capture set memo 64m
scalar rc_memo = _rc
capture set type double
scalar rc_type_dbl = _rc
scalar c_type_dbl = (c(type) == "double")
set type float

* 2. tsline & tsrline standalone
tsset t
capture tsline y, nodraw name(g_ts, replace)
scalar rc_tsline = _rc
capture tsrline ylo yhi, nodraw name(g_tsr, replace)
scalar rc_tsrline = _rc

* 3. graph box / hbox
capture graph box y, over(g1) over(g2) nodraw name(g_box1, replace)
scalar rc_gbox = _rc
capture graph hbox y, over(g1) nooutsides nodraw name(g_hbox1, replace)
scalar rc_ghbox = _rc

* 4. graph copy
capture graph copy g_box1 g_box2
scalar rc_gcopy_ok = _rc
capture graph copy g_box1 g_box2
scalar rc_gcopy_dup = _rc
capture graph copy g_box1 g_box2, replace
scalar rc_gcopy_rep = _rc
capture graph copy nosuch_g g_box3
scalar rc_gcopy_miss = _rc

* 5. graph bar: (count) / (percent) / bare with over(), weights, percentages, 3 overs
capture graph bar (count), over(g1) nodraw
scalar rc_gbar_cnt = _rc
capture graph bar (percent), over(g1) nodraw
scalar rc_gbar_pct = _rc
capture graph bar, over(g1) nodraw
scalar rc_gbar_bare_over = _rc
capture graph bar y [aw=w], over(g1) nodraw
scalar rc_gbar_aw = _rc
capture graph bar y, over(g1) percentages nodraw
scalar rc_gbar_percentages = _rc
capture graph bar y, over(g1) over(g2) over(g3) nodraw
scalar rc_gbar_3over = _rc
capture graph bar y, over(g1) over(g2) over(g1) nodraw
scalar rc_gbar_dupover = _rc

* 6. marginsplot: by(), byopts(), addplot(), recastci(), recast()
regress y c.x##i.g1 i.g2
margins g1#g2
capture marginsplot, by(g2) nodraw
scalar rc_mp_by = _rc
capture marginsplot, by(g2, cols(1)) nodraw
scalar rc_mp_by_sub = _rc
capture marginsplot, bydimension(g2) byopts(cols(1)) nodraw
scalar rc_mp_byopts = _rc
capture marginsplot, addplot(scatter y x) nodraw
scalar rc_mp_addplot = _rc
capture marginsplot, recastci(rbar) recast(spike) nodraw
scalar rc_mp_recast = _rc

* 7. twoway extended plottypes
capture twoway bar y x, base(1) nodraw
scalar rc_tw_bar_base = _rc
capture twoway spike y x, base(1) nodraw
scalar rc_tw_spike_base = _rc
capture twoway dropline y x, base(1) nodraw
scalar rc_tw_dropline = _rc
capture twoway kdensity y, horizontal nodraw
scalar rc_tw_kd_horiz = _rc
capture twoway mband y x, bands(5) nodraw
scalar rc_tw_mband = _rc
capture twoway mspline y x, bands(5) n(8) nodraw
scalar rc_tw_mspline = _rc
capture twoway pcarrow ylo x yhi x, nodraw
scalar rc_tw_pcarrow = _rc
capture twoway pci 1 1 2 2 5 5 6 6, nodraw
scalar rc_tw_pci = _rc
capture graph matrix y x w, half nodraw
scalar rc_gmatrix = _rc
capture graph matrix y x, bogusopt nodraw
scalar rc_gmatrix_bad = _rc
capture graph bar (mean) y [iw=w], over(g1) nodraw
scalar rc_gbar_iw = _rc
capture graph bar (sd) y [pw=w], over(g1) nodraw
scalar rc_gbar_sd_pw = _rc
* @OBSERVE
"#;

    let case = DiffCase::new("wave2b_m1_graphics_and_schemes", script)
        .require_scalars(counted(45, script_scalars(script)))
        .tolerances(1e-9, 1e-9);

    run_case_from_env(&case, &GoldenStore::workspace_default())
        .expect("Wave 2B M1 graphics & schemes parity must match StataNow/SE 19.5");
}

#[test]
fn wave2b_m1_core_commands_macros_and_tests_parity() {
    let script = r#"
clear all
set obs 30
gen int g = 1 + mod(_n - 1, 3)
gen int h = 1 + mod(_n - 1, 2)
gen double y = 10 + 2 * g + 0.5 * h + sin(_n)
gen double z = _n
gen str3 sv = "abc"

* 1. mvdecode & mvencode (rules, ranges, override, clash rc=9, string skip)
preserve
replace z = 99 in 1
replace z = 98 in 2
replace z = -9 in 3
mvdecode z sv, mv(99)
scalar mvd_1 = missing(z[1])
mvdecode z, mv(98=.a \ -9=.b \ 4/6=.c)
scalar mvd_2a = (z[2] == .a)
scalar mvd_3b = (z[3] == .b)
scalar mvd_5c = (z[5] == .c)
scalar mvd_7 = z[7]
mvencode z, mv(.=999 \ .a=888 \ else=777)
scalar mve_1 = z[1]
scalar mve_2 = z[2]
scalar mve_3 = z[3]
scalar mve_5 = z[5]
replace z = . in 1
capture mvencode z, mv(888)
scalar rc_mve_clash = _rc
mvencode z, mv(888) override
scalar mve_override_1 = z[1]
* Float precision + numlist + if-scoped clash + o abbreviation + by: r(190)
gen float zf = 1.0
replace zf = 99.9 in 1/2
replace zf = 1 in 3
replace zf = 2 in 4
replace zf = 3 in 5
mvdecode zf, mv(99.9)
scalar mvd_flt_miss = (missing(zf[1]) & missing(zf[2]))
mvdecode zf, mv(1(1)3=.a)
scalar mvd_numlist_ok = (zf[3] == .a & zf[4] == .a & zf[5] == .a)
replace z = 777 in 10
replace z = . in 1
capture mvencode z in 1/5, mv(777)
scalar rc_mve_if_ok = _rc
replace z = . in 2
mvencode z in 1/2, mv(777) o
scalar mve_o_abbrev = z[2]
capture bysort g: mvdecode z, mv(777)
scalar rc_by_mvdec = _rc
capture bysort g: mvencode z, mv(777)
scalar rc_by_mvenc = _rc
restore
* Full Stata numlist syntax in mvdecode: to, :, [], descending a/b (exact, not continuous range)
preserve
clear
set obs 10
gen double xn = _n
replace xn = 4.5 in 10
mvdecode xn, mv(5/3=.a)
scalar mvd_desc_ok = (xn[3] == .a & xn[4] == .a & xn[5] == .a & xn[10] == 4.5)
clear
set obs 10
gen double xn = _n
mvdecode xn, mv(1 2 to 5=.a)
scalar mvd_to_ok = (xn[1] == .a & xn[2] == .a & xn[5] == .a & xn[6] == 6)
clear
set obs 10
gen double xn = _n
mvdecode xn, mv(1 3:7=.a)
scalar mvd_colon_ok = (xn[1] == .a & xn[3] == .a & xn[5] == .a & xn[7] == .a & xn[8] == 8)
clear
set obs 10
gen double xn = _n
mvdecode xn, mv(1[2]7=.a)
scalar mvd_brack_ok = (xn[1] == .a & xn[3] == .a & xn[5] == .a & xn[7] == .a & xn[2] == 2)
capture mvdecode xn, mv(else=.a)
scalar rc_mvd_else = _rc
clear
set obs 401
gen double xd = (_n - 1) * 0.1
mvdecode xd, mv(0(.1)40=.a)
count if xd == .a
scalar mvd_frac_dbl = r(N)
clear
set obs 401
gen float xfl = (_n - 1) * 0.1
mvdecode xfl, mv(0(.1)40=.a)
count if xfl == .a
scalar mvd_frac_flt = r(N)
restore

* 2. pwmean across multiple-comparison adjustments
pwmean y, over(g) mcompare(noadjust)
matrix T0 = r(table_vs)
scalar pw_b1 = T0[1, 1]
scalar pw_se1 = T0[2, 1]
scalar pw_p_noadj = T0[4, 1]
scalar pw_crit_noadj = T0[8, 1]

pwmean y, over(g) mcompare(bonferroni)
matrix Tb = r(table_vs)
scalar pw_p_bonf = Tb[4, 1]
scalar pw_crit_bonf = Tb[8, 1]

pwmean y, over(g) mcompare(sidak)
matrix Ts = r(table_vs)
scalar pw_p_sidak = Ts[4, 1]
scalar pw_crit_sidak = Ts[8, 1]

pwmean y, over(g) mcompare(scheffe)
matrix Tsc = r(table_vs)
scalar pw_p_scheffe = Tsc[4, 1]
scalar pw_crit_scheffe = Tsc[8, 1]

pwmean y, over(g) mcompare(tukey) cimeans
matrix Tt = r(table_vs)
matrix Tm = r(table)
scalar pw_p_tukey = Tt[4, 1]
scalar pw_crit_tukey = Tt[8, 1]
scalar pw_m1 = Tm[1, 1]
scalar pw_m1_se = Tm[2, 1]

pwmean y, over(g) mcompare(dunnett)
matrix Td = r(table_vs)
scalar pw_p_dunnett = Td[4, 1]
scalar pw_crit_dunnett = Td[8, 1]

pwmean y, over(g h)
matrix Tgh = r(table_vs)
scalar pw_gh_cols = colsof(Tgh)
capture pwmean y [fw=g], over(h)
scalar rc_pw_fw = _rc
* Unbalanced groups Dunnett (rho = 0.5)
preserve
clear
set obs 60
gen int ug = cond(_n<=4, 1, cond(_n<=12, 2, cond(_n<=30, 3, cond(_n<=33, 4, 5))))
gen double uy = 5 + 1.2 * ug + sin(_n * 1.7)
pwmean uy, over(ug) mcompare(dunnett)
matrix Tdu = r(table_vs)
scalar pw_unbal_dun_p = Tdu[4, 1]
scalar pw_unbal_dun_crit = Tdu[8, 1]
restore

* 3. collapse (sem), (seb), (sep)
preserve
collapse (sem) sem_y=y, by(g)
scalar coll_sem_1 = sem_y[1]
restore
preserve
gen byte b01 = mod(_n, 2)
collapse (seb) seb_b=b01 (sep) sep_g=g
scalar coll_seb = seb_b[1]
scalar coll_sep = sep_g[1]
restore

* 4. Extended macro `: pwd`, `exit, clear`, `macro define`, `token`, `aorder`, `float()`, `monthly()`, `quarterly()`
local p_ext : pwd
scalar pwd_match = (`"`p_ext'"' == `"`c(pwd)'"')

program define _w2b_exit_clear
    exit, clear
end
capture _w2b_exit_clear
scalar rc_exit_clear = _rc

macro define _w2b_loc "hello"
macro define w2b_glob "world"
macro define _w2b_eval = 2 + 3
scalar macdef_ok = ("`w2b_loc'" == "hello" & "$w2b_glob" == "world" & "`w2b_eval'" == "5")
capture macro define 9bad "nope"
scalar rc_macdef_bad = _rc
macro drop w2b_glob

token "alpha beta gamma"
scalar token_ok = ("`1'" == "alpha" & "`2'" == "beta" & "`3'" == "gamma")

scalar fn_flt = float(1.1)
scalar fn_flt_ext = (float(.a) == .a)
scalar fn_mon1 = monthly("2020m3", "YM")
scalar fn_mon2 = monthly("Mar 2020", "MY")
scalar fn_mon_bad = missing(monthly("202001", "YM"))
scalar fn_qtr1 = quarterly("2020q2", "YQ")
scalar fn_qtr_bad = missing(quarterly("Q3 2020", "QY"))

* 5. xttest0 (balanced, unbalanced, negative-ratio zero clamp, and after FE r(301))
clear
set obs 40
gen int id = ceil(_n / 4)
gen int tm = 1 + mod(_n - 1, 4)
gen double x = sin(_n) + 0.3 * id
gen double y = 1.0 + 2.0 * x + 0.5 * id + cos(_n)
xtset id tm
xtreg y x, re
xttest0
scalar xt0_bal_lm = r(lm)
scalar xt0_bal_p = r(p)
scalar xt0_bal_df = r(df)

preserve
drop in 1
xtreg y x, re
xttest0
scalar xt0_unbal_lm = r(lm)
scalar xt0_unbal_p = r(p)
restore

preserve
replace y = 2 * x + cond(mod(tm, 2) == 0, 1, -1)
xtreg y x, re
xttest0
scalar xt0_neg_lm = r(lm)
scalar xt0_neg_p = r(p)
restore

* xttest0 edge cases: large-scale covariate, L.x, and post-estimation drop
preserve
gen double xbig = 1e7 + x
xtreg y xbig, re
xttest0
scalar xt0_big_lm = r(lm)
restore

preserve
xtreg y L.x, re
xttest0
scalar xt0_lag_lm = r(lm)
restore

preserve
xtreg y x, re
drop in 1/4
xttest0
scalar xt0_drop_lm = r(lm)
restore

xtreg y x, fe
capture xttest0
scalar rc_xt0_fe = _rc
* @OBSERVE
"#;

    let case = DiffCase::new("wave2b_m1_core_commands_macros_and_tests", script)
        .require_scalars(counted(70, script_scalars(script)))
        .tolerances(1e-5, 1e-5);

    run_case_from_env(&case, &GoldenStore::workspace_default())
        .expect("Wave 2B M1 core commands, macros & tests parity must match StataNow/SE 19.5");
}

#[test]
fn wave2b_m1b_cascade_commands_parity() {
    let script = r#"
* 1. xt_tis, _nobs, _evlist, _get_gropts, parse
clear
set obs 20
gen id = ceil(_n / 2)
gen tm = mod(_n - 1, 2) + 1
gen t2 = _n
gen str2 s = "ab"
capture xt_tis
scalar rc_xttis_unset = _rc
xtset id
capture xt_tis
scalar rc_xttis_idonly = _rc
xt_tis tm
scalar xttis_idonly_ok = ("`s(timevar)'" == "tm")
xtset id tm
xt_tis
scalar xttis_both_ok = ("`s(timevar)'" == "tm")
capture xt_tis t2
scalar rc_xttis_conflict = _rc
capture xt_tis s
scalar rc_xttis_str = _rc

gen touse = (_n <= 12)
gen w = 2
_nobs touse, min(5)
scalar nobs_1 = r(N)
capture _nobs touse, min(15)
scalar rc_nobs_min = _rc
_nobs touse [fw=w], min(5)
scalar nobs_fw = r(N)

gen y = _n + mod(_n, 3) + 0.5 * id
gen x1 = _n
gen x2 = _n * _n
quietly regress y x1 x2
_evlist
scalar evlist_ok = ("`s(varlist)'" == "x1 x2")

_get_gropts , graphopts(title("Hi") ytitle("Y") plot(line y x1)) getallowed(plot) gettwoway
scalar gropts_pl_ok = ("`s(plot)'" == "line y x1")

program drop _all
program define w2b_parse_test, rclass
    local varlist "opt ex"
    local if "opt"
    local options "Foo(integer 5) Bar"
    parse "`*'"
    return local vl "`varlist'"
    return scalar f = `foo'
    return local b "`bar'"
end
w2b_parse_test y x1 if x1 > 1, foo(9) bar
scalar parse_vl_ok = ("`r(vl)'" == "y x1")
scalar parse_f = r(f)
scalar parse_bar_ok = ("`r(b)'" == "bar")

program define w2b_parse_tok, rclass
    parse "`1'", parse(",")
    return local a "`1'"
    return local b "`2'"
    return local c "`3'"
end
w2b_parse_tok "alpha,beta"
scalar parse_tok_ok = ("`r(a)'" == "alpha" & "`r(b)'" == "," & "`r(c)'" == "beta")

* 2. frame create typed parens + display %tdDD/NN/CCYY
frame create w2b_f str10(fa fb) fc int fd fe
frame w2b_f {
    local t_fa : type fa
    local t_fc : type fc
    local t_fd : type fd
    local t_fe : type fe
}
frame drop w2b_f
scalar fr_types_ok = ("`t_fa'" == "str10" & "`t_fc'" == "`c(type)'" & "`t_fd'" == "int" & "`t_fe'" == "`c(type)'")

local dt_slash : display %tdDD/NN/CCYY 20000
scalar disp_dt_slash_ok = ("`dt_slash'" == "04/10/2014")

* 3. mvdecode comma numlist + merge keep(matched)
clear
set obs 5
gen mx = _n
replace mx = 777 in 1
replace mx = 888 in 2
replace mx = 999 in 3
mvdecode mx, mv(777,888=.a \ 999=.b)
scalar mvd_comma_ok = (mx[1] == .a & mx[2] == .a & mx[3] == .b & mx[4] == 4)

tempfile mu_f
clear
set obs 3
gen mid = _n
save `mu_f', replace
clear
set obs 4
gen mid = _n
merge 1:1 mid using `mu_f', keep(matched) nogenerate
scalar merge_matched_n = _N

* 4. marginsplot by(first_dim) without xdimension()
clear
set obs 40
gen a = mod(_n, 2)
gen b = mod(floor((_n - 1) / 2), 3)
gen y = 1 + 2 * a + 3 * b + a * b + 0.1 * _n
quietly regress y i.a##i.b
quietly margins a#b
capture marginsplot, by(a) nodraw
scalar rc_mp_by_first = _rc
quietly margins a
capture marginsplot, by(a) nodraw
scalar rc_mp_by_1dim = _rc

* 5. insobs, ipolate, egen mode() / pc()
clear
set obs 3
gen x = _n
insobs 2
insobs 1, before(2)
insobs 1, after(3)
scalar insobs_n = _N
scalar insobs_v1 = x[1]
scalar insobs_v2_miss = missing(x[2])
scalar insobs_v3 = x[3]
scalar insobs_v4_miss = missing(x[4])
scalar insobs_v5 = x[5]

clear
set obs 7
gen x = _n
replace x = 2 in 3
gen y = .
replace y = 10 in 1
replace y = 20 in 2
replace y = 30 in 3
replace y = 60 in 6
ipolate y x, gen(yi)
ipolate y x, gen(ye) epolate
scalar ipol_dup = yi[2]
scalar ipol_mid = yi[4]
scalar ipol_miss = missing(yi[7])
scalar epol_end = ye[7]
gen int ig = cond(_n <= 3, 1, 2)
bysort ig: ipolate y x, gen(y_by)
scalar by_ipol_ok = (y_by[2] == 25 & missing(y_by[7]))

clear
set obs 8
gen g = cond(_n <= 4, 1, 2)
gen x = 1 in 1/2
replace x = 2 in 3/4
replace x = 5 in 5/7
replace x = 6 in 8
gen long bigid = cond(_n <= 3, 123456789, 123456788)
egen m_big = mode(bigid)
scalar mode_long_exact = (m_big[1] == 123456789)
egen m_def = mode(x), by(g)
egen m_min = mode(x), minmode by(g)
egen m_max = mode(x), maxmode by(g)
egen m_num = mode(x), nummode(2) by(g)
egen p_pct = pc(x), by(g)
egen p_prop = pc(x), prop by(g)
scalar mode_tie_miss = missing(m_def[1])
scalar mode_uniq = m_def[5]
scalar mode_min = m_min[1]
scalar mode_max = m_max[1]
scalar mode_num2 = m_num[1]
scalar mode_num2_single_miss = missing(m_num[5])
capture egen m_num3 = mode(x), nummode(3) by(g)
scalar rc_mode_num3 = _rc
gen str2 sxm = "a" in 1/2
replace sxm = "b" in 3/4
replace sxm = "c" in 5/7
replace sxm = "d" in 8
egen sm_num = mode(sxm), nummode(2) by(g)
scalar smode_num2_ok = (sm_num[1] == "b" & sm_num[5] == "")
scalar pc_pct1 = p_pct[1]
scalar pc_prop1 = p_prop[1]

* 6. mkspline linear (r(knots)), marginal, pctile, cubic (incl. N=39 outer-knot clamp)
clear
set obs 100
gen x = _n
mkspline sl1 25 sl2 75 sl3 = x
matrix KL = r(knots)
scalar mks_lin_nk = r(N_knots)
scalar mks_lin_k1 = KL[1, 1]
scalar mks_l1 = sl1[50]
scalar mks_l2 = sl2[50]
scalar mks_l3 = sl3[90]
mkspline sm1 25 sm2 75 sm3 = x, marginal
scalar mks_m1 = sm1[50]
scalar mks_m2 = sm2[50]
mkspline sp 4 = x, pctile
scalar mks_p1 = sp1[50]
scalar mks_p2 = sp2[50]
mkspline sc = x, cubic nknots(5)
matrix K = r(knots)
scalar mks_nk = r(N_knots)
scalar mks_k1 = K[1, 1]
scalar mks_k3 = K[1, 3]
scalar mks_c2 = sc2[50]
scalar mks_c3 = sc3[50]
preserve
clear
set obs 39
gen double x39 = _n * 3.0 - 0.5
mkspline sc39 = x39, cubic nknots(5)
matrix K39 = r(knots)
scalar mks39_k1 = K39[1, 1]
scalar mks39_k5 = K39[1, 5]
restore

* 7. robvar, tabi, ztesti, sktest, two-way tabulate summarize & expected, by: means
clear
set obs 30
gen g = cond(_n <= 10, 1, cond(_n <= 20, 2, 3))
gen y = _n + mod(_n, 3) * 2 + (_n > 20) * (_n - 20) * 1.5
replace y = . in 5
robvar y, by(g)
scalar rv_n = r(N)
scalar rv_df1 = r(df_1)
scalar rv_df2 = r(df_2)
scalar rv_w0 = r(w0)
scalar rv_p0 = r(p_w0)
scalar rv_w50 = r(w50)
scalar rv_p50 = r(p_w50)
scalar rv_w10 = r(w10)
scalar rv_p10 = r(p_w10)
* robvar W10 with ties at p10/p90 boundaries
preserve
clear
set obs 40
gen g = cond(_n <= 20, 1, 2)
gen y = cond(g==1, cond(_n<=3, 1, cond(_n<=17, 5, 20)), cond(_n<=23, 2, cond(_n<=37, 6, 30)))
robvar y, by(g)
scalar rv_tied_w10 = r(w10)
scalar rv_tied_p10 = r(p_w10)
restore

tabi 10 20 \ 30 40, chi2 exact lrchi2 V gamma taub expected
scalar tabi_n = r(N)
scalar tabi_chi2 = r(chi2)
scalar tabi_p = r(p)
scalar tabi_lr = r(chi2_lr)
scalar tabi_v = r(CramersV)
scalar tabi_gam = r(gamma)
scalar tabi_ase_gam = r(ase_gam)
scalar tabi_taub = r(taub)
scalar tabi_ase_taub = r(ase_taub)
scalar tabi_ex = r(p_exact)
tabi 4 6 \ 8 5
scalar tabi_def2x2_ex = r(p_exact)
tabi 10 20 5 \ 30 40 15
scalar tabi_def2x3_chi2 = r(chi2)
tabi 2 3 1 \ 4 1 2, exact
scalar tabi_2x3_ex = r(p_exact)

set level 90
ztesti 50 10.5 2 10
scalar z1_z = r(z)
scalar z1_p = r(p)
scalar z1_se = r(se)
scalar z1_lvl = r(level)
scalar z1_lb = r(lb)
scalar z1_ub = r(ub)
scalar z1_n = r(N)
scalar z1_mu = r(mu)
scalar z1_sd = r(sd)
ztesti 50 10.5 2 60 9.8 2.5
scalar z2_z = r(z)
scalar z2_p = r(p)
scalar z2_se = r(se)
scalar z2_mu_diff = r(mu_diff)
scalar z2_se_diff = r(se_diff)
scalar z2_lb_diff = r(lb_diff)
scalar z2_ub_diff = r(ub_diff)
set level 95

clear
set obs 40
gen sx = _n + (_n > 30) * (_n - 30) ^ 2
sktest sx
scalar sk_n = r(N)
scalar sk_pskew = r(P_skew)
scalar sk_pskew_lo = r(p_skew)
scalar sk_pkurt = r(P_kurt)
scalar sk_pkurt_lo = r(p_kurt)
scalar sk_chi2 = r(chi2)
scalar sk_pchi2 = r(P_chi2)
scalar sk_pchi2_lo = r(p_chi2)
matrix SKT = r(table)
matrix SKU = r(Utest)
scalar sk_tbl_c4 = SKT[1, 4]
scalar sk_ut_c3 = SKU[1, 3]
sktest sx, noadjust
scalar sk_na_chi2 = r(chi2)
scalar sk_na_p = r(P_chi2)
preserve
clear
set obs 5
gen sx5 = _n
sktest sx5
scalar sk_small_n = r(N)
scalar sk_small_miss = missing(r(chi2))
* sktest high-p cutoff (p_unadj > normal(1) => unadjusted), flat sine wave, extreme large N
clear
set obs 10
gen double xs = invnormal((_n - 0.5) / 10) + 0.08 * (invnormal((_n - 0.5) / 10))^3
sktest xs
scalar sk_hip_chi2 = r(chi2)
scalar sk_hip_p = r(p_chi2)
clear
set obs 200
gen double xsin = sin(_n * 0.3)
sktest xsin
scalar sk_sin_pskew = r(p_skew)
scalar sk_sin_pkurt_miss = missing(r(p_kurt))
scalar sk_sin_chi2_miss = missing(r(chi2))
clear
set obs 2000
gen double xbig = cond(_n == 1, 1e6, _n)
sktest xbig
scalar sk_big_chi2_miss = missing(r(chi2))
scalar sk_big_p_miss = missing(r(p_chi2))
sktest xbig, noadjust
scalar sk_big_na_chi2 = r(chi2)
restore

clear
set obs 20
gen a = mod(_n, 2)
gen b = mod(floor((_n - 1) / 2), 3)
gen y = _n * 1.5
capture tab a b, expected
scalar rc_tab_exp = _rc
capture tab a b, summarize(y)
scalar rc_tab_sum2 = _rc
capture bysort a: means y
scalar rc_by_means = _rc

* 8. numlabel, labelbook, label save, uselabel
clear
set obs 3
gen g = _n
label define glbl 1 "Low" 2 "Mid" 3 "High"
label values g glbl
numlabel glbl, add
local l1_add : label glbl 1
scalar numlab_add_ok = ("`l1_add'" == "1. Low")
numlabel glbl, remove
local l1_rem : label glbl 1
scalar numlab_rem_ok = ("`l1_rem'" == "Low")
labelbook
scalar labbook_ok = ("`r(names)'" == "glbl")
capture labelbook, bogusopt
scalar rc_labbook_bad = _rc
tempfile lsave_do
label save glbl using `lsave_do', replace
uselabel glbl, clear
scalar uselab_n = _N
scalar uselab_v1 = value[1]
scalar uselab_l1_ok = (label[1] == "Low" & lname[1] == "glbl")

* 9. graph pie, serrbar, screeplot
clear
set obs 20
gen g = mod(_n, 3)
gen y = _n + 1
gen yneg = -1
gen w = 1
gen s = 0.5
gen x = _n
capture graph pie y, over(g) nodraw
scalar rc_gpie = _rc
capture graph pie y [iw=w], over(g) nodraw
scalar rc_gpie_iw = _rc
capture graph pie yneg, over(g) nodraw
scalar rc_gpie_neg = _rc
capture graph pie y x in 1/10, by(g) nodraw
scalar rc_gpie_in_by = _rc
capture serrbar y s x, scale(1.96) nodraw
scalar rc_serrbar = _rc
capture serrbar y s x, scale(-1) nodraw
scalar rc_serrbar_neg = _rc
capture serrbar y s x, bogusopt nodraw
scalar rc_serrbar_bad = _rc
gen z1 = _n + mod(_n, 5)
gen z2 = mod(_n, 7) + 0.1 * _n
quietly pca y z1 z2
capture screeplot, nodraw
scalar rc_scree = _rc
* @OBSERVE
"#;

    let case = DiffCase::new("wave2b_m1b_cascade_commands", script)
        .require_scalars(counted(139, script_scalars(script)))
        .tolerances(1e-5, 1e-5);

    run_case_from_env(&case, &GoldenStore::workspace_default())
        .expect("Wave 2B M1b cascade commands parity must match StataNow/SE 19.5");
}

// Good test, 2026-12-25: a margins change stopped a command with r(199) that Stata runs.
#[test]
fn wave2b_m2_margins_mfx_dprobit_parity() {
    let script = r#"
clear all
set obs 120
gen double x = sin(_n * 0.37) + 0.5 * cos(_n * 0.13)
gen double z = cos(_n * 0.53) - 0.3 * sin(_n * 0.29)
gen int g = 1 + mod(_n - 1, 3)
gen int d = (_n > 60)
gen int id = ceil(_n / 4)

* Deterministic count, binary, censored, selection, and 3-category outcomes
gen double lin = 0.25 + 0.65 * x - 0.45 * z + 0.35 * (g == 2) + 0.2 * d
gen int y_cnt = max(0, round(exp(0.4 + 0.5 * x - 0.3 * z + 0.25 * (g == 2)) + 1.5 * sin(_n * 1.17)))
gen byte y_bin = (lin + 0.7 * sin(_n * 1.31) > 0.1)
gen double y_cen = max(0, 0.8 + 0.9 * x - 0.5 * z + 0.8 * sin(_n * 1.73))
gen byte y_sel = (0.3 + 0.8 * z + 0.4 * x + 0.7 * cos(_n * 1.41) > 0)
gen byte y_hb = y_bin if y_sel == 1
gen int y_cat = 1 + (0.5 * x + 0.6 * sin(_n * 1.13) > 0) + (0.6 * z + 0.6 * cos(_n * 1.57) > 0.2)

* 1. standalone margins after nbreg (dydx, predict(ir), at((means)_all), predict(xb))
quietly nbreg y_cnt x z i.g
quietly margins, dydx(*)
matrix T = r(table)
scalar nb_b_x = T[1, 1]
scalar nb_se_x = T[2, 1]
scalar nb_b_z = T[1, 2]
scalar nb_se_z = T[2, 2]
scalar nb_b_g2 = T[1, 4]
scalar nb_se_g2 = T[2, 4]
scalar nb_df_miss = missing(r(df_r))
quietly margins, predict(ir) at((means)_all)
matrix T = r(table)
scalar nb_ir_b = T[1, 1]
scalar nb_ir_se = T[2, 1]
quietly margins, predict(xb) at((zero) x)
matrix T = r(table)
scalar nb_xb_b = T[1, 1]
scalar nb_xb_se = T[2, 1]

* 2. standalone margins after tobit (xb t-dist, pr(0,.), ystar(0,.), e(0,.) z-dist + /var(e.y))
quietly tobit y_cen x z, ll(0)
quietly margins, dydx(*)
matrix T = r(table)
scalar tob_xb_b = T[1, 1]
scalar tob_xb_se = T[2, 1]
scalar tob_xb_df = r(df_r)
scalar tob_xb_crit = T[8, 1]
quietly margins, predict(pr(0,.)) dydx(x)
matrix T = r(table)
scalar tob_pr_b = T[1, 1]
scalar tob_pr_se = T[2, 1]
scalar tob_pr_df_miss = missing(r(df_r))
quietly margins, predict(ystar(0,.)) dydx(x)
matrix T = r(table)
scalar tob_ys_b = T[1, 1]
scalar tob_ys_se = T[2, 1]
quietly margins, predict(e(0,.)) dydx(x)
matrix T = r(table)
scalar tob_e_b = T[1, 1]
scalar tob_e_se = T[2, 1]
quietly margins, predict(ystar(0, 2))
matrix T = r(table)
scalar tob_ys2_b = T[1, 1]
scalar tob_ys2_se = T[2, 1]

* 3. standalone margins after clogit (pu0 default + xb)
quietly clogit y_bin x z, group(id)
quietly margins, dydx(x z)
matrix T = r(table)
scalar cl_b_x = T[1, 1]
scalar cl_se_x = T[2, 1]
scalar cl_b_z = T[1, 2]
scalar cl_se_z = T[2, 2]
quietly margins, predict(xb) dydx(x)
matrix T = r(table)
scalar cl_xb_b = T[1, 1]
scalar cl_xb_se = T[2, 1]

* 4. standalone margins after heckprobit (pmarg default + xb)
quietly heckprobit y_hb x, select(y_sel = z x)
quietly margins, dydx(x)
matrix T = r(table)
scalar hp_b_x = T[1, 1]
scalar hp_se_x = T[2, 1]
quietly margins, predict(xb)
matrix T = r(table)
scalar hp_xb_b = T[1, 1]
scalar hp_xb_se = T[2, 1]

* 5. standalone margins after mprobit (Gauss-Hermite quadrature + analytical derivatives)
quietly mprobit y_cat x z
quietly margins, dydx(x)
matrix T = r(table)
scalar mp_b1 = T[1, 1]
scalar mp_se1 = T[2, 1]
scalar mp_b2 = T[1, 2]
scalar mp_se2 = T[2, 2]
scalar mp_b3 = T[1, 3]
scalar mp_se3 = T[2, 3]

* 6. margins, pwcompare & mcompare (noadjust, bonferroni, sidak, scheffe, tukey=r(322), post)
quietly regress y_cen x i.g
quietly margins g, pwcompare
matrix TV = r(table_vs)
scalar pw_b1 = TV[1, 1]
scalar pw_se1 = TV[2, 1]
scalar pw_p1 = TV[4, 1]
scalar pw_crit1 = TV[8, 1]
scalar pw_l_rows = rowsof(r(L))
scalar pw_l_cols = colsof(r(L))
scalar pw_cmd_ok = ("`r(cmd)'" == "pwcompare")
quietly margins g, pwcompare mcompare(bonferroni)
matrix TV = r(table_vs)
scalar pw_bonf_p1 = TV[4, 1]
scalar pw_bonf_crit = TV[8, 1]
scalar pw_bonf_ll1 = TV[5, 1]
quietly margins g, pwcompare mcompare(sidak)
matrix TV = r(table_vs)
scalar pw_sid_p1 = TV[4, 1]
scalar pw_sid_crit = TV[8, 1]
quietly margins g, pwcompare mcompare(scheffe)
matrix TV = r(table_vs)
scalar pw_sch_p1 = TV[4, 1]
scalar pw_sch_crit = TV[8, 1]
capture margins g, pwcompare mcompare(tukey)
scalar rc_pw_tukey = _rc
quietly margins g, mcompare(bonferroni)
matrix T = r(table)
scalar mc_only_p1 = T[4, 1]
scalar mc_only_crit = T[8, 1]
scalar mc_only_cmd_ok = ("`r(cmd)'" == "margins")
quietly margins g, pwcompare post
scalar pw_post_ok = ("`e(cmd)'" == "pwcompare")

* 7. margins at((means)) / plural stats / factor stat rejection
quietly regress y_cen x z i.g
quietly margins, at((means) _all)
scalar at_means_ok = ("`r(atstats1)'" == "mean mean mean mean mean")
quietly margins, at((medians) x (mins) z)
matrix T = r(table)
scalar at_med_min_b = T[1, 1]
capture margins, at((median) _all)
scalar rc_at_fac_med = _rc
capture margins, at((sd) x)
scalar rc_at_sd = _rc

* 8. mfx (dydx with dummy, eyex, eydx, dyex, nodiscrete)
quietly probit y_bin x z d
quietly mfx
matrix MFX_B = e(Xmfx_dydx)
matrix MFX_SE = e(Xmfx_se_dydx)
matrix MFX_X = e(Xmfx_X)
scalar mfx_y = e(Xmfx_y)
scalar mfx_bx = MFX_B[1, 1]
scalar mfx_sex = MFX_SE[1, 1]
scalar mfx_bd = MFX_B[1, 3]
scalar mfx_sed = MFX_SE[1, 3]
scalar mfx_xx = MFX_X[1, 1]
scalar mfx_cmd_kept = ("`e(cmd)'" == "probit")
quietly mfx, eyex
matrix MFX_EE = e(Xmfx_eyex)
matrix MFX_EES = e(Xmfx_se_eyex)
scalar mfx_eyex_x = MFX_EE[1, 1]
scalar mfx_eyex_d = MFX_EE[1, 3]
scalar mfx_eyex_sed = MFX_EES[1, 3]
quietly mfx, nodiscrete
matrix MFX_ND = e(Xmfx_dydx)
scalar mfx_nd_d = MFX_ND[1, 3]
quietly mfx, varlist(x)
matrix MFX_VL = e(Xmfx_dydx)
scalar mfx_vl_cols = colsof(MFX_VL)
scalar mfx_vl_x = MFX_VL[1, 1]
scalar mfx_vl_z_miss = missing(MFX_VL[1, 2])

* 8b. Multi-outcome pwcompare (ologit joint pairing across outcomes & levels)
quietly ologit y_cat i.g x
quietly margins g, pwcompare mcompare(sidak)
matrix OLPW_L = r(L)
matrix OLPW_T = r(table_vs)
scalar ol_pw_lr = rowsof(OLPW_L)
scalar ol_pw_p1 = OLPW_T[4, 1]
quietly margins g, pwcompare mcompare(scheffe)
matrix OLSCH_T = r(table_vs)
scalar ol_sch_p1 = OLSCH_T[4, 1]

* 9. dprobit (default, classic, at(), noconstant r(399), factor r(101))
quietly dprobit y_bin x z d
matrix DP_B = e(dfdx)
matrix DP_SE = e(se_dfdx)
scalar dp_cmd_ok = ("`e(cmd)'" == "dprobit")
scalar dp_pbar = e(pbar)
scalar dp_xbar = e(xbar)
scalar dp_bx = DP_B[1, 1]
scalar dp_sex = DP_SE[1, 1]
scalar dp_bd = DP_B[1, 3]
scalar dp_sed = DP_SE[1, 3]
quietly dprobit y_bin x z d, classic
matrix DP_CB = e(dfdx)
matrix DP_CSE = e(se_dfdx)
scalar dp_cl_cols = colsof(DP_CB)
scalar dp_cl_bd = DP_CB[1, 3]
scalar dp_cl_bc = DP_CB[1, 4]
scalar dp_cl_sed = DP_CSE[1, 3]
scalar dp_cl_dummy_ok = (strtrim("`e(dummy)'") == "0 0 1 0")
matrix DP_AT = (0.5, 1, 0)
quietly dprobit y_bin x z d, at(DP_AT)
matrix DP_AB = e(dfdx)
matrix DP_AM = e(mns)
scalar dp_at_bx = DP_AB[1, 1]
scalar dp_at_mns1 = DP_AM[1, 1]
capture dprobit y_bin x z d, noconstant
scalar rc_dp_nocons = _rc
capture dprobit y_bin i.g x
scalar rc_dp_fac = _rc

* 10. M2 P1 hardening: Tobit far-tail e(), clogit factor margins, per-term mcompare, empty-cell pwcompare, sort/keep e(sample), mfx at()/weights/guards
preserve
gen double w_skew = exp(1.2 * x)
gen double y_skew = max(0, 1 - 0.9 * w_skew + 0.3 * z + 0.5 * sin(_n * 1.73))
quietly tobit y_skew w_skew z, ll(0)
quietly margins, predict(e(0,.))
matrix TT = r(table)
scalar tob_tail_e0_b = TT[1, 1]
scalar tob_tail_e0_se = TT[2, 1]
quietly margins, dydx(w_skew) predict(e(0,.))
matrix TT = r(table)
scalar tob_tail_dx_b = TT[1, 1]
scalar tob_tail_dx_se = TT[2, 1]
capture margins, predict(e(5, 6))
scalar rc_tob_e56 = _rc
restore

quietly clogit y_bin x i.g, group(id)
quietly margins, dydx(*)
matrix CLF = r(table)
scalar clf_dx = CLF[1, 1]
scalar clf_dg2 = CLF[1, 3]
quietly margins g
matrix CLG = r(table)
scalar clf_g1 = CLG[1, 1]
scalar clf_g2 = CLG[1, 2]
capture mfx
scalar rc_mfx_clogit = _rc

quietly regress y_cen i.g##i.d x
quietly margins g d, mcompare(bonferroni)
matrix MC_PT = r(table)
scalar mc_pt_crit_g = MC_PT[8, 1]
scalar mc_pt_crit_d = MC_PT[8, 4]
quietly margins g d, mcompare(bonferroni adjustall)
matrix MC_AA = r(table)
scalar mc_aa_crit_g = MC_AA[8, 1]
scalar mc_aa_crit_d = MC_AA[8, 4]
capture margins g d, mcompare(bonferroni, adjustall)
scalar rc_mc_comma = _rc
capture margins g, mcompare()
scalar rc_mc_empty = _rc

preserve
drop if g == 3 & d == 1
quietly regress y_cen i.g##i.d x
quietly margins g, pwcompare mcompare(bonferroni)
matrix PWE1 = r(table_vs)
scalar pwe_bonf_p1 = PWE1[4, 1]
scalar pwe_bonf_crit = PWE1[8, 1]
quietly margins g#d, pwcompare mcompare(scheffe)
matrix PWE2 = r(table_vs)
scalar pwe_sch_p1 = PWE2[4, 1]
scalar pwe_sch_crit = PWE2[8, 1]
restore

preserve
quietly logit y_bin x z d if g != 2
gsort -x
quietly margins, dydx(x)
matrix SM = r(table)
scalar sort_mrg_dx = SM[1, 1]
quietly mfx
matrix SMFX = e(Xmfx_dydx)
scalar sort_mfx_dx = SMFX[1, 1]
keep if e(sample)
quietly mfx
matrix KMFX = e(Xmfx_dydx)
scalar keep_mfx_dx = KMFX[1, 1]
restore

quietly logit y_bin x z d
quietly mfx, at(0.5 1 0)
matrix MA1 = e(Xmfx_dydx)
scalar mfx_at_nl = MA1[1, 1]
quietly mfx, at(DP_AT)
matrix MA2 = e(Xmfx_dydx)
scalar mfx_at_mat = MA2[1, 1]
quietly mfx, at(median x=1)
matrix MA3 = e(Xmfx_dydx)
matrix MX3 = e(Xmfx_X)
scalar mfx_at_med_b = MA3[1, 1]
scalar mfx_at_med_xz = MX3[1, 2]
capture mfx, at(nosuchvar=1)
scalar rc_mfx_badvar = _rc
gen int w_mfx = 1 + mod(_n, 4)
quietly logit y_bin x z d [fw=w_mfx]
quietly mfx, at(median)
matrix MXW = e(Xmfx_X)
scalar mfx_fw_med_x = MXW[1, 1]
quietly logit y_bin x i.g
capture mfx
scalar rc_mfx_fv = _rc

* 11. M2 Re-Review #2 hardening: multi-outcome/multi-predict mcompare, two-sided Tobit far tail, mfx if dummy
quietly ologit y_cat x z i.g i.d
quietly margins g d, mcompare(bonferroni)
matrix OL_MC = r(table)
scalar ol_mc_g = OL_MC[8, 1]
scalar ol_mc_d = OL_MC[8, 4]
quietly margins g d, mcompare(bonferroni adjustall)
matrix OL_AA = r(table)
scalar ol_mc_aa = OL_AA[8, 1]
quietly margins g d, mcompare(scheffe)
matrix OL_SC = r(table)
scalar ol_mc_sch_g = OL_SC[8, 1]
scalar ol_mc_sch_d = OL_SC[8, 4]
quietly margins g, mcompare(bonferroni)
matrix OL_1T = r(table)
scalar ol_mc_1t = OL_1T[8, 1]

quietly logit y_bin x z i.g i.d
quietly margins g d, predict(xb) predict(pr) mcompare(bonferroni)
matrix LG_2P = r(table)
scalar lg_2p_mc_g = LG_2P[8, 1]
scalar lg_2p_mc_d = LG_2P[8, 4]

preserve
gen double xs_far = exp(2.2 * x)
gen double y_far = max(0, 1 + 0.5 * xs_far - 0.5 * z + 2 * sin(_n * 1.73))
quietly tobit y_far xs_far z, ll(0)
quietly margins, predict(e(0, 5))
matrix TF1 = r(table)
scalar tob_e05_b = TF1[1, 1]
scalar tob_e05_se = TF1[2, 1]
quietly margins, dydx(xs_far) predict(e(0, 5)) at(xs_far=44.2 z=0)
matrix TF2 = r(table)
scalar tob_e05_dx_b = TF2[1, 1]
scalar tob_e05_dx_se = TF2[2, 1]
restore

quietly logit y_bin x z d
quietly mfx if d == 1
matrix MIFB = e(Xmfx_dydx)
matrix MIFS = e(Xmfx_se_dydx)
scalar mfx_ifd_bd = MIFB[1, 3]
scalar mfx_ifd_sd = MIFS[1, 3]
scalar mfx_ifd_dum_ok = (strtrim("`e(Xmfx_dummy)'") == "0 0 1")
quietly mfx if d == 1, at(median)
matrix MIFMB = e(Xmfx_dydx)
matrix MIFMX = e(Xmfx_X)
scalar mfx_ifd_med_bd = MIFMB[1, 3]
scalar mfx_ifd_med_xx = MIFMX[1, 1]

* 12. M2 Re-Review #3 hardening: multi-outcome/multi-predict contrast mcompare & keep if d==1 mfx
quietly ologit y_cat x z i.g i.d
quietly margins r.g r.d, mcompare(bonferroni)
matrix OL_CR = r(table)
scalar ol_cr_p = OL_CR[4, 1]
scalar ol_cr_ll = OL_CR[5, 1]
scalar ol_cr_crit = OL_CR[8, 1]
quietly margins r.g r.d, mcompare(sidak)
matrix OL_CRS = r(table)
scalar ol_cr_sid_crit = OL_CRS[8, 1]

quietly logit y_bin x z i.g i.d
quietly margins r.g r.d, predict(pr) predict(xb) mcompare(sidak)
matrix LG_CR = r(table)
scalar lg_cr_sid_p = LG_CR[4, 1]
scalar lg_cr_sid_crit = LG_CR[8, 1]

preserve
quietly logit y_bin x z d
keep if d == 1
quietly mfx
matrix MKPB = e(Xmfx_dydx)
scalar mfx_keep_bd = MKPB[1, 3]
scalar mfx_keep_dum_ok = (strtrim("`e(Xmfx_dummy)'") == "0 0 1")
restore
* @OBSERVE
"#;

    let case = DiffCase::new("wave2b_m2_margins_mfx_dprobit", script)
        .require_scalars(counted(151, script_scalars(script)))
        .tolerances(5e-4, 5e-4);

    run_case_from_env(&case, &GoldenStore::workspace_default())
        .expect("Wave 2B M2 margins/mfx/dprobit parity must match StataNow/SE 19.5");
}

#[test]
fn wave2b_m2_estat_hausman_predictnl_parity() {
    let script = r#"
clear all
set obs 120
gen int t = _n
tsset t
gen double x = sin(_n * 0.37) + 0.5 * cos(_n * 0.13)
gen double z = cos(_n * 0.53) - 0.3 * sin(_n * 0.29)
gen double w = 0.5 * x + 0.5 * z + 0.7 * sin(_n * 0.89)
gen byte d = (_n > 60)
gen double y = 1.0 + 0.8 * x - 0.5 * z + 0.35 * d + 0.6 * sin(_n * 1.47)
gen byte yb = (0.2 + 0.9 * x - 0.6 * z + 0.4 * d + 0.7 * cos(_n * 1.23) > 0)

* 1. estat bootstrap
quietly regress y x z
capture estat bootstrap
scalar rc_bs_nonbs = _rc
quietly bootstrap, reps(20) seed(42): regress y x z
capture estat bootstrap, all
scalar rc_bs_all = _rc
scalar bs_svysum = r(is_svysum)
scalar bs_keeps_cmd = ("`e(prefix)'" == "bootstrap")

* 2. estat classification (default cutoff 0.5 and cutoff 0.4)
quietly logit yb x z d
quietly estat classification
scalar cl_corr = r(P_corr)
scalar cl_p1 = r(P_p1)
scalar cl_n0 = r(P_n0)
scalar cl_1p = r(P_1p)
scalar cl_0n = r(P_0n)
scalar cl_p0 = r(P_p0)
scalar cl_n1 = r(P_n1)
scalar cl_0p = r(P_0p)
scalar cl_1n = r(P_1n)
matrix CT = r(ctable)
scalar cl_tp = CT[1, 1]
scalar cl_tn = CT[2, 2]
scalar cl_tot = CT[3, 3]
quietly estat classification, cutoff(0.4)
scalar cl4_corr = r(P_corr)
scalar cl4_p1 = r(P_p1)

* 3. estat gof (Pearson + Hosmer-Lemeshow group(10) + outsample)
quietly estat gof
scalar gof_n = r(N)
scalar gof_m = r(m)
scalar gof_df = r(df)
scalar gof_chi2 = r(chi2)
scalar gof_p = r(p)
quietly estat gof, group(10)
scalar hl_m = r(m)
scalar hl_df = r(df)
scalar hl_chi2 = r(chi2)
scalar hl_p = r(p)
quietly estat gof, group(10) outsample
scalar hl_out_df = r(df)

* 3b. estat gof after poisson (default, pearson, fw, and invalid group() r(198))
gen int y_cnt = floor(exp(0.5 + 0.3 * x - 0.2 * z + 0.2 * d))
gen int pw_w = 1 + mod(_n, 3)
quietly poisson y_cnt x z d [fw=pw_w]
quietly estat gof
scalar pgof_df = r(df)
scalar pgof_dev = r(chi2_d)
scalar pgof_pd = r(p_d)
scalar pgof_pear = r(chi2_p)
scalar pgof_pp = r(p_p)
quietly estat gof, pearson
scalar pgof_p_chi2 = r(chi2)
scalar pgof_p_df = r(df)
capture estat gof, group(10)
scalar rc_pgof_grp = _rc

* 4. estat dwatson (no gaps + with gap)
quietly regress y x z
quietly estat dwatson
scalar dw_stat = r(dw)
scalar dw_k = r(k)
scalar dw_n = r(N)
scalar dw_gaps = r(N_gaps)
quietly regress y x z if t != 50
quietly estat dwatson
scalar dw_gap_stat = r(dw)
scalar dw_gap_cnt = r(N_gaps)

* 5. estat kmo (after pca, pca covariance, and factor)
quietly pca x z w
quietly estat kmo
scalar kmo_pca = r(kmo)
matrix KW = r(kmow)
scalar kmo_x = KW[1, 1]
scalar kmo_z = KW[2, 1]
scalar kmo_w = KW[3, 1]
scalar kmo_all = KW[4, 1]
gen double x_big = x * 10
quietly pca x_big z w, covariance
quietly estat kmo
scalar kmo_pca_cov = r(kmo)
matrix KWC = r(kmow)
scalar kmo_cov_x = KWC[1, 1]
quietly factor x z w, pcf
quietly estat kmo
scalar kmo_fac = r(kmo)

* 6. hausman (OLS default/sigmamore/sigmaless/constant/neg/robust + xtreg FE vs RE + logit guard)
quietly regress y x z
estimates store m_eff
quietly regress y x z d
estimates store m_con
quietly hausman m_con m_eff
scalar h_chi2 = r(chi2)
scalar h_df = r(df)
scalar h_p = r(p)
scalar h_rank = r(rank)
quietly hausman m_con m_eff, sigmamore
scalar hm_chi2 = r(chi2)
scalar hm_df = r(df)
scalar hm_p = r(p)
quietly hausman m_con m_eff, sigmaless
scalar hl2_chi2 = r(chi2)
scalar hl2_df = r(df)
scalar hl2_p = r(p)
quietly hausman m_con m_eff, constant
scalar hc_chi2 = r(chi2)
scalar hc_df = r(df)
quietly hausman m_eff m_con
scalar hneg_chi2 = r(chi2)
scalar hneg_p = r(p)
quietly regress y x z d, vce(robust)
estimates store m_rob
capture hausman m_rob m_eff
scalar rc_h_rob = _rc
capture hausman m_rob m_eff, force
scalar rc_h_rob_force = _rc

preserve
clear
set obs 100
gen int pid = ceil(_n / 5)
gen int ptm = mod(_n - 1, 5) + 1
xtset pid ptm
gen double u = sin(pid * 1.1)
gen double px1 = cos(_n * 0.43) + 0.5 * u
gen double px2 = sin(_n * 0.71)
gen double py = 1.0 + 1.5 * px1 - 0.6 * px2 + u + 0.5 * cos(_n * 1.37)
quietly xtreg py px1 px2, fe
estimates store h_fe
quietly xtreg py px1 px2, re
estimates store h_re
quietly hausman h_fe h_re
scalar h_xt_chi2 = r(chi2)
quietly hausman h_fe h_re, sigmamore
scalar h_xt_more_chi2 = r(chi2)
scalar h_xt_more_p = r(p)
quietly hausman h_fe h_re, sigmaless
scalar h_xt_less_chi2 = r(chi2)
* P1-11: mutating/dropping/collapsing live data after estimates store, eststo, active '.', and _estimates hold/unhold must not alter hausman, sigmamore
quietly eststo h_es_fe: xtreg py px1 px2, fe
quietly eststo h_es_re: xtreg py px1 px2, re
replace py = py + 1000
quietly hausman h_fe ., sigmamore
scalar h_xt_active_chi2 = r(chi2)
_estimates hold h_re_held
drop in 1/20
_estimates unhold h_re_held
quietly hausman h_fe ., sigmamore
scalar h_xt_hold_chi2 = r(chi2)
quietly hausman h_fe h_re, sigmamore
scalar h_xt_mut_chi2 = r(chi2)
scalar h_xt_mut_p = r(p)
quietly hausman h_es_fe h_es_re, sigmamore
scalar h_es_rep_chi2 = r(chi2)
collapse (mean) py px1 px2, by(pid)
quietly hausman h_es_fe h_es_re, sigmamore
scalar h_es_coll_chi2 = r(chi2)
restore

* P1-10: hausman rank tolerance on large-scale covariate
preserve
clear
set obs 180
gen int pid = ceil(_n / 6)
gen int ptm = mod(_n - 1, 6) + 1
xtset pid ptm
gen double u = sin(pid * 1.7)
gen double px = sin(_n * 0.37) + 0.5 * cos(_n * 0.13)
gen double pz = cos(_n * 0.53) - 0.3 * sin(_n * 0.29)
gen byte pd = mod(_n, 5) < 2
gen double pinc = px * 50000
gen double py = 1 + 0.65 * px - 0.45 * pz + 0.2 * pd + u + 0.8 * sin(_n * 2.31)
quietly xtreg py pinc pz pd, fe
estimates store hs_fe
quietly xtreg py pinc pz pd, re
estimates store hs_re
quietly hausman hs_fe hs_re
scalar h_scale_df = r(df)
scalar h_scale_chi2 = r(chi2)
restore

quietly logit yb x z d
estimates store h_lg1
quietly logit yb x z
estimates store h_lg2
capture hausman h_lg1 h_lg2, sigmamore
scalar rc_h_lg_more = _rc

* 7. predictnl (nonlinear expression + xb() with missing factor level + tobit eq1 xb())
quietly regress y x z
quietly predictnl double phat = _b[_cons] + _b[x] * x + _b[z] * z^2, se(se_p) variance(v_p) wald(w_p) p(pv_p) ci(lo_p hi_p) g(gr_)
scalar pnl_p1 = phat[1]
scalar pnl_se1 = se_p[1]
scalar pnl_v1 = v_p[1]
scalar pnl_w1 = w_p[1]
scalar pnl_pv1 = pv_p[1]
scalar pnl_lo1 = lo_p[1]
scalar pnl_hi1 = hi_p[1]
scalar pnl_g1_1 = gr_1[1]
scalar pnl_g2_1 = gr_2[1]
scalar pnl_p5 = phat[5]
scalar pnl_se5 = se_p[5]

preserve
gen int fg = 1 + mod(_n - 1, 3)
replace fg = . in 5
quietly logit yb x z i.fg
quietly predictnl double pfac = invlogit(xb()), se(pfac_se)
scalar pnl_fac_1 = pfac[1]
scalar pnl_fac_se1 = pfac_se[1]
scalar pnl_fac_5_miss = missing(pfac[5])
scalar pnl_fac_se5_miss = missing(pfac_se[5])
gen double yt_p = max(0, y)
quietly tobit yt_p x z, ll(0)
quietly predictnl double ptob = xb(), se(ptob_se)
scalar pnl_tob_1 = ptob[1]
scalar pnl_tob_se1 = ptob_se[1]
restore

* 8. M2 P1 hardening: HL non-divisible N=187 + tied predictions, sort/keep/if e(sample), weights
preserve
clear
set obs 187
gen double x = sin(_n * 0.37) + 0.5 * cos(_n * 0.13)
gen double z = cos(_n * 0.53) - 0.3 * sin(_n * 0.29)
gen byte d = mod(_n, 5) < 2
gen byte yb = (0.25 + 0.65 * x - 0.45 * z + 0.2 * d + 0.9 * sin(_n * 1.31) > 0.1)
quietly logit yb x z
quietly estat gof, group(10)
scalar hl187_chi2 = r(chi2)
scalar hl187_m = r(m)
gen int xi = round(2 * x)
quietly logit yb xi d
quietly estat gof, group(10)
scalar hltie_chi2 = r(chi2)
scalar hltie_m = r(m)
restore

preserve
quietly logit yb x z if d
gsort -x
quietly estat classification
scalar cls_sort_corr = r(P_corr)
quietly estat classification if mod(_n, 3) == 1
scalar cls_if_corr = r(P_corr)
quietly estat gof
scalar gof_sort_chi2 = r(chi2)
keep if e(sample)
quietly estat classification
scalar cls_keep_corr = r(P_corr)
quietly estat gof
scalar gof_keep_chi2 = r(chi2)
restore

preserve
quietly regress y x z if t != 50
gsort -x
quietly estat dwatson
scalar dw_sort_stat = r(dw)
scalar dw_sort_gaps = r(N_gaps)
restore

quietly logit yb x z [pw=pw_w]
capture estat gof
scalar rc_gof_pw = _rc
capture estat classification
scalar rc_cls_pw = _rc
quietly logit yb x z [iw=pw_w]
quietly estat gof
scalar gof_iw_chi2 = r(chi2)
scalar gof_iw_n = r(N)
capture estat classification
scalar rc_cls_iw = _rc
quietly poisson y_cnt x z [pw=pw_w]
quietly estat gof
scalar pgof_pw_dev = r(chi2_d)
scalar pgof_pw_df = r(df)
* @OBSERVE
"#;

    let case = DiffCase::new("wave2b_m2_estat_hausman_predictnl", script)
        .require_addons(["estout"])
        .require_scalars(counted(114, script_scalars(script)))
        .tolerances(1e-5, 1e-5);

    run_case_from_env(&case, &GoldenStore::workspace_default())
        .expect("Wave 2B M2 estat/hausman/predictnl parity must match StataNow/SE 19.5");
}

#[test]
fn wave2b_m2_core_quickwins_parity() {
    let script = r#"
clear all
set obs 20
gen int t = _n
gen double x = _n * 1.5
gen double y = sin(_n)

* 1. graph export .jpg option validation & .jpeg r(111) (note: stata-se's Graph2jpg writes
*    to hardcoded /tmp which is read-only under DiffCase bwrap; full .jpg byte-stream decode
*    and confinement tests run in rustata-kernel unit tests)
quietly scatter y x
capture graph export w2b_test.jpeg, replace
scalar rc_jpeg_111 = _rc
capture graph export w2b_test.jpg, quality(0) replace
scalar rc_jpg_q0 = _rc
capture graph export w2b_test.jpg, quality(101) replace
scalar rc_jpg_q101 = _rc
capture graph export w2b_test.png, quality(80) replace
scalar rc_png_q = _rc

* 2. matname
matrix M = (1, 2 \ 3, 4)
matname M col_a col_b, columns(1..2) explicit
local cn : colnames M
scalar mn_cols_ok = ("`cn'" == "col_a col_b")
matname M row_a row_b, rows(.) explicit
local rn : rownames M
scalar mn_rows_ok = ("`rn'" == "row_a row_b")
matname M last_c, columns(2) explicit
local cn2 : colnames M
scalar mn_c2_ok = ("`cn2'" == "col_a last_c")
capture matname M bad_c, columns(-1) explicit
scalar rc_mn_neg = _rc
capture matname M only_one, columns(1..2) explicit
scalar rc_mn_conf = _rc
matname M x y, columns(.)
local cn_vl : colnames M
scalar mn_vl_ok = ("`cn_vl'" == "x y")
capture matname M nosuch1 nosuch2, columns(.)
scalar rc_mn_novar = _rc

* 3. tsappend (single series add, gap filling, unsorted preservation, tw/th/tm, panel add, guards)
tsset t
preserve
tsappend, add(5)
scalar tsa_n1 = _N
scalar tsa_last1 = t[_N]
scalar tsa_xmiss = missing(x[_N])
capture tsappend, last(30)
scalar rc_tsa_notsfmt = _rc
capture tsappend, add(0)
scalar rc_tsa_add0 = _rc
restore

* P1-13: gap filling on sorted series + unsorted preservation
preserve
clear
set obs 4
gen int t = cond(_n == 4, 8, _n)
gen int xx = _n
tsset t
tsappend, add(2)
scalar tsa_gap_n = _N
scalar tsa_gap_t4 = t[4]
scalar tsa_gap_x4_miss = missing(xx[4])
scalar tsa_gap_t8 = t[8]
scalar tsa_gap_x8 = xx[8]
restore

preserve
gsort -t
tsappend, add(2)
scalar tsa_unsort_t1 = t[1]
scalar tsa_unsort_tN = t[_N]
restore

preserve
clear
set obs 5
gen int tw_v = tw(2019w50) + _n
format tw_v %tw
tsset tw_v
tsappend, last(2020w8) tsfmt(tw)
scalar tsa_tw_n = _N
clear
set obs 5
gen int th_v = th(2019h1) + _n
format th_v %th
tsset th_v
tsappend, last(2025h2) tsfmt(th)
scalar tsa_th_n = _N
restore

preserve
clear
set obs 10
gen int tm = ym(2020, _n)
format tm %tm
tsset tm
tsappend, last(2020m12) tsfmt(tm)
scalar tsa_n2 = _N
scalar tsa_last2 = tm[_N]
restore

clear
set obs 6
gen int id = ceil(_n / 3)
gen int tm = 1 + mod(_n - 1, 3)
xtset id tm
tsappend, add(2)
scalar tsa_pn = _N
scalar tsa_p1_max = tm[5]
scalar tsa_p2_max = tm[10]
tsappend, add(1) panel(1)
scalar tsa_pn2 = _N
capture tsappend, add(1) panel(99)
scalar rc_tsa_badpan = _rc

* 4. European comma display format (%9,2fc)
local fmt_out : display %9,2fc 1234.56
scalar euro_fmt_ok = ("`fmt_out'" == " 1.234,56")
local fmt_f : display %6,2f 3.14
scalar euro_f_ok = ("`fmt_f'" == "  3,14")
* @OBSERVE
"#;

    let case = DiffCase::new("wave2b_m2_core_quickwins", script)
        .require_scalars(counted(34, script_scalars(script)))
        .tolerances(1e-9, 1e-9);

    run_case_from_env(&case, &GoldenStore::workspace_default())
        .expect("Wave 2B M2 core quickwins parity must match StataNow/SE 19.5");
}

#[test]
fn wave2b_m2_dprobit_outreg2_parity() {
    use rustata_kernel::StataSession;

    let tmp = tempfile::tempdir().expect("tempdir");
    let mut session = StataSession::new(tmp.path());
    let script = r#"
clear all
set obs 437
gen int id = ceil(_n / 7)
gen double u = sin(id * 1.7)
gen double x = sin(_n * 0.37) + 0.5 * cos(_n * 0.13) + 0.4 * u
gen double z = cos(_n * 0.53) - 0.3 * sin(_n * 0.29)
gen int g = 1 + mod(_n - 1, 3)
gen byte d = mod(_n, 5) < 2
gen double lin = 0.25 + 0.65 * x - 0.45 * z + 0.35 * (g == 2) + 0.2 * d
gen byte yb = (lin + 0.9 * sin(_n * 1.31) > 0.1)

quietly dprobit yb x z d
outreg2 using o1, replace
estimates store dp1
quietly dprobit yb x z d, robust
estimates store dp2
outreg2 [dp1 dp2] using o2, replace
quietly dprobit yb x z d, classic
outreg2 using o3, replace
quietly xi: dprobit yb i.g x
outreg2 using o4, replace
* Failing outreg2 must still restore original probit e(b)/e(V)
capture outreg2 using o_err, nosuchopt
test x
scalar restored_chi2 = r(chi2)
"#;
    session
        .run_script(script)
        .expect("dprobit + outreg2 script must succeed");

    let o1 = std::fs::read_to_string(tmp.path().join("o1.txt")).expect("o1.txt");
    let o2 = std::fs::read_to_string(tmp.path().join("o2.txt")).expect("o2.txt");
    let o3 = std::fs::read_to_string(tmp.path().join("o3.txt")).expect("o3.txt");
    let o4 = std::fs::read_to_string(tmp.path().join("o4.txt")).expect("o4.txt");

    // Exact Stata 19.5 + SSC outreg2 output: marginal effects dF/dx & se_dfdx, no Constant row.
    assert!(o1.contains("x\t0.311***"), "o1 x row mismatch:\n{o1}");
    assert!(o1.contains("(0.0335)"), "o1 x se mismatch:\n{o1}");
    assert!(o1.contains("z\t-0.212***"), "o1 z row mismatch:\n{o1}");
    assert!(o1.contains("(0.0357)"), "o1 z se mismatch:\n{o1}");
    assert!(o1.contains("d\t0.0875*"), "o1 d row mismatch:\n{o1}");
    assert!(o1.contains("(0.0494)"), "o1 d se mismatch:\n{o1}");
    assert!(
        !o1.contains("Constant"),
        "o1 must not include Constant:\n{o1}"
    );

    assert!(o2.contains("dp1\tdp2"), "o2 stored headers mismatch:\n{o2}");
    assert!(
        o2.contains("x\t0.311***\t0.311***"),
        "o2 x row mismatch:\n{o2}"
    );
    assert!(
        !o2.contains("Constant"),
        "o2 must not include Constant:\n{o2}"
    );

    assert!(
        o3.contains("d\t0.0887*"),
        "o3 classic d row mismatch:\n{o3}"
    );
    assert!(o3.contains("(0.0508)"), "o3 classic d se mismatch:\n{o3}");
    assert!(
        !o3.contains("Constant"),
        "o3 classic must not include Constant:\n{o3}"
    );

    assert!(o4.contains("_Ig_2\t"), "o4 xi indicator missing:\n{o4}");
    assert!(
        !o4.contains("Constant"),
        "o4 xi must not include Constant:\n{o4}"
    );

    // Verify probit e(b) was cleanly restored even after a failing outreg2 call.
    let chi2 = match session.scalar("restored_chi2") {
        Some(rustata_kernel::StataScalar::Float(v)) => *v,
        other => panic!("expected finite restored_chi2, got {other:?}"),
    };
    assert!(
        (chi2 - 77.57).abs() < 0.05,
        "restored probit test x chi2 mismatch: {chi2}"
    );

    // Re-Review #3 P1-2: `outreg2, tstat/ci/pval/stats(...)` after `dprobit` uses probit z-stat
    // (`se_eff = |dfdx / z_probit|`), while default `outreg2` uses `e(se_dfdx)`.
    let script2 = r#"
clear all
set obs 120
gen double x = sin(_n * 0.37) + 0.5 * cos(_n * 0.13)
gen double z = cos(_n * 0.53) - 0.3 * sin(_n * 0.29)
gen byte d = mod(_n, 5) < 2
gen byte yr = 0.25 + 0.65 * x - 0.45 * z + 0.3 * d + 0.9 * sin(_n * 1.31) > 1.2

quietly dprobit yr x z d
outreg2 using yr_def, replace
outreg2 using yr_tstat, replace tstat
outreg2 using yr_ci, replace ci
outreg2 using yr_pval, replace pval
outreg2 using yr_sse, replace stats(coef se)
estimates store m_yr
outreg2 [m_yr] using yr_store_t, replace tstat
quietly dprobit yr x z d, robust
outreg2 using yr_rob_t, replace tstat
quietly dprobit yr x z d, classic
outreg2 using yr_cl_t, replace tstat
"#;
    session
        .run_script(script2)
        .expect("dprobit outreg2 tstat/ci script must succeed");

    let yr_def = std::fs::read_to_string(tmp.path().join("yr_def.txt")).expect("yr_def.txt");
    let yr_tstat = std::fs::read_to_string(tmp.path().join("yr_tstat.txt")).expect("yr_tstat.txt");
    let yr_ci = std::fs::read_to_string(tmp.path().join("yr_ci.txt")).expect("yr_ci.txt");
    let yr_pval = std::fs::read_to_string(tmp.path().join("yr_pval.txt")).expect("yr_pval.txt");
    let yr_sse = std::fs::read_to_string(tmp.path().join("yr_sse.txt")).expect("yr_sse.txt");
    let yr_store_t =
        std::fs::read_to_string(tmp.path().join("yr_store_t.txt")).expect("yr_store_t.txt");
    let yr_rob_t = std::fs::read_to_string(tmp.path().join("yr_rob_t.txt")).expect("yr_rob_t.txt");
    let yr_cl_t = std::fs::read_to_string(tmp.path().join("yr_cl_t.txt")).expect("yr_cl_t.txt");

    assert!(
        yr_def.contains("z\t-0.0762*\n\t(0.0402)"),
        "yr_def:\n{yr_def}"
    );
    assert!(
        yr_tstat.contains("x\t0.191***\n\t(4.682)"),
        "yr_tstat x:\n{yr_tstat}"
    );
    assert!(
        yr_tstat.contains("z\t-0.0762**\n\t(-2.344)"),
        "yr_tstat z:\n{yr_tstat}"
    );
    assert!(
        yr_tstat.contains("d\t0.0595\n\t(1.182)"),
        "yr_tstat d:\n{yr_tstat}"
    );
    assert!(
        yr_ci.contains("z\t-0.0762**\n\t(-0.140 - -0.0125)"),
        "yr_ci z:\n{yr_ci}"
    );
    assert!(
        yr_pval.contains("z\t-0.0762**\n\t(0.0191)"),
        "yr_pval z:\n{yr_pval}"
    );
    assert!(
        yr_sse.contains("z\t-0.0762**\n\t(0.0325)"),
        "yr_sse z:\n{yr_sse}"
    );
    assert!(
        yr_store_t.contains("z\t-0.0762**\n\t(-2.344)"),
        "yr_store_t z:\n{yr_store_t}"
    );
    assert!(
        yr_rob_t.contains("x\t0.191***\n\t(5.075)"),
        "yr_rob_t x:\n{yr_rob_t}"
    );
    assert!(
        yr_rob_t.contains("z\t-0.0762**\n\t(-2.391)"),
        "yr_rob_t z:\n{yr_rob_t}"
    );
    assert!(
        yr_cl_t.contains("d\t0.0556\n\t(1.182)"),
        "yr_cl_t d:\n{yr_cl_t}"
    );
}
