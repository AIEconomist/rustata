//! Clean-room synthetic differential parity tests for Crater M3a data/language/runtime hardening:
//! `xpose` (with `varname`, `promote`, round-trip), `egen seq()` (`from()`, `to()`,
//! `block()`, `by:`, `if`), `frame` / `frlink` / `frget` / `c(frame)` / `c(frames)`, `fvset base`,
//! `summarize i.g`, `xi` continuous interaction 5-char stub naming (`_It2Xinter_1`), `bysort: ttest`
//! with empty by-group (`r(2000)` tolerance), `comb()`, legacy `invchi()`, `r(Stat1)` 1x1 matrix
//! unboxing, `infile` dictionary, `import delimited` overlapping `stringcols`/`numericcols`,
//! `levelsof, l()`, `file w`/`r`, and `_crcslbl`.

use rustata_stata_test::{DiffCase, GoldenStore, run_case_from_env, scalar_key};

#[test]
fn crater_m3a_xpose_egen_seq_frames_fvset_xi_and_runtime() {
    let script = r#"
clear all
set obs 12
gen int g = cond(_n <= 6, 1, 2)
gen double a = _n + 0.25
gen int b = _n * 10

* egen seq() with from/to/block/by/if
egen s1 = seq()
egen s2 = seq(), from(2) to(4)
bysort g: egen s3 = seq(), from(3) to(1)
bysort g: egen s4 = seq() if _n != 3, from(1) to(2) block(2)
summarize s1
scalar seq1_sum = r(sum)
summarize s2
scalar seq2_sum = r(sum)
summarize s3
scalar seq3_sum = r(sum)
summarize s4
scalar seq4_N = r(N)
scalar seq4_sum = r(sum)

* comb() and legacy invchi() (under version 6)
scalar fn_comb = comb(10, 3)
version 6: scalar fn_invchi = invchi(5, 0.05)

* r(Stat1) 1x1 matrix unboxing via tabstat
tabstat a, by(g) save
matrix M = J(2, 1, .)
matrix M[1, 1] = r(Stat1)
matrix M[2, 1] = r(Stat2)

* summarize i.g and fvset base
gen double y = 1.0 + 2.0 * (g == 2) + 0.5 * a
fvset base 2 g
quietly regress y i.g a
matrix fv_b = e(b)
fvset base default g
summarize i.g
scalar sum_ig_N = r(N)

* xi continuous interaction 5-char stub naming
gen int t2 = mod(_n, 2)
gen double inter = _n * 0.5
xi: quietly regress y i.t2*inter
confirm variable _It2Xinter_1
scalar rc_xi_5char = _rc
matrix xi_b = e(b)

* bysort: ttest with empty by-group (cit == 0 empty for tech == 1)
gen int tech = cond(_n <= 6, 1, 2)
gen byte cit = cond(tech == 1, 1, 0)
gen byte blame = mod(_n, 2)
bysort tech: ttest y if cit == 0, by(blame)
scalar bt_t = r(t)
scalar bt_N1 = r(N_1)
scalar bt_N2 = r(N_2)

* levelsof l() abbreviation, _crcslbl, file w/r abbreviations
label var a "Source Label"
gen double a_copy = a
_crcslbl a_copy a
gen str24 lbl_copy = "`: variable label a_copy'" in 1
levelsof g, l(g_lvls)
gen str16 g_lvls_s = "`g_lvls'" in 1
file open fh using "m3a_io.txt", write replace
file w fh "hello_m3a" _n
file close fh
file open fh using "m3a_io.txt", read
file r fh line1
file close fh
gen str16 f_read = "`line1'" in 1

* frames + frlink m:1 + frget + c(frame)/c(frames)
frame create lookup
frame change lookup
set obs 2
gen int g = _n
gen double rate = cond(g == 1, 1.5, 2.5)
label var rate "Group Rate"
frame change default
frlink m:1 g, frame(lookup)
frget rate, from(lookup)
summarize rate
scalar fr_mean = r(mean)
gen str16 cur_fr = "`c(frame)'" in 1

* xpose, clear varname promote + round-trip
preserve
keep in 1/3
keep a b
xpose, clear varname promote
scalar xp1_N = _N
scalar xp1_k = c(k)
scalar xp1_v2_1 = v2[1]
scalar xp1_v3_2 = v3[2]
xpose, clear varname
scalar xp2_N = _N
scalar xp2_a2 = a[2]
scalar xp2_b3 = b[3]
restore

* infile with .dct dictionary
file open dh using "m3a_in.dct", write replace
file write dh "dictionary using m3a_in.raw {" _n
file write dh "    int id" _n
file write dh "    double val" _n
file write dh "}" _n
file close dh
file open rh using "m3a_in.raw", write replace
file write rh "1 10.5" _n "2 20.25" _n "3 30.75" _n
file close rh
preserve
infile using "m3a_in.dct", clear
scalar inf_N = _N
summarize val
scalar inf_sum = r(sum)
restore

* import delimited overlapping stringcols / numericcols
file open ch using "m3a_ov.csv", write replace
file write ch "k,v,s" _n "1,10,abc" _n "2,20,def" _n
file close ch
preserve
import delimited using "m3a_ov.csv", clear stringcols(1 2) numericcols(2)
summarize v
scalar imp_v_sum = r(sum)
restore

* @OBSERVE
"#;

    let case = DiffCase::new(
        "crater_m3a_xpose_egen_seq_frames_fvset_xi_and_runtime",
        script,
    )
    .require_scalars([
        scalar_key::scalar("seq1_sum"),
        scalar_key::scalar("seq2_sum"),
        scalar_key::scalar("seq3_sum"),
        scalar_key::scalar("seq4_N"),
        scalar_key::scalar("seq4_sum"),
        scalar_key::scalar("fn_comb"),
        scalar_key::scalar("fn_invchi"),
        scalar_key::scalar("sum_ig_N"),
        scalar_key::scalar("rc_xi_5char"),
        scalar_key::scalar("bt_t"),
        scalar_key::scalar("bt_N1"),
        scalar_key::scalar("bt_N2"),
        scalar_key::scalar("fr_mean"),
        scalar_key::scalar("xp1_N"),
        scalar_key::scalar("xp1_k"),
        scalar_key::scalar("xp1_v2_1"),
        scalar_key::scalar("xp1_v3_2"),
        scalar_key::scalar("xp2_N"),
        scalar_key::scalar("xp2_a2"),
        scalar_key::scalar("xp2_b3"),
        scalar_key::scalar("inf_N"),
        scalar_key::scalar("inf_sum"),
        scalar_key::scalar("imp_v_sum"),
    ])
    .require_matrices(["M", "fv_b", "xi_b"])
    .tolerances(1e-5, 1e-4);

    run_case_from_env(&case, &GoldenStore::workspace_default())
        .expect("M3a data/runtime parity must match StataNow/SE 19.5");
}

