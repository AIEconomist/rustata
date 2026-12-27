//! `esttab` and `estout` read their options once for all formats. Each case writes the
//! return codes of its calls, in their order, to `rcs.txt`.

use rustata_stata_test::{DiffCase, GoldenStore, run_case_from_env};

fn run(name: &str, calls: &str, files: &[&str]) {
    let script = format!(
        r#"
clear all
set obs 40
gen double x1 = mod(_n * 7, 13) - 6
gen double x2 = mod(_n * 5, 11) - 5
gen double y = 2.0 + 0.8 * x1 - 0.5 * x2 + 0.3 * sin(_n)
gen byte d = (0.35 * x1 - 0.2 * x2 + cos(_n) > 0)
label variable x1 "Score One"
quietly regress y x1
estimates store m1
quietly regress y x1 x2
estimates store m2
quietly logit d x1
estimates store l1
file open rcs using rcs.txt, write text replace
program rc
    capture `0'
    file write rcs "`=_rc'" _n
end
{calls}
file close rcs
* @OBSERVE
"#
    );
    let case = DiffCase::new(name, script)
        .with_reference_ssc_packages(["estout"])
        .capture_output_files(files.iter().copied().chain(["rcs.txt"]));
    run_case_from_env(&case, &GoldenStore::workspace_default())
        .unwrap_or_else(|err| panic!("{name}: {err}"));
}

