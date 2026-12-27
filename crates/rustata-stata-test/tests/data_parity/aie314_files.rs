//! Commands that lost or damaged data without an error. `copy` of a file onto itself,
//! `infile` and `insheet` on text that is not UTF-8, `infile` on shared value labels, tabs and
//! quotes, `xi` levels and `frget` value labels with such text, and accented names in `absorb()`.

use rustata_stata_test::{DiffCase, GoldenStore, run_case_from_env, scalar_key};

fn run(case: DiffCase, scalars: &[&str]) {
    let case = case.require_scalars(scalars.iter().map(|s| scalar_key::scalar(s)));
    run_case_from_env(&case, &GoldenStore::workspace_default())
        .unwrap_or_else(|err| panic!("{}: {err}", case.case_id));
}

#[test]
fn aie314_copy_onto_itself() {
    let script = r#"
clear
set obs 3
gen x = _n
mkdir raw
save raw/a.dta, replace
save b.dta, replace
capture copy b.dta b.dta
scalar rc_noreplace = _rc
copy b.dta b.dta, replace
copy raw/a.dta ./raw/a.dta, replace
copy raw/a.dta raw/../raw/a.dta, replace
copy raw/a.dta raw/, replace
copy "`c(pwd)'/b.dta" ., replace
use raw/a.dta, clear
scalar n_a = _N
use b.dta, clear
scalar n_b = _N
copy b.dta raw/a.dta, replace
* @OBSERVE
"#;
    let case = DiffCase::new("aie314_copy_onto_itself", script).compare_dataset(true);
    run(case, &["rc_noreplace", "n_a", "n_b"]);
}

/// Links are out of reach of a differential script, which may not run `shell`.
#[cfg(unix)]
#[test]
fn copy_onto_a_link_to_itself_keeps_the_file() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("a.raw");
    std::fs::write(&file, "1 2\n").unwrap();
    std::os::unix::fs::symlink("a.raw", dir.path().join("soft.raw")).unwrap();
    std::fs::hard_link(&file, dir.path().join("hard.raw")).unwrap();
    let mut session = rustata_kernel::StataSession::new(dir.path());
    for pair in [
        "a.raw soft.raw",
        "soft.raw a.raw",
        "a.raw hard.raw",
        "hard.raw a.raw",
    ] {
        let _ = session.run_script(&format!("copy {pair}, replace"));
        assert_eq!(std::fs::read(&file).unwrap(), b"1 2\n", "copy {pair}");
    }
}