#[test]
fn crater_m3a_r2_clobber_guards_and_file_safety() {
    let script = r#"
clear all
set obs 36
gen double x = mod(7 * _n, 11) * 0.3 - 1.2
gen double z = cos(_n * 0.4)
gen double y = 1.0 + 1.5 * x - 0.8 * z + sin(_n * 0.7)
gen double stt = 1 + mod(_n, 12)
gen byte fail = mod(_n, 3) != 0
gen int grp = mod(_n, 2) + 1

* Create sentinel files containing ORIGINAL (literal paths for static clean-room checks)
file open fh using "guard_av.gph", write replace
file write fh "ORIGINAL" _n
file close fh
file open fh using "guard_avs.gph", write replace
file write fh "ORIGINAL" _n
file close fh
file open fh using "guard_sg.gph", write replace
file write fh "ORIGINAL" _n
file close fh
file open fh using "guard_sl.dta", write replace
file write fh "ORIGINAL" _n
file close fh
file open fh using "guard_sl2.dta", write replace
file write fh "ORIGINAL" _n
file close fh
file open fh using "guard_sc.dta", write replace
file write fh "ORIGINAL" _n
file close fh
file open fh using "guard_out.pdf", write replace
file write fh "ORIGINAL" _n
file close fh
file open fh using "guard_tab0", write replace
file write fh "ORIGINAL" _n
file close fh
file open fh using "guard_est.csv", write replace
file write fh "ORIGINAL" _n
file close fh
file open fh using "guard_fo.txt", write replace
file write fh "ORIGINAL" _n
file close fh
file open fh using "guard_in.smcl", write replace
file write fh "{smcl}" _n "hello world" _n
file close fh

* 1. stepwise must validate estimator BEFORE executing inner command (`drop x z`)
capture stepwise, pr(.2): drop x z
scalar rc_sw_drop = _rc
capture confirm variable x
scalar rc_x_still = _rc
capture confirm variable z
scalar rc_z_still = _rc

* 2. saving(..., noreplace) / outfile(..., noreplace) / bogus suboptions must preserve files
quietly regress y x z
capture avplot x, saving("guard_av.gph", noreplace)
scalar rc_av_norep = _rc
capture avplots, saving("guard_avs.gph", noreplace)
scalar rc_avs_norep = _rc

stset stt, failure(fail)
capture sts graph, saving("guard_sg.gph", noreplace)
scalar rc_sg_norep = _rc
capture sts list, saving("guard_sl.dta", noreplace)
scalar rc_sl_norep = _rc
capture sts list, saving("guard_sl2.dta", replace bogus)
scalar rc_sl_bogus = _rc

quietly stcox x
capture stcurve, survival outfile("guard_sc.dta", noreplace)
scalar rc_sc_norep = _rc
capture stcurve
scalar rc_sc_bare = _rc

* 3. translate invalid/duplicate options must fail before touching destination
capture translate "guard_in.smcl" "guard_out.pdf", replace linesize(bad)
scalar rc_tr_lsbad = _rc
capture translate "guard_in.smcl" "guard_out.pdf", replace replace
scalar rc_tr_duprep = _rc
capture translate "guard_in.smcl" "guard_out.pdf", replace translator
scalar rc_tr_bare = _rc

* 4. esttab extensionless tex writes guard_tab0.tex and preserves guard_tab0;
*    duplicate / conflicting options fail with r(198) and preserve guard_est.csv
quietly regress y x z
esttab using "guard_tab0", replace tex se
capture confirm file "guard_tab0.tex"
scalar rc_tab0_tex = _rc
capture esttab using "guard_est.csv", replace onecell onecell
scalar rc_est_dupon = _rc
capture esttab using "guard_est.csv", replace cells("b") cells("se")
scalar rc_est_dupcl = _rc
capture esttab using "guard_est.csv", replace csv tex
scalar rc_est_conf = _rc

* 5. file open duplicate/conflicting options fail with r(198) and preserve file
capture file open fh using "guard_fo.txt", write replace binary text
scalar rc_fo_conf = _rc
capture file open fh using "guard_fo.txt", write replace replace
scalar rc_fo_dup = _rc

* 6. graph combine with quoted name resolves disk file only (not memory graph)
quietly twoway scatter y x, name(memonly, replace) nodraw
capture graph combine "memonly"
scalar rc_gc_quoted = _rc

* Verify EVERY sentinel file still begins with ORIGINAL
scalar intact_cnt = 0
foreach fn in guard_av.gph guard_avs.gph guard_sg.gph guard_sl.dta guard_sl2.dta guard_sc.dta guard_out.pdf guard_tab0 guard_est.csv guard_fo.txt {
    file open fh using "`fn'", read
    file read fh line
    file close fh
    if "`line'" == "ORIGINAL" {
        scalar intact_cnt = intact_cnt + 1
    }
}

* @OBSERVE
"#;

    let case = DiffCase::new("crater_m3a_r2_clobber_guards_and_file_safety", script)
        .require_addons(["estout"])
        .require_scalars([
            scalar_key::scalar("rc_sw_drop"),
            scalar_key::scalar("rc_x_still"),
            scalar_key::scalar("rc_z_still"),
            scalar_key::scalar("rc_av_norep"),
            scalar_key::scalar("rc_avs_norep"),
            scalar_key::scalar("rc_sg_norep"),
            scalar_key::scalar("rc_sl_norep"),
            scalar_key::scalar("rc_sl_bogus"),
            scalar_key::scalar("rc_sc_norep"),
            scalar_key::scalar("rc_sc_bare"),
            scalar_key::scalar("rc_tr_lsbad"),
            scalar_key::scalar("rc_tr_duprep"),
            scalar_key::scalar("rc_tr_bare"),
            scalar_key::scalar("rc_tab0_tex"),
            scalar_key::scalar("rc_est_dupon"),
            scalar_key::scalar("rc_est_dupcl"),
            scalar_key::scalar("rc_est_conf"),
            scalar_key::scalar("rc_fo_conf"),
            scalar_key::scalar("rc_fo_dup"),
            scalar_key::scalar("rc_gc_quoted"),
            scalar_key::scalar("intact_cnt"),
        ])
        .tolerances(1e-6, 1e-5);

    run_case_from_env(&case, &GoldenStore::workspace_default())
        .expect("M3a R2 clobber guards and file safety must match StataNow/SE 19.5");
}