/// `style()` names a definition file of `estout`, in its exact case: there is none for `latex`,
/// `rtf` or `csv`.
#[test]
fn aie314_esttab_style_names() {
    let calls = r#"
foreach name in latex `""latex""' rtf `""rtf""' RTF TEX csv md mfx {
    rc esttab m1 using no.txt, style(`name')
    rc esttab m1 using no.tex, style(`name')
    rc esttab m1 using no.rtf, style(`name')
    rc estout m1 using no.txt, style(`name')
}
foreach ext in txt tex rtf {
    capture confirm file no.`ext'
    file write rcs "`=_rc'" _n
}
rc esttab m1 m2 using a.tex, style("tex")
rc esttab m1 m2 using b.tex, style( tex )
rc estout m1 m2 using c.tex, style("tex")
rc estout m1 m2 using d.txt, style("fixed")
"#;
    let files = ["a.tex", "b.tex", "c.tex", "d.txt"];
    run("aie314_esttab_style_names", calls, &files);
}

/// `delimiter()` stands in place of the comma, for `.csv` with the quotes around it, and `page`
/// puts the date above a table in either format, that of a matrix too.
#[test]
fn aie314_esttab_delimited() {
    let calls = r#"
matrix M = (1.5, 2 \ 3, 4.25)
matrix rownames M = r1 r2
matrix colnames M = c1 c2
rc esttab m1 m2 using a.csv, delimiter(;) title(T) note(N1)
rc esttab m1 m2 using b.csv, plain delimiter(_tab) mlabels(, span lhs(LL)) refcat(x1 "R")
rc esttab m1 l1 using c.txt, tab delimiter(;) unstack title(T) refcat(x1 "R", below)
rc esttab matrix(M) using d.csv, delimiter(;) title(T) mgroups(G, pattern(1 0)) note(N1)
rc esttab matrix(M) using e.txt, tab mlabels(, span lhs(LL))
rc esttab m1 using f.csv, delimiter()
rc esttab m1 using g.txt, tab delimiter("")
rc esttab m1 using p1.csv, page title(T)
rc esttab m1 using p2.txt, tab plain page
rc esttab matrix(M) using p3.csv, page note(N1)
rc esttab matrix(M) using p4.txt, tab page title(T)
rc esttab m1 using p5.txt, tab page prehead(PH)
foreach name in p1.csv p2.txt p3.csv p4.txt p5.txt {
    mata: L = cat("`name'"); L[1] = regexr(L[1], "% [0-9].*[0-9]", "% DATE")
    mata: f = fopen("`name'.out", "w"); for (i = 1; i <= rows(L); i++) fput(f, L[i]); fclose(f)
}
"#;
    let files = [
        "a.csv",
        "b.csv",
        "c.txt",
        "d.csv",
        "e.txt",
        "f.csv",
        "g.txt",
        "p1.csv.out",
        "p2.txt.out",
        "p3.csv.out",
        "p4.txt.out",
        "p5.txt.out",
    ];
    run("aie314_esttab_delimited", calls, &files);
}

/// What each option takes, and how often: the same for a text, a TeX and an RTF table.
#[test]
fn aie314_esttab_option_check() {
    let calls = r#"
local first `" "nocollabels" "nomlabels" "noeqlabels" "latex" "USING" "SE" "'
local abbreviated `" "coefl(x1 A)" "'
local refused `" "csv tab" "style(tab) style(tab)" "page fragment" "b(2 foo)" "b(%9gc)" "'
local refused `"`refused' "b(fmt(3))" "main(b fmt(3))" "cells(b(fmt(fmt(3))))" "eform(1 x)" "'
local refused `"`refused' "eform eform" "star(* 0)" "star(* .05 ** .1)" "star(*)" "star(* x)" "'
local refused `"`refused' "mlabels(A, PREFIX(P))" "mlabels(A, foo)" "mlabels(A, span span)" "'
local refused `"`refused' "mtitles(A B, foo)" "coeflabels(x1 A, prefix(P))" "scalars(r2, fmt(2))" "'
local refused `"`refused' "margin(x)" "rename(x1)" "modelwidth(-1)" "varwidth(a)" "obslast obslast" "'
local refused `"`refused' "type notype" "nostar staraux" "se nose" "lz lz" "dropped dropped" "'
local refused `"`refused' "intera(x)" "obsl" "csv scsv" "tex scsv" "equations" "'
local taken `" "eform eform(1 0)" "noeform noeform noeform" "nolabel nolabel" "nogaps nogaps" "'
local taken `"`taken' "star(* 1)" "style()" "title() title(x)" "substitute(x1 A y)" "'
local taken `"`taken' "lz nolz" "dropped nodropped" "alignment()" "width()" "cells() se p" "r(2) ar(3) bet" "b b(4)" "'
foreach short in replace replac r {
    rc esttab m1 using z.txt, `short'
}
foreach ext in txt csv tex rtf {
    foreach option in `first' `abbreviated' `refused' `taken' {
        rc esttab m1 m2 using z.`ext', replace `option'
    }
    rc estout m1 m2 using z.`ext', replace coeflabels(x1 A)
    rc estout m1 m2 using z.`ext', replace starlevels(** .01 * .05)
    rc estout m1 m2 using z.`ext', replace style()
    rc estout m1 m2 using z.`ext', replace scsv
    rc estout m1 m2 using z.`ext', replace style(tex) scsv
}
"#;
    run("aie314_esttab_option_check", calls, &[]);
}

/// The titles, labels and formats that the text and the TeX tables once read each in its own way.
#[test]
fn aie314_esttab_shared_options() {
    let calls = r#"
rc esttab m1 m2 using a1.txt, mlabels(A, numbers prefix(P) suffix("S" "T")) b(2 4) z
rc esttab m1 m2 using a1.tex, mlabels(A, numbers prefix(P) suffix("S" "T")) b(2 4) z
rc esttab m1 m2 using a2.txt, main(z 2) aux(t) collabels(, prefix(p)) eform(1 0) eform
rc esttab m1 m2 using a2.tex, main(z 2) aux(t) collabels(, prefix(p)) eform(1 0) eform
rc esttab m1 m2 using a3.csv, varlabels(x1 A x1 B x2 "") coeflabels(_cons K) dropped()
rc esttab m1 m2 using a3.rtf, fragment varlabels(x1 A x1 B x2 "") coeflabels(_cons K) dropped()
rc esttab m1 m2 using a4.txt, wide star stats(N r2 df_r, layout("@ [@]" @) fmt(0 3 1) star(r2))
rc estout m1 m2 using a5.txt, cells("b se") stats(N r2 df_r, layout("@ [@]" @) fmt(0 3 1) star(r2))
rc esttab m1 m2 using a6.txt, fragment title(T) addnotes(AA) beta b(2) plain mtitles(none)
rc esttab m1 using a7, style(tab) beta
rc esttab m1 using a8, csv scalars("rss Sum" ll) sfmt("2 4")
rc esttab m1 using missing/a9.txt
matrix M = (1, 2 \ 3, 4)
rc esttab matrix(M) using b1.csv, collabels(, prefix(p) suffix(s))
rc esttab matrix(M) using b2.txt, collabels(, prefix(p) suffix(s))
rc esttab matrix(M) using b3.rtf, fragment collabels(, prefix(p) suffix(s))
rc esttab matrix(M) using b4.tex, collabels(, prefix(p) suffix(s))
rc esttab matrix(M) using b5.txt, numbers("A" "B") b(foo) se(x)
rc esttab matrix(M) using b6.tex, numbers
rc esttab matrix(M) using b7.csv, fragment title(T) note(NN)
rc esttab matrix(M) using b8.txt, ci
rc esttab matrix(M) using b9.tex, ci cells("b") compress
rc esttab matrix(M) using no.txt, beta
quietly regress y x1 i.d
estimates store m3
rc esttab m3 using c1.txt, main(b 2 4) aux("se 3") b
rc esttab m3 using c2.csv, plain fragment title(T) note(NN)
"#;
    let files = [
        "a1.txt", "a1.tex", "a2.txt", "a2.tex", "a3.csv", "a3.rtf", "a4.txt", "a5.txt", "a6.txt",
        "a7.txt", "a8.csv", "b1.csv", "b2.txt", "b3.rtf", "b4.tex", "b5.txt", "b6.tex", "b7.csv",
        "b8.txt", "b9.tex", "c1.txt", "c2.csv",
    ];
    run("aie314_esttab_shared_options", calls, &files);
}

/// Under `unstack` the limits of every equation use the t distribution, a text among the
/// statistics stands once per model, and `N` has all its digits.
#[test]
fn aie314_esttab_unstacked_statistics() {
    let calls = r#"
quietly sureg (y x1) (d x1 x2), small
estimates store s1
rc esttab s1 m1 using a.txt, unstack ci stats(N cmd df_r)
rc esttab s1 m1 using b.csv, unstack stats(N cmd df_r, layout("@ @" @))
program big, eclass
    tempname b
    matrix `b' = (-1e-17, 12345.678)
    matrix colnames `b' = x1 x2
    ereturn post `b'
    ereturn scalar N = 1234567.25
    ereturn local cmd big
end
big
estimates store e1
rc esttab e1 using c.txt, b(3) not
rc esttab e1 using c.tex, b(3) not
"#;
    let files = ["a.txt", "b.csv", "c.txt", "c.tex"];
    run("aie314_esttab_unstacked_statistics", calls, &files);
}

/// Texts in quotes, with the blanks, commas, quotes and parentheses they may hold.
#[test]
fn aie314_esttab_quoted_texts() {
    let calls = r#"
foreach ext in txt csv tex rtf {
    local all replace fragment
    rc esttab m1 m2 using a1.`ext', `all' stats(N r2 F, layout(`""@ (@)" @"'))
    rc esttab m1 m2 using a2.`ext', `all' stats(N r2, layout("@" "" `""a b" @"') labels(A B C))
    rc esttab m1 m2 using a3.`ext', `all' mtitles(`"Panel "A, B""' (p q))
    rc esttab m1 m2 using a4.`ext', `all' coeflabels(x1 `"Effect "A, B""' x2 "C, D")
    rc esttab m1 m2 using a5.`ext', `all' scalars(`"r2 "R2, adj""' "F (p q)")
    rc esttab m1 m2 using a6.`ext', `all' stats(N r2, labels(`"A "p, q""' "B", prefix("[") suffix("]")))
    rc esttab m1 m2 using a7.`ext', `all' refcat(x1 `"R "a, b""', label("x" "y")) stats(N r2, labels(none))
    rc esttab m1 m2 using a8.`ext', `all' indicate("X = x1", l("Y, y" "N")) substitute(N `"n "N""')
    rc esttab m1 m2 using no.`ext', `all' mtitles(A, "B")
    rc esttab m1 m2 using no.`ext', `all' coeflabels(x1 "A", B)
    rc esttab m1 m2 using no.`ext', `all' scalars("r2 A", B)
    rc esttab m1 m2 using no.`ext', `all' scalars((2 3))
    rc esttab m1 m2 using no.`ext', `all' star(2(a b) .05)
    rc esttab m1 m2 using no.`ext', `all' rename(x1 (2 3))
}
"#;
    let files: Vec<String> = ["txt", "csv", "tex", "rtf"]
        .iter()
        .flat_map(|ext| (1..=8).map(move |i| format!("a{i}.{ext}")))
        .collect();
    let files: Vec<&str> = files.iter().map(String::as_str).collect();
    run("aie314_esttab_quoted_texts", calls, &files);
}

