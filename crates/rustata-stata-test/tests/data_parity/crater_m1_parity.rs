//! Clean-room synthetic differential parity tests for Crater M1 Dev hardening:
//! date/time literals (`d`, `td`, `w`, `tw`, `m`, `tm`, `q`, `tq`, `h`, `th`, `y`, `tc`, `tC`),
//! `tin()` / `twithin()`, statistical & string functions, `recode` / `label define` / `egen r*` /
//! option abbreviations, `#delimit` / comments / braces, ado utilities (`_on_colon_parse`,
//! `_getfilename`, `est_expand`), `iis` / `tis` / `xtset` frequency options, and `tabstat`
//! quantiles.

use rustata_stata_test::{DiffCase, GoldenStore, run_case_from_env, scalar_key};

use crate::common::{counted, script_scalars};

#[test]
fn crater_m1_date_literals_and_tin_twithin() {
    let script = r#"
clear all
set obs 8
gen int qdate = tq(2000q1) + _n - 1
format qdate %tq
tsset qdate

scalar lit_d = d(03jan2020)
scalar lit_td = td(15mar1999)
scalar lit_w = w(2020w5)
scalar lit_tw = tw(1999w12)
scalar lit_m = m(2020m3)
scalar lit_tm = tm(1985m11)
scalar lit_q = q(2020q2)
scalar lit_tq = tq(1990q4)
scalar lit_h = h(2020h1)
scalar lit_th = th(2005h2)
scalar lit_y = y(2020)
scalar lit_tc = tc(01jan2020 12:30:15)
scalar lit_tC_before = tC(01jan2015 00:00:00)
scalar lit_tC_after = tC(01jan2017 00:00:00)
scalar lit_tC_diff = lit_tC_after - lit_tC_before
scalar lit_tC_leap = tC(01jan2017 00:00:00) - tc(01jan2017 00:00:00)

gen byte in_both = tin(2000q2, 2001q1)
gen byte in_left_open = tin(, 2000q3)
gen byte in_right_open = tin(2001q2, )
gen byte within_both = twithin(2000q2, 2001q1)
gen byte within_left = twithin(, 2000q3)
gen byte within_right = twithin(2001q2, )

* Reject format mismatch (daily bound on %tq) and nested function call in tin()
capture gen byte bad_tin_fmt = tin(01jan2000, 01jan2001)
scalar rc_tin_fmt = _rc
capture gen byte bad_tin_nested = tin(tq(2000q2), tq(2000q3))
scalar rc_tin_nested = _rc

* Leap-second-aware %tC clock bounds in tin() / twithin()
gen double tclock = tC(31dec2016 23:59:58) + (_n - 1) * 1000
format tclock %tC
tsset tclock
gen byte tc_in = tin(01jan2017 00:00:00, 01jan2017 00:00:04)
gen byte tc_within = twithin(01jan2017 00:00:00, 01jan2017 00:00:04)

* Unset tsset -> r(101)
tsset, clear
capture gen byte bad_tin_unset = tin(1, 2)
scalar rc_tin_unset = _rc

* @OBSERVE
"#;

    let case = DiffCase::new("crater_m1_date_literals_and_tin_twithin", script)
        .require_scalars(counted(19, script_scalars(script)))
        .compare_dataset(true)
        .tolerances(1e-9, 1e-9);

    run_case_from_env(&case, &GoldenStore::workspace_default())
        .expect("M1 date literals and tin/twithin must match Stata/SE 19.5");
}