#[test]
fn crater_m3a_r2_frlink_infile_table_collect_seq_and_bysort() {
    let script = r#"
clear all

* 1. frlink / frget: missing keys match (. vs .a), type mismatch r(459), live lookup after
*    target re-sort & non-key edit, spaces around `=`, exclude(), and r(459) on target drop
set obs 5
gen int id = _n
replace id = . in 4
replace id = .a in 5
gen str4 sid = string(_n)

frame create lk
frame lk {
    set obs 6
    gen int id = _n
    replace id = . in 4
    replace id = .a in 5
    replace id = 99 in 6
    gen double val = 10 * _n
    gen double extra = 100 * _n
}
capture frlink m:1 sid, frame(lk id)
scalar fr_type_rc = _rc

frlink m:1 id, frame(lk)
frame lk: gsort -id
frame lk: replace val = val + 500
frget newv = val, from(lk)
scalar fr_v1 = newv[1]
scalar fr_v2 = newv[2]
scalar fr_v4_dot = newv[4]
scalar fr_v5_dota = newv[5]

* Drop unmatched row (id==99) from target -> frget must fail with r(459)
frame lk: drop if id == 99
capture frget ex2 = extra, from(lk)
scalar fr_drop_rc = _rc

* 2. egen seq() default to = _N (upward wrap, downward wrap, by())
clear
set obs 12
gen int g = cond(_n <= 6, 1, 2)
egen s_up = seq(), from(4)
egen s_dn = seq(), from(15)
egen s_by = seq(), from(3) by(g)
summarize s_up
scalar seq_up_sum = r(sum)
scalar seq_up_last = s_up[12]
summarize s_dn
scalar seq_dn_sum = r(sum)
scalar seq_dn_last = s_dn[12]
summarize s_by
scalar seq_by_sum = r(sum)

* 3. bysort: ttest with empty trailing group clears r()
gen double yy = sin(_n * 0.7) + 0.5 * g
gen byte hh = mod(_n, 2)
bysort g: ttest yy if g == 1, by(hh)
scalar bt_empty_t = r(t)
scalar bt_empty_N1 = r(N_1)

* 4. infile dictionary: _firstline(2), %4.2f implied decimals, unquoted label, `if`, _lines/_line, multi-var line
file open fh using "r2_fw.txt", write replace
file write fh "HEADER_TO_SKIP" _n
file write fh "011234" _n
file write fh "025678" _n
file write fh "039012" _n
file close fh
file open fh using "r2_fw.dct", write replace
file write fh `"infile dictionary using "r2_fw.txt" {"' _n
file write fh "_firstline(2)" _n
file write fh `"int id %2f "ID Label""' _n
file write fh `"double val %4.2f "Val Label""' _n
file write fh "}" _n
file close fh
infile using "r2_fw.dct" if id >= 2, clear
scalar inf_fw_N = _N
scalar inf_fw_id1 = id[1]
scalar inf_fw_v1 = val[1]
scalar inf_fw_v2 = val[2]
local vlbl : variable label val
scalar inf_lbl_ok = ("`vlbl'" == "Val Label")

file open fh using "r2_ml.txt", write replace
file write fh "1 10" _n "100 200" _n "2 20" _n "300 400" _n
file close fh
file open fh using "r2_ml.dct", write replace
file write fh `"infile dictionary using "r2_ml.txt" {"' _n
file write fh "_lines(2)" _n "_line(1)" _n "int a int b" _n "_line(2)" _n "int c int d" _n "}" _n
file close fh
infile using "r2_ml.dct", clear
scalar inf_ml_N = _N
scalar inf_ml_c2 = c[2]
scalar inf_ml_d2 = d[2]

file open fh using "r2_free.txt", write replace
file write fh `"1, "alpha beta", 15"' _n
file write fh `"2, "gamma""' _n
file close fh
infile id str12 nm x using "r2_free.txt", clear
scalar inf_fr_N = _N
scalar inf_fr_x1 = x[1]
scalar inf_fr_x2_miss = missing(x[2])
scalar inf_fr_nm1_ok = (nm[1] == "alpha beta")

* 5. table weights & stats + collect export format checks
clear
input g y w
1 10 2
1 20 6
2 30 1
2 40 3
end
table g [aw=w], statistic(mean y) statistic(sd y) statistic(semean y) statistic(variance y) statistic(cv y) statistic(percent) statistic(total y)
capture table g, statistic(bogus y)
scalar tab_bogus_rc = _rc
table g [fw=w], statistic(mean y) statistic(total y) statistic(percent)
table g
capture collect export "r2_col.csv", replace
scalar col_csv_rc = _rc
collect export "r2_col.html", replace
capture confirm file "r2_col.html"
scalar col_html_rc = _rc
collect export "r2_col.xlsx", replace
capture confirm file "r2_col.xlsx"
scalar col_xlsx_rc = _rc

* @OBSERVE
"#;

    let case = DiffCase::new(
        "crater_m3a_r2_frlink_infile_table_collect_seq_and_bysort",
        script,
    )
    .require_scalars([
        scalar_key::scalar("fr_type_rc"),
        scalar_key::scalar("fr_v1"),
        scalar_key::scalar("fr_v2"),
        scalar_key::scalar("fr_v4_dot"),
        scalar_key::scalar("fr_v5_dota"),
        scalar_key::scalar("fr_drop_rc"),
        scalar_key::scalar("seq_up_sum"),
        scalar_key::scalar("seq_up_last"),
        scalar_key::scalar("seq_dn_sum"),
        scalar_key::scalar("seq_dn_last"),
        scalar_key::scalar("seq_by_sum"),
        scalar_key::scalar("bt_empty_t"),
        scalar_key::scalar("bt_empty_N1"),
        scalar_key::scalar("inf_fw_N"),
        scalar_key::scalar("inf_fw_id1"),
        scalar_key::scalar("inf_fw_v1"),
        scalar_key::scalar("inf_fw_v2"),
        scalar_key::scalar("inf_lbl_ok"),
        scalar_key::scalar("inf_ml_N"),
        scalar_key::scalar("inf_ml_c2"),
        scalar_key::scalar("inf_ml_d2"),
        scalar_key::scalar("inf_fr_N"),
        scalar_key::scalar("inf_fr_x1"),
        scalar_key::scalar("inf_fr_x2_miss"),
        scalar_key::scalar("inf_fr_nm1_ok"),
        scalar_key::scalar("tab_bogus_rc"),
        scalar_key::scalar("col_csv_rc"),
        scalar_key::scalar("col_html_rc"),
        scalar_key::scalar("col_xlsx_rc"),
    ])
    .tolerances(1e-6, 1e-5);

    run_case_from_env(&case, &GoldenStore::workspace_default())
        .expect("M3a R2 frlink/infile/table/collect/seq/bysort must match StataNow/SE 19.5");
}

#[test]
fn crater_m3a_r3_file_safety_frlink_infile_and_collect_parity() {
    let script = r#"
clear all
set obs 40
gen double x = sin(_n * 0.43)
gen double z = cos(_n * 0.71)
gen double y = 1.0 + 2.0 * x + 0.8 * z + sin(_n * 0.91)
gen int g = mod(_n, 2) + 1
gen double dur = 1 + mod(_n, 10)
gen byte fail = mod(_n, 3) != 0

* Sentinel files (literal paths for static clean-room checks)
file open fh using "r3_src.smcl", write replace
file write fh "{smcl}" _n "hello" _n
file close fh
file open fh using "r3_e1.tex", write replace
file write fh "ORIGINAL" _n
file close fh
file open fh using "r3_e2.csv", write replace
file write fh "ORIGINAL" _n
file close fh
file open fh using "r3_e3.tex", write replace
file write fh "ORIGINAL" _n
file close fh
file open fh using "r3_stex", write replace
file write fh "ORIGINAL" _n
file close fh
file open fh using "r3_stex.tex", write replace
file write fh "ORIGINAL" _n
file close fh
file open fh using "r3_pdf.pdf", write replace
file write fh "ORIGINAL" _n
file close fh
file open fh using "r3_av.gph", write replace
file write fh "ORIGINAL" _n
file close fh
file open fh using "r3_sg.gph", write replace
file write fh "ORIGINAL" _n
file close fh
file open fh using "r3_sl.dta", write replace
file write fh "ORIGINAL" _n
file close fh
file open fh using "r3_sc.dta", write replace
file write fh "ORIGINAL" _n
file close fh
file open fh using "r3_col", write replace
file write fh "ORIGINAL" _n
file close fh
file open fh using "r3_col.xlsx", write replace
file write fh "ORIGINAL" _n
file close fh
file open fh using "r3_col_nm.xlsx", write replace
file write fh "ORIGINAL" _n
file close fh

* 1. esttab duplicate/conflicting/argument-bearing options fail with r(198); se t succeeds;
*    extensionless style(tex) writes .txt and preserves both extensionless and .tex files.
quietly regress y x z
capture esttab using "r3_e1.tex", replace plain plain
scalar rc_e_plain = _rc
capture esttab using "r3_e1.tex", replace se se
scalar rc_e_sese = _rc
capture esttab using "r3_e1.tex", replace label label
scalar rc_e_lbl = _rc
capture esttab using "r3_e1.tex", replace tex booktabs
scalar rc_e_tb = _rc
capture esttab using "r3_e1.tex", replace se ci
scalar rc_e_seci = _rc
capture esttab using "r3_e1.tex", replace b(3) b(2)
scalar rc_e_bb = _rc
capture esttab using "r3_e1.tex", replace nostar star
scalar rc_e_star = _rc
capture esttab using "r3_e1.tex", replace stats(N) stats(r2)
scalar rc_e_stat = _rc
capture esttab using "r3_e1.tex", replace title(a) title(b)
scalar rc_e_ttl = _rc
capture esttab using "r3_e1.tex", replace unknown
scalar rc_e_unk = _rc
capture esttab using "r3_e1.tex", replace(0)
scalar rc_e_rep0 = _rc
capture esttab using "r3_e2.csv", replace se ci
scalar rc_e_csv_seci = _rc
capture esttab using "r3_e2.csv", replace tex scsv
scalar rc_e_csv_scsv = _rc
capture esttab using "r3_set.tex", replace se t
scalar rc_e_set = _rc
esttab using "r3_stex", replace style(tex)
capture confirm file "r3_stex.txt"
scalar rc_stex_txt = _rc

* 2. translate PDF linesize() rejected with r(198), name() allowed
capture translate "r3_src.smcl" "r3_pdf.pdf", replace linesize(40)
scalar rc_tr_pdf40 = _rc
capture translate "r3_src.smcl" "r3_pdf.pdf", replace translator(smcl2pdf) linesize(200)
scalar rc_tr_pdf200 = _rc
capture translate "r3_src.smcl" "r3_pdf_ok.pdf", replace name(foo)
scalar rc_tr_pdfnm = _rc

* 3. avplot/avplots, sts graph, sts list, stcurve option & argument guards
capture avplot x, saving("r3_av.gph", replace) bogus
scalar rc_av_bog = _rc
capture avplot x, saving("r3_tmp.gph") saving("r3_av.gph", replace)
scalar rc_av_dup = _rc
capture avplots, saving("r3_av.gph", replace) bogus
scalar rc_avs_bog = _rc
capture avplots, saving("r3_tmp.gph") saving("r3_avs_ok.gph", replace)
scalar rc_avs_dup = _rc

stset dur, failure(fail)
capture sts graph, saving("r3_sg.gph", replace) bogus
scalar rc_sg_bog = _rc
capture sts graph, saving("r3_tmp.gph") saving("r3_sg.gph", replace)
scalar rc_sg_dup = _rc
capture sts graph, saving("r3_sg.gph", replace) failure cumhaz
scalar rc_sg_conf = _rc

capture sts list, saving("r3_tmp.dta") saving("r3_sl.dta", replace)
scalar rc_sl_dup = _rc
capture sts list, saving("r3_sl.dta", replace) at(nonsense)
scalar rc_sl_atbad = _rc

quietly stcox x
capture stcurve, survival outfile("r3_sc.dta", replace) bogus
scalar rc_sc_bog = _rc
capture stcurve, survival outfile("r3_sc.dta", replace) hazard
scalar rc_sc_conf = _rc
capture stcurve, survival outfile("r3_tmp.dta") outfile("r3_sc.dta", replace)
scalar rc_sc_dup = _rc
capture stcurve, survival outfile("r3_sc.dta", replace) at(x=bogus)
scalar rc_sc_atval = _rc
capture stcurve, survival outfile("r3_sc.dta", replace) at(abc=2)
scalar rc_sc_atvar = _rc
capture stcurve, survival outfile("r3_sc.dta", replace) range(bad)
scalar rc_sc_rng = _rc

* 4. collect export guards, extensionless as(xlsx), name(bogus) -> r(111), collect clear -> r(0)
table g
capture collect export "r3_col_opt.xlsx", replace replace
scalar rc_c_duprep = _rc
capture collect export "r3_col_opt.xlsx", replace append
scalar rc_c_repapp = _rc
capture collect export "r3_col_opt.xlsx", replace as(xlsx) as(html)
scalar rc_c_dupas = _rc
capture collect export "r3_col_nm.xlsx", replace name(bogus)
scalar rc_c_badnm = _rc
capture collect export "r3_col_opt.xlsx", replace sheet("abc") cell(zzz)
scalar rc_c_cell = _rc
capture collect export "r3_col_opt.xlsx", replace tableonly
scalar rc_c_tabonly = _rc
capture collect export "r3_col", replace as(xlsx)
scalar rc_c_ext = _rc
capture collect export "r3_cmod.xlsx", replace modify
scalar rc_c_mod = _rc
collect clear
capture collect export "r3_cempty.html", replace
scalar rc_c_empty = _rc

* Verify sentinel files remained ORIGINAL (note: r3_col.xlsx was intentionally replaced by as(xlsx))
scalar r3_intact = 0
foreach fn in r3_e1.tex r3_e2.csv r3_e3.tex r3_stex r3_stex.tex r3_pdf.pdf r3_av.gph r3_sg.gph r3_sl.dta r3_sc.dta r3_col r3_col_nm.xlsx {
    file open fh using "`fn'", read
    file read fh line
    file close fh
    if "`line'" == "ORIGINAL" {
        scalar r3_intact = r3_intact + 1
    }
}