/// `substitute()` works once, also on what `append` adds; and options that are given empty or twice.
#[test]
fn aie314_esttab_once_or_empty() {
    let calls = r#"
matrix MS = (1, 2 \ 3, 4)
matrix rownames MS = alpha beta
foreach ext in txt csv tex rtf {
    local twice fragment substitute(alpha "alpha (est)" 3 "33")
    rc esttab matrix(MS) using b1.`ext', replace `twice'
    rc esttab matrix(MS) using b1.`ext', append `twice'
    rc esttab m1 using b2.`ext', replace fragment substitute(x1 "x1 x1")
    rc esttab m1 using b2.`ext', append fragment substitute(x1 "x1 x1")
    rc esttab m1 m2 using b3.`ext', replace fragment page()
    rc esttab m1 m2 using b4.`ext', replace fragment dropped("OMIT") dropped drop(x1)
    if "`ext'" != "txt" rc esttab m1 m2 using b5.`ext', replace fragment delimiter( ; )
    rc esttab matrix(MS) using b6.`ext', replace fragment mlabels() mlabels()
    rc esttab matrix(MS) using no.`ext', replace mlabels() mlabels() mlabels()
    rc esttab m1 m2 using b7.`ext', replace fragment cells("b & se") transform(exp(@) exp(@))
    rc esttab m1 m2 using no.`ext', replace cells("b & se") transform(exp(@) badfn(@))
    rc esttab m1 m2 using no.`ext', replace cells(b) transform(exp(@) badfn(@))
}
rc esttab m1 m2 using c1.html, replace fragment numbers
rc esttab m1 m2 using c2.html, replace fragment numbers("[" "]")
rc esttab m1 m2 using no.tex, replace numbers("[" "]")
rc esttab matrix(MS) using c3.tex, replace width(5in)
rc esttab matrix(MS) using c4.tex, replace width(\hsize) booktabs title(T)
rc esttab matrix(MS) using no.tex, replace width(5in) longtable
rc esttab m1 using c5.tex, replace width(5in) nolongtable
rc esttab m1 using no.tex, replace page nofragment
rc esttab m1 using no.tex, replace page fragment
"#;
    let mut files: Vec<String> = ["txt", "csv", "tex", "rtf"]
        .iter()
        .flat_map(|ext| (1..=7).map(move |i| format!("b{i}.{ext}")))
        .filter(|name| name != "b5.txt")
        .collect();
    files.extend(["c1.html", "c2.html", "c3.tex", "c4.tex", "c5.tex"].map(String::from));
    let files: Vec<&str> = files.iter().map(String::as_str).collect();
    run("aie314_esttab_once_or_empty", calls, &files);
}