#[test]
fn crater_m1_stat_and_string_functions() {
    let script = r#"
clear all
set obs 4
gen double x = _n * 0.5

scalar s_F = F(3, 12, 2.5)
scalar s_Fden = Fden(3, 12, 2.5)
scalar s_Fden_big = Fden(200, 200, 1)
scalar s_Fden_0_2 = Fden(2, 12, 0)
scalar s_Fden_0_1 = Fden(1, 12, 0)
scalar s_Fden_0_3 = Fden(3, 12, 0)
scalar s_invF = invF(3, 12, 0.95)
scalar s_invF_big = invF(1, 1e8, 0.95)
scalar s_invFtail = invFtail(3, 12, 0.05)
scalar s_invFtail_ext = invFtail(2, 10, 1e-20)
scalar s_invFtail_1_5e5 = invFtail(1, 5e5, 0.05)
scalar s_invFtail_1_3e6 = invFtail(1, 3e6, 0.05)
scalar s_invFtail_1_1e7 = invFtail(1, 1e7, 0.05)
scalar s_invFtail_1_1e8 = invFtail(1, 1e8, 0.05)
scalar s_invFtail_3_2e7 = invFtail(3, 2e7, 0.1)
scalar s_invFtail_1e7_5 = invFtail(1e7, 5, 0.05)
scalar s_invFtail_1e8_5 = invFtail(1e8, 5, 0.05)
scalar s_invFtail_both = invFtail(1e7, 1e7, 0.05)
scalar s_invFtail_50k_1e5 = invFtail(50000, 1e5, 0.05)
scalar s_invFtail_5_1e5 = invFtail(5, 1e5, 1e-100)
scalar s_invFtail_1e5_5 = invFtail(1e5, 5, 1e-100)
scalar s_invFtail_20_40 = invFtail(20, 40, 1e-200)
scalar s_invFtail_3_3 = invFtail(3, 3, 1e-300)
scalar s_invFtail_8_8 = invFtail(8, 8, 1e-250)
scalar s_invFtail_3_10 = invFtail(3, 10, 1e-100)
scalar s_invFtail_2_2 = invFtail(2, 2, 1e-200)
scalar s_invFtail_1e6_2 = invFtail(1e6, 2, 1.1e-8)
scalar s_invFtail_1e5_2 = invFtail(1e5, 2, 1e-7)
scalar s_invF_2_1e9 = invF(2, 1e9, 0.05)
scalar s_invFtail_1e12_2 = invFtail(1e12, 2, 1e-5)
scalar s_invchi2 = invchi2(5, 0.95)
scalar s_invchi2_1_20 = invchi2(1, 1e-20)
scalar s_invchi2_5_100 = invchi2(5, 1e-100)
scalar s_invchi2tail = invchi2tail(5, 0.05)
scalar s_invchi2tail_ext2 = invchi2tail(2, 1e-20)
scalar s_invchi2tail_ext10 = invchi2tail(10, 1e-12)
scalar s_invchi2tail_1_100 = invchi2tail(1, 1e-100)
scalar s_invchi2tail_5_300 = invchi2tail(5, 1e-300)
scalar s_invt = invt(10, 0.975)
scalar s_invt_lo = invt(10, 0.025)
scalar s_invt_1e8 = invt(1e8, 0.025)
scalar s_invttail_ext = invttail(10, 1e-12)
scalar s_invttail_1_20 = invttail(1, 1e-20)
scalar s_invttail_2_300 = invttail(2, 1e-300)
scalar s_invttail_5_300 = invttail(5, 1e-300)
scalar s_invttail_1e7 = invttail(1e7, 0.025)
scalar s_invttail_1e8 = invttail(1e8, 0.025)

gen double g_F = F(2, 10, x)
gen double g_Fden = Fden(2, 10, x)
gen str32 u_esc = ustrunescape("hello\u0020world\u0021")
gen str32 u_hex = ustrunescape("A\x42C")

* @OBSERVE
"#;

    let case = DiffCase::new("crater_m1_stat_and_string_functions", script)
        .require_scalars(counted(47, script_scalars(script)))
        .compare_dataset(true)
        .tolerances(1e-8, 1e-7);

    run_case_from_env(&case, &GoldenStore::workspace_default())
        .expect("M1 statistical and string functions must match Stata/SE 19.5");
}