* 5. frlink/frget preserves established link after editing match variable in current frame
clear
set obs 2
gen int id = _n
frame create lk3
frame lk3 {
    set obs 2
    gen int id = _n
    gen double val = 10 * _n
}
frlink m:1 id, frame(lk3)
replace id = 2 in 1
frget got = val, from(lk3)
scalar fr_kept_v1 = got[1]
scalar fr_kept_v2 = got[2]

* 6. free-format infile: trailing comma, extended missing .a, Fortran 1d2 exponent
file open fh using "r3_trail.txt", write replace
file write fh "1,2," _n "3,4,5" _n
file close fh
infile a b c using "r3_trail.txt", clear
scalar inf_tr_N = _N
scalar inf_tr_c1m = missing(c[1])
scalar inf_tr_a2 = a[2]
scalar inf_tr_c2 = c[2]

file open fh using "r3_ext.txt", write replace
file write fh "1 .a" _n "2 1d2" _n
file close fh
infile id x using "r3_ext.txt", clear
scalar inf_ext_is_a = (x[1] == .a)
scalar inf_ext_d2 = x[2]

* @OBSERVE
"#;

    let case = DiffCase::new(
        "crater_m3a_r3_file_safety_frlink_infile_and_collect_parity",
        script,
    )
    .require_addons(["estout"])
    .require_scalars([
        scalar_key::scalar("rc_e_plain"),
        scalar_key::scalar("rc_e_sese"),
        scalar_key::scalar("rc_e_lbl"),
        scalar_key::scalar("rc_e_tb"),
        scalar_key::scalar("rc_e_seci"),
        scalar_key::scalar("rc_e_bb"),
        scalar_key::scalar("rc_e_star"),
        scalar_key::scalar("rc_e_stat"),
        scalar_key::scalar("rc_e_ttl"),
        scalar_key::scalar("rc_e_unk"),
        scalar_key::scalar("rc_e_rep0"),
        scalar_key::scalar("rc_e_csv_seci"),
        scalar_key::scalar("rc_e_csv_scsv"),
        scalar_key::scalar("rc_e_set"),
        scalar_key::scalar("rc_stex_txt"),
        scalar_key::scalar("rc_tr_pdf40"),
        scalar_key::scalar("rc_tr_pdf200"),
        scalar_key::scalar("rc_tr_pdfnm"),
        scalar_key::scalar("rc_av_bog"),
        scalar_key::scalar("rc_av_dup"),
        scalar_key::scalar("rc_avs_bog"),
        scalar_key::scalar("rc_avs_dup"),
        scalar_key::scalar("rc_sg_bog"),
        scalar_key::scalar("rc_sg_dup"),
        scalar_key::scalar("rc_sg_conf"),
        scalar_key::scalar("rc_sl_dup"),
        scalar_key::scalar("rc_sl_atbad"),
        scalar_key::scalar("rc_sc_bog"),
        scalar_key::scalar("rc_sc_conf"),
        scalar_key::scalar("rc_sc_dup"),
        scalar_key::scalar("rc_sc_atval"),
        scalar_key::scalar("rc_sc_atvar"),
        scalar_key::scalar("rc_sc_rng"),
        scalar_key::scalar("rc_c_duprep"),
        scalar_key::scalar("rc_c_repapp"),
        scalar_key::scalar("rc_c_dupas"),
        scalar_key::scalar("rc_c_badnm"),
        scalar_key::scalar("rc_c_cell"),
        scalar_key::scalar("rc_c_tabonly"),
        scalar_key::scalar("rc_c_ext"),
        scalar_key::scalar("rc_c_mod"),
        scalar_key::scalar("rc_c_empty"),
        scalar_key::scalar("r3_intact"),
        scalar_key::scalar("fr_kept_v1"),
        scalar_key::scalar("fr_kept_v2"),
        scalar_key::scalar("inf_tr_N"),
        scalar_key::scalar("inf_tr_c1m"),
        scalar_key::scalar("inf_tr_a2"),
        scalar_key::scalar("inf_tr_c2"),
        scalar_key::scalar("inf_ext_is_a"),
        scalar_key::scalar("inf_ext_d2"),
    ])
    .tolerances(1e-6, 1e-5);

    run_case_from_env(&case, &GoldenStore::workspace_default()).expect(
        "M3a R3 file safety, frlink, infile, and collect parity must match StataNow/SE 19.5",
    );
}