/// An `=` outside quotes makes one group of `indicate()`; without one, each word is a group.
#[test]
fn aie314_esttab_indicate_groups() {
    let calls = r#"
foreach ext in txt csv tex rtf {
    local all replace fragment
    rc esttab m1 m2 using a1.`ext', `all' indicate(x1 "Controls = x2")
    rc esttab m1 m2 using a2.`ext', `all' indicate(Controls = "x1" "x2")
    if "`ext'" != "rtf" rc esttab m1 m2 using a3.`ext', `all' indicate(x1 x2 "Const = _cons") nogaps
    rc esttab m1 m2 using a4.`ext', `all' indicate(x1 `"FE, 2 = x2"')
    rc esttab m1 m2 using a5.`ext', `all' indicate("State FE" = x1 "x2")
    rc esttab m1 m2 using a6.`ext', `all' indicate(State "FE" = "x*", l( ))
    rc esttab m1 m2 using a7.`ext', `all' indicate(`"A "B" = *2"' "C = _cons", labels(Y))
    rc esttab m1 m2 using a8.`ext', `all' indicate(FE = x1, l()) varlabels(x1 "A", none) refcat(x2 "R")
    rc esttab m1 m2 using no.`ext', `all' indicate(FE = x1, l)
    rc esttab m1 m2 using no.`ext', `all' indicate(FE = x1, l(Y N) l(A B))
    rc esttab m1 m2 using no.`ext', `all' indicate(x1 "Controls = x9")
    rc esttab m1 m2 using no.`ext', `all' indicate(Controls)
    rc esttab m1 m2 using no.`ext', `all' indicate(Controls =)
}
"#;
    let files: Vec<String> = ["txt", "csv", "tex", "rtf"]
        .iter()
        .flat_map(|ext| (1..=8).map(move |i| format!("a{i}.{ext}")))
        .filter(|name| name != "a3.rtf")
        .collect();
    let files: Vec<&str> = files.iter().map(String::as_str).collect();
    run("aie314_esttab_indicate_groups", calls, &files);
}