#[test]
fn aie314_infile_keeps_bytes() {
    let script = r#"
clear
file open fh using lat.raw, write text replace
file write fh "Jos" (char(233)) " 1" _n "Jos" (char(232)) " 2" _n
file write fh "Zo" (uchar(235)) "e 3" _n (char(160)) "q" (char(133)) " 4" _n
file write fh `"""' "Caf" (char(201)) " x " `"","' "5" _n "e" (char(12)) "f 6" _n
file close fh
infile str8 s byte n using lat.raw, clear
scalar same = s[1] == s[2]
scalar b1 = s[1] == "Jos" + char(233)
scalar b2 = s[2] == "Jos" + char(232)
scalar b3 = s[3] == "Zo" + uchar(235) + "e"
scalar b4 = s[4] == char(160) + "q" + char(133)
scalar b5 = s[5] == "Caf" + char(201) + " x "
scalar b6 = s[6] == "e" + char(12) + "f"
infile str3 s byte n using lat.raw if n == 3 | n == 5, clear
scalar cut = s[1] == "Zo" + char(195)
scalar cut_n = _N
file open fh using fx.txt, write text replace
file write fh "Jos" (char(233)) "12345" _n "Jos" (uchar(233)) "2345" _n
file close fh
file open fh using fx.dct, write text replace
file write fh "infile dictionary using fx.txt {" _n
file write fh "_column(1) str4 s %4s " `"""' "Pr" (char(233)) "nom" `"""' _n
file write fh "_column(5) int n %3f" _n "}" _n
file close fh
infile using fx.dct, clear
scalar d1 = s[1] == "Jos" + char(233)
scalar d2 = s[2] == "Jos" + char(195)
scalar n1 = n[1]
scalar n2 = n[2]
local label : variable label s
scalar lb = "`label'" == "Pr" + char(233) + "nom"
* @OBSERVE
"#;
    run(
        DiffCase::new("aie314_infile_keeps_bytes", script),
        &[
            "same", "b1", "b2", "b3", "b4", "b5", "b6", "cut", "cut_n", "d1", "d2", "n1", "n2",
            "lb",
        ],
    );
}

#[test]
fn aie314_infile_automatic_shares_labels() {
    let script = r#"
clear
file open fh using ab.raw, write text replace
file write fh "yes no maybe" _n "no zz yes" _n "3 1 qq" _n "yes yes no" _n
file close fh
infile byte a:yn byte b:other byte c:yn using ab.raw, automatic
decode a, gen(as)
decode c, gen(cs)
scalar plain = as[1] + "/" + cs[1] + "/" + as[2] + "/" + cs[2] + "/" + cs[4]
label drop _all
infile byte a:yn byte b:yn byte c:yn using ab.raw in 2/4, automatic clear
scalar in1 = 100*a[1] + 10*b[1] + c[1]
scalar in2 = 100*a[2] + 10*b[2] + c[2]
label drop _all
infile byte a:yn byte b:yn byte c:yn using ab.raw if b != 1, automatic clear
scalar if_n = _N
scalar if2 = 100*a[2] + 10*b[2] + c[2]
label drop _all
infile byte a:yn byte b:yn using ab.raw, automatic byvariable(4) clear
scalar by1 = 1000*a[1] + 100*a[2] + 10*a[3] + a[4]
scalar by2 = 1000*b[1] + 100*b[2] + 10*b[3] + b[4]
label define yn 5 "yes" 9 "s`=char(237)'", replace
label define keep 1 "one"
infile byte a:yn byte b:yn byte c:yn using ab.raw, clear
scalar known = 100*a[1] + 10*c[2] + b[4]
scalar unknown = b[1]
file open fh using lat.raw, write text replace
file write fh "s" (char(236)) " yes" _n "s" (char(237)) " new" _n
file close fh
infile byte a:yn byte b:yn using lat.raw, automatic clear
decode a, gen(as)
scalar raw = as[1] == "s" + char(236) & as[2] == "s" + char(237)
scalar codes = 1000*a[1] + 100*b[1] + 10*a[2] + b[2]
local kept : label keep 1
scalar kept = "`kept'"
* @OBSERVE
"#;
    run(
        DiffCase::new("aie314_infile_automatic_shares_labels", script),
        &[
            "plain", "in1", "in2", "if_n", "if2", "by1", "by2", "known", "unknown", "raw", "codes",
            "kept",
        ],
    );
}

#[test]
fn aie314_xi_levels_in_byte_order() {
    let script = r#"
clear
set obs 12
gen str6 s = cond(mod(_n,4)==0, "z", cond(mod(_n,4)==1, "caf" + char(233), cond(mod(_n,4)==2, "b", "T")))
gen g = mod(_n, 2)
gen x = _n
gen y = mod(_n*7, 11) + 3*(s == "b")
xi: regress y i.s
local l2 : variable label _Is_2
local l3 : variable label _Is_3
scalar l2 = "`l2'"
scalar l3 = "`l3'" == "s==caf" + char(233)
xi i.g*i.s
local t : variable label _IgXs_1_3
scalar both = "`t'" == "g==1 & s==caf" + char(233)
xi i.s*x
local t : variable label _IsXx_3
scalar cont = "`t'" == "(s==caf" + char(233) + ")*x"
local e = "caf" + char(233)
char s[omit] "`e'"
xi i.s
capture confirm variable _Is_3
scalar rc_omit = _rc
local l1 : variable label _Is_1
scalar l1 = "`l1'"
* @OBSERVE
"#;
    let case = DiffCase::new("aie314_xi_levels_in_byte_order", script)
        .require_scalars(["e(N)", "e(df_m)", "e(r2)"])
        .require_matrices(["e(b)", "e(V)"]);
    run(case, &["l2", "l3", "both", "cont", "rc_omit", "l1"]);
}

#[test]
fn aie314_frget_keeps_the_whole_value_label() {
    let script = r#"
clear
set obs 3
gen k = _n
gen byte size = _n
label define S 1 "Grande" 2 "Peque`=char(241)'o" 3 "Medio"
label values size S
frame create info
save lat.dta, replace
frame info: use lat.dta
clear
label drop _all
set obs 3
gen k = 4 - _n
frlink 1:1 k, frame(info)
frget size, from(info)
decode size, gen(txt)
scalar all = txt[3] == "Grande" & txt[2] == "Peque" + char(241) + "o" & txt[1] == "Medio"
* the same table under that name is shared; a table with another plain or another raw entry is not
frget again = size, from(info)
local n : value label again
scalar shared = "`n'"
drop size again txt
label define S 1 "Small", modify
frget size, from(info)
local n : value label size
scalar plain = "`n'"
decode size, gen(txt)
scalar plain_1 = txt[3]
drop size txt
label define S 1 "Grande" 2 "Peque`=char(242)'o", modify
label drop S1
frget size, from(info)
local n : value label size
scalar raw = "`n'"
decode size, gen(txt)
scalar raw_1 = txt[3]
* @OBSERVE
"#;
    run(
        DiffCase::new("aie314_frget_keeps_the_whole_value_label", script),
        &["all", "shared", "plain", "plain_1", "raw", "raw_1"],
    );
}

#[test]
fn aie314_absorb_accented_names() {
    let script = r#"
clear
set obs 40
gen año = 2000 + mod(_n, 4)
gen é = mod(_n, 3)
gen x = mod(_n*7, 11)
gen y = 2*x + año - 2000 + mod(_n*3, 7)
reghdfe y x if _n > 2, absorb(é año#é)
scalar b_cross = _b[x]
reghdfe y x, absorb(FE=é I.año)
scalar b_named = _b[x]
reghdfe y x, absorb(año)
* @OBSERVE
"#;
    let case = DiffCase::new("aie314_absorb_accented_names", script)
        .with_reference_ssc_packages(["reghdfe"])
        .require_scalars(["e(N)", "e(df_r)", "e(df_a)", "e(r2)"])
        .require_matrices(["e(b)", "e(V)"]);
    run(case, &["b_cross", "b_named"]);
}

/// The blanks around and inside a field, and what is left of it for a value label.
#[test]
fn aie314_infile_label_lookup_blanks() {
    let script = r#"
clear
file open fh using d.txt, write text replace
file write fh "  yes  123  1 2" _n "   no  456not so" _n "maybe  789      " _n " yes   111   no" _n
file close fh
file open fh using d.dct, write text replace
file write fh "infile dictionary using d.txt {" _n "_column(1) byte ans:yn %5f" _n
file write fh "_column(8) int val %3f" _n "_column(11) byte b:yn %6f" _n "}" _n
file close fh
infile using d.dct, automatic clear
scalar new = 1000*ans[1] + 100*ans[2] + 10*ans[3] + ans[4]
scalar inner = 100*b[1] + 10*b[2] + b[4]
scalar blank = b[3]
local text : label yn 3
scalar text = "`text'"
label drop _all
label define yn 1 "yes" 2 "no" 3 "  yes" 4 "not so"
infile using d.dct, automatic clear
scalar old = 1000*ans[1] + 100*ans[2] + 10*ans[3] + ans[4]
infile using d.dct if val < 789, clear
scalar if_n = _N
scalar if_a = 100*ans[1] + 10*ans[2] + ans[3]
infile using d.dct in 3/4, clear
scalar in_1 = ans[1]
scalar in_2 = ans[2]
file open fh using f.raw, write text replace
file write fh `"" yes" "yes " yes"' (char(9)) `"no"' _n `""not so" " 5" "7 " 3"' _n
file close fh
label drop _all
infile byte(a:yn b:yn c:yn d:other) using f.raw, automatic clear
scalar free1 = 1000*a[1] + 100*b[1] + 10*c[1] + d[1]
scalar free2 = 100*a[2] + 10*b[2] + c[2]
label define yn 1 "yes " 2 " yes" 3 "yes", replace
infile byte(a:yn b:yn c:yn) d using f.raw, clear
scalar free3 = 100*a[1] + 10*b[1] + c[1]
scalar quoted = b[2]
scalar plain = d[2]
file open fh using q.dct, write text replace
file write fh "infile dictionary using f.raw {" _n "byte a" _n "byte b" _n "byte c" _n "byte d" _n "}" _n
file close fh
infile using q.dct, clear
scalar dict_b = b[2]
scalar dict_c = c[2]
* @OBSERVE
"#;
    run(
        DiffCase::new("aie314_infile_label_lookup_blanks", script),
        &[
            "new", "inner", "blank", "text", "old", "if_n", "if_a", "in_1", "in_2", "free1",
            "free2", "free3", "quoted", "plain", "dict_b", "dict_c",
        ],
    );
}

#[test]
fn aie314_insheet_keeps_bytes() {
    let script = r#"
clear
file open fh using l.csv, write text replace
file write fh "Nom" (char(233)) ",Prix " (char(163)) "," (char(201)) "tat" _n
file write fh "Ren" (char(233)) ",1," (char(160)) "x " _n "Ren" (char(232)) " ,2," (char(133)) _n
file write fh `"""' " Zo" (char(235)) ", B " `"""' ",3,Zo" (uchar(235)) _n
file close fh
insheet using l.csv, clear
scalar same = nom[1] == nom[2]
scalar b1 = nom[1] == "Ren" + char(233) & nom[2] == "Ren" + char(232)
scalar b2 = nom[3] == " Zo" + char(235) + ", B "
scalar b3 = tat[1] == char(160) + "x" & tat[2] == char(133) & tat[3] == "Zo" + uchar(235)
local t1 : type nom
local t2 : type tat
scalar types = "`t1' `t2'"
local l1 : variable label nom
local l2 : variable label prix
local l3 : variable label tat
scalar labels = "`l1'" == "Nom" + char(233) & "`l2'" == "Prix " + char(163) & "`l3'" == char(201) + "tat"
file open fh using c.txt, write text replace
file write fh "x" _tab "y"
forvalues i = 1/99 {
    file write fh (char(233))
}
file write fh _n (char(233)) _tab "1" _n ".a" _tab "2" _n "b" _tab "3" (char(160)) _n
file close fh
insheet using c.txt, tab names clear
local t : type x
scalar cut = "`t'" + x[2]
scalar y3 = y[3] == "3" + char(160)
local l : variable label y
scalar label_n = strlen("`l'")
file open fh using w.csv, write text replace
file write fh "x" _n
forvalues i = 1/1023 {
    file write fh (uchar(233))
}
file write fh _n
file close fh
insheet using w.csv, names clear
scalar wide = strlen(x[1])
scalar wide_end = substr(x[1], -1, 1) == char(195)
* @OBSERVE
"#;
    run(
        DiffCase::new("aie314_insheet_keeps_bytes", script),
        &[
            "same", "b1", "b2", "b3", "types", "labels", "cut", "y3", "label_n", "wide", "wide_end",
        ],
    );
}