#[test]
fn crater_m3a_r3_table_weighted_stats_listwise_and_outreg2_guards() {
    use rustata_kernel::session::StataSession;
    let dir = tempfile::tempdir().expect("tempdir");
    let mut s = StataSession::new(dir.path());

    // Exact Stata 19.5 weighted table cell parity (`[aw]`, `[fw]`, `[pw]`, `[iw]`, `listwise`, `q1..q3`).
    s.run_script(
        r#"
clear
input g y z w
1 10 . 2
1 20 8 6
2 30 4 1
2 40 2 3
end
"#,
    )
    .expect("setup");

    // 1. [aw=w] frequency is unweighted obs count (2, 2, 4), percent is weighted (66.67, 33.33, 100)
    s.run_script("table g [aw=w], statistic(frequency) statistic(percent)")
        .expect("aw freq");
    let tbl = s.collected_table().expect("aw table");
    assert_eq!(tbl.rows[0].1[0], Some(2.0));
    assert_eq!(tbl.rows[1].1[0], Some(2.0));
    assert_eq!(tbl.rows[2].1[0], Some(4.0));
    assert!((tbl.rows[0].1[1].unwrap() - 66.66666666666667).abs() < 1e-9);

    // 2. [fw=w] weighted quartiles (g=1: 15, 20, 20; g=2: 35, 40, 40; Total: 20, 20, 35)
    s.run_script("table g [fw=w], statistic(q1 y) statistic(q2 y) statistic(q3 y)")
        .expect("fw quartiles");
    let tbl = s.collected_table().expect("fw quartiles");
    assert_eq!(tbl.rows[0].1, vec![Some(15.0), Some(20.0), Some(20.0)]);
    assert_eq!(tbl.rows[1].1, vec![Some(35.0), Some(40.0), Some(40.0)]);
    assert_eq!(tbl.rows[2].1, vec![Some(20.0), Some(20.0), Some(35.0)]);

    // 3. [pw=w] linearized semean (3.75, 3.75, 5.86740525653755)
    s.run_script("table g [pw=w], statistic(mean y) statistic(semean y)")
        .expect("pw semean");
    let tbl = s.collected_table().expect("pw table");
    assert!((tbl.rows[0].1[1].unwrap() - 3.75).abs() < 1e-9);
    assert!((tbl.rows[1].1[1].unwrap() - 3.75).abs() < 1e-9);
    assert!((tbl.rows[2].1[1].unwrap() - 5.86740525653755).abs() < 1e-6);

    // 4. [iw=w] sd uses sum_w - 1 (4.629100498862757, 5.0, 10.83624669450832)
    s.run_script("table g [iw=w], statistic(mean y) statistic(sd y) statistic(semean y)")
        .expect("iw sd");
    let tbl = s.collected_table().expect("iw table");
    assert!((tbl.rows[0].1[1].unwrap() - (150.0_f64 / 7.0).sqrt()).abs() < 1e-9);
    assert!((tbl.rows[1].1[1].unwrap() - 5.0).abs() < 1e-9);
    assert!((tbl.rows[2].1[1].unwrap() - 10.83624669450832).abs() < 1e-6);

    // 5. listwise excludes rows with missing z before computing mean(y) (g=1: 20, g=2: 35, Total: 30)
    s.run_script("table g, statistic(mean y) statistic(mean z) listwise")
        .expect("listwise");
    let tbl = s.collected_table().expect("listwise table");
    assert_eq!(tbl.rows[0].1[0], Some(20.0));
    assert_eq!(tbl.rows[1].1[0], Some(35.0));
    assert_eq!(tbl.rows[2].1[0], Some(30.0));

    // 6. fvpercent with variable fails closed (r(199)) instead of silently returning row percent
    let err = s
        .run_script("table g, statistic(fvpercent z)")
        .expect_err("fvpercent(var) must fail closed");
    assert_eq!(err.rc(), 199);

    // 7. outreg2 duplicate replace / excel / argument-bearing replace(bad) fail with r(198) and preserve file
    std::fs::write(dir.path().join("or_guard.xls"), b"ORIGINAL\n").expect("write sentinel");
    s.run_script("quietly regress y g").expect("reg");
    for bad in [
        r#"outreg2 using "or_guard.xls", replace replace"#,
        r#"outreg2 using "or_guard.xls", replace(bad)"#,
        r#"outreg2 using "or_guard.xls", replace excel excel"#,
    ] {
        let e = s.run_script(bad).expect_err(bad);
        assert_eq!(e.rc(), 198, "expected r(198) for {bad}");
    }
    assert_eq!(
        std::fs::read_to_string(dir.path().join("or_guard.xls")).expect("read sentinel"),
        "ORIGINAL\n"
    );

    // 8. M3a R4 outreg2 guards: stats(b) -> r(198), keep(nosuchvar) -> r(111), keep()+drop() -> r(198),
    //    replace append -> r(0).
    for (cmd, want_rc) in [
        (r#"outreg2 using "or_guard.xls", replace stats(b)"#, 198),
        (
            r#"outreg2 using "or_guard.xls", replace keep(nosuchvar)"#,
            111,
        ),
        (
            r#"outreg2 using "or_guard.xls", replace keep(g) drop(g)"#,
            198,
        ),
    ] {
        let e = s.run_script(cmd).expect_err(cmd);
        assert_eq!(e.rc(), want_rc, "expected r({want_rc}) for {cmd}");
    }
    assert_eq!(
        std::fs::read_to_string(dir.path().join("or_guard.xls")).expect("read sentinel"),
        "ORIGINAL\n"
    );
    s.run_script(r#"outreg2 using "or_ra.xls", replace append"#)
        .expect("outreg2 replace append must succeed like Stata");
}

#[test]
fn crater_m3a_r4_collect_table_infile_translate_and_file_safety_parity() {
    let script = r#"
clear all
set obs 45
gen int grp = 1 + mod(_n, 3)
gen double z = mod(_n * 19 + 5, 37) / 10
gen double y = 10 + 3 * grp + 2.5 * z + sin(_n * 0.7)
replace y = . if mod(_n, 11) == 0
gen double aw = 0.5 + mod(_n * 7, 11) / 5
replace aw = 0 if _n == 4
gen int fw = 1 + mod(_n, 4)
gen double pw = 0.4 + mod(_n * 13, 9) / 4

* 1. Multi-collection & collect export modify preserving existing workbook sheets
preserve
clear
set obs 3
gen double keep_a = _n * 10
gen str8 keep_b = "row" + string(_n)
export excel using "r4_mod.xlsx", sheet("KeepMe") firstrow(variables) replace
restore

table grp [aw=aw], statistic(mean y) statistic(sd y) statistic(semean y) statistic(variance y) statistic(total y) statistic(frequency) statistic(count y) statistic(percent) name(WeightedAW) nformat(%12.6f)
table grp [fw=fw], statistic(mean y) statistic(sd y) statistic(skewness y) statistic(kurtosis y) statistic(geomean y) statistic(rawtotal y) statistic(rawpercent) statistic(firstnm y) statistic(lastnm y) name(WeightedFW) nformat(%12.6f)
table grp [pw=pw], statistic(sumw) statistic(mean y) statistic(semean y) statistic(range y) nformat(%12.6f)
capture collect dir
scalar c_dir_rc = _rc
capture collect create EmptyCol
scalar c_cre_rc = _rc

capture collect export "r4_mod.xlsx", name(WeightedAW) modify sheet("Added") cell(B2)
scalar c_mod_rc = _rc
capture collect export "r4_fw.txt", name(WeightedFW) replace
scalar c_fw_rc = _rc
capture collect export "r4_tbl.txt", name(Table) replace
scalar c_tbl_rc = _rc
capture collect export "r4_tbl_case.txt", name(table) replace
scalar c_case_rc = _rc
capture collect export "r4_pdf.pdf", name(Table) replace
scalar c_pdf_rc = _rc

* Verify KeepMe sheet cells survived collect export, modify AND Added sheet has data
preserve
import excel using "r4_mod.xlsx", sheet("KeepMe") firstrow clear
scalar km_N = _N
scalar km_a2 = keep_a[2]
scalar km_b3_ok = (keep_b[3] == "row3")
import excel using "r4_mod.xlsx", sheet("Added") clear
scalar ad_has_rows = (_N >= 5)
restore

* Also verify live weighted table cell values (mean/sd/semean/variance/total/freq/count/percent) via txt export
capture collect export "r4_aw.txt", name(WeightedAW) replace
scalar c_aw_rc = _rc
file open fh using "r4_aw.txt", read
file read fh line
scalar aw_m1 = .
scalar aw_sd1 = .
scalar aw_se1 = .
scalar aw_var1 = .
scalar aw_tot1 = .
scalar aw_frq1 = .
scalar aw_cnt1 = .
scalar aw_pct1 = .
while r(eof) == 0 {
    local clean = subinstr(`"`line'"', "|", " ", .)
    if word(`"`clean'"', 1) == "1" & wordcount(`"`clean'"') >= 9 {
        scalar aw_m1 = real(word(`"`clean'"', 2))
        scalar aw_sd1 = real(word(`"`clean'"', 3))
        scalar aw_se1 = real(word(`"`clean'"', 4))
        scalar aw_var1 = real(word(`"`clean'"', 5))
        scalar aw_tot1 = real(word(`"`clean'"', 6))
        scalar aw_frq1 = real(word(`"`clean'"', 7))
        scalar aw_cnt1 = real(word(`"`clean'"', 8))
        scalar aw_pct1 = real(word(`"`clean'"', 9))
    }
    file read fh line
}
file close fh

* Invalid non-zip xlsx must fail closed with r(603) and preserve ORIGINAL bytes
file open fh using "r4_bad.xlsx", write text replace
file write fh "ORIGINAL" _n
file close fh
capture collect export "r4_bad.xlsx", name(Table) modify
scalar c_badzip_rc = _rc
capture collect export using "r4_bad2.xlsx", name(Table) replace
scalar c_using_rc = _rc
capture collect export "r4_bad2.xlsx", name(Table) replace as(csv)
scalar c_asmm_rc = _rc
capture collect export "r4_bad2.xlsx", name(Table) replace sheet("")
scalar c_sh0_rc = _rc

* 2. infile: unchanged data r(18) (free + dict + 0-obs with vars), single quotes, grouped types, automatic, byvariable, dict directives
clear
set obs 2
gen double dummy = _n
file open fh using "r4_free.txt", write text replace
file write fh "10 20 'hello world'" _n
file write fh "30 40 'second val'" _n
file close fh
capture infile a b str20 s using "r4_free.txt"
scalar in_noclr_rc = _rc
drop in 1/2
capture infile a b str20 s using "r4_free.txt"
scalar in_zobs_rc = _rc
infile int(a b) str20 s using "r4_free.txt", clear
scalar in_f_N = _N
scalar in_f_a2 = a[2]
scalar in_f_s1 = (s[1] == "hello world")
scalar in_f_s2 = (s[2] == "second val")

file open fh using "r4_byv.txt", write text replace
file write fh "1 2 3" _n "10 20 30" _n
file close fh
infile a b using "r4_byv.txt", byvariable(3) clear
scalar in_bv_N = _N
scalar in_bv_a3 = a[3]
scalar in_bv_b2 = b[2]

file open fh using "r4_lab.txt", write text replace
file write fh "alpha 5" _n "beta 9" _n "alpha 7" _n
file close fh
infile grp:grplbl x using "r4_lab.txt", automatic clear
scalar in_aut_N = _N
scalar in_aut_same = (grp[1] == grp[3] & grp[1] != grp[2])
scalar in_aut_x3 = x[3]

file open fh using "r4_fix.dat", write text replace
file write fh "HEADER1" _n "HEADER2" _n
file write fh " 12  abc  99" _n
file write fh " 34  xyz  88" _n
file close fh
file open fh using "r4_fix.dct", write text replace
file write fh "infile dictionary using r4_fix.dat {" _n
file write fh "  _firstlineoffile(3)" _n
file write fh "  _column(1) int id %3f" _n
file write fh "  _skip(2)" _n
file write fh "  str5 code %5s" _n
file write fh "  int score %2f" _n
file write fh "}" _n
file close fh
capture infile using "r4_fix.dct"
scalar in_dnoclr_rc = _rc
infile using "r4_fix.dct", clear
scalar in_d_N = _N
scalar in_d_id2 = id[2]
scalar in_d_sc1 = score[1]
scalar in_d_c1 = (code[1] == "abc")

file open fh using "r4_badd.dct", write text replace
file write fh "infile dictionary using r4_fix.dat {" _n
file write fh "  _bogusdir(2) int id %3f" _n
file write fh "}" _n
file close fh
capture infile using "r4_badd.dct", clear
scalar in_dbad_rc = _rc

* 3. translate linesize(20) regression check + invalid bounds + extra tokens + extensionless
file open fh using "r4_tr.smcl", write text replace
file write fh "{smcl}" _n "{txt}hello translate" _n
file close fh
capture translate "r4_tr.smcl" "r4_tr20.log", replace linesize(20)
scalar tr_ls20_rc = _rc
capture translate "r4_tr.smcl" "r4_tr19.log", replace linesize(19)
scalar tr_ls19_rc = _rc
capture translate "r4_tr.smcl" "r4_tr_noext", replace
scalar tr_noext_rc = _rc
capture translate "r4_tr.smcl" "r4_tr1.log" "extra.log", replace
scalar tr_extra_rc = _rc

* 4. Option/file-safety guards on avplot, scatter, graph save/export, esttab, outreg2
clear
set obs 40
gen double x = sin(_n * 0.41)
gen double z = cos(_n * 0.29)
gen double y = 1 + 1.5 * x - 0.8 * z + sin(_n) * 0.2
quietly regress y x z

file open fh using "r4_av.gph", write text replace
file write fh "ORIGINAL" _n
file close fh
file open fh using "r4_sc.gph", write text replace
file write fh "ORIGINAL" _n
file close fh
file open fh using "r4_gs.gph", write text replace
file write fh "ORIGINAL" _n
file close fh
file open fh using "r4_ge.pdf", write text replace
file write fh "ORIGINAL" _n
file close fh
file open fh using "r4_et.tex", write text replace
file write fh "ORIGINAL" _n
file close fh
capture avplot x, saving("r4_av.gph", replace) nodraw(1)
scalar av_nod_rc = _rc
capture avplot x, saving("r4_av.gph", replace) name(123bad)
scalar av_nm_rc = _rc
capture avplot x, saving("r4_av.gph", replace) xlabel(bad)
scalar av_xl_rc = _rc
capture avplot x, saving("r4_av.gph", replace) xscale(bogus)
scalar av_xs_rc = _rc
capture avplot x, saving("r4_av.gph", replace) msymbol
scalar av_ms_rc = _rc
capture avplot nosuchvar, saving("r4_av.gph", replace)
scalar av_ns_rc = _rc

capture scatter y x, saving("r4_sc.gph", noreplace)
scalar sc_norep_rc = _rc
capture scatter y x, saving("r4_sc.gph", replace) saving("r4_sc.gph", replace)
scalar sc_dup_rc = _rc
capture scatter y x, saving("r4_sc.gph", replace) bogusopt(1)
scalar sc_bog_rc = _rc
scatter y x, name(r4g, replace)
capture graph save "r4_gs.gph", replace replace
scalar gs_dup_rc = _rc
capture graph export "r4_ge.pdf", replace width(200)
scalar ge_pdfw_rc = _rc
graph export "r4_exact_svg", replace as(svg)
capture confirm file "r4_exact_svg"
scalar ge_esvg_rc = _rc

capture esttab using "r4_et.tex", replace star(* bad)
scalar et_star_rc = _rc
capture esttab using "r4_et.", replace
scalar et_dot_rc = _rc
capture esttab using "r4_et_ok.tex", replace nogaps nogaps nonumbers nonumbers
scalar et_neg_rc = _rc
capture esttab using "r4_et_num.tex", replace numbers(1)
scalar et_num_tex_rc = _rc
capture esttab using "r4_et_num.csv", replace numbers(1)
scalar et_num_csv_rc = _rc
capture esttab using "r4_et_senot.tex", replace se not
scalar et_senot_rc = _rc
capture esttab using "r4_et.tex", replace se nose
scalar et_senose_rc = _rc

* Verify all 6 sentinel files remain untouched ("ORIGINAL")
scalar r4_sentinels_ok = 0
foreach fn in r4_bad.xlsx r4_av.gph r4_sc.gph r4_gs.gph r4_ge.pdf r4_et.tex {
    file open fh using "`fn'", read
    file read fh line
    file close fh
    if "`line'" == "ORIGINAL" {
        scalar r4_sentinels_ok = r4_sentinels_ok + 1
    }
}

* 5. egen seq() compact storage types & promotion & error codes
clear
set obs 20
egen seq_b = seq(), from(1) to(5)
scalar sq_b_is_byte = ("`: type seq_b'" == "byte")
egen byte seq_p = seq(), from(100) to(115)
scalar sq_p_is_int = ("`: type seq_p'" == "int")
scalar sq_p_16 = seq_p[16]
capture egen seq_z = seq(), from(3) to(1) block(0)
scalar sq_b0_rc = _rc
capture egen seq_e = seq(), from(1) to(1e3)
scalar sq_1e3_rc = _rc

* @OBSERVE
"#;

    let case = DiffCase::new(
        "crater_m3a_r4_collect_table_infile_translate_and_file_safety_parity",
        script,
    )
    .require_addons(["estout"])
    .require_scalars([
        scalar_key::scalar("c_dir_rc"),
        scalar_key::scalar("c_cre_rc"),
        scalar_key::scalar("c_mod_rc"),
        scalar_key::scalar("c_fw_rc"),
        scalar_key::scalar("c_tbl_rc"),
        scalar_key::scalar("c_case_rc"),
        scalar_key::scalar("c_pdf_rc"),
        scalar_key::scalar("km_N"),
        scalar_key::scalar("km_a2"),
        scalar_key::scalar("km_b3_ok"),
        scalar_key::scalar("ad_has_rows"),
        scalar_key::scalar("c_aw_rc"),
        scalar_key::scalar("aw_m1"),
        scalar_key::scalar("aw_sd1"),
        scalar_key::scalar("aw_se1"),
        scalar_key::scalar("aw_var1"),
        scalar_key::scalar("aw_tot1"),
        scalar_key::scalar("aw_frq1"),
        scalar_key::scalar("aw_cnt1"),
        scalar_key::scalar("aw_pct1"),
        scalar_key::scalar("c_badzip_rc"),
        scalar_key::scalar("c_using_rc"),
        scalar_key::scalar("c_asmm_rc"),
        scalar_key::scalar("c_sh0_rc"),
        scalar_key::scalar("in_noclr_rc"),
        scalar_key::scalar("in_zobs_rc"),
        scalar_key::scalar("in_f_N"),
        scalar_key::scalar("in_f_a2"),
        scalar_key::scalar("in_f_s1"),
        scalar_key::scalar("in_f_s2"),
        scalar_key::scalar("in_bv_N"),
        scalar_key::scalar("in_bv_a3"),
        scalar_key::scalar("in_bv_b2"),
        scalar_key::scalar("in_aut_N"),
        scalar_key::scalar("in_aut_same"),
        scalar_key::scalar("in_aut_x3"),
        scalar_key::scalar("in_dnoclr_rc"),
        scalar_key::scalar("in_d_N"),
        scalar_key::scalar("in_d_id2"),
        scalar_key::scalar("in_d_sc1"),
        scalar_key::scalar("in_d_c1"),
        scalar_key::scalar("in_dbad_rc"),
        scalar_key::scalar("tr_ls20_rc"),
        scalar_key::scalar("tr_ls19_rc"),
        scalar_key::scalar("tr_noext_rc"),
        scalar_key::scalar("tr_extra_rc"),
        scalar_key::scalar("av_nod_rc"),
        scalar_key::scalar("av_nm_rc"),
        scalar_key::scalar("av_xl_rc"),
        scalar_key::scalar("av_xs_rc"),
        scalar_key::scalar("av_ms_rc"),
        scalar_key::scalar("av_ns_rc"),
        scalar_key::scalar("sc_norep_rc"),
        scalar_key::scalar("sc_dup_rc"),
        scalar_key::scalar("sc_bog_rc"),
        scalar_key::scalar("gs_dup_rc"),
        scalar_key::scalar("ge_pdfw_rc"),
        scalar_key::scalar("ge_esvg_rc"),
        scalar_key::scalar("et_star_rc"),
        scalar_key::scalar("et_dot_rc"),
        scalar_key::scalar("et_neg_rc"),
        scalar_key::scalar("et_num_tex_rc"),
        scalar_key::scalar("et_num_csv_rc"),
        scalar_key::scalar("et_senot_rc"),
        scalar_key::scalar("et_senose_rc"),
        scalar_key::scalar("r4_sentinels_ok"),
        scalar_key::scalar("sq_b_is_byte"),
        scalar_key::scalar("sq_p_is_int"),
        scalar_key::scalar("sq_p_16"),
        scalar_key::scalar("sq_b0_rc"),
        scalar_key::scalar("sq_1e3_rc"),
    ])
    .tolerances(1e-6, 1e-5);

    run_case_from_env(&case, &GoldenStore::workspace_default()).expect(
        "M3a R4 collect/table/infile/translate/file-safety/egen parity must match StataNow/SE 19.5",
    );
}

#[test]
fn crater_m3a_r5_outreg2_keep_multimodel_and_cttop() {
    use rustata_kernel::session::StataSession;

    let dir = tempfile::tempdir().expect("tempdir");
    let mut s = StataSession::new(dir.path());
    s.run_script(
        r#"
clear all
set obs 60
gen double u1 = mod(_n*_n*_n*7919 + _n*_n*104729 + 1299709*_n, 65537)/65537
gen double u2 = mod(_n*_n*_n*6151 + _n*_n*86243 + 999983*_n + 17, 65521)/65521
gen int g = 1 + mod(_n, 3)
gen double x = 2*u1 - 1
gen double z = 2*u2 - 1
gen double w = u1 + u2
gen double y = 1 + 2*x + 0.5*z + 0.3*g + mod(_n*_n*13 + 5*_n, 211)/211

quietly regress y x z
estimates store m1
quietly regress y z
estimates store m2

* Accepting-side keep(): dataset variable outside model, multi-model [m1 m2], append keep(x),
* keep(g) when i.g is in the model, positional varlist, repeated cttop()
outreg2 using "r5_kw.xls", replace keep(w)
outreg2 [m1 m2] using "r5_mm.xls", replace keep(x)
quietly regress y x z
outreg2 using "r5_ap.xls", replace keep(x)
quietly regress y z
outreg2 using "r5_ap.xls", append keep(x)
quietly regress y x i.g
outreg2 using "r5_kg.xls", replace keep(g)
outreg2 nosuch using "r5_pos.xls", replace
outreg2 using "r5_ct.xls", replace cttop(a) cttop(b)
"#,
    )
    .expect("outreg2 accepting-side keep / multi-model / cttop patterns must succeed");

    // Verify [m1 m2] wrote both columns (1) and (2) and kept x from m1 while leaving m2 blank
    let mm_txt = std::fs::read_to_string(dir.path().join("r5_mm.txt")).expect("read r5_mm.txt");
    assert!(
        mm_txt.contains("(1)\t(2)") && mm_txt.contains("\nx\t"),
        "expected two columns with x row in r5_mm.txt:\n{mm_txt}"
    );
    let ap_txt = std::fs::read_to_string(dir.path().join("r5_ap.txt")).expect("read r5_ap.txt");
    assert!(
        ap_txt.contains("(1)\t(2)") && ap_txt.contains("\nx\t"),
        "expected two appended columns with x row in r5_ap.txt:\n{ap_txt}"
    );

    // Rejecting-side keep(): names absent from the dataset fail with r(111)
    for bad in [
        r#"outreg2 using "r5_bad1.xls", replace keep(nosuch)"#,
        r#"outreg2 using "r5_bad2.xls", replace keep(x nosuch)"#,
        r#"outreg2 using "r5_bad3.xls", replace keep(_cons)"#,
    ] {
        let e = s.run_script(bad).expect_err(bad);
        assert_eq!(e.rc(), 111, "expected r(111) for {bad}");
    }
}

#[test]
fn crater_m3a_r5_accepting_side_abbreviations_across_and_collect_parity() {
    let script = r#"
clear all
set obs 60
gen double u1 = mod(_n*_n*_n*7919 + _n*_n*104729 + 1299709*_n, 65537)/65537
gen double u2 = mod(_n*_n*_n*6151 + _n*_n*86243 + 999983*_n + 17, 65521)/65521
gen int r = 1 + floor(2*u1)
gen int c = 10 * (1 + floor(2*u2))
gen int s = mod(_n, 2)
gen int g = 1 + mod(_n, 3)
gen double x = 2*u1 - 1
gen double z = 2*u2 - 1
gen double y = 1 + 2*x + 0.5*z + 0.3*g + mod(_n*_n*13 + 5*_n, 211)/211
gen double wa = 0.5 + 3*u2
gen int wf = 1 + mod(_n*7, 5)

* 1. table statistic(percent, across(...)): unweighted across(c), across(r), weighted [aw] across(c),
*    [fw] rawpercent across(c), plus guards (non-table var r(198), unknown var r(111), mean+across r(198))
table (r) (c), statistic(percent, across(c)) nformat(%16.9g)
collect export "r5_ac_c.txt", replace
table (r) (c), statistic(percent, across(r)) nformat(%16.9g)
collect export "r5_ac_r.txt", replace
table (r) (c) [aw=wa], statistic(percent, across(c)) nformat(%16.9g)
collect export "r5_ac_aw.txt", replace
table (r) (c) [fw=wf], statistic(rawpercent, across(c)) nformat(%16.9g)
collect export "r5_ac_rawfw.txt", replace

capture table (r) (c), statistic(percent, across(s))
scalar ac_nondim_rc = _rc
capture table (r) (c), statistic(percent, across(nosuch))
scalar ac_novar_rc = _rc
capture table (r) (c), statistic(mean y, across(c))
scalar ac_mean_rc = _rc

* Parse (r=1,c=10) and (r=1,c=20) cells from both Stata 2D and Rustata flat collect exports
foreach tag in ac_c ac_r ac_aw ac_rawfw {
    scalar `tag'_11 = .
    scalar `tag'_12 = .
    file open fh using "r5_`tag'.txt", read
    file read fh line
    while r(eof) == 0 {
        local clean = subinstr(`"`line'"', "|", " ", .)
        local clean = subinstr(`"`clean'"', "/", " ", .)
        if word(`"`clean'"', 1) == "1" {
            if word(`"`clean'"', 2) == "10" & wordcount(`"`clean'"') >= 3 {
                scalar `tag'_11 = real(word(`"`clean'"', 3))
            }
            else if word(`"`clean'"', 2) == "20" & wordcount(`"`clean'"') >= 3 {
                scalar `tag'_12 = real(word(`"`clean'"', 3))
            }
            else if wordcount(`"`clean'"') >= 3 & !missing(real(word(`"`clean'"', 2))) & !missing(real(word(`"`clean'"', 3))) {
                scalar `tag'_11 = real(word(`"`clean'"', 2))
                scalar `tag'_12 = real(word(`"`clean'"', 3))
            }
        }
        file read fh line
    }
    file close fh
}

* 2. scatter & lfit accepting-side Stata option abbreviations + strict unknown rejection
set graphics off
capture scatter y x, xla(#3) yla(#3) xtic(#3) ytic(#3) xmt(##2) ymt(##2) xml(##2) yml(##2) t1("top") b1("bot") l1("left") r1("right") xsiz(5) ysiz(4) ml(g) m(O) ls(p1) xax(1) yax(1)
scalar sc_abbr1_rc = _rc
capture scatter y x, xlabels(#3) ylabels(#3) xl(#3) yl(#3) xt("X") yt("Y") t("Title") s("Sub")
scalar sc_abbr2_rc = _rc
capture twoway (lfit y x, xla(#3) yla(#3) xtic(#3) ytic(#3))
scalar lf_abbr_rc = _rc
capture scatter y x, bogusopt(1)
scalar sc_strict_rc = _rc
capture graph drop _all

* 3. collect export missing parent dir r(603), as(md) on .txt, sheet("Keep", replace), modify replace r(604)
capture collect export "nosubdir/r5_k.html", replace
scalar ce_nodir_rc = _rc
capture confirm file "nosubdir/r5_k.html"
scalar ce_nodir_absent = (_rc != 0)
capture collect export "r5_asmd.txt", replace as(md)
scalar ce_asmd_rc = _rc

putexcel set "r5_wb.xlsx", sheet("Keep") replace
putexcel A1 = "keepme" B2 = 42 D5 = "corner"
putexcel set "r5_wb.xlsx", sheet("Other") modify
putexcel A1 = "other" C3 = 7
putexcel clear
quietly table g, statistic(mean y)
capture collect export "r5_wb.xlsx", modify sheet("Keep", replace)
scalar ce_shrep_rc = _rc
capture collect export "r5_wb_mr.xlsx", modify replace
scalar ce_modrep_rc = _rc
preserve
import excel using "r5_wb.xlsx", sheet("Other") clear allstring
scalar ce_other_ok = (A[1] == "other" & C[3] == "7")
import excel using "r5_wb.xlsx", sheet("Keep") clear allstring
scalar ce_keep_cleared = (A[1] != "keepme" & c(k) == 2)
restore

* 4. esttab repeated nobaselevels + egen seq() from() r(198) / to() r(7) / from(1e3) / block(-1)
quietly regress y x z
estimates store m1
quietly regress y z
estimates store m2
capture esttab m1 m2 using "r5_nb.tex", replace nobaselevels nobaselevels
scalar et_nb2_rc = _rc

clear
set obs 20
gen int keep_n = _n
capture egen sq1 = seq(), from(2.5)
scalar sq_f25_rc = _rc
capture egen sq2 = seq(), from(abc)
scalar sq_fabc_rc = _rc
capture egen sq3 = seq(), to(4.5)
scalar sq_t45_rc = _rc
capture egen sq4 = seq(), from(1e3)
scalar sq_f1e3_rc = _rc
scalar sq_f1e3_v1 = sq4[1]
capture egen sq5 = seq(), block(-1)
scalar sq_bm1_rc = _rc
capture egen sq6 = seq(), from(1) from(2)
scalar sq_fdup_rc = _rc

* @OBSERVE
"#;

    let case = DiffCase::new(
        "crater_m3a_r5_accepting_side_abbreviations_across_and_collect_parity",
        script,
    )
    .require_addons(["estout"])
    .require_scalars([
        scalar_key::scalar("ac_nondim_rc"),
        scalar_key::scalar("ac_novar_rc"),
        scalar_key::scalar("ac_mean_rc"),
        scalar_key::scalar("ac_c_11"),
        scalar_key::scalar("ac_c_12"),
        scalar_key::scalar("ac_r_11"),
        scalar_key::scalar("ac_r_12"),
        scalar_key::scalar("ac_aw_11"),
        scalar_key::scalar("ac_aw_12"),
        scalar_key::scalar("ac_rawfw_11"),
        scalar_key::scalar("ac_rawfw_12"),
        scalar_key::scalar("sc_abbr1_rc"),
        scalar_key::scalar("sc_abbr2_rc"),
        scalar_key::scalar("lf_abbr_rc"),
        scalar_key::scalar("sc_strict_rc"),
        scalar_key::scalar("ce_nodir_rc"),
        scalar_key::scalar("ce_nodir_absent"),
        scalar_key::scalar("ce_asmd_rc"),
        scalar_key::scalar("ce_shrep_rc"),
        scalar_key::scalar("ce_modrep_rc"),
        scalar_key::scalar("ce_other_ok"),
        scalar_key::scalar("ce_keep_cleared"),
        scalar_key::scalar("et_nb2_rc"),
        scalar_key::scalar("sq_f25_rc"),
        scalar_key::scalar("sq_fabc_rc"),
        scalar_key::scalar("sq_t45_rc"),
        scalar_key::scalar("sq_f1e3_rc"),
        scalar_key::scalar("sq_f1e3_v1"),
        scalar_key::scalar("sq_bm1_rc"),
        scalar_key::scalar("sq_fdup_rc"),
    ])
    .tolerances(1e-6, 1e-5);

    run_case_from_env(&case, &GoldenStore::workspace_default()).expect(
        "M3a R5 accepting-side abbreviations/across/collect parity must match StataNow/SE 19.5",
    );
}
