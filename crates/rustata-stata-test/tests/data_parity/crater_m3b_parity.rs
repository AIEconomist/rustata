//! Clean-room synthetic differential parity tests for Crater M3b data/language/runtime/graphics
//! hardening:
//! - `table ..., statistic(percent, across(...))` case sensitivity &
//!   `#`-joint vs whitespace multi-column percentages; `collect export` `as(xlsx)`/`as(markdown)`
//!   and mismatched/unsupported format rejection + repeated `sheet(..., replace replace)`;
//!   `scatter` `s()` vs `su()`/`sub()`, `ttext`/`mlabels` min abbrev, required arg on `t1title..r2title`;
//!   `graph bar` numeric x-axis option rejection; `sts graph` & `stcurve` repeatable cosmetics,
//!   `width()` validation, and `addplot()`.
//! - General Stata runtime, parser, and commands: multi-site `sum(a)/sum(b)`, `confirm [new] frame`,
//!   temp frame auto-cleanup on program exit, `frget` characteristic & value-label copying, leading
//!   `#` non-`#delimit` comment lines, `xtset` ignoring missing panelvar rows, `display = expr`,
//!   `local = expr` leading-blank trim under `version < 13` vs `>= 13`, `` `return(...)' `` /
//!   `` `ereturn(...)' `` / `` `sreturn(...)' `` macros, `separate`, `stack`, `power`, `tabulate x x`,
//!   `export delimited` value-label default vs `nolabel`/`datafmt`, `reshape long` column order
//!   under `version < 19` vs `>= 19`, `graph export` quoted `name()`, `sysdir set SITE` safety,
//!   and `import excel` `.xlsx` `<sheetData>` empty trailing column/row bounds.

use rustata_stata_test::{DiffCase, GoldenStore, run_case_from_env};

use crate::common::{counted, script_scalars};