/// Columns behind tabs: `_column()`, `_skip()`, widths, `_newline`, `_lines()` and tabs in text.
#[test]
fn aie314_infile_dictionary_expands_tabs() {
    let script = r#"
clear
file open fh using a.txt, write text replace
file write fh (char(9)) "12" (char(9)) "34" (char(9)) "x y" _n
file write fh "1" (char(9)) "5 6" (char(9)) (char(9)) "z" (char(9)) "w" _n
file write fh "1234567" (char(9)) "9" (char(9)) "7" (char(9)) "q" _n
file write fh "12345678" (char(9)) "8" (char(9)) "q" _n
file close fh
file open fh using skip.dct, write text replace
file write fh "infile dictionary using a.txt {" _n "_column(1) str8 s %8s" _n "_column(9) int a %4f" _n
file write fh "_skip(4) int b %3f" _n "_column(25) str10 t %10s" _n "}" _n
file close fh
infile using skip.dct, clear
scalar skip_a = 1000*a[1] + 10*a[2] + a[3]
scalar skip_b = 100*b[1] + 10*b[3] + b[4]
scalar skip_1 = "[" + s[1] + "|" + t[1] + "]"
scalar skip_2 = "[" + s[2] + "|" + t[2] + "]"
scalar skip_4 = "[" + s[4] + "|" + t[4] + "]"
file open fh using width.dct, write text replace
file write fh "infile dictionary using a.txt {" _n "str4 s %4s" _n "str8 t %8s" _n "int a %5f" _n "}" _n
file close fh
infile using width.dct, clear
scalar width_1 = "[" + s[1] + "|" + t[1] + "]"
scalar width_3 = "[" + s[3] + "|" + t[3] + "]"
scalar width_a = 100*a[1] + 10*a[3] + a[4]

file open fh using c.txt, write text replace
file write fh "a" (char(9)) (char(34)) "p" (char(9)) "q" (char(34)) (char(9)) "5" _n
file write fh "bb" (char(9)) "r" (char(9)) "6" _n
file close fh
file open fh using column.dct, write text replace
file write fh "infile dictionary using c.txt {" _n "_column(9) str16 s" _n "int a" _n "}" _n
file close fh
infile using column.dct, clear
scalar column_1 = "[" + s[1] + "]"
scalar column_a = 10*a[1] + a[2]
file open fh using none.dct, write text replace
file write fh "infile dictionary using c.txt {" _n "str4 k" _n "str16 s" _n "int a" _n "}" _n
file close fh
infile using none.dct, clear
scalar none_1 = "[" + k[1] + "|" + s[1] + "]"
infile str4 k str16 s int a using c.txt, clear
scalar free_len = strlen(s[1])

file open fh using n.txt, write text replace
file write fh "head" (char(9)) "er" _n
file write fh "1" (char(9)) "2" _n (char(9)) "3" (char(9)) "4" _n
file write fh "5" (char(9)) "6" _n (char(9)) "7" (char(9)) "8" _n
file close fh
file open fh using newline.dct, write text replace
file write fh "infile dictionary using n.txt {" _n "_firstlineoffile(2)" _n "_column(1) int a %1f" _n
file write fh "_column(9) int b %1f" _n "_newline" _n "_column(9) int c %1f" _n "_column(17) int d %1f" _n "}" _n
file close fh
infile using newline.dct, clear
scalar newline_1 = 1000*a[1] + 100*b[1] + 10*c[1] + d[1]
scalar newline_2 = 1000*a[2] + 100*b[2] + 10*c[2] + d[2]
file open fh using lines.dct, write text replace
file write fh "infile dictionary using n.txt {" _n "_firstlineoffile(2)" _n "_lines(2)" _n
file write fh "_line(2) _column(9) int c %1f" _n "_skip(7) int d %1f" _n "_line(1) int a %8f" _n "int b %1f" _n "}" _n
file close fh
infile using lines.dct, clear
scalar lines_1 = 1000*a[1] + 100*b[1] + 10*c[1] + d[1]
scalar lines_2 = 1000*a[2] + 100*b[2] + 10*c[2] + d[2]

file open fh using u.txt, write text replace
file write fh (uchar(233)) "a" (char(9)) "1" (char(13)) _n
file write fh (char(233)) "a" (char(9)) "2" (char(9)) (char(13)) _n
file write fh "ab" (char(12)) (char(9)) "3" _n
file close fh
file open fh using bytes.dct, write text replace
file write fh "infile dictionary using u.txt {" _n "_column(1) str8 s %8s" _n "_column(9) int a %1f" _n "}" _n
file close fh
infile using bytes.dct, clear
scalar bytes_a = 100*a[1] + 10*a[2] + a[3]
scalar bytes_s = 100*strlen(s[1]) + 10*strlen(s[2]) + strlen(s[3])
* @OBSERVE
"#;
    run(
        DiffCase::new("aie314_infile_dictionary_expands_tabs", script),
        &[
            "skip_a",
            "skip_b",
            "skip_1",
            "skip_2",
            "skip_4",
            "width_1",
            "width_3",
            "width_a",
            "column_1",
            "column_a",
            "none_1",
            "free_len",
            "newline_1",
            "newline_2",
            "lines_1",
            "lines_2",
            "bytes_a",
            "bytes_s",
        ],
    );
}