/// Blanks around a quoted name in `indicate()`, as a loop that collects names leaves them.
#[test]
fn aie314_esttab_indicate_blanks() {
    let calls = r#"
local fe ""
foreach v in x1 {
    local fe "`fe' `v'"
}
foreach ext in txt csv tex rtf html {
    local all replace fragment
    rc esttab m1 m2 using a1.`ext', `all' indicate(FE = "`fe'")
    rc esttab m1 m2 using a2.`ext', `all' indicate("Controls" = " x* ")
    rc esttab m1 m2 using a3.`ext', `all' indicate(FE = "x1 " "  x2")
    rc esttab m1 m2 using a4.`ext', `all' indicate(`"FE = " x2""' "Const = _cons")
    rc esttab m1 m2 using a5.`ext', `all' indicate(FE = "x1 x2")
    rc esttab m1 m2 using a6.`ext', `all' indicate(FE = `" *1 "')
    rc esttab m1 m2 using a7.`ext', `all' indicate(FE = " " "x1")
    rc esttab m1 m2 using no.`ext', `all' indicate(FE = " x9 ")
}
rc estout m1 m2 using e1.txt, replace indicate(FE = "`fe'")
"#;
    let mut files: Vec<String> = ["txt", "csv", "tex", "rtf", "html"]
        .iter()
        .flat_map(|ext| (1..=7).map(move |i| format!("a{i}.{ext}")))
        .collect();
    files.push("e1.txt".to_string());
    let files: Vec<&str> = files.iter().map(String::as_str).collect();
    run("aie314_esttab_indicate_blanks", calls, &files);
}

/// `none` is a word of `labels()` when a comma follows it; `scalars()` is not read beside `stats()`;
/// and with `unstack` a row of statistics fills as many columns as its `layout()` has.
#[test]
fn aie314_esttab_none_and_layout() {
    let calls = r#"
gen byte group = 1 + mod(_n, 3)
quietly mlogit group x1 x2, baseoutcome(1)
estimates store ml
foreach ext in txt csv tex rtf {
    local all replace fragment
    rc esttab m1 m2 using a1.`ext', `all' stats(N r2, labels(none,)) mlabels(none,) collabels(none,)
    rc esttab m1 m2 using a2.`ext', `all' stats(N, labels(none)) mlabels(none) scalars((r2))
    rc esttab ml m1 using a3.`ext', `all' unstack stats(N ll chi2, layout("@ @ @") star(chi2))
    rc esttab ml m1 using a4.`ext', `all' unstack wide stats(N ll chi2, layout(`""@ (@)" @"'))
    rc esttab m1 m2 using no.`ext', `all' scalars(if)
}
"#;
    let files: Vec<String> = ["txt", "csv", "tex", "rtf"]
        .iter()
        .flat_map(|ext| (1..=4).map(move |i| format!("a{i}.{ext}")))
        .collect();
    let files: Vec<&str> = files.iter().map(String::as_str).collect();
    run("aie314_esttab_none_and_layout", calls, &files);
}