#[test]
fn crater_m3b_m3a_followup_table_collect_graphics_and_survival() {
    let script = r#"
clear all
set obs 48
gen int a = 1 + mod(_n, 2)
gen int b = 10 * (1 + mod(floor((_n - 1) / 2), 3))
gen double x = _n * 0.25
gen double y = 1.5 + 0.4 * x + sin(_n)

* 1. table percent across(): # joint vs whitespace multi-column + case-sensitivity
table (a) (b), statistic(percent, across(a#b)) nototals nformat(%16.9g)
collect export "m3b_tbl_joint.txt", replace
table (a) (b), statistic(percent, across(a b)) nototals nformat(%16.9g)
collect export "m3b_tbl_space.txt", replace
capture table (a) (b), statistic(percent, across(A)) nototals
scalar rc_tbl_case = _rc

* Parse (a=1,b=10) cells from joint (#) vs multi-column (space) exports on both Stata 2D and Rustata flat layout
scalar tbl_joint_00 = .
file open fh using "m3b_tbl_joint.txt", read
file read fh line
while r(eof) == 0 {
    if strpos(`"`line'"', "/") > 0 {
        local clean = subinstr(`"`line'"', "/", " ", .)
        if word(`"`clean'"', 1) == "1" & word(`"`clean'"', 2) == "10" {
            scalar tbl_joint_00 = real(word(`"`clean'"', 3))
        }
    }
    else if strpos(`"`line'"', "|") > 0 {
        local clean = subinstr(`"`line'"', "|", " ", .)
        if word(`"`clean'"', 1) == "1" & wordcount(`"`clean'"') >= 2 & !missing(real(word(`"`clean'"', 2))) {
            scalar tbl_joint_00 = real(word(`"`clean'"', 2))
        }
    }
    file read fh line
}
file close fh

scalar tbl_space_a = .
scalar tbl_space_b = .
file open fh using "m3b_tbl_space.txt", read
file read fh line
while r(eof) == 0 {
    if strpos(`"`line'"', "/") > 0 {
        local clean = subinstr(`"`line'"', "/", " ", .)
        if word(`"`clean'"', 1) == "1" & word(`"`clean'"', 2) == "10" {
            scalar tbl_space_a = real(word(`"`clean'"', 3))
            scalar tbl_space_b = real(word(`"`clean'"', 4))
        }
    }
    else if strpos(`"`line'"', "|") > 0 {
        local clean = subinstr(`"`line'"', "|", " ", .)
        if word(`"`clean'"', 1) == "a" & missing(tbl_space_a) & wordcount(`"`clean'"') >= 2 & !missing(real(word(`"`clean'"', 2))) {
            scalar tbl_space_a = real(word(`"`clean'"', 2))
        }
        else if word(`"`clean'"', 1) == "b" & missing(tbl_space_b) & wordcount(`"`clean'"') >= 2 & !missing(real(word(`"`clean'"', 2))) {
            scalar tbl_space_b = real(word(`"`clean'"', 2))
        }
    }
    file read fh line
}
file close fh

* 2. collect export: as(xlsx) on non-xlsx ext, as(markdown), reject htm/mismatched, dup replace
capture collect export "m3b_col_any.dat", as(xlsx) replace
scalar rc_col_any_xlsx = _rc
capture collect export "m3b_col_md.md", as(markdown) replace
scalar rc_col_md = _rc
capture collect export "m3b_col_bad.htm", replace
scalar rc_col_htm_ext = _rc
capture collect export "m3b_col_bad.txt", as(htm) replace
scalar rc_col_htm_as = _rc
capture collect export "m3b_col_bad.xlsx", as(docx) replace
scalar rc_col_docx_mis = _rc
capture collect export "m3b_col_bad.xlsx", as(pdf) replace
scalar rc_col_pdf_mis = _rc
capture collect export "m3b_col_sheet.xlsx", sheet("Keep", replace replace) replace
scalar rc_col_dup_rep = _rc

* 3. scatter legacy s() vs su() vs sub(), t1title empty arg, graph export quoted name()
capture scatter y x, s("Sub One") name("M3bPlot", replace)
scalar rc_sc_s = _rc
capture graph export "m3b_sc.svg", name("M3bPlot") as(svg) replace
scalar rc_gexp_quoted = _rc
capture scatter y x, su("Bad") nodraw
scalar rc_sc_su = _rc
capture scatter y x, sub("Good") nodraw
scalar rc_sc_sub = _rc
capture scatter y x, t1title nodraw
scalar rc_sc_t1_empty = _rc

* 4. graph bar rejects numeric x-axis options
capture graph bar (mean) y, over(a) xlabel(0 1) nodraw
scalar rc_bar_xlab = _rc
capture graph bar (mean) y, over(a) xscale(range(0 2)) nodraw
scalar rc_bar_xscale = _rc

* 5. sts graph & stcurve: repeatable cosmetics, width() validation, addplot()
clear
set obs 40
gen double time = 1 + mod(7 * _n, 19) * 0.5
gen int fail = mod(_n, 3) != 0
gen int grp = mod(_n, 2)
gen double z = sin(_n)
stset time, failure(fail)
capture sts graph, by(grp) title("A") title("B") addplot(function y=0.5, range(1 8)) nodraw
scalar rc_sts_addplot = _rc
capture sts graph, hazard width() nodraw
scalar rc_sts_w_empty = _rc
capture sts graph, hazard width(1 2) nodraw
scalar rc_sts_w_multi = _rc
quietly stcox grp z
capture stcurve, survival title("A") title("B") nodraw
scalar rc_stc_ok = _rc
capture stcurve, survival addplot(function y=0.5, range(1 8)) nodraw
scalar rc_stc_addplot = _rc
capture stcurve, hazard width() nodraw
scalar rc_stc_w_empty = _rc
capture stcurve, hazard width(1 2) nodraw
scalar rc_stc_w_multi = _rc
* @OBSERVE
"#;

    let case = DiffCase::new(
        "crater_m3b_m3a_followup_table_collect_graphics_and_survival",
        script,
    )
    .require_scalars(counted(25, script_scalars(script)))
    .tolerances(1e-5, 1e-4);

    run_case_from_env(&case, &GoldenStore::workspace_default())
        .expect("M3b M3a follow-up parity must match StataNow/SE 19.5");
}

#[test]
fn crater_m3b_runtime_parser_wrangle_and_power() {
    let script = r#"
clear all
# non-delimit hash comment at top level is ignored in Stata

* 1. Multi-site running sum(a)/sum(b)
set obs 10
gen double a = _n
gen double b = _n * 2 + 1
gen double ratio = sum(a) / sum(b)
scalar rsum_last = ratio[_N]
scalar rsum_mid = ratio[5]

* 2. display with leading =, version < 13 local trim, return/ereturn/sreturn macros
display = 3 + 4 * 5
version 12: local s12 = "   abc"
version 13: local s13 = "   abc"
scalar len_v12 = strlen("`s12'")
scalar len_v13 = strlen("`s13'")
quietly summarize a
local rm_val "`r(mean)'"
scalar ret_macro_mean = real("`rm_val'")
local non_ret "`return(mean)'"
scalar ret_non_macro_len = strlen("`non_ret'")

* 3. confirm [new] frame, tempname frame cleanup on program exit, and frget chars + value labels
program define m3b_tmp_frame
    # hash comment inside program
    tempname tf
    frame create `tf'
    confirm frame `tf'
    capture confirm frame `tf'
    scalar in_prog_rc = _rc
    frame `tf' {
        set obs 3
        gen int id = _n
        gen int val = _n * 10
        char val[tag] "meta42"
        label define vlab 10 "Ten" 20 "Twenty" 30 "Thirty"
        label values val vlab
    }
    clear
    set obs 3
    gen int id = _n
    frlink 1:1 id, frame(`tf')
    frget val = val, from(`tf')
    local ctag : char val[tag]
    global got_char "`ctag'"
    global got_vlab : label (val) 20
end
m3b_tmp_frame
scalar char_ok = ("$got_char" == "meta42")
scalar vlab_ok = ("$got_vlab" == "Twenty")
frame dir
local flist "`r(frames)'"
scalar n_frames_after = wordcount("`flist'")
capture confirm frame default
scalar rc_cf_def = _rc
capture confirm frame no_such_frame
scalar rc_cf_miss = _rc
capture confirm new frame default
scalar rc_cnf_def = _rc
capture confirm new frame fresh_ok_name
scalar rc_cnf_ok = _rc
capture confirm new frame 1badname
scalar rc_cnf_bad = _rc

* 4. xtset ignores missing panelvar rows in delta() check
clear
set obs 8
gen int id = cond(_n <= 4, 1, cond(_n <= 6, 2, .))
gen int t = cond(_n <= 4, _n * 2, cond(_n <= 6, (_n - 4) * 2, _n * 100 + 1))
xtset id t, delta(2)
scalar xt_delta = r(tdelta)

* 5. tabulate x x, matcell()
clear
set obs 12
gen int k = mod(_n, 3)
tabulate k k, matcell(m3b_tab)
scalar tab_diag_sum = m3b_tab[1, 1] + m3b_tab[2, 2] + m3b_tab[3, 3]
scalar tab_off_sum = m3b_tab[1, 2] + m3b_tab[2, 3]

* 6. separate (by var and by expr) + stack
clear
set obs 6
gen int g = mod(_n, 2)
gen double v = _n * 1.5
separate v, by(g)
scalar sep_v0_n = !missing(v0[1]) + !missing(v0[2]) + !missing(v0[3]) + !missing(v0[4]) + !missing(v0[5]) + !missing(v0[6])
separate v, by(v > 4) gen(hi)
scalar sep_hi1_sum = hi1[4] + hi1[5] + hi1[6]

clear
set obs 4
gen double a = _n
gen double b = _n * 10
gen double c = _n * 100
gen double d = _n * 1000
stack a b c d, into(x y) clear
scalar stk_N = _N
quietly summarize x
scalar stk_x_sum = r(sum)
quietly summarize y
scalar stk_y_sum = r(sum)
quietly summarize _stack
scalar stk_g_sum = r(sum)

* 7. power: twomeans, onemean, oneproportion, twoproportions
power twomeans 0 0.5, power(0.8) sd(1)
scalar pw_tm_N = r(N)
scalar pw_tm_N1 = r(N1)
scalar pw_tm_p = r(power)
scalar pw_tm_pa = r(power_a)
power onemean 0 0.5, n(40) sd(1)
scalar pw_om_p = r(power)
power oneproportion 0.2 0.35, power(0.8)
scalar pw_op_N = r(N)
power twoproportions 0.2 0.35, power(0.8)
scalar pw_tp_N = r(N)

* 8. export delimited honors value labels by default vs nolabel and datafmt
clear
set obs 3
gen int code = _n
label define clab 1 "Alpha" 2 "Beta" 3 "Gamma"
label values code clab
export delimited using "m3b_exp_lab.csv", replace
export delimited using "m3b_exp_nolab.csv", replace nolabel
export delimited using "m3b_exp_dfmt.csv", replace datafmt

* 9. reshape long column ordering: version < 19 (dataset order) vs version >= 19 (stub order)
clear
set obs 2
gen int id = _n
gen double z1 = _n
gen double a1 = _n * 10
gen double z2 = _n + 1
gen double a2 = _n * 20
preserve
version 18: reshape long a z, i(id) j(t)
quietly ds
local v18 "`r(varlist)'"
restore
version 19: reshape long a z, i(id) j(t)
quietly ds
local v19 "`r(varlist)'"
scalar rsh_v18_ok = ("`v18'" == "id t z a")
scalar rsh_v19_ok = ("`v19'" == "id t a z")
* @OBSERVE
"#;

    let case = DiffCase::new("crater_m3b_runtime_parser_wrangle_and_power", script)
        .require_scalars(counted(33, script_scalars(script)))
        .capture_output_files(["m3b_exp_lab.csv", "m3b_exp_nolab.csv", "m3b_exp_dfmt.csv"])
        .tolerances(1e-5, 1e-4);

    run_case_from_env(&case, &GoldenStore::workspace_default())
        .expect("M3b runtime/parser/wrangle/power parity must match StataNow/SE 19.5");
}

#[test]
fn crater_m3b_sysdir_site_and_import_excel_empty_cells() {
    use rustata_kernel::session::StataSession;
    use std::io::Write;

    let dir = tempfile::tempdir().expect("tempdir");

    // 1. sysdir set SITE accepts non-StataCorp directories and rejects StataCorp/base paths.
    let custom_site = dir.path().join("project_ado");
    std::fs::create_dir_all(&custom_site).expect("mkdir custom_site");
    let fake_base = dir.path().join("ado").join("base");
    std::fs::create_dir_all(&fake_base).expect("mkdir fake_base");
    let mut s = StataSession::new(dir.path());
    s.run_script(&format!("sysdir set SITE \"{}\"\n", custom_site.display()))
        .expect("sysdir set SITE must accept a non-StataCorp project directory");
    let err = s
        .run_script(&format!("sysdir set SITE \"{}\"\n", fake_base.display()))
        .expect_err("sysdir set SITE must refuse ado/base clean-room paths");
    assert_ne!(err.rc(), 0);
    // Case-sensitive codeword lookup: lowercase `site` must fail with r(111).
    let err_lc = s
        .run_script(&format!("sysdir set site \"{}\"\n", custom_site.display()))
        .expect_err("sysdir set site (lowercase) must fail with r(111)");
    assert_eq!(err_lc.rc(), 111);

    // 2. import excel preserves empty trailing columns/rows present in .xlsx <sheetData>,
    //    matching live StataNow/SE 19.5 (N=3, k=4: a b C D for empty <c r="D2"/> and <row r="4"/>).
    let xlsx_path = dir.path().join("trailing_empty.xlsx");
    {
        let file = std::fs::File::create(&xlsx_path).expect("create xlsx");
        let mut zip = zip::ZipWriter::new(file);
        let opts = zip::write::SimpleFileOptions::default();
        let parts: &[(&str, &str)] = &[
            (
                "[Content_Types].xml",
                r#"<?xml version="1.0" encoding="UTF-8"?><Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/xl/workbook.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml"/><Override PartName="/xl/worksheets/sheet1.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml"/></Types>"#,
            ),
            (
                "_rels/.rels",
                r#"<?xml version="1.0" encoding="UTF-8"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="xl/workbook.xml"/></Relationships>"#,
            ),
            (
                "xl/workbook.xml",
                r#"<?xml version="1.0" encoding="UTF-8"?><workbook xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><sheets><sheet name="Sheet1" sheetId="1" r:id="rId1"/></sheets></workbook>"#,
            ),
            (
                "xl/_rels/workbook.xml.rels",
                r#"<?xml version="1.0" encoding="UTF-8"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="worksheets/sheet1.xml"/></Relationships>"#,
            ),
            (
                "xl/worksheets/sheet1.xml",
                r#"<?xml version="1.0" encoding="UTF-8"?><worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><dimension ref="A1:B2"/><sheetData><row r="1"><c r="A1" t="inlineStr"><is><t>a</t></is></c><c r="B1" t="inlineStr"><is><t>b</t></is></c></row><row r="2"><c r="A2"><v>1</v></c><c r="B2"><v>2</v></c><c r="D2"/></row><row r="4"/></sheetData></worksheet>"#,
            ),
        ];
        for (name, body) in parts {
            zip.start_file(*name, opts).expect("start_file");
            zip.write_all(body.as_bytes()).expect("write_all");
        }
        zip.finish().expect("finish zip");
    }
    s.run_script("import excel \"trailing_empty.xlsx\", sheet(\"Sheet1\") firstrow clear\n")
        .expect("import excel with trailing empty cells/rows");
    assert_eq!(s.dataset().n_obs(), 3);
    let names: Vec<&str> = s
        .dataset()
        .variables()
        .iter()
        .map(|v| v.name.as_str())
        .collect();
    assert_eq!(names, vec!["a", "b", "C", "D"]);
}

#[test]
fn crater_m3b_r2_data_runtime_wrangle_and_power_parity() {
    let script = r#"
clear all

* 1. collect export ..., as(markdown) preserves existing .md file and writes .markdown; uppercase fails
file open fh using "r2_keep.md", write replace text
file write fh "KEEP_MD_SENTINEL" _n
file close fh
set obs 12
gen int grp = mod(_n, 2)
gen int cat = mod(_n, 3)
gen double val = _n * 1.5
table (grp) (cat), statistic(mean val)
collect export r2_keep, as(markdown) replace
capture confirm file "r2_keep.markdown"
scalar rc_coll_md_created = _rc
capture collect export r2_keep, as(MARKDOWN) replace
scalar rc_coll_md_uc = _rc
* table across() duplicate var dedup
capture table (grp), statistic(percent, across(grp grp))
scalar rc_tab_across_dup = _rc

* 2. stack pre-validation preserves dataset on invalid/duplicate options + wide/range/label/type parity
clear
set obs 5
label data "Stack R2 Dataset"
gen byte id = _n
gen int a = _n * 2
gen float b = _n + 0.5
gen str3 s = "k" + string(_n)
label define idlbl 1 "One" 2 "Two"
label values id idlbl
capture stack id a id b, into(u v) into(p q) clear
scalar rc_stk_dup_into = _rc
scalar stk_keep_n1 = _N
capture stack id a id b, group(2) group(2) clear
scalar rc_stk_dup_grp = _rc
scalar stk_keep_n2 = _N
capture stack id a id b, into(u v) clear clear
scalar rc_stk_dup_clr = _rc
scalar stk_keep_n3 = _N
capture stack id a id b, into(u v) w clear
scalar rc_stk_bad_w = _rc
preserve
capture stack id a id b, into(u _stack) clear
scalar rc_stk_res_name = _rc
restore
capture stack id, group(2) clear
scalar rc_stk_onevar = _rc
capture stack id a, group(1) clear
scalar rc_stk_grp1 = _rc
preserve
stack id a id b, i(u1-u2) wi clear
scalar stk_wide_N = _N
local stk_t_stack : type _stack
local stk_t_u1 : type u1
local stk_t_u2 : type u2
local stk_vl_u1 : value label u1
local stk_dlab : data label
scalar stk_wide_meta_ok = ("`stk_t_stack'" == "int") & ("`stk_t_u1'" == "byte") & ("`stk_t_u2'" == "float") & ("`stk_vl_u1'" == "") & ("`stk_dlab'" == "Stack R2 Dataset")
quietly count if !missing(id)
scalar stk_wide_id_nonmiss = r(N)
restore
preserve
stack a s b s, into(mix1 mix2) clear
local stk_mix1_t : type mix1
local stk_mix2_t : type mix2
scalar stk_mix_ok = ("`stk_mix1_t'" == "float") & (substr("`stk_mix2_t'", 1, 3) == "str")
quietly count if missing(mix1)
scalar stk_mix1_miss = r(N)
restore

* 3. sum() cross-statement isolation (no AST-address running-sum leak)
clear
set obs 6
gen double w = _n
quietly summarize w if sum(w) <= 6
scalar rsum_s1 = r(sum)
quietly summarize w if sum(w) <= 6
scalar rsum_s2 = r(sum)
gen double cs = sum(w)
quietly count if sum(w) > 6
scalar rsum_cnt = r(N)
scalar rsum_cs_last = cs[6]

* 4. c(userversion) and reshape long interleaving (program & foreach do NOT mutate userversion)
program drop _all
program define r2_rsh_helper
    version 14
    reshape long a z, i(id) j(t)
end
program define r2_rsh_user_helper
    version 17, user
    reshape long a z, i(id) j(t)
end
clear
set obs 2
gen int id = _n
gen double z1 = _n
gen double aux = _n * 100
gen double a1 = _n * 10
gen double z2 = _n + 1
gen double a2 = _n * 20
version 19
foreach k in 1 2 {
    version 14
}
scalar uv_after_loop = c(userversion)
preserve
r2_rsh_helper
quietly ds
local ord_prog "`r(varlist)'"
restore
preserve
r2_rsh_user_helper
quietly ds
local ord_user "`r(varlist)'"
restore
scalar uv_restored = c(userversion)
version 19
scalar rsh_prog_ok = ("`ord_prog'" == "id t a z aux")
scalar rsh_user_ok = ("`ord_user'" == "id t aux z a")

* 5. xtset checks duplicate & <delta time on missing panel IDs, while skipping missing time
clear
set obs 6
gen int pid = cond(_n <= 2, 1, .)
gen int tt = cond(_n == 1, 1, cond(_n == 2, 9, cond(_n == 3, 2, cond(_n == 4, 2, .))))
capture xtset pid tt
scalar rc_xt_miss_dup = _rc
replace tt = 5 if _n == 4
capture xtset pid tt, delta(4)
scalar rc_xt_miss_delta = _rc
replace tt = 6 if _n == 4
capture xtset pid tt, delta(2)
scalar rc_xt_miss_ok = _rc

* 6. separate: extended missing suffixes, >=9999 fallback, by(exp) r(9), multi-var r(103), string & numeric compress, .5 label
clear
set obs 8
gen int g = cond(_n <= 2, 0, cond(_n <= 4, 1, cond(_n <= 6, ., .a)))
gen double frac = cond(_n <= 4, 0.5, 1)
gen int big = cond(_n <= 4, 9998, 9999)
gen double v = _n
label var v "Verbose Label Ignored"
gen str6 sv = cond(mod(_n, 2) == 0, "ab", "xyz")
capture separate v, by(g frac)
scalar rc_sep_2var = _rc
capture separate v, by(g + 5)
scalar rc_sep_expr_bad = _rc
capture separate v if _n > 100, by(g)
scalar rc_sep_empty = _rc
local sep_empty_r "`r(varlist)'"
scalar sep_empty_clr = ("`sep_empty_r'" == "")
separate v, by(g) gen(em) missing
local sep_em_r "`r(varlist)'"
local sep_em_t : type em0
scalar sep_em_ok = ("`sep_em_r'" == "em0 em1 em_ em_a") & ("`sep_em_t'" == "byte")
separate v, by(big) gen(bg)
local sep_bg_r "`r(varlist)'"
scalar sep_bg_ok = ("`sep_bg_r'" == "bg1 bg2")
separate v, by(frac) gen(fr)
local sep_fr1_lbl : variable label fr1
scalar sep_fr_lbl_ok = ("`sep_fr1_lbl'" == "v, frac == .5")
separate sv if _n > 2, by(g) gen(qs)
local sep_qs_t : type qs1
scalar sep_qs_ok = ("`sep_qs_t'" == "str3")

* 7. power: p=0.5 (former SIGABRT), unequal sd, nratio/nfractional, exact binomial & Fisher, lrchi2, error guards
power twomeans 0 0.5, power(0.5) notitle
scalar pw_p05_N = r(N)
power twomeans 0 0.5, sd1(1) sd2(2)
scalar pw_uneq_N = r(N)
scalar pw_uneq_pa = r(power_a)
power twomeans 0 0.5, n(91)
scalar pw_n91_N = r(N)
scalar pw_n91_N1 = r(N1)
scalar pw_n91_N2 = r(N2)
power twomeans 0 0.5, n1(20) n2(35)
scalar pw_n1n2_nr = r(nratio)
power twomeans 0 0.5, n2(10) nratio(3)
scalar pw_n2nr_N1 = r(N1)
scalar pw_n2nr_N = r(N)
power twomeans 0 0.5, nfractional
scalar pw_frac_N = r(N)
power onemean 0 1, sd(2)
scalar pw_om_delta = r(delta)
scalar pw_om_nfrac_s = r(nfractional)
power onemean 0 1, n(20)
scalar pw_om_nfrac_p = missing(r(nfractional))
power onemean 0 0.5, n(1)
scalar pw_om_n1_miss = missing(r(power))
power oneproportion 0.25 0.45, test(wald)
scalar pw_op_wald_N = r(N)
power oneproportion 0.25 0.45, test(binomial) n(40)
scalar pw_op_bin_p = r(power)
capture power oneproportion 0.25 0.45, test(binomial)
scalar rc_pw_bin_non = _rc
power twoproportion 0.2 0.4, test(lrchi2)
scalar pw_tp_lr_N = r(N)
power twoproportions 0.2 0.4, test(fisher) n(60)
scalar pw_tp_fish_p = r(power)
capture power twoproportions 0.2 0.4, test(fisher)
scalar rc_pw_fish_non = _rc
capture power TWOMEANS 0 0.5
scalar rc_pw_uc = _rc
capture power twomeans 0 0.5, power(0.8) beta(0.2)
scalar rc_pw_pb = _rc
capture power twomeans 0 0.5, n(40) power(0.8)
scalar rc_pw_over = _rc
capture power twomeans 0 0.5, direction(lower)
scalar rc_pw_dir = _rc
capture power twomeans 0 0.5, n(12.5)
scalar rc_pw_nonint = _rc

* 8. frget value-label collision, tempname active frame cleanup, export delimited extended missing, version<13 tab trim, sysdir case
clear
set obs 3
gen int id = _n
gen int x = _n
label define shared_vl 1 "DstOne" 2 "DstTwo"
label values x shared_vl
frame create src_fr
frame src_fr {
    set obs 3
    gen int id = _n
    gen int y = _n
    label define shared_vl 1 "SrcOne" 2 "SrcTwo"
    label values y shared_vl
}
frlink 1:1 id, frame(src_fr)
frget y, from(src_fr)
local y_vlab : value label y
local x_l1 : label shared_vl 1
local y_l1 : label `y_vlab' 1
scalar frget_vl_ok = ("`y_vlab'" != "shared_vl") & ("`x_l1'" == "DstOne") & ("`y_l1'" == "SrcOne")
frame drop src_fr

program define r2_tmpframe_exit
    tempname tf
    frame create `tf'
    frame change `tf'
    set obs 2
    gen int z = _n
end
r2_tmpframe_exit
scalar cur_frame_default = ("`c(frame)'" == "default")

clear
set obs 4
gen int code = cond(_n == 1, 1, cond(_n == 2, ., cond(_n == 3, .a, .b)))
label define ext_vl 1 "Valid" .a "Refused"
label values code ext_vl
export delimited using "r2_ext_miss.csv", replace

version 12: local tab_v12 = char(9) + "abc"
version 13: local tab_v13 = char(9) + "abc"
scalar tab_v12_len = strlen("`tab_v12'")
scalar tab_v13_len = strlen("`tab_v13'")

* 9. Graphics & survival validation guards
clear
set obs 10
gen double t = _n
gen int d = mod(_n, 2)
gen double z = _n * 0.5
stset t, failure(d)
capture sts graph, ttex(2 3 "hi")
scalar rc_gr_ttex = _rc
capture scatter z t, mlabels(no_such_var)
scalar rc_gr_mlab = _rc
quietly scatter z t, name(PlotR2, replace)
capture graph export "r2_plot.png", name("PlotR2 ") replace
scalar rc_gr_trail = _rc
capture sts graph, addplot(scatter z)
scalar rc_sts_add_few = _rc
capture sts graph, addplot((line z t) (scatter z t))
scalar rc_sts_add_cmp = _rc
quietly stcox z
capture stcurve, survival width(-1)
scalar rc_stc_wneg = _rc
capture stcurve, survival addplot()
scalar rc_stc_addempty = _rc
capture stcurve, survival width(abc)
scalar rc_stc_wbad = _rc
* @OBSERVE
"#;

    let case = DiffCase::new(
        "crater_m3b_r2_data_runtime_wrangle_and_power_parity",
        script,
    )
    .require_scalars(counted(74, script_scalars(script)))
    .capture_output_files(["r2_keep.md", "r2_ext_miss.csv"])
    .tolerances(1e-5, 1e-4);

    run_case_from_env(&case, &GoldenStore::workspace_default())
        .expect("M3b R2 data/runtime/wrangle/power parity must match StataNow/SE 19.5");
}

#[test]
fn crater_m3b_r3_data_runtime_wrangle_power_and_export_parity() {
    let script = r#"
clear all

* 1. Nested do/run version isolation restores c(userversion), program version 10 vs 11, unbalanced reshape long
clear
set obs 3
gen int id = _n
gen double q1 = _n * 2
gen double mid = 50 + _n
gen double p1 = _n * 10
gen double q2 = _n * 3
gen double p2 = _n * 20

version 19
do "r3_sub_v15.do"
scalar uv_after_do = c(userversion)
scalar v_after_do = c(version)
preserve
reshape long p q, i(id) j(t)
quietly ds
local ord_after_do "`r(varlist)'"
restore

run "r3_sub_v15.do"
scalar uv_after_run = c(userversion)
preserve
reshape long p q, i(id) j(t)
quietly ds
local ord_after_run "`r(varlist)'"
restore

program drop _all
program define r3_rsh_v10
    version 10
    reshape long p q, i(id) j(t)
end
program define r3_rsh_v11
    version 11
    reshape long p q, i(id) j(t)
end
preserve
r3_rsh_v10
quietly ds
local ord_v10 "`r(varlist)'"
restore
preserve
r3_rsh_v11
quietly ds
local ord_v11 "`r(varlist)'"
restore
scalar rsh_nested_ok = ("`ord_after_do'" == "id t p q mid") ///
    & ("`ord_after_run'" == "id t p q mid") ///
    & ("`ord_v10'" == "id t mid q p") ///
    & ("`ord_v11'" == "id t p q mid")

* Unbalanced stubs under userversion < 19: stubs with j_last keep dataset position; missing-at-j_last append in arg order
clear
set obs 2
gen int id = _n
gen double u1 = _n
gen double v1 = _n * 5
gen double u2 = _n + 1
gen double keepcol = 9
gen double v2 = _n * 6
gen double u3 = _n + 2
gen double w1 = 4
preserve
version 16
reshape long u v w, i(id) j(t)
quietly ds
local ord_unbal_16 "`r(varlist)'"
restore
preserve
version 19
reshape long u v w, i(id) j(t)
quietly ds
local ord_unbal_19 "`r(varlist)'"
restore
scalar rsh_unbal_ok = ("`ord_unbal_16'" == "id t keepcol u v w") ///
    & ("`ord_unbal_19'" == "id t u v w keepcol")

* 2. stack: single-group into() & case-sensitive INTO() fail with r(198) preserving dataset
clear
set obs 6
gen byte k1 = _n
gen int k2 = 20 + _n
gen double sentinel_col = 500 + _n
capture stack k1 k2, into(c1 c2)
scalar rc_stk_1grp = _rc
capture stack k1 k2, into(c1 c2) clear
scalar rc_stk_1grp_clr = _rc
capture stack k1 k2, INTO(c1) clear
scalar rc_stk_uc_into = _rc
capture confirm variable sentinel_col
scalar stk_sentinel_kept = (_rc == 0) & (_N == 6)

* 3. separate: negative + missing always use _ / _a suffixes even under sequential
clear
set obs 6
gen double val = _n * 2
gen double grp = cond(_n == 1, -7, cond(_n == 2, -1, cond(_n == 3, 4, cond(_n == 4, ., cond(_n == 5, .a, .m)))))
separate val, by(grp) gen(sn) missing
local sep_neg "`r(varlist)'"
separate val, by(grp) gen(sq) missing sequential
local sep_seq "`r(varlist)'"
scalar sep_neg_ok = ("`sep_neg'" == "sn1 sn2 sn3 sn_ sn_a sn_m") ///
    & ("`sep_seq'" == "sq1 sq2 sq3 sq_ sq_a sq_m")

* 4. collect export & graph export: quoted leading spaces, case-sensitive options/extensions, sentinel preservation
file open fh using "r3_memo.md", write replace text
file write fh "MEMO_SENTINEL" _n
file close fh
file open fh using "r3_old.md", write replace text
file write fh "OLD_SENTINEL" _n
file close fh
file open fh using "r3_uc.MD", write replace text
file write fh "UC_MD_SENTINEL" _n
file close fh
file open fh using "r3_g1.svg", write replace text
file write fh "SVG1_SENTINEL" _n
file close fh
file open fh using "r3_g2.svg", write replace text
file write fh "SVG2_SENTINEL" _n
file close fh

clear
set obs 10
gen int a = mod(_n, 2)
gen double b = _n * 1.25
table (a), statistic(frequency)
capture collect export " r3_memo.md", replace
scalar rc_col_leadsp = _rc
capture confirm file " r3_memo.md"
scalar col_leadsp_exists = (_rc == 0)
capture collect export "r3_old.md", as(markdown) REPLACE
scalar rc_col_uc_rep = _rc
capture collect export "r3_uc.MD", replace
scalar rc_col_uc_ext = _rc
capture collect export "r3_fresh.md", AS(markdown) replace
scalar rc_col_uc_as = _rc
capture collect export "r3_longext.markdown", replace
scalar rc_col_md_ext = _rc

scatter b a, name(R3Plot, replace) nodraw
capture graph export "r3_g1.svg", name(R3Plot) replace as(SVG)
scalar rc_gexp_uc_as = _rc
capture graph export "r3_g2.svg", REPLACE name(R3Plot)
scalar rc_gexp_uc_rep = _rc

* 5. power: equal-tailed Fisher exact, n1()+nratio() floor, n1(1), infeasible r(498), fallback, guards & abbreviations
power twoproportions 0.08 0.48, n1(11) n2(29) test(fisher)
scalar pw_fish_a = r(power)
power twoproportions 0.22 0.42, n1(15) n2(27) test(fisher)
scalar pw_fish_b = r(power)
power twomeans 2 2.7, n1(17) nrat(0.6)
scalar pw_nr_N1 = r(N1)
scalar pw_nr_N2 = r(N2)
scalar pw_nr_p = r(power)
power twoproportions 0.15 0.45, n1(19) nratio(1.4)
scalar pw_pr_N2 = r(N2)
scalar pw_pr_p = r(power)
power twomeans 0 0.6, n1(1) n2(18)
scalar pw_n1_one_p = r(power)
power twomeans 0 0.6, n(40) onesid
scalar pw_onesid_p = r(power)
power twomeans 0 0.6, power(0.8) nfrac
scalar pw_nfrac_N = r(N)

capture power twoproportions 0.5, n(36) power(0.995)
scalar rc_pw_infeas_tp = _rc
capture power twoproportions 0.15, n(20) power(0.95) dir(lower)
scalar rc_pw_infeas_tp_lo = _rc
power oneproportion 0.25, n(12) power(0.95) dir(lower)
scalar pw_op_lower_d = r(delta)
power oneproportion 0.20, n(12) power(0.95) dir(lower)
scalar pw_op_fallback_d = r(delta)
capture power oneproportion 0.10, n(12) power(0.95) dir(lower) onesided
scalar rc_pw_infeas_op1 = _rc
capture power onemean 2, n(25)
scalar rc_pw_no_pow = _rc
capture power twomeans 0 0.5, n(50) n(40)
scalar rc_pw_dup_n = _rc
capture power twomeans 0 0.5, n(50) n1(20) n2(30)
scalar rc_pw_3n = _rc
capture power twoproportions 0.2 0.4, n(50) n1(20) nratio(1.5)
scalar rc_pw_n_n1_nr = _rc
capture power twomeans 0 0.5, Alpha(0.05)
scalar rc_pw_uc_alpha = _rc
capture power oneproportion 0.2 0.4, test(Wald)
scalar rc_pw_uc_test = _rc

* 6. Graphics & survival: tt("x") ok, bare tt r(198), sts addplot if/option guards, stcurve survival/cumhaz width(0)
clear
set obs 24
gen double tm = 1 + mod(_n * 5, 19)
gen byte fl = mod(_n, 3) != 0
gen double z = sin(_n * 0.4)
capture scatter z tm, tt("Top Title") nodraw
scalar rc_sc_tt_ok = _rc
capture scatter z tm, tt nodraw
scalar rc_sc_tt_bare = _rc
stset tm, failure(fl)
capture sts graph, addplot(scatter z tm, nonexistentopt) nodraw
scalar rc_sts_add_opt = _rc
capture sts graph, addplot(line z tm if missing_var_xyz) nodraw
scalar rc_sts_add_if = _rc
quietly stcox z
capture stcurve, survival width(0) nodraw
scalar rc_stc_surv_w0 = _rc
capture stcurve, cumhaz width(0) nodraw
scalar rc_stc_cumhaz_w0 = _rc
capture stcurve, hazard width(0) nodraw
scalar rc_stc_haz_w0 = _rc
* @OBSERVE
"#;

    let case = DiffCase::new(
        "crater_m3b_r3_data_runtime_wrangle_power_and_export_parity",
        script,
    )
    .with_input_file("r3_sub_v15.do", b"version 15\n".to_vec())
    .require_scalars(counted(46, script_scalars(script)))
    .capture_output_files([
        "r3_memo.md",
        "r3_old.md",
        "r3_uc.MD",
        "r3_g1.svg",
        "r3_g2.svg",
    ])
    .tolerances(1e-5, 1e-4);

    run_case_from_env(&case, &GoldenStore::workspace_default())
        .expect("M3b R3 data/runtime/wrangle/power/export parity must match StataNow/SE 19.5");
}

#[test]
fn crater_m3b_r4_data_graphics_survival_wrangle_and_power_parity() {
    let script = r#"
clear all

* 1. graph export rejects uppercase inferred file extensions while preserving sentinels
set obs 20
gen int id = _n
gen int grp = 1 + mod(_n, 3)
gen double t = 1 + mod(_n * 5, 17)
gen byte d = mod(_n, 3) != 0
gen double zz = 1 - t / 25
gen int fw = 1 + mod(_n, 2)

file open sfh using "r4_fig.SVG", write replace text
file write sfh "SVG_SENTINEL" _n
file close sfh
file open sfh using "r4_img.PNG", write replace text
file write sfh "PNG_SENTINEL" _n
file close sfh

quietly scatter zz t, name(R4Plot, replace)
capture graph export "r4_fig.SVG", name("R4Plot") replace
scalar rc_gexp_uc_svg = _rc
capture graph export "r4_img.PNG", name("R4Plot") replace
scalar rc_gexp_uc_png = _rc
capture graph export "r4_ok.svg", name("R4Plot") replace
scalar rc_gexp_ok_svg = _rc

* 2. sts graph, addplot(...) supports full twoway options, repeated styles, and weights while rejecting bad options
quietly stset t, failure(d)
capture sts graph, addplot(line zz t, sort cmissing(n)) nodraw
scalar rc_ap_cmiss = _rc
capture sts graph, addplot(scatter zz t, mstyle(p1)) nodraw
scalar rc_ap_mstyle = _rc
capture sts graph, addplot(line zz t, sort lcolor(navy) lcolor(cranberry)) nodraw
scalar rc_ap_repop = _rc
capture sts graph, addplot(bar zz t, bcolor(gs10)) nodraw
scalar rc_ap_bcolor = _rc
capture sts graph, addplot(scatter zz t [fw=fw]) nodraw
scalar rc_ap_fw = _rc
capture sts graph, addplot(scatter zz t, mlabel(id) mlabvposition(grp)) nodraw
scalar rc_ap_mlabvp = _rc
capture sts graph, addplot(line zz t, nonexistentopt) nodraw
scalar rc_ap_badopt = _rc

* 3. reshape long program version 10 vs 10.1 boundary
program drop _all
program define r4_rsh_v100
    version 10
    reshape long p q, i(id) j(t)
end
program define r4_rsh_v101
    version 10.1
    reshape long p q, i(id) j(t)
end
clear
set obs 2
gen int id = _n
gen double q1 = 1
gen double keepcol = 7
gen double p1 = 2
gen double q2 = 3
gen double p2 = 4
preserve
r4_rsh_v100
quietly ds
local ord_100 "`r(varlist)'"
restore
preserve
r4_rsh_v101
quietly ds
local ord_101 "`r(varlist)'"
restore
scalar rsh_v101_ok = ("`ord_100'" == "id t keepcol q p") & ("`ord_101'" == "id t p q keepcol")

* 4. separate with string by-variable and missing ("") sorts "" last with _ suffix
clear
set obs 6
gen double v = _n * 2
gen str5 s = cond(_n <= 2, "beta", cond(_n <= 4, "", "alpha"))
separate v, by(s) missing
local sep_s_vars "`r(varlist)'"
quietly summarize v1
scalar sep_s_v1_sum = r(sum)
scalar sep_s_ok = ("`sep_s_vars'" == "v1 v2 v_")

* 5. stack rejects _stack in varlist with r(110), allows unrelated _stack in dataset
clear
set obs 5
gen double x = _n
gen double y = _n * 3
gen double _stack = 77
preserve
capture stack x _stack, into(v) clear
scalar rc_stk_self = _rc
restore
preserve
capture stack x y, into(v) clear
scalar rc_stk_other = _rc
restore

* 6. power allocation floor r(498), exact+nfractional, method guards, dup flags, direction abbrevs, power<=alpha
capture power twomeans 0 0.5, n1(4) nratio(0.2)
scalar rc_pw_n1_zero = _rc
power twomeans 0 0.5, n1(5) nratio(0.2)
scalar pw_n1_one_n2 = r(N2)
scalar pw_n1_one_p = r(power)
capture power twoproportions 0.2 0.5, n(5) nratio(9)
scalar rc_pw_n_zero = _rc
capture power twoproportions 0.2 0.5, n2(4) nratio(9)
scalar rc_pw_n2_zero = _rc
capture power twoproportions 0.25 0.55, n(25) test(fisher) nfractional
scalar rc_pw_fish_nf = _rc
capture power oneproportion 0.25 0.55, n(25) test(binomial) nfractional
scalar rc_pw_bin_nf = _rc
capture power onemean 0 0.5, n1(30)
scalar rc_pw_om_n1 = _rc
capture power twomeans 0 0.5, n(80) sd1(2)
scalar rc_pw_tm_sd1only = _rc
capture power twomeans 0 0.5, n(80) diff(0.2)
scalar rc_pw_tm_diff2 = _rc
capture power twomeans 0 0.5, n(80) onesided onesided
scalar rc_pw_dup_1s = _rc
capture power twomeans 0, n(35) power(0.8) direction(upp)
scalar rc_pw_dir_upp = _rc
capture power twomeans 0, n(35) power(0.8) direction(lowe)
scalar rc_pw_dir_lowe = _rc
capture power twomeans 0, n(35) power(0.8) direction(U)
scalar rc_pw_dir_uc = _rc
capture power twomeans 0 0.5, n(35) direction(u)
scalar rc_pw_dir_2arg = _rc
capture power twomeans 0, n(35) power(0.02)
scalar rc_pw_le_alpha = _rc
* @OBSERVE
"#;

    let case = DiffCase::new(
        "crater_m3b_r4_data_graphics_survival_wrangle_and_power_parity",
        script,
    )
    .require_scalars(counted(31, script_scalars(script)))
    .capture_output_files(["r4_fig.SVG", "r4_img.PNG"])
    .tolerances(1e-5, 1e-4);

    run_case_from_env(&case, &GoldenStore::workspace_default())
        .expect("M3b R4 data/graphics/survival/wrangle/power parity must match StataNow/SE 19.5");
}

#[test]
fn crater_m3b_r5_data_addplot_separate_gexp_and_power_parity() {
    let script = r#"
clear all

* 1. graph export format-specific option validation (preserving sentinels before any overwrite)
set obs 48
gen double tm = 1 + mod(_n * 5, 19)
gen double tm2 = tm + 1.5
gen byte fl = mod(_n, 3) != 0
gen double z = 1.1 - tm / 24
gen double lo = z - 0.08
gen double hi = z + 0.08
gen int fw = 1 + mod(_n, 3)
gen int grp = 1 + mod(_n, 4)

file open sfh using "r5_sent_svg.svg", write replace text
file write sfh "R5_SVG_KEEP" _n
file close sfh
file open sfh using "r5_sent_png.png", write replace text
file write sfh "R5_PNG_KEEP" _n
file close sfh
file open sfh using "r5_sent_pdf.pdf", write replace text
file write sfh "R5_PDF_KEEP" _n
file close sfh

quietly scatter z tm, name(R5Fig, replace)
capture graph export "r5_sent_svg.svg", name("R5Fig") replace cmyk
scalar rc_ge_svg_cmyk = _rc
capture graph export "r5_sent_svg.svg", name("R5Fig") replace logo(off)
scalar rc_ge_svg_logo = _rc
capture graph export "r5_sent_svg.svg", name("R5Fig") replace orientation(landscape)
scalar rc_ge_svg_orient = _rc
capture graph export "r5_sent_png.png", name("R5Fig") replace preview
scalar rc_ge_png_prev = _rc
capture graph export "r5_sent_png.png", name("R5Fig") replace cmyk(on)
scalar rc_ge_png_cmyk = _rc
capture graph export "r5_sent_pdf.pdf", name("R5Fig") replace preview(on)
scalar rc_ge_pdf_prev = _rc
capture graph export "r5_sent_pdf.pdf", name("R5Fig") replace width(400)
scalar rc_ge_pdf_w = _rc
capture graph export "r5_ok.pdf", name("R5Fig") replace cmyk(on) orientation(landscape) logo(off) mag(95)
scalar rc_ge_pdf_ok = _rc
capture graph export "r5_ok.eps", name("R5Fig") replace preview(on) cmyk(off)
scalar rc_ge_eps_ok = _rc

* 2. sts graph, addplot(...) full plot-type & option coverage (no renderer r(199) leak, strict badopt/arity/if guards)
quietly stset tm, failure(fl)
local ap_ok = 1
foreach spec in ///
    "histogram z, bin(7)" ///
    "histogram z, width(.12) start(0)" ///
    "histogram z, frequency" ///
    "histogram z, percent" ///
    "histogram z, fraction" ///
    "histogram z, density gap(8)" ///
    "histogram grp, discrete" ///
    "histogram z, horizontal" ///
    "kdensity z, epanechnikov" ///
    "kdensity z, biweight bw(.18)" ///
    "kdensity z, horizontal" ///
    "kdensity z [fw=fw]" ///
    "bar z tm, horizontal" ///
    "bar z tm, base(.15)" ///
    "scatter z tm, recast(dropline)" ///
    "scatter z tm, yaxis(3)" ///
    "line z tm, sort recast(spike)" ///
    "rcap lo hi tm, recast(rspike)" ///
    "rcapsym lo hi tm, horizontal" ///
    "lfit z tm [aw=fw]" ///
    "lfit z tm [fw=fw]" ///
    "qfit z tm [fw=fw]" ///
    "lfitci z tm [fw=fw]" ///
    "lfitci z tm, fitplot(connected)" ///
    "dot z tm, ndots(16)" ///
    "pcarrow lo tm hi tm2, barbsize(2) msize(3)" ///
    "fpfit z tm, estcmd(regress)" ///
    "function y = 1 - x/24, range(0 19) droplines(4 12)" {
    capture sts graph, addplot(`spec') nodraw
    if _rc != 0 {
        local ap_ok = 0
    }
}
scalar ap_all_valid_ok = `ap_ok'
capture sts graph, addplot(scatter z tm, badopt_xyz) nodraw
scalar rc_ap_r5_badopt = _rc
capture sts graph, addplot(scatter z) nodraw
scalar rc_ap_r5_few = _rc
capture sts graph, addplot(scatter z tm if no_such_var_r5) nodraw
scalar rc_ap_r5_if = _rc
capture sts graph, addplot(twoway scatter z tm) nodraw
scalar rc_ap_r5_tw = _rc

* 3. separate 31-char stub with extended missing (.a) returns r(198) cleanly (no panic) and preserves dataset
clear
set obs 3
gen double v = _n * 2
gen double g = cond(_n == 1, 1, cond(_n == 2, .a, 2))
capture separate v, by(g) generate(stub123456789012345678901234567) missing
scalar rc_sep_long_miss = _rc
quietly ds
local sep_after "`r(varlist)'"
scalar sep_preserved_ok = ("`sep_after'" == "v g")

* 4. power feasibility boundaries, nfractional df rules, strict oneproportion direction(), option abbreviations
capture power twomeans 0 0.4, power(0.02)
scalar rc_pw_tm_n_lt = _rc
capture power twomeans 0 0.4, power(0.05)
scalar rc_pw_tm_n_eq = _rc
capture power onemean 0 0.4, power(0.05)
scalar rc_pw_om_n_eq = _rc
capture power twoproportions 0.3 0.5, power(0.05)
scalar rc_pw_tp_n_eq = _rc
capture power oneproportion 0.3 0.5, power(0.02)
scalar rc_pw_op_n_lt = _rc
capture power oneproportion 0.3 0.5, power(0.05)
scalar rc_pw_op_n_infeas = _rc
power oneproportion 0.5 0.6, power(0.05)
scalar pw_op_n_eq_N = r(N)

capture power twomeans 0, n(44) power(0.051)
scalar rc_pw_tm_eff_ok = _rc
capture power twomeans 0, n(44) power(0.049)
scalar rc_pw_tm_eff_lt = _rc
capture power onemean 0, n(44) power(0.051)
scalar rc_pw_om_eff_ok = _rc
capture power onemean 0, n(44) power(0.049)
scalar rc_pw_om_eff_lt = _rc
capture power oneproportion 0.4, n(44) power(0.05)
scalar rc_pw_op_eff_eq = _rc
capture power twoproportions 0.4, n(88) power(0.05)
scalar rc_pw_tp_eff_eq = _rc

power twomeans 0 0.6, n(5) nratio(9) nfractional
scalar pw_tm_nf_n1 = r(N1)
scalar pw_tm_nf_n2 = r(N2)
scalar pw_tm_nf_p = r(power)
capture power twomeans 0 0.6, n(5) nratio(9) sd1(1) sd2(2) nfractional
scalar rc_pw_tm_nf_un = _rc
power twomeans 0 0.6, n(3) nratio(1) sd1(1) sd2(2) nfractional
scalar pw_tm_nf_un3_p = r(power)
capture power twomeans 0 0.6, n(2) nratio(1) nfractional
scalar rc_pw_tm_nf_n2 = _rc

capture power oneproportion 0.50, n(2) power(0.99)
scalar rc_pw_op_hi_infeas = _rc
power oneproportion 0.85, n(10) power(0.95) direction(lower)
scalar pw_op_hi_lo_pa = r(pa)
capture power oneproportion 0.20, n(10) power(0.95) direction(lower) onesided
scalar rc_pw_op_lo_infeas = _rc

capture power twomeans 0 0.5, tab
scalar rc_pw_tab = _rc
capture power twomeans 0 0.5, notab
scalar rc_pw_notab = _rc
capture power twomeans 0 0.5, noti
scalar rc_pw_noti = _rc
capture power twomeans 0 0.5, par
scalar rc_pw_par = _rc
* @OBSERVE
"#;

    let case = DiffCase::new(
        "crater_m3b_r5_data_addplot_separate_gexp_and_power_parity",
        script,
    )
    .require_scalars(counted(42, script_scalars(script)))
    .capture_output_files(["r5_sent_svg.svg", "r5_sent_png.png", "r5_sent_pdf.pdf"])
    .tolerances(1e-5, 1e-4);

    run_case_from_env(&case, &GoldenStore::workspace_default()).expect(
        "M3b R5 data/addplot/separate/graph-export/power parity must match StataNow/SE 19.5",
    );
}

#[test]
fn crater_m3b_r6_data_file_guards_addplot_and_power_parity() {
    let script = r#"
clear all
set obs 45
gen int g = mod(_n, 3)
gen double x = mod(_n * 7, 13)
gen double y = 3 + 1.5 * x + 2.5 * g + mod(_n, 5)
gen str4 s = "txt"
gen double t = 1 + mod(_n * 5, 19)
gen byte d = mod(_n, 3) != 0

* 1. export delimited case-sensitivity & duplicate guards (preserving sentinel files)
file open fh using "r6_csv_rep.csv", write replace text
file write fh "R6_CSV_REP_KEEP" _n
file close fh
file open fh using "r6_csv_nl.csv", write replace text
file write fh "R6_CSV_NL_KEEP" _n
file close fh
file open fh using "r6_csv_dup.csv", write replace text
file write fh "R6_CSV_DUP_KEEP" _n
file close fh

capture export delimited g s using "r6_csv_rep.csv", REPLACE
scalar rc_ed_uc_rep = _rc
capture export delimited g s using "r6_csv_nl.csv", replace NOLABEL
scalar rc_ed_uc_nl = _rc
capture export delimited g s using "r6_csv_dup.csv", replace nolab nolabel
scalar rc_ed_dup_nl = _rc

* 2. graph export integer mag(), nofontface, duplicate fontface(), pathprefix() format guards (preserving sentinels)
quietly scatter y x, name(R6Plot, replace)
file open fh using "r6_ge_mag.pdf", write replace text
file write fh "R6_MAG_KEEP" _n
file close fh
file open fh using "r6_ge_noff.svg", write replace text
file write fh "R6_NOFF_KEEP" _n
file close fh
file open fh using "r6_ge_dupff.svg", write replace text
file write fh "R6_DUPFF_KEEP" _n
file close fh
file open fh using "r6_ge_pp.png", write replace text
file write fh "R6_PP_KEEP" _n
file close fh

capture graph export "r6_ge_mag.pdf", name(R6Plot) replace mag(95.5)
scalar rc_ge_mag_frac = _rc
capture graph export "r6_ge_noff.svg", name(R6Plot) replace nofontface
scalar rc_ge_noff = _rc
capture graph export "r6_ge_dupff.svg", name(R6Plot) replace fontface(Arial) fontface(Helvetica)
scalar rc_ge_dupff = _rc
capture graph export "r6_ge_pp.png", name(R6Plot) replace pathprefix(figs)
scalar rc_ge_pp_png = _rc
capture graph export "r6_ge_pp_ok.svg", name(R6Plot) replace pathprefix(figs)
scalar rc_ge_pp_svg = _rc

* 3. sts graph, addplot(...) strict arity, plot-family options, function vars, numeric type, fweight, bin(), mlabel()
quietly stset t, failure(d)
capture sts graph, addplot(histogram y x) nodraw
scalar rc_ap_hist_2v = _rc
capture sts graph, addplot(kdensity y x) nodraw
scalar rc_ap_kd_2v = _rc
capture sts graph, addplot(scatter y x, bin(7)) nodraw
scalar rc_ap_scat_bin = _rc
capture sts graph, addplot(function y = unknown_var_r6 + x) nodraw
scalar rc_ap_fn_miss = _rc
capture sts graph, addplot(scatter s x) nodraw
scalar rc_ap_str_var = _rc
capture sts graph, addplot(lfit y x [fw=0.5]) nodraw
scalar rc_ap_fw_frac = _rc
capture sts graph, addplot(histogram y, bin(-1)) nodraw
scalar rc_ap_bin_neg = _rc
capture sts graph, addplot(scatter y x, mlabel(no_such_lbl_r6)) nodraw
scalar rc_ap_mlab_miss = _rc

* 4. power twomeans min-N r(498), onesided proportion closed-form N, effect-solving r(power_a)
capture power twomeans 0 4, nratio(9) nfractional
scalar rc_pw_tm_smalln = _rc
capture power twomeans 0 10, nratio(1) nfractional
scalar rc_pw_tm_smalln1 = _rc
power twomeans 0 2, nratio(9) nfractional
scalar pw_tm_2_n1 = r(N1)
scalar pw_tm_2_n = r(N)

power twoproportions 0.2 0.5, power(0.05) onesided
scalar pw_tp_1s_N = r(N)
scalar pw_tp_1s_pa = r(power_a)
power oneproportion 0.2 0.45, power(0.06) onesided
scalar pw_op_1s_N = r(N)
scalar pw_op_1s_pa = r(power_a)
power oneproportion 0.5 0.6, power(0.01) onesided
scalar pw_op_1s01_N = r(N)
power twoproportions 0.5 0.6, power(0.01) onesided
scalar pw_tp_1s01_N = r(N)

power onemean 0, n(24) power(0.7)
scalar pw_om_eff_pa = r(power_a)
scalar pw_om_eff_d = r(delta)
power oneproportion 0.25, n(16) power(0.9) dir(upper)
scalar pw_op_eff_pa = r(power_a)
scalar pw_op_eff_d = r(delta)
* @OBSERVE
"#;

    let case = DiffCase::new(
        "crater_m3b_r6_data_file_guards_addplot_and_power_parity",
        script,
    )
    .require_scalars(counted(30, script_scalars(script)))
    .capture_output_files([
        "r6_csv_rep.csv",
        "r6_csv_nl.csv",
        "r6_csv_dup.csv",
        "r6_ge_mag.pdf",
        "r6_ge_noff.svg",
        "r6_ge_dupff.svg",
        "r6_ge_pp.png",
    ])
    .tolerances(1e-5, 1e-4);

    run_case_from_env(&case, &GoldenStore::workspace_default())
        .expect("M3b R6 data/file-guards/addplot/power parity must match StataNow/SE 19.5");
}

#[test]
fn crater_m3b_r7_data_file_guards_addplot_and_power_parity() {
    let script = r#"
clear all
set obs 50
gen int g = mod(_n, 3)
gen double x = mod(_n * 7, 13)
gen double y = 3 + 1.5 * x + 2.5 * g + mod(_n, 5)
gen str4 s = "foo"
gen double t = 1 + mod(_n * 5, 19)
gen byte d = mod(_n, 3) != 0

* 1. export delimited: export-specific delimiter validation, abbreviations, and quote output
file open fh using "r7_ed_comma.csv", write replace text
file write fh "R7_ED_COMMA_KEEP" _n
file close fh
file open fh using "r7_ed_tabuc.csv", write replace text
file write fh "R7_ED_TABUC_KEEP" _n
file close fh
file open fh using "r7_ed_sub.csv", write replace text
file write fh "R7_ED_SUB_KEEP" _n
file close fh
file open fh using "r7_ed_spc.csv", write replace text
file write fh "R7_ED_SPC_KEEP" _n
file close fh

capture export delimited g s using "r7_ed_comma.csv", replace delim(comma)
scalar rc_ed_comma = _rc
capture export delimited g s using "r7_ed_tabuc.csv", replace delimiter(TAB)
scalar rc_ed_tabuc = _rc
capture export delimited g s using "r7_ed_sub.csv", replace delim(tab, bad)
scalar rc_ed_sub = _rc
capture export delimited g s using "r7_ed_spc.csv", replace delim(space)
scalar rc_ed_spc = _rc
export delimited g s using "r7_ed_quote.csv", replace q
capture export delimited g s using "r7_ed_empty.csv", replace delimiter()
scalar rc_ed_empty = _rc
capture export delimited g s using "r7_ed_dataf.csv", replace dataf
scalar rc_ed_dataf = _rc
capture export delimited g s using "r7_ed_pipe.csv", replace delim("|")
scalar rc_ed_pipe = _rc

* 2. graph export: strict integer syntax, PNG 8..=16000 bounds, PDF vs EPS mag(), PS/SVG options
quietly scatter y x, name(R7Plot, replace)
file open fh using "r7_ge_m100.pdf", write replace text
file write fh "R7_GE_M100_KEEP" _n
file close fh
file open fh using "r7_ge_m1e2.pdf", write replace text
file write fh "R7_GE_M1E2_KEEP" _n
file close fh
file open fh using "r7_ge_w4.png", write replace text
file write fh "R7_GE_W4_KEEP" _n
file close fh
file open fh using "r7_ge_w100f.png", write replace text
file write fh "R7_GE_W100F_KEEP" _n
file close fh
file open fh using "r7_ge_ph.ps", write replace text
file write fh "R7_GE_PH_KEEP" _n
file close fh

capture graph export "r7_ge_m100.pdf", name(R7Plot) replace mag(100.0)
scalar rc_ge_m100 = _rc
capture graph export "r7_ge_m1e2.pdf", name(R7Plot) replace mag(1e2)
scalar rc_ge_m1e2 = _rc
capture graph export "r7_ge_w4.png", name(R7Plot) replace width(4)
scalar rc_ge_w4 = _rc
capture graph export "r7_ge_w100f.png", name(R7Plot) replace width(100.0)
scalar rc_ge_w100f = _rc
capture graph export "r7_ge_ph.ps", name(R7Plot) replace pageheight(11)
scalar rc_ge_ph = _rc
capture graph export "r7_ge_w8.png", name(R7Plot) replace width(8)
scalar rc_ge_w8 = _rc
capture graph export "r7_ge_eps0.eps", name(R7Plot) replace mag(0)
scalar rc_ge_eps0 = _rc
capture graph export "r7_ge_eps1001.eps", name(R7Plot) replace mag(1001)
scalar rc_ge_eps1001 = _rc
capture graph export "r7_ge_svgcs.svg", name(R7Plot) replace clipstroke(on)
scalar rc_ge_svgcs = _rc

* 3. sts graph, addplot(...): plot-type weights, option families, mlabel/bin/range/bwidth/immediate/tsline
quietly stset t, failure(d)
capture sts graph, addplot(scatter y x [fw=0.5]) nodraw
scalar rc_ap_sc_fw = _rc
capture sts graph, addplot(bar y x [fw=0.5]) nodraw
scalar rc_ap_bar_fw = _rc
capture sts graph, addplot(qfit y x [fw=0.5]) nodraw
scalar rc_ap_qfit_fw = _rc
capture sts graph, addplot(lfit y x [fw=0.5]) nodraw
scalar rc_ap_lfit_fw = _rc
capture sts graph, addplot(histogram y [fw=-1]) nodraw
scalar rc_ap_hist_neg = _rc
capture sts graph, addplot(scatter y x [iw=0.5]) nodraw
scalar rc_ap_sc_iw = _rc
capture sts graph, addplot(scatter y x, mlabel()) nodraw
scalar rc_ap_ml_empty = _rc
capture sts graph, addplot(scatter y x, mlabels(no_such_ml_r7)) nodraw
scalar rc_ap_mls_miss = _rc
capture sts graph, addplot(scatter y x, mlabvposition(y x)) nodraw
scalar rc_ap_mlvp_2 = _rc
capture sts graph, addplot(scatter y x, barwidth(0.5)) nodraw
scalar rc_ap_sc_bw = _rc
capture sts graph, addplot(lfit y x, kernel(gaussian)) nodraw
scalar rc_ap_lf_kern = _rc
capture sts graph, addplot(lfit y x, atobs) nodraw
scalar rc_ap_lf_atobs = _rc
capture sts graph, addplot(qfit y x, atobs) nodraw
scalar rc_ap_qf_atobs = _rc
capture sts graph, addplot(lfitci y x, nofit) nodraw
scalar rc_ap_lfci_nf = _rc
capture sts graph, addplot(lpolyci y x, pwidth(1) var(1)) nodraw
scalar rc_ap_lpci_pw = _rc
capture sts graph, addplot(pcarrowi 0.2 5 0.8 15, barbsize(2)) nodraw
scalar rc_ap_pcai = _rc
capture sts graph, addplot(histogram y, bin(3) width(1)) nodraw
scalar rc_ap_h_bw = _rc
capture sts graph, addplot(histogram y, bin(1.5)) nodraw
scalar rc_ap_h_b15 = _rc
capture sts graph, addplot(function y = sin(x), range(no_such_rg_r7)) nodraw
scalar rc_ap_fn_rg = _rc
capture sts graph, addplot(kdensity y, bwidth(-1)) nodraw
scalar rc_ap_kd_bw = _rc
capture sts graph, addplot(scatteri bogus) nodraw
scalar rc_ap_sci_bad = _rc
capture sts graph, addplot(scatteri 0.5) nodraw
scalar rc_ap_sci_1 = _rc
capture sts graph, addplot(pci 1 2) nodraw
scalar rc_ap_pci_2 = _rc
capture sts graph, addplot(tsline y) nodraw
scalar rc_ap_ts_nots = _rc

* 4. power: twomeans integer vs fractional min-N, lrchi2 onesided, oneproportion fallback, onemean alpha, options
power twomeans 0 6
scalar pw_tm6_N = r(N)
scalar pw_tm6_pa = r(power_a)
capture power twomeans 0 6, nfractional
scalar rc_pw_tm6_nf = _rc
power twomeans 0 4, nratio(2)
scalar pw_tm4r2_N1 = r(N1)
scalar pw_tm4r2_N2 = r(N2)
scalar pw_tm4r2_pa = r(power_a)
power twomeans 0 3, nratio(4)
scalar pw_tm3r4_N = r(N)
power twomeans 0 1, power(0.06)
scalar pw_tm1p06_N = r(N)
capture power twomeans 0 2.5, nratio(2) knownsd nfractional
scalar rc_pw_tm_ks_nf = _rc
power twoproportions 0.1 0.9, test(lrchi2) onesided
scalar pw_lr1_N = r(N)
scalar pw_lr1_pa = r(power_a)
power twoproportions 0.2 0.5, test(lrchi2) onesided nratio(2)
scalar pw_lr2_N = r(N)
scalar pw_lr2_pa = r(power_a)
power twoproportions 0.2 0.5, test(lrchi2) onesided nfractional
scalar pw_lr3_N = r(N)
capture power onemean 0, n(40) power(0.05)
scalar rc_pw_om_eqa = _rc
power oneproportion 0.80, n(12) power(0.95)
scalar pw_op80_d = r(delta)
capture power twomeans 0 1, table notable
scalar rc_pw_tab_conf = _rc
capture power twomeans 0 1, notable notable
scalar rc_pw_notab_dup = _rc
capture power twomeans 0 1, nohead
scalar rc_pw_nohead = _rc
capture power twomeans 0 1, noleg
scalar rc_pw_noleg = _rc
* @OBSERVE
"#;

    let case = DiffCase::new(
        "crater_m3b_r7_data_file_guards_addplot_and_power_parity",
        script,
    )
    .require_scalars(counted(60, script_scalars(script)))
    .capture_output_files([
        "r7_ed_comma.csv",
        "r7_ed_tabuc.csv",
        "r7_ed_sub.csv",
        "r7_ed_spc.csv",
        "r7_ed_quote.csv",
        "r7_ge_m100.pdf",
        "r7_ge_m1e2.pdf",
        "r7_ge_w4.png",
        "r7_ge_w100f.png",
        "r7_ge_ph.ps",
    ])
    .tolerances(1e-5, 1e-4);

    run_case_from_env(&case, &GoldenStore::workspace_default())
        .expect("M3b R7 data/file-guards/addplot/power parity must match StataNow/SE 19.5");
}

#[test]
fn crater_m3b_r8_data_export_addplot_and_power_parity() {
    let script = r#"
clear all
set obs 120
gen int g = mod(_n,3)
gen int h = mod(_n,4)
gen double x = mod(_n,11)
gen double z = mod(_n,7)
gen double y = 2 + x + 5*g + mod(_n,5)
gen str4 s = "foo"
gen double t = 1 + mod(_n*5, 19)
gen byte d = mod(_n, 3) != 0
stset t, failure(d)
scatter y x, name(P, replace)

* 1. export delimited delim("tab") and delim(tab) produce identical tab-separated files
export delimited g s using "r8_ed_qtab.csv", replace delim("tab")
export delimited g s using "r8_ed_tab.csv", replace delim(tab)

* 2. graph export per-option duplicates, pagesize/margin validation, sentinel preservation, SVG width/height
file open ff using "r8_gx_bogus.ps", write replace text
file write ff "KEEP" _n
file close ff
file open ff using "r8_gx_psdup.ps", write replace text
file write ff "KEEP" _n
file close ff
file open ff using "r8_gx_tmneg.ps", write replace text
file write ff "KEEP" _n
file close ff
file open ff using "r8_gx_lmunit.ps", write replace text
file write ff "KEEP" _n
file close ff
file open ff using "r8_gx_fdup.eps", write replace text
file write ff "KEEP" _n
file close ff
file open ff using "r8_gx_csdup.svg", write replace text
file write ff "KEEP" _n
file close ff
capture graph export "r8_gx_bogus.ps", replace name(P) pagesize(bogus)
scalar rc_gx_bogus = _rc
capture graph export "r8_gx_psdup.ps", replace name(P) pagesize(a4) pagesize(letter)
scalar rc_gx_psdup = _rc
capture graph export "r8_gx_tmneg.ps", replace name(P) tmargin(-1)
scalar rc_gx_tmneg = _rc
capture graph export "r8_gx_lmunit.ps", replace name(P) lmargin(1in)
scalar rc_gx_lmunit = _rc
capture graph export "r8_gx_fdup.eps", replace name(P) fontdir(.) fontdir(.)
scalar rc_gx_fdup = _rc
capture graph export "r8_gx_csdup.svg", replace name(P) clipstroke(on) clipstroke(off)
scalar rc_gx_csdup = _rc
capture graph export "r8_gx_a4.ps", replace name(P) pagesize(a4)
scalar rc_gx_a4 = _rc
capture graph export "r8_gx_let.ps", replace name(P) pagesize(letter)
scalar rc_gx_let = _rc
capture graph export "r8_gx_w300.svg", replace name(P) width(300)
scalar rc_gx_w300 = _rc
capture graph export "r8_gx_w600.svg", replace name(P) width(600)
scalar rc_gx_w600 = _rc

* 3. sts graph addplot validation (ap0..ap21)
capture sts graph, addplot(lfit y x, nofit) nodraw
scalar rc_ap_lfit_nf = _rc
capture sts graph, addplot(lfitci y x, nofit) nodraw
scalar rc_ap_lfitci_nf = _rc
capture sts graph, addplot(lfit y x, atobs range(0 1)) nodraw
scalar rc_ap_atobs_rg = _rc
capture sts graph, addplot(scatter y x, mlabel) nodraw
scalar rc_ap_ml_bare = _rc
capture sts graph, addplot(scatter y x, mlabel()) nodraw
scalar rc_ap_ml_par = _rc
capture sts graph, addplot(function y = sin(x), range(x y)) nodraw
scalar rc_ap_fn_xy = _rc
capture sts graph, addplot(function y = sin(x), range(1)) nodraw
scalar rc_ap_fn_1 = _rc
capture sts graph, addplot(lpoly y x, pwidth(-2)) nodraw
scalar rc_ap_lp_pw = _rc
capture sts graph, addplot(lpoly y x [fw=-1]) nodraw
scalar rc_ap_lp_fwneg = _rc
capture sts graph, addplot(lpoly y x [aw=-1]) nodraw
scalar rc_ap_lp_awneg = _rc
capture sts graph, addplot(kdensity y [aw=-1]) nodraw
scalar rc_ap_kd_awneg = _rc
capture sts graph, addplot(histogram y [pw=1]) nodraw
scalar rc_ap_h_pw = _rc
capture sts graph, addplot(histogram y, width(-3)) nodraw
scalar rc_ap_h_wneg = _rc
capture sts graph, addplot(histogram y, width(abc)) nodraw
scalar rc_ap_h_wabc = _rc
capture sts graph, addplot(histogram y, discrete bin(3)) nodraw
scalar rc_ap_h_dbin = _rc
capture sts graph, addplot(histogram y, frequency percent) nodraw
scalar rc_ap_h_fp = _rc
capture sts graph, addplot(lfit y x, n(0)) nodraw
scalar rc_ap_lf_n0 = _rc
capture sts graph, addplot(kdensity y, kernel(foo)) nodraw
scalar rc_ap_kd_kfoo = _rc
capture sts graph, addplot(scatteri 1 2 (bogus)) nodraw
scalar rc_ap_sci_bg = _rc
capture sts graph, addplot(pci 1 2 3 4 (bogus)) nodraw
scalar rc_ap_pci_bg = _rc
capture sts graph, addplot(rarea y x z, barwidth(.5)) nodraw
scalar rc_ap_ra_bw = _rc
capture sts graph, addplot(area y x, barwidth(.5)) nodraw
scalar rc_ap_a_bw = _rc
capture sts graph, addplot(lowess y x, degree(3)) nodraw
scalar rc_ap_low_deg = _rc

* 4. power feasibility boundaries (twomeans, oneproportion, twoproportions lrchi2 nfractional)
capture power twomeans 0 6, nratio(2)
scalar rc_pw_tm6r2 = _rc
capture power twomeans 0 5, nratio(.5)
scalar rc_pw_tm5r05 = _rc
capture power twomeans 0 9, onesided
scalar rc_pw_tm9_1s = _rc
capture power twomeans 0 2.25, nratio(.1)
scalar rc_pw_tm225 = _rc
capture power twomeans 0 3, nratio(.5) knownsd
scalar rc_pw_tm3ks = _rc
capture power twomeans 0 6, nratio(.5) sd1(1) sd2(2) nfractional
scalar rc_pw_tm6un = _rc
power twomeans 0 5, nratio(.5) sd1(1) sd2(2) nfractional
scalar pw_tm5un_N = r(N)
power oneproportion .2, n(12) power(.95) dir(lower)
scalar pw_op2_12_d = r(delta)
power oneproportion .1, n(10) power(.95) dir(lower)
scalar pw_op1_10_d = r(delta)
capture power twoproportions .2 .4, test(lrchi2) power(.06) onesided nfractional
scalar rc_pw_lr06 = _rc
capture power twoproportions .2 .4, test(lrchi2) power(.04) onesided nfractional
scalar rc_pw_lr04 = _rc
power twoproportions .2 .5, test(lrchi2) onesided nfractional
scalar pw_lr_ok_N = r(N)
* @OBSERVE
"#;

    let case = DiffCase::new("crater_m3b_r8_data_export_addplot_and_power_parity", script)
        .require_scalars(counted(45, script_scalars(script)))
        .capture_output_files([
            "r8_ed_qtab.csv",
            "r8_ed_tab.csv",
            "r8_gx_bogus.ps",
            "r8_gx_psdup.ps",
            "r8_gx_tmneg.ps",
            "r8_gx_lmunit.ps",
            "r8_gx_fdup.eps",
            "r8_gx_csdup.svg",
        ])
        .tolerances(1e-5, 1e-4);

    run_case_from_env(&case, &GoldenStore::workspace_default())
        .expect("M3b R8 data/export/addplot/power parity must match StataNow/SE 19.5");
}

#[test]
fn crater_m3b_r9_data_export_addplot_and_power_parity() {
    let script = r#"
clear all
set obs 120
gen int g = mod(_n, 3)
gen int h = mod(_n, 4)
gen double x = mod(_n, 11)
gen double z = mod(_n, 7)
gen double y = 2 + x + 5*g + mod(_n, 5)
gen str4 s = "foo"
gen double t = 1 + mod(_n * 5, 19)
gen byte d = mod(_n, 3) != 0

* 1. PS margin upper bound (0..=20), quoted pagesize(), orientation(landscape), SVG width/clipstroke/aspect
scatter y x, name(P, replace)

file open __s using "r9_tm2001.ps", write text replace
file write __s "KEEP" _n
file close __s
file open __s using "r9_tm21e1.ps", write text replace
file write __s "KEEP" _n
file close __s
file open __s using "r9_lm2001.ps", write text replace
file write __s "KEEP" _n
file close __s
file open __s using "r9_ps_sp1.ps", write text replace
file write __s "KEEP" _n
file close __s
file open __s using "r9_ps_sp2.ps", write text replace
file write __s "KEEP" _n
file close __s
file open __s using "r9_svg_cs.svg", write text replace
file write __s "KEEP" _n
file close __s

capture graph export "r9_tm20.ps", name(P) replace tmargin(20)
scalar rc_r9_tm20 = _rc
capture graph export "r9_tm2001.ps", name(P) replace tmargin(20.001)
scalar rc_r9_tm2001 = _rc
capture graph export "r9_tm21e1.ps", name(P) replace tmargin(2.1e1)
scalar rc_r9_tm21e1 = _rc
capture graph export "r9_lm2001.ps", name(P) replace lmargin(20.001)
scalar rc_r9_lm2001 = _rc

capture graph export "r9_ps_qa4.ps", name(P) replace pagesize("a4")
scalar rc_r9_qa4 = _rc
capture graph export "r9_ps_qleg.ps", name(P) replace pagesize("LEGAL")
scalar rc_r9_qleg = _rc
capture graph export "r9_ps_sp1.ps", name(P) replace pagesize(" a4 ")
scalar rc_r9_sp1 = _rc
capture graph export "r9_ps_sp2.ps", name(P) replace pagesize("a4 ")
scalar rc_r9_sp2 = _rc
capture graph export "r9_ps_land.ps", name(P) replace orientation(landscape)
scalar rc_r9_land = _rc

capture graph export "r9_svg_16k.svg", name(P) replace width(16001)
scalar rc_r9_svg16k = _rc
capture graph export "r9_svg_cs.svg", name(P) replace clipstroke(ON)
scalar rc_r9_svgcs = _rc
scatter y x, xsize(4) ysize(4) name(SQ, replace)
capture graph export "r9_sq_w300.svg", name(SQ) replace width(300)
scalar rc_r9_sqw = _rc
capture graph export "r9_sq_h300.svg", name(SQ) replace height(300)
scalar rc_r9_sqh = _rc

* 2. sts graph addplot() R9 option & range/weight parity
quietly stset t, failure(d)
capture sts graph, addplot(histogram y, width()) nodraw
scalar rc_ap_hw_empty = _rc
capture sts graph, addplot(histogram y, width) nodraw
scalar rc_ap_hw_bare = _rc
capture sts graph, addplot(histogram y, width(.)) nodraw
scalar rc_ap_hw_dot = _rc
capture sts graph, addplot(histogram y, start(abc)) nodraw
scalar rc_ap_h_sabc = _rc
capture sts graph, addplot(lfit y x, range(1)) nodraw
scalar rc_ap_lf_r1 = _rc
capture sts graph, addplot(lfit y x, range(1 2 3)) nodraw
scalar rc_ap_lf_r3 = _rc
capture sts graph, addplot(lfit y x, ci) nodraw
scalar rc_ap_lf_ci = _rc
capture sts graph, addplot(lowess y x, n(50)) nodraw
scalar rc_ap_low_n = _rc
capture sts graph, addplot(lpoly y x, degree(-1)) nodraw
scalar rc_ap_lp_dneg = _rc
capture sts graph, addplot(lpoly y x [fw=0]) nodraw
scalar rc_ap_lp_fw0 = _rc
capture sts graph, addplot(lpolyci y x, nofit) nodraw
scalar rc_ap_lpci_nf = _rc
capture sts graph, addplot(lpolyci y x, pwidth(1) var(1)) nodraw
scalar rc_ap_lpci_pwv = _rc
capture sts graph, addplot(kdensity y, kernel(Gaussian)) nodraw
scalar rc_ap_kd_case = _rc
capture sts graph, addplot(function y=sin(x), range(x y z)) nodraw
scalar rc_ap_fn_xyz = _rc
capture sts graph, addplot(function y=sin(x), range(0(1)1)) nodraw
scalar rc_ap_fn_step = _rc

* 3. power feasibility: twomeans unequal n1_init, equal/unequal Newton step, twoproportions min_frac, oneproportion non-regression
power twomeans 0 7, nratio(0.75) sd1(1) sd2(2)
scalar pw_t108_N = r(N)
scalar pw_t108_pa = r(power_a)
power twomeans 0 8, nratio(0.75) sd1(1) sd2(2) nfractional
scalar pw_t114_N = r(N)
scalar pw_t114_N1 = r(N1)
power twomeans 0 6, onesided
scalar pw_t141_N = r(N)
scalar pw_t141_pa = r(power_a)
power twomeans 0 9
scalar pw_t155_N = r(N)
scalar pw_t155_pa = r(power_a)
power twomeans 0 5, nratio(2)
scalar pw_t215_N = r(N)
scalar pw_t215_pa = r(power_a)
power twomeans 0 9, nratio(2) onesided
scalar pw_t236_N = r(N)
scalar pw_t236_pa = r(power_a)
capture power twomeans 0 8, nratio(2) sd1(1) sd2(2)
scalar rc_pw_t233 = _rc
capture power twomeans 0 6, nratio(2)
scalar rc_pw_t220 = _rc
power oneproportion 0.25, n(11) power(0.8) dir(lower)
scalar pw_p96_d = r(delta)
power oneproportion 0.8, n(8) power(0.8) dir(upper)
scalar pw_p158_d = r(delta)
power oneproportion 0.9, n(20) power(0.8) dir(upper)
scalar pw_p192_d = r(delta)
capture power twoproportions .2 .4, test(chi2) power(0.06) nfractional
scalar rc_pw_q10 = _rc
capture power twoproportions .2 .8, test(lrchi2) power(0.2) nfractional
scalar rc_pw_q49 = _rc
* @OBSERVE
"#;

    let case = DiffCase::new("crater_m3b_r9_data_export_addplot_and_power_parity", script)
        .require_scalars(counted(47, script_scalars(script)))
        .capture_output_files([
            "r9_tm2001.ps",
            "r9_tm21e1.ps",
            "r9_lm2001.ps",
            "r9_ps_sp1.ps",
            "r9_ps_sp2.ps",
            "r9_svg_cs.svg",
        ])
        .tolerances(1e-5, 1e-4);

    run_case_from_env(&case, &GoldenStore::workspace_default())
        .expect("M3b R9 data/export/addplot/power parity must match StataNow/SE 19.5");
}

#[test]
fn crater_m3b_r10_data_active_graph_svg_ps_addplot_and_power_parity() {
    let script = r#"
clear all
set obs 120
gen int g = mod(_n, 3)
gen int h = mod(_n, 4)
gen double x = mod(_n, 11)
gen double z = mod(_n, 7)
gen double y = 2 + x + 5*g + mod(_n, 5)
gen str4 s = "foo"
gen double t = 1 + mod(_n * 5, 19)
gen byte d = mod(_n, 3) != 0

* 1. Active displayed graph check (r(693) before SVG option checks & before touching files), SVG width(0)/flags, PS tight margins
scatter y x, name(G1, replace)
scatter y x, name(G2, replace)
scatter y x, name(G3, replace) nodraw

file open __s using "r10_g1_disp.svg", write text replace
file write __s "KEEP" _n
file close __s
file open __s using "r10_g3_nd.svg", write text replace
file write __s "KEEP" _n
file close __s
file open __s using "r10_g1_badsvg.svg", write text replace
file write __s "KEEP" _n
file close __s
file open __s using "r10_g3_badsvg.svg", write text replace
file write __s "KEEP" _n
file close __s
file open __s using "r10_g2_badsvg.svg", write text replace
file write __s "KEEP" _n
file close __s
file open __s using "r10_g3_closed.svg", write text replace
file write __s "KEEP" _n
file close __s

capture graph export "r10_g1_disp.svg", name(G1) replace
scalar rc_r10_g1_disp = _rc
capture graph export "r10_g3_nd.svg", name(G3) replace
scalar rc_r10_g3_nd = _rc
capture graph export "r10_g1_badsvg.svg", name(G1) replace bgfill(bogus)
scalar rc_r10_g1_badsvg = _rc
capture graph export "r10_g3_badsvg.svg", name(G3) replace clipstroke(bogus)
scalar rc_r10_g3_badsvg = _rc
capture graph export "r10_g2_badsvg.svg", name(G2) replace clipstroke(bogus)
scalar rc_r10_g2_badsvg = _rc

graph display G3
capture graph export "r10_g3_ok.svg", name(G3) replace clipstroke("off") bgfill()
scalar rc_r10_g3_ok = _rc
capture graph export "r10_g_empty.svg", name() replace
scalar rc_r10_g_empty = _rc
capture graph export "r10_svg_w0.svg", name(G3) replace width(0)
scalar rc_r10_svg_w0 = _rc
capture graph export "r10_svg_w0h300.svg", name(G3) replace width(0) height(300)
scalar rc_r10_svg_w0h300 = _rc
capture graph export "r10_ps_lm8.ps", name(G3) replace lmargin(8.484)
scalar rc_r10_ps_lm8 = _rc
capture graph export "r10_ps_land10.ps", name(G3) replace orientation(landscape) lmargin(10.984)
scalar rc_r10_ps_land10 = _rc

graph close G3
capture graph export "r10_g3_closed.svg", name(G3) replace
scalar rc_r10_g3_closed = _rc

* 2. Survival addplot() R10 validation (numlist/missing/type/duplicate checks)
quietly stset t, failure(d)
capture sts graph, addplot(lfit y x, range(0/1)) nodraw
scalar rc_ap10_lf_r01 = _rc
capture sts graph, addplot(lfit y x, range(1 .)) nodraw
scalar rc_ap10_lf_rmiss = _rc
capture sts graph, addplot(lfit y x, range()) nodraw
scalar rc_ap10_lf_remp = _rc
capture sts graph, addplot(kdensity y, range(x)) nodraw
scalar rc_ap10_kd_rx = _rc
capture sts graph, addplot(kdensity y, bwidth(.)) nodraw
scalar rc_ap10_kd_bmiss = _rc
capture sts graph, addplot(lpolyci y x, var(-1)) nodraw
scalar rc_ap10_lpci_vneg = _rc
capture sts graph, addplot(lpolyci y x, var(z)) nodraw
scalar rc_ap10_lpci_vvar = _rc
capture sts graph, addplot(lpolyci y x, nofit nofit) nodraw
scalar rc_ap10_lpci_nf2 = _rc
capture sts graph, addplot(lpoly y x, at(s)) nodraw
scalar rc_ap10_lp_ats = _rc
capture sts graph, addplot(lpoly y x, bwidth(1) bwidth(2)) nodraw
scalar rc_ap10_lp_bdup = _rc
capture sts graph, addplot(lowess y x, bwidth(.)) nodraw
scalar rc_ap10_low_bmiss = _rc
capture sts graph, addplot(lowess y x, bwidth(-1)) nodraw
scalar rc_ap10_low_bneg = _rc
capture sts graph, addplot(function y=sin(x), range(0/1)) nodraw
scalar rc_ap10_fn_r01 = _rc
capture sts graph, addplot(function y=sin(x), range(0/2)) nodraw
scalar rc_ap10_fn_r02 = _rc
capture sts graph, addplot(function y=sin(x), range(s)) nodraw
scalar rc_ap10_fn_rs = _rc

* 3. power R10: twomeans saturated-tail & small-N Newton + oneproportion opposite-side reachability
power twomeans 0 6.5, nratio(1) onesided power(0.7)
scalar pw10_tm65_N = r(N)
scalar pw10_tm65_pa = r(power_a)
capture power twomeans 0 10, nratio(2.25) power(0.7)
scalar rc_pw10_tm10_225 = _rc
power twomeans 0 10, nratio(1.5) onesided power(0.7)
scalar pw10_tm10_15_N = r(N)
capture power twomeans 0 10, nratio(1.5) onesided power(0.9)
scalar rc_pw10_tm10_15_9 = _rc
capture power oneproportion .1, n(12) power(.95) dir(lower)
scalar rc_pw10_dir1 = _rc
capture power oneproportion .9, n(12) power(.95) dir(upper)
scalar rc_pw10_dir2 = _rc
capture power oneproportion .2, n(5) power(.8) dir(lower)
scalar rc_pw10_dir3 = _rc
power oneproportion .8, n(8) power(.8) dir(upper)
scalar pw10_op80_8_d = r(delta)
power oneproportion .1, n(10) power(.95) dir(lower)
scalar pw10_op10_10_d = r(delta)
* @OBSERVE
"#;

    let case = DiffCase::new(
        "crater_m3b_r10_data_active_graph_svg_ps_addplot_and_power_parity",
        script,
    )
    .require_scalars(counted(37, script_scalars(script)))
    .capture_output_files([
        "r10_g1_disp.svg",
        "r10_g3_nd.svg",
        "r10_g1_badsvg.svg",
        "r10_g3_badsvg.svg",
        "r10_g2_badsvg.svg",
    ])
    .tolerances(1e-5, 1e-4);

    run_case_from_env(&case, &GoldenStore::workspace_default()).expect(
        "M3b R10 data/active-graph/svg/ps/addplot/power parity must match StataNow/SE 19.5",
    );
}

#[test]
fn crater_m3b_r11_data_graph_state_addplot_and_power_parity() {
    // M3b R11 regressions:
    // 1. Separate displayed-graph state (`nodraw` across `sts graph`/`graph use`/`graph combine`,
    //    `graph drop <name>` / `graph rename` preserving displayed window, bare `graph display`
    //    activating latest memory graph, bare `name`/`bgfill`/`clipstroke` -> r(198),
    //    `name("")`/`name(" ")` -> r(693), `bgfill("")`/`clipstroke("")` -> 0) + KEEP sentinels.
    // 2. Survival `addplot(...)` validation (bare `range`/`bwidth` -> 198, spaced `range(0 (1) 1)`
    //    -> 0, `range(,1,2,)` -> 121, `lfit`/`qfitci` `range() atobs` -> 0, `kdensity` `range(x z)`
    //    -> 0, `range(1(1)2)` -> 133, `range(2/1)` -> 198, duplicate/empty `bwidth` -> 198,
    //    `n() n(4)` -> 0, `lpoly`/`lpolyci` empty `bwidth()` -> 0 & duplicate `kernel()` -> 198,
    //    `lowess` empty `bwidth()` & `bwidth(.a)` -> 198).
    // 3. `power oneproportion` boundary/rebound feasibility parity.
    let script = r#"
clear all
set obs 120
gen int g = mod(_n, 3)
gen int h = mod(_n, 4)
gen double x = mod(_n, 11)
gen double z = mod(_n, 7)
gen double y = 2 + x + 5*g + mod(_n, 5)
gen double t = 1 + mod(_n * 5, 19)
gen byte d = mod(_n, 3) != 0
quietly stset t, failure(d)

* 1. Graph display state, nodraw, drop/rename, and option guards (with KEEP sentinels)
scatter y x, name(GA) saving("r11_base.gph", replace)
scatter z x, name(GB)
graph drop GB
file open __s using "r11_drop_a.svg", write text replace
file write __s "KEEP" _n
file close __s
capture graph export "r11_drop_a.svg", replace name(GA)
scalar rc_g_drop_a = _rc
capture graph export "r11_drop_b.svg", replace name(GB)
scalar rc_g_drop_b = _rc
capture graph export "r11_drop_cur.svg", replace
scalar rc_g_drop_cur = _rc

graph drop _all
scatter y x, name(GA)
sts graph, nodraw name(GN0, replace)
file open __s using "r11_nd_sts.svg", write text replace
file write __s "KEEP" _n
file close __s
capture graph export "r11_nd_sts.svg", replace name(GN0)
scalar rc_g_nd_sts = _rc
capture graph export "r11_nd_sts_a.svg", replace name(GA)
scalar rc_g_nd_sts_a = _rc

graph use "r11_base.gph", nodraw name(GN1, replace)
file open __s using "r11_nd_use.svg", write text replace
file write __s "KEEP" _n
file close __s
capture graph export "r11_nd_use.svg", replace name(GN1)
scalar rc_g_nd_use = _rc

graph combine GA GA, nodraw name(GN2, replace)
file open __s using "r11_nd_comb.svg", write text replace
file write __s "KEEP" _n
file close __s
capture graph export "r11_nd_comb.svg", replace name(GN2)
scalar rc_g_nd_comb = _rc

scatter z x, name(GA, replace) nodraw
capture graph export "r11_nd_rep.svg", replace name(GA)
scalar rc_g_nd_rep = _rc

scatter z x, name(GB) nodraw
graph display
file open __s using "r11_disp_a.svg", write text replace
file write __s "KEEP" _n
file close __s
capture graph export "r11_disp_a.svg", replace name(GA)
scalar rc_g_disp_a = _rc
capture graph export "r11_disp_b.svg", replace name(GB)
scalar rc_g_disp_b = _rc

graph rename GB GD
file open __s using "r11_ren_d.svg", write text replace
file write __s "KEEP" _n
file close __s
capture graph export "r11_ren_d.svg", replace name(GD)
scalar rc_g_ren_d = _rc
capture graph export "r11_ren_cur.svg", replace
scalar rc_g_ren_cur = _rc

graph drop _all
scatter y x
file open __s using "r11_bare_name.svg", write text replace
file write __s "KEEP" _n
file close __s
capture graph export "r11_bare_name.svg", replace name
scalar rc_g_bare_name = _rc

file open __s using "r11_qempty.svg", write text replace
file write __s "KEEP" _n
file close __s
capture graph export "r11_qempty.svg", replace name("")
scalar rc_g_qempty = _rc

file open __s using "r11_qspace.svg", write text replace
file write __s "KEEP" _n
file close __s
capture graph export "r11_qspace.svg", replace name(" ")
scalar rc_g_qspace = _rc

file open __s using "r11_bare_bg.svg", write text replace
file write __s "KEEP" _n
file close __s
capture graph export "r11_bare_bg.svg", replace bgfill
scalar rc_g_bare_bg = _rc

file open __s using "r11_bare_cs.svg", write text replace
file write __s "KEEP" _n
file close __s
capture graph export "r11_bare_cs.svg", replace clipstroke
scalar rc_g_bare_cs = _rc

capture graph export "r11_bg_qempty.svg", replace bgfill("")
scalar rc_g_bg_qempty = _rc
capture graph export "r11_cs_qempty.svg", replace clipstroke("")
scalar rc_g_cs_qempty = _rc

* 2. Survival addplot validation
capture sts graph, addplot(lfit y x, range) nodraw
scalar rc_ap11_lf_bare = _rc
capture sts graph, addplot(lfit y x, range(0 (1) 1)) nodraw
scalar rc_ap11_lf_sp = _rc
capture sts graph, addplot(lfit y x, range() atobs) nodraw
scalar rc_ap11_lf_emp_at = _rc
capture sts graph, addplot(lfit y x, range(,1,2,)) nodraw
scalar rc_ap11_lf_leadc = _rc
capture sts graph, addplot(function y=sin(x), range(0 (1) 1)) nodraw
scalar rc_ap11_fn_sp = _rc
capture sts graph, addplot(function y=sin(x), range(,1,2,)) nodraw
scalar rc_ap11_fn_leadc = _rc
capture sts graph, addplot(kdensity y, range) nodraw
scalar rc_ap11_kd_bare = _rc
capture sts graph, addplot(kdensity y, range(0,1)) nodraw
scalar rc_ap11_kd_c = _rc
capture sts graph, addplot(kdensity y, range(1(1)2)) nodraw
scalar rc_ap11_kd_p = _rc
capture sts graph, addplot(kdensity y, range(2/1)) nodraw
scalar rc_ap11_kd_s = _rc
capture sts graph, addplot(kdensity y, range(x z)) nodraw
scalar rc_ap11_kd_vars = _rc
capture sts graph, addplot(kdensity y, range(0 (1) 1)) nodraw
scalar rc_ap11_kd_sp = _rc
capture sts graph, addplot(kdensity y, bwidth) nodraw
scalar rc_ap11_kd_bwb = _rc
capture sts graph, addplot(kdensity y, bwidth(1) bwidth(2)) nodraw
scalar rc_ap11_kd_bwdup = _rc
capture sts graph, addplot(kdensity y, bwidth()) nodraw
scalar rc_ap11_kd_bwemp = _rc
capture sts graph, addplot(kdensity y, n() n(4)) nodraw
scalar rc_ap11_kd_nemp = _rc
capture sts graph, addplot(lpoly y x, bwidth()) nodraw
scalar rc_ap11_lp_bwemp = _rc
capture sts graph, addplot(lpoly y x, kernel(epan) kernel(epan)) nodraw
scalar rc_ap11_lp_kdup = _rc
capture sts graph, addplot(lowess y x, bwidth) nodraw
scalar rc_ap11_low_bwb = _rc
capture sts graph, addplot(lowess y x, bwidth()) nodraw
scalar rc_ap11_low_bwemp = _rc
capture sts graph, addplot(lowess y x, bwidth(.a)) nodraw
scalar rc_ap11_low_bwa = _rc

* 3. Power oneproportion boundary/rebound feasibility
power oneproportion 0.05, n(9) power(0.8) dir(lower)
scalar pw11_05_9_d = r(delta)
power oneproportion 0.85, n(11) power(0.8) dir(upper)
scalar pw11_85_11_d = r(delta)
power oneproportion 0.70, n(4) power(0.8) dir(upper)
scalar pw11_70_4_d = r(delta)
power oneproportion 0.75, n(11) power(0.8) dir(upper)
scalar pw11_75_11_80_d = r(delta)
capture power oneproportion 0.75, n(11) power(0.9) dir(upper)
scalar rc_pw11_75_11_90 = _rc
capture power oneproportion 0.20, n(15) power(0.8) dir(lower)
scalar rc_pw11_20_15_lo = _rc
capture power oneproportion 0.80, n(15) power(0.8) dir(upper)
scalar rc_pw11_80_15_hi = _rc
capture power oneproportion 0.15, n(6) power(0.8) dir(lower)
scalar rc_pw11_15_6_lo = _rc
capture power oneproportion 0.85, n(4) power(0.8) dir(upper)
scalar rc_pw11_85_4_hi = _rc
* @OBSERVE
"#;

    let case = DiffCase::new(
        "crater_m3b_r11_data_graph_state_addplot_and_power_parity",
        script,
    )
    .require_scalars(counted(49, script_scalars(script)))
    .capture_output_files([
        "r11_drop_a.svg",
        "r11_nd_sts.svg",
        "r11_nd_use.svg",
        "r11_nd_comb.svg",
        "r11_disp_a.svg",
        "r11_ren_d.svg",
        "r11_bare_name.svg",
        "r11_qempty.svg",
        "r11_qspace.svg",
        "r11_bare_bg.svg",
        "r11_bare_cs.svg",
    ])
    .tolerances(1e-5, 1e-4);

    run_case_from_env(&case, &GoldenStore::workspace_default())
        .expect("M3b R11 data/graph-state/addplot/power parity must match StataNow/SE 19.5");
}

#[test]
fn crater_m3b_r12_data_graph_state_gr_edit_and_addplot_parity() {
    let script = r#"
clear all
set obs 40
gen double t = _n
gen int d = mod(_n, 2)
gen double x = _n / 10
gen double y = 1 + 0.5 * x + sin(_n)
gen double z = 2 - 0.3 * x
stset t, failure(d)

* 1. graph export whitespace name( ) preserves sentinel file
scatter y x
file open __s using "r12_g_ws.svg", write text replace
file write __s "KEEP" _n
file close __s
capture graph export "r12_g_ws.svg", replace name( )
scalar rc_g12_ws_name = _rc

* 2. gr_edit . targets current_plot_name (including nodraw & rename) and updates displayed graph
graph drop _all
scatter y x, name(GA, replace)
scatter z x, name(GB, replace) nodraw
capture gr_edit .title.text = {"R12 Edited"}
scalar rc_g12_ge_b = _rc
file open __s using "r12_ge_a.svg", write text replace
file write __s "KEEP" _n
file close __s
capture graph export "r12_ge_a.svg", replace name(GA)
scalar rc_g12_ge_exp_a = _rc
capture graph export "r12_ge_b.svg", replace name(GB)
scalar rc_g12_ge_exp_b = _rc

graph rename GB GC
capture gr_edit .title.text = {"R12 Renamed"}
scalar rc_g12_ge_c = _rc
capture graph export "r12_ge_c.svg", replace name(GC)
scalar rc_g12_ge_exp_c = _rc

* 3. graph display current/fallback, graph close _all, and graph drop _all display preservation
graph drop _all
scatter y x, name(A, replace)
scatter z x, name(B, replace) nodraw
graph drop B
capture graph display
scalar rc_g12_drop_cur_disp = _rc

graph drop _all
scatter y x
scatter z x, name(A, replace)
graph drop A
capture graph display
scalar rc_g12_drop_fb_disp = _rc

graph drop _all
scatter y x, name(A, replace)
scatter z x, name(B, replace) nodraw
graph close _all
capture graph display
scalar rc_g12_close_disp = _rc

graph drop _all
scatter y x, name(A, replace)
scatter z x, name(B, replace) nodraw
graph drop _all
capture graph display
scalar rc_g12_da_disp = _rc
capture graph export "r12_da_bare.svg", replace
scalar rc_g12_da_bare = _rc
capture graph export "r12_da_a.svg", replace name(A)
scalar rc_g12_da_a = _rc
file open __s using "r12_da_b.svg", write text replace
file write __s "KEEP" _n
file close __s
capture graph export "r12_da_b.svg", replace name(B)
scalar rc_g12_da_b = _rc

* 4. Survival addplot() whitespace & last-option-wins validation
capture sts graph, addplot(lfit y x, range( ) range(0 1)) nodraw
scalar rc_ap12_lf_rng_ws_ok = _rc
capture sts graph, addplot(lfit y x, range(0 1) range( )) nodraw
scalar rc_ap12_lf_rng_ws_bad = _rc
capture sts graph, addplot(lfit y x, n( ) n(3)) nodraw
scalar rc_ap12_lf_n_ws_ok = _rc
capture sts graph, addplot(lfit y x, n(3) n( )) nodraw
scalar rc_ap12_lf_n_ws_bad = _rc
capture sts graph, addplot(function y=sin(x), range( ) range(0 1)) nodraw
scalar rc_ap12_fn_rng_ws_ok = _rc
capture sts graph, addplot(function y=sin(x), n(3) n( )) nodraw
scalar rc_ap12_fn_n_ws_bad = _rc
capture sts graph, addplot(kdensity y, range(0 1) at(x)) nodraw
scalar rc_ap12_kd_rng_at = _rc
capture sts graph, addplot(kdensity y, n() at(x)) nodraw
scalar rc_ap12_kd_nemp_at = _rc
capture sts graph, addplot(kdensity y, n( ) at(x)) nodraw
scalar rc_ap12_kd_nws_at = _rc
capture sts graph, addplot(lpoly y x, bwidth() bwidth(1)) nodraw
scalar rc_ap12_lp_bw_dup = _rc
capture sts graph, addplot(lpoly y x, n( ) n(5)) nodraw
scalar rc_ap12_lp_n_ws = _rc
* @OBSERVE
"#;

    let case = DiffCase::new(
        "crater_m3b_r12_data_graph_state_gr_edit_and_addplot_parity",
        script,
    )
    .require_scalars(counted(24, script_scalars(script)))
    .capture_output_files(["r12_g_ws.svg", "r12_ge_a.svg", "r12_da_b.svg"])
    .tolerances(1e-5, 1e-4);

    run_case_from_env(&case, &GoldenStore::workspace_default())
        .expect("M3b R12 graph-state/gr_edit/addplot parity must match StataNow/SE 19.5");
}

#[test]
fn crater_m3b_r13_data_gr_edit_after_close_parity() {
    let script = r#"
clear all
set obs 40
gen double x = _n / 10
gen double y = 1 + 0.5 * x + sin(_n)

* 1. Unnamed "Graph" -> graph close -> bare gr_edit . succeeds and re-displays "Graph"
graph drop _all
scatter y x
graph close
capture gr_edit .title.text = {"R13 Closed Unnamed"}
scalar rc_g13_un_close_ge = _rc
capture graph display
scalar rc_g13_un_close_disp = _rc

* 2. Unnamed "Graph" + named GA -> graph close GA -> bare gr_edit . falls back to "Graph"
graph drop _all
scatter y x
scatter y x, name(GA, replace)
graph close GA
capture gr_edit .title.text = {"R13 Fallback Graph"}
scalar rc_g13_fb_close_ge = _rc
capture graph display
scalar rc_g13_fb_close_disp = _rc

* 3. Only named GA (no "Graph") -> graph close GA -> bare gr_edit . returns r(111)
graph drop _all
scatter y x, name(GA, replace)
graph close GA
capture gr_edit .title.text = {"R13 No Fallback"}
scalar rc_g13_named_close_ge = _rc

* 4. Only named GA -> graph drop GA -> bare gr_edit . returns r(111)
graph drop _all
scatter y x, name(GA, replace)
graph drop GA
capture gr_edit .title.text = {"R13 Dropped"}
scalar rc_g13_drop_ge = _rc
* @OBSERVE
"#;

    let case = DiffCase::new("crater_m3b_r13_data_gr_edit_after_close_parity", script)
        .require_scalars(counted(6, script_scalars(script)))
        .tolerances(1e-5, 1e-4);

    run_case_from_env(&case, &GoldenStore::workspace_default())
        .expect("M3b R13 gr_edit after graph close parity must match StataNow/SE 19.5");
}