/// In free format a quoted token is never a number.
#[test]
fn aie314_infile_free_quoted_tokens() {
    let script = r#"
clear
file open fh using q.raw, write text replace
file write fh `""5" "-5" "3.14" 7"' _n `""" "." ".a" ."' _n `"'5' '-6' x "5""' _n `""5", 6,,"8","' _n `"2"3" "2"3 4"' _n
file close fh
infile a b c d using q.raw, clear
scalar n = _N
egen given = rownonmiss(a b c d)
scalar given = 10000*given[1] + 1000*given[2] + 100*given[3] + 10*given[4] + given[5]
scalar plain_1 = d[1]
scalar plain_4 = b[4]
infile double(a:yn b:yn c:yn d:yn) using q.raw, automatic clear
scalar codes_1 = 1000*a[1] + 100*b[1] + 10*c[1] + d[1]
scalar codes_2 = 100*a[2] + 10*b[2] + c[2]
scalar codes_3 = 1000*a[3] + 100*b[3] + 10*c[3] + d[3]
scalar codes_4 = 100*a[4] + 10*b[4] + d[4]
decode a, gen(ta)
decode c, gen(tc)
scalar text_1 = ta[1] + "|" + tc[1]
scalar text_2 = "[" + ta[2] + "|" + tc[2] + "]"
label drop _all
label define yn 9 "5" 8 ""
infile a:yn b:yn c d using q.raw, clear
scalar known_1 = a[1]
scalar known_2 = a[2]
scalar unknown = b[1]
infile a:yn b:yn using q.raw, byvariable(3) automatic clear
scalar byvar_a = 10000*a[1] + 100*a[2] + a[3]
scalar byvar_b = 100*b[2] + b[3]
infile str5(a b c d) using q.raw, clear
scalar strings = a[1] + b[1] + c[1] + d[1] + a[3] + b[3]
* @OBSERVE
"#;
    run(
        DiffCase::new("aie314_infile_free_quoted_tokens", script),
        &[
            "n", "given", "plain_1", "plain_4", "codes_1", "codes_2", "codes_3", "codes_4",
            "text_1", "text_2", "known_1", "known_2", "unknown", "byvar_a", "byvar_b", "strings",
        ],
    );
}

/// A dictionary reads one record per observation, splits tokens at blanks only, and takes a quoted
/// number as a number.
#[test]
fn aie314_infile_dictionary_tokens() {
    let script = r#"
clear
file open fh using h.raw, write text replace
file write fh "1,2,3" _n "4 5 6 7" _n "8 9" _n _n "10, 11 ,12" _n "13 14 15" _n _n
file close fh
file open fh using number.dct, write text replace
file write fh "infile dictionary using h.raw {" _n "a" _n "b" _n "c" _n "}" _n
file close fh
infile using number.dct, clear
scalar n = _N
egen given = rownonmiss(a b c)
scalar given = 100000*given[1] + 10000*given[2] + 1000*given[3] + 100*given[4] + 10*given[5] + given[6]
scalar number_3 = 10*a[3] + b[3]
scalar number_5 = b[5]
scalar number_6 = a[6] + b[6] + c[6]
file open fh using text.dct, write text replace
file write fh "infile dictionary using h.raw {" _n "_column(1) str8 a" _n "str8 b" _n "str8 c" _n "}" _n
file close fh
infile using text.dct, clear
scalar text_1 = a[1] + "|" + b[1]
scalar text_5 = a[5] + "|" + b[5] + "|" + c[5]

file open fh using b.raw, write text replace
file write fh (char(34)) "  a " (char(34)) " " (char(34)) " 5 " (char(34)) " " (char(34)) (char(34)) " 1" _n
file write fh "'  b ' '' " (char(34)) "  " (char(34)) " 2" _n
file write fh "don't '7' " (char(34)) "x y" (char(34)) "3" _n
file close fh
file open fh using quoted.dct, write text replace
file write fh "infile dictionary using b.raw {" _n "str8 a" _n "str8 b" _n "str8 c" _n "d" _n "}" _n
file close fh
infile using quoted.dct, clear
scalar quoted_1 = "[" + a[1] + "|" + b[1] + "|" + c[1] + "]"
scalar quoted_2 = "[" + a[2] + "|" + b[2] + "|" + c[2] + "]"
scalar quoted_3 = "[" + a[3] + "|" + b[3] + "|" + c[3] + "]"
scalar quoted_d = 100*d[1] + 10*d[2] + d[3]
file open fh using label.dct, write text replace
file write fh "infile dictionary using b.raw {" _n "a:yn" _n "b:yn" _n "c:yn" _n "d" _n "}" _n
file close fh
infile using label.dct, automatic clear
scalar codes_1 = 100*a[1] + 10*b[1] + c[1]
scalar codes_2 = 100*a[2] + 10*b[2] + c[2]
scalar codes_3 = 100*a[3] + 10*b[3] + c[3]

file open fh using w.txt, write text replace
file write fh (char(34)) "yes" (char(34)) " " (char(34)) "5" (char(34)) "  'a'  " _n
file write fh "yes" (char(34)) "  5" (char(34)) "   " (char(34)) "b" (char(34)) "  " _n
file write fh " " (char(34)) "7   '6'  " (char(34)) "  c d" _n
file write fh (char(34)) "      no  e" (char(34)) _n
file close fh
file open fh using width.dct, write text replace
file write fh "infile dictionary using w.txt {" _n "_column(1) a:lab %6f" _n "_column(7) b:lab %5f" _n
file write fh "_column(12) str6 s %6s" _n "}" _n
file close fh
infile using width.dct, automatic clear
scalar width_a = 1000*a[1] + 100*a[2] + 10*a[3] + a[4]
scalar width_b = 1000*b[1] + 100*b[2] + 10*b[3] + b[4]
scalar width_1 = "[" + s[1] + "|" + s[2] + "|" + s[3] + "|" + s[4] + "]"
decode a, gen(ta)
decode b, gen(tb)
scalar width_2 = ta[1] + "|" + tb[1] + "|" + tb[3]
* @OBSERVE
"#;
    run(
        DiffCase::new("aie314_infile_dictionary_tokens", script),
        &[
            "n", "given", "number_3", "number_5", "number_6", "text_1", "text_5", "quoted_1",
            "quoted_2", "quoted_3", "quoted_d", "codes_1", "codes_2", "codes_3", "width_a",
            "width_b", "width_1", "width_2",
        ],
    );
}

/// Dictionary directives that move the line or the column.
#[test]
fn aie314_infile_dictionary_positions() {
    let mut script = String::from(
        r#"
clear
file open fh using s.txt, write text replace
forvalues r = 1/9 {
file write fh "a`r'b`r'c`r'd`r'e`r'f`r'" _n
}
file close fh
"#,
    );
    let dictionaries = [
        ("a", "_line(2) str2 a %2s _line(1) str2 b %2s"),
        ("b", "str2 a %2s _line(3) str2 b %2s _line(1) str2 c %2s"),
        ("c", "str2 a %2s _newline"),
        ("d", "str2 a %2s _newline str2 b %2s _newline(2)"),
        ("e", "_lines(3) str2 a %2s _newline"),
        (
            "f",
            "_line(2) str2 a %2s _line(1) str2 b %2s _newline str2 c %2s",
        ),
        ("g", "_column(3) _skip(2) str2 a %2s _skip str2 b %2s"),
        ("h", "_column(3)\" _n \"str2 a %2s"),
        ("i", "_column(5) _newline str2 a %2s"),
        (
            "j",
            "_skip(2) _column(7) str2 a %2s _column(1) _skip(2) str2 b %2s",
        ),
        ("k", "_line(3) _line(1) str2 a %2s"),
        ("l", "_lines str2 a %2s _line str2 b %2s"),
        ("m", "_skip(0) str2 a %2s"),
        ("n", "_newline(0) str2 a %2s"),
        ("o", "_lines(2) str2 a %2s _line(3) str2 b %2s"),
        ("p", "_lines(2) str2 a %2s _newline(2)"),
    ];
    let mut scalars = Vec::new();
    for (tag, spec) in dictionaries {
        let mut shown = String::from("string(_rc)");
        script.push_str(&format!(
            "file open fh using {tag}.dct, write text replace
file write fh \"infile dictionary using s.txt {{\" _n \"{spec}\" _n \"}}\" _n
file close fh
clear
capture infile using {tag}.dct, clear
"
        ));
        if !["m", "n", "o", "p"].contains(&tag) {
            shown.push_str(" + \" \" + string(_N)");
            for var in ["a", "b", "c"] {
                if spec.contains(&format!("str2 {var} ")) {
                    shown.push_str(&format!(" + \" \" + {var}[1] + {var}[2]"));
                }
            }
        }
        script.push_str(&format!("scalar r_{tag} = {shown}\n"));
        scalars.push(format!("r_{tag}"));
    }
    script.push_str("* @OBSERVE\n");
    let scalars: Vec<&str> = scalars.iter().map(String::as_str).collect();
    run(
        DiffCase::new("aie314_infile_dictionary_positions", script),
        &scalars,
    );
}

/// `in` counts lines from the top and may end behind the data.
#[test]
fn aie314_infile_in_range() {
    let mut script = String::from(
        r#"
clear
file open fh using i.raw, write text replace
file write fh "1 10" _n "2 20" _n "3 30" _n "4 40" _n "5 50" _n
file close fh
file open fh using i.dct, write text replace
file write fh "infile dictionary using i.raw {" _n "a" _n "b" _n "}" _n
file close fh
"#,
    );
    let mut scalars = Vec::new();
    for (k, range) in [
        "1/100", "4/100", "6/9", "5", "f/2", "3/l", "l", "-2/-1", "-1", "0/2", "4/2", "2/-1",
    ]
    .iter()
    .enumerate()
    {
        for (tag, source) in [("d", "using i.dct"), ("f", "a b using i.raw")] {
            script.push_str(&format!(
                "clear
capture infile {source} in {range}, clear
scalar {tag}{k} = 1000 * _rc + _N
capture replace a = a + 100 * sum(b)
if _N > 0 scalar {tag}{k} = {tag}{k} + a[_N] / 10000000
"
            ));
            scalars.push(format!("{tag}{k}"));
        }
    }
    script.push_str("* @OBSERVE\n");
    let scalars: Vec<&str> = scalars.iter().map(String::as_str).collect();
    run(DiffCase::new("aie314_infile_in_range", script), &scalars);
}

/// Label text in a dictionary loses its leading quote, also behind the one that opens the field.
#[test]
fn aie314_infile_label_text_with_quotes() {
    let script = r#"
clear
file open fh using q.txt, write text replace
file write fh (char(34)) (char(34)) "    '" (char(34)) "a'" _n
file write fh "  " (char(34)) (char(34)) "  '" (char(34)) "'" _n
file write fh (char(34)) (char(34)) "a   a" _n
file write fh (char(34)) (char(34)) (char(34)) "a  b" (char(34)) "c" _n
file write fh (char(34)) (char(34)) "7   7" _n
file write fh (char(34)) "7    7" _n
file close fh
file open fh using q.dct, write text replace
file write fh "infile dictionary using q.txt {" _n "_column(1) a:yn %6f" _n "_column(7) b:yn" _n "}" _n
file close fh
infile using q.dct, automatic clear
scalar codes_a = 100000*a[1] + 10000*a[2] + 1000*a[3] + 100*a[4] + 10*a[5] + a[6]
scalar codes_b = 100000*b[1] + 10000*b[2] + 1000*b[3] + 100*b[4] + 10*b[5] + b[6]
decode a, gen(sa)
decode b, gen(sb)
scalar text_a = sa[1] + "|" + sa[2] + "|" + sa[3] + "|" + sa[4] + "|" + sa[5]
scalar text_b = sb[1] + "|" + sb[2] + "|" + sb[3] + "|" + sb[4]
label drop _all
label define yn 8 "" 9 "a"
infile using q.dct, clear
scalar known = 1000*a[1] + 100*a[3] + 10*b[1] + b[2]
* @OBSERVE
"#;
    run(
        DiffCase::new("aie314_infile_label_text_with_quotes", script),
        &["codes_a", "codes_b", "text_a", "text_b", "known"],
    );
}