#[test]
fn crater_m1_recode_label_egen_and_options() {
    let script = r#"
clear all
set obs 10
gen double x = _n - 2
replace x = . in 9
replace x = .b in 10
gen double y = mod(_n, 3) + 1
gen double z = .
replace z = _n * 2 if _n <= 5
gen str4 s = string(_n)

* Unparenthesized recode, min/max, extended missing range, g() abbreviation
recode x -1=100 0/2=200 3 4=300 .=900 .a/.z=950 else=400, g(rx1)
recode x min/0=1 1/max=2 *=9, g(rx2)
recode x missing=0 nonmissing=1, g(rx3)
capture recode x y 1=10
local rc_recode_v = _rc
capture recode rx* 1=9
local rc_recode_wild_v = _rc

* label define with code adjacent to quote
label define lb_adj 1"single_never" 2"<750" 3"high"
label values y lb_adj
decode y, g(y_dec)
encode s, g(s_enc)
destring s, g(s_num)
tostring y, g(y_str)
duplicates tag y, g(y_dup)
tabulate y, g(y_tab)
tabulate y y_dup, r co nof
xtile qx = x, n(4)

* move var1 var2 (both backward and forward moves!)
move z x
move z y

* summarize sep()
summarize x, sep(0)
local sum_mean_v = r(mean)

* Legacy egen r* aliases
egen e_rmiss = rmiss(x y z)
egen e_robs = robs(x y z)
egen e_rmean = rmean(x y z)
egen e_rsum = rsum(x y z)
egen e_rmin = rmin(x y z)
egen e_rmax = rmax(x y z)
egen e_rsd = rsd(x y z)
egen e_rfirst = rfirst(z x y)
egen e_rlast = rlast(x y z)

* Save and reload via `u` abbreviation and `clear *`
save m1_tmp_data, replace
clear *
scalar n_after_clear = _N
u m1_tmp_data, clear
scalar n_after_u = _N
scalar sum_mean = `sum_mean_v'
scalar rc_recode_multivar = `rc_recode_v'
scalar rc_recode_wild = `rc_recode_wild_v'

* @OBSERVE
"#;

    let case = DiffCase::new("crater_m1_recode_label_egen_and_options", script)
        .require_scalars(counted(5, script_scalars(script)))
        .compare_dataset(true)
        .tolerances(1e-8, 1e-7);

    run_case_from_env(&case, &GoldenStore::workspace_default()).expect(
        "M1 recode, label define, egen r*, and option abbreviations must match Stata/SE 19.5",
    );
}

#[test]
fn crater_m1_delimit_comments_and_braces() {
    let script = r#"
clear all
set obs 1

* Test set mat abbreviation
set mat 800
query memory
scalar s_matsize = r(matsize)

* #delim / # delimit / #d + comments + multi-line * comment + quoted ; in * comment + same-line #delimit cr
#delim ; // trailing comment
local a = 10;
* multi-line star comment
  spanning two lines;
* note "a;b" more;
* don't break;
local b = 20; #delimit cr
local c = `a' + `b'

# delimit ;
local d = 5;
#d cr
local e = `c' + `d'

capture #DELIMIT ;
scalar rc_upper_delim = _rc

* Braced global inside if block header with trailing comment
global g_flag = 1
local g_hit = 0
if ${g_flag} == 1 { // trailing comment
    local g_hit = 9
}

* Star comment with /// continues onto next line (so `if 1 {` is commented out!)
local star_cont = 1
* comment continuing ///
if 1 {
local star_cont = 2

/* inline block comment */ * star comment after block comment

* Trailing prefix on if / else blocks
local branch = 0
if 0 quietly {
    local branch = 1
}
else quietly {
    local branch = 2
}

local if_qui = 0
if 1 quietly {
    local if_qui = 7
}

* Single-line if whose command contains `{` must not open a block
local brace_str ""
if 1 local brace_str "a{"
local brace_len = strlen("`brace_str'")

* Nested macro call inside if block condition
local words "one two three"
local wc_hit = 0
if `: word count `words'' == 3 {
    local wc_hit = 1
}

scalar s_e = `e'
scalar s_g_hit = `g_hit'
scalar s_star_cont = `star_cont'
scalar s_branch = `branch'
scalar s_if_qui = `if_qui'
scalar s_brace_len = `brace_len'
scalar s_wc_hit = `wc_hit'

* @OBSERVE
"#;

    let case = DiffCase::new("crater_m1_delimit_comments_and_braces", script)
        .require_scalars(counted(9, script_scalars(script)))
        .compare_dataset(true)
        .tolerances(1e-8, 1e-7);

    run_case_from_env(&case, &GoldenStore::workspace_default())
        .expect("M1 #delimit, comment, and brace semantics must match Stata/SE 19.5");
}

#[test]
fn crater_m1_ado_utilities() {
    let script = r#"
clear all
set obs 20
gen double x = _n
gen double y = 1.5 + 2.0 * x + mod(_n, 3)

* _on_colon_parse
_on_colon_parse foo "a:b" (c:d) : bar : baz
gen str64 ocp_before = `"`s(before)'"' in 1
gen str64 ocp_after = `"`s(after)'"' in 1
capture _on_colon_parse no colon here
scalar rc_ocp_missing = _rc

* _getfilename
_getfilename "dir/sub/my_file.dta"
gen str64 gf1 = `"`r(filename)'"' in 1
_getfilename "C:\work\sub\table.tex"
gen str64 gf2 = `"`r(filename)'"' in 1
_getfilename "dir,1/file,2.csv"
gen str64 gf3 = `"`r(filename)'"' in 1
_getfilename ""
gen str64 gf4 = `"`r(filename)'"' in 1
capture _getfilename "dir/sub/"
scalar rc_gf_slash = _rc
capture _getfilename "a.dta" "b.dta"
scalar rc_gf_extra = _rc

* est_expand: insertion order, wildcards, active `.`, default(), min/max, errors
quietly regress y x
estimates store z_first
quietly regress y x if _n <= 15
estimates store a_second
quietly regress y x if _n <= 10
estimates store m_third

est_expand "*"
gen str64 ee_star = `"`r(names)'"' in 1
est_expand "_all"
gen str64 ee_all = `"`r(names)'"' in 1
est_expand "a* z*"
gen str64 ee_wild = `"`r(names)'"' in 1
est_expand "."
gen str64 ee_dot_stored = `"`r(names)'"' in 1
quietly regress y x if _n <= 12
est_expand "."
gen str64 ee_dot_active = `"`r(names)'"' in 1
est_expand "", default(a_second z_first)
gen str64 ee_default = `"`r(names)'"' in 1
est_expand "z_first z_first"
gen str64 ee_dup = `"`r(names)'"' in 1
estimates dir, estsystem
gen str64 ed_sys = `"`r(names)'"' in 1

* Inline `: subinstr ...' with all, word, count() and same-line `: copy' / `: length' overlay
local sub_src "a b a c"
local sub_cnt "999"
gen str64 sub_inline = `"`: subinstr local sub_src "a" "X", all count(local sub_cnt)'|`: copy local sub_cnt'|`: length local sub_cnt'"' in 1
scalar s_sub_cnt = `sub_cnt'

capture est_expand "z_first a_second", max(1)
scalar rc_ee_max = _rc
capture est_expand "z_first", min(2)
scalar rc_ee_min = _rc
capture est_expand "nosuch"
scalar rc_ee_nosuch = _rc

* _estimates hold ..., estsystem/estimates and unhold/drop/dir on stored estimates
_estimates hold h_sys, copy estsystem
_estimates dir
gen str64 udir_with_hold = `"`r(names)'"' in 1
_estimates dir, estimates
gen str64 udir_only_est = `"`r(names)'"' in 1
_estimates unhold h_sys
_estimates unhold a_second
gen str64 uhold_cmd = `"`e(cmd)'"' in 1
_estimates hold a_second, varname(_est_a_second) estimates
estimates dir
gen str64 edir_after_rehold = `"`r(names)'"' in 1
_estimates drop m_third
estimates dir
gen str64 edir_after_udrop = `"`r(names)'"' in 1

* Custom sample varname() collision safety & bare `<name>` sample var on `_estimates hold ..., estimates`
quietly regress y x if _n <= 14
gen double _est_m_cust = 42
_estimates hold m_cust, estimates varname(custom_samp)
_estimates unhold m_cust
count if e(sample)
scalar s_cust_samp_n = r(N)
scalar s_cust_guard_val = _est_m_cust[1]
capture confirm variable custom_samp
scalar rc_cust_dropped = _rc
drop _est_m_cust

quietly regress y x if _n <= 11
_estimates hold m_bare, estimates
capture confirm variable m_bare
scalar rc_bare_has_var = _rc
capture confirm variable _est_m_bare
scalar rc_bare_no_estvar = _rc
_estimates unhold m_bare
count if e(sample)
scalar s_bare_samp_n = r(N)
capture confirm variable m_bare
scalar rc_bare_dropped = _rc

* `_estimates hold ..., estimates restore` auto-unholds on program exit
program define _m1_hold_restore_est
    _estimates hold mr_prog, estimates restore
    quietly regress y x if _n <= 5
end
quietly regress y x if _n <= 9
_m1_hold_restore_est
count if e(sample)
scalar s_prog_restore_n = r(N)

* Temp-named `_estimates hold ..., estimates varname()` must not leak past program exit
program define _m1_temp_hold_est
    tempname th
    tempvar tv
    _estimates hold `th', copy estimates varname(`tv')
end
_m1_temp_hold_est
capture _m1_temp_hold_est
scalar rc_temp_hold_second = _rc

* Replacing a custom-sample slot with `estimates store` drops the superseded custom variable
quietly regress y x if _n <= 10
_estimates hold m_rep, estimates varname(custom_rep_v)
quietly regress y x if _n <= 16
estimates store m_rep
capture confirm variable custom_rep_v
scalar rc_rep_old_dropped = _rc
estimates drop m_rep

* Quoted matrix stripe extended macro functions (`: colnames/coleq/colfullnames ..., q`)
matrix MQ = (1, 2 \ 3, 4)
matrix colnames MQ = "a b" c
matrix coleq MQ = "eq 1" eq2
local mq_cn : colnames MQ, q
local mq_ce : coleq MQ, q
local mq_cf : colfullnames MQ, q
gen str64 mq_cn_s = `"`mq_cn'"' in 1
gen str64 mq_ce_s = `"`mq_ce'"' in 1
gen str64 mq_cf_s = `"`mq_cf'"' in 1

* mat_capp / mat_rapp with miss(), cons, ts, and equations
matrix MC1 = (1 \ 2 \ 3)
matrix rownames MC1 = eq1:x1 eq1:_cons eq2:z1
matrix colnames MC1 = m1
matrix MC2 = (4 \ 5 \ 6)
matrix rownames MC2 = eq1:x2 eq1:_cons eq3:w1
matrix colnames MC2 = m2
mat_capp MC_out : MC1 MC2, miss(.) cons
matrix MC1T = MC1'
matrix MC2T = MC2'
mat_rapp MR_out : MC1T MC2T, miss(0) cons

* nobreak / break block prefixes
local nb_val = 0
nobreak {
    break {
        local nb_val = 42
    }
}
scalar s_nb_val = `nb_val'

* syntax option with whitespace before `(`
program define _m1_space_opt, rclass
    syntax [, EStimates (string) ]
    return local got `"`estimates'"'
end
_m1_space_opt, estimates(hello)
gen str32 syn_space = `"`r(got)'"' in 1

estimates clear
ereturn clear
capture est_expand "."
scalar rc_ee_noest = _rc
capture est_expand "*"
scalar rc_ee_nostored = _rc
capture est_expand ""
scalar rc_ee_empty = _rc

* @OBSERVE
"#;

    let case = DiffCase::new("crater_m1_ado_utilities", script)
        .require_scalars(counted(21, script_scalars(script)))
        .require_matrices(["MC_out", "MR_out"])
        .compare_dataset(true)
        .tolerances(1e-8, 1e-7);

    run_case_from_env(&case, &GoldenStore::workspace_default()).expect(
        "M1 ado utilities (_on_colon_parse, _getfilename, est_expand) must match Stata/SE 19.5",
    );
}

#[test]
fn crater_m1_panel_and_tabstat() {
    let script = r#"
clear all
set obs 20
gen int id = ceil(_n / 4)
gen int yr = 2000 + mod(_n - 1, 4)
gen double val = _n * 1.5 + mod(_n * 7, 5)
gen byte grp = mod(_n, 2)

* iis / tis legacy panel commands
iis id
tis yr
gen str32 iis_c = `"`: char _dta[iis]'"' in 1
gen str32 tis_c = `"`: char _dta[tis]'"' in 1
quietly xtreg val grp, fe
xtset
gen str32 pvar1 = `"`r(panelvar)'"' in 1
gen str32 tvar1 = `"`r(timevar)'"' in 1
iis, clear
tis, clear

* xtset with frequency & format options + reject bare `xtset, noquery`
xtset id yr, yearly noquery
gen str32 unit_y = `"`r(unit)'"' in 1
capture xtset, noquery
scalar rc_xtset_noquery = _rc
capture tsset, noquery
scalar rc_tsset_noquery = _rc
gen str32 ts_nq_tvar = `"`r(timevar)'"' in 1
gen str32 ts_nq_pvar = `"`r(panelvar)'"' in 1
xtset id yr, quarterly
gen str32 unit_q = `"`r(unit)'"' in 1
xtset id yr, monthly
gen str32 unit_m = `"`r(unit)'"' in 1

* tabstat quantiles, q, iqr, semean, skewness, kurtosis, cv, long, nototal, casewise, r/ra
gen double val2 = val * 2
replace val2 = . if mod(_n, 4) == 0
tabstat val, stat(n mean sd semean p1 p5 p10 p25 p50 p75 p90 p95 p99 iqr skewness kurtosis cv r) save
matrix M_all = r(StatTotal)
tabstat val, stat(ra) save
matrix M_ra = r(StatTotal)
tabstat val, stat(q median) by(grp) long nototal save
matrix M_g1 = r(Stat1)
matrix M_g2 = r(Stat2)
tabstat val val2, stat(n mean r) casewise save
matrix M_cw = r(StatTotal)
tabstat val val2, stat(n mean) by(grp) casewise save
matrix M_cw_g1 = r(Stat1)
matrix M_cw_g2 = r(Stat2)

* @OBSERVE
"#;

    let case = DiffCase::new("crater_m1_panel_and_tabstat", script)
        .require_scalars([
            scalar_key::scalar("rc_xtset_noquery"),
            scalar_key::scalar("rc_tsset_noquery"),
        ])
        .require_matrices([
            "M_all", "M_ra", "M_g1", "M_g2", "M_cw", "M_cw_g1", "M_cw_g2",
        ])
        .compare_dataset(true)
        .tolerances(1e-8, 1e-7);

    run_case_from_env(&case, &GoldenStore::workspace_default()).expect(
        "M1 iis/tis, xtset frequency options, and tabstat quantiles must match Stata/SE 19.5",
    );
}
