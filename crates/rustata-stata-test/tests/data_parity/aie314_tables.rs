//! Tables and postestimation plots that ignored an option, or used the wrong rows or
//! file name: `rdplot` with fractions in `scale()`, `stcurve` after a sort, `esttab using` with
//! compound quotes, options of `outreg` and `frmttable`, and `table, command()`.
//!
//! Live runs take `outreg` and `rdrobust` from `~/ado/plus`, or from the `ado/plus` folder named
//! in `RUSTATA_REFERENCE_PLUS_DIR`.

use rustata_stata_test::{DiffCase, GoldenStore, run_case_from_env, scalar_key};

fn run(case: DiffCase, scalars: &[&str]) {
    let case = case.require_scalars(scalars.iter().map(|s| scalar_key::scalar(s)));
    run_case_from_env(&case, &GoldenStore::workspace_default())
        .unwrap_or_else(|err| panic!("{}: {err}", case.case_id));
}

fn with_package(case: DiffCase, package: &str) -> DiffCase {
    let case = case.with_reference_ssc_packages([package]);
    match std::env::var_os("RUSTATA_REFERENCE_PLUS_DIR") {
        Some(dir) => case.with_reference_plus_dir(dir),
        None => case,
    }
}

#[test]
fn aie314_rdplot_scale_and_nbins() {
    let script = r#"
clear
set obs 400
gen x = (_n - 200.5)/200
gen y = x + (x >= 0) + sin(_n*7)/3
matrix J = J(17, 3, .)
local i 0
foreach o in "scale(0.5)" "scale(.75 1)" "scale(1 .3)" "scale(1.7)" "scale(2.9)" "scale(1.2 2.5)" "scale(0.01)" "scale(0.001)" "scale(.)" "nbins(0.5)" "nbins(0.2 3)" "nbins(7.9 4.5)" "nbins(.)" "nbins(5) scale(0.5)" "nbins(5 7) scale(3)" "nbins(3.5) binselect(qs)" "scale(0.5) binselect(qs)" {
    local ++i
    capture rdplot y x, `o' hide
    matrix J[`i', 1] = _rc
    if _rc == 0 {
        matrix J[`i', 2] = e(J_star_l)
        matrix J[`i', 3] = e(J_star_r)
    }
}
rdplot y x if abs(x) < .8, scale(.1 .25) genvars hide
summarize rdplot_mean_y
scalar bins = r(sum)
summarize rdplot_hat_y
scalar fit = r(sum)
* @OBSERVE
"#;
    let case =
        DiffCase::new("aie314_rdplot_scale_and_nbins", script).require_matrices(["J", "e(coef_l)"]);
    run(with_package(case, "rdrobust"), &["bins", "fit"]);
}

#[test]
fn aie314_stcurve_after_sort() {
    let script = r#"
clear
set obs 60
gen id = _n
gen x = mod(_n*7, 11)/5
replace x = . if mod(_n, 9) == 4
gen z = mod(_n*5, 7)/3
gen t = 1 + mod(_n*13, 31)
gen d = mod(_n, 4) != 0
stset t, failure(d)
stcox x z if id <= 50
stcurve, survival outfile(c1)
gsort -id
stcurve, survival outfile(c2)
sort x
stcurve, cumhaz outfile(c3)
gsort -_t
stcurve, hazard outfile(c4)
drop if id > 50
capture stcurve, survival outfile(c5)
scalar rc_out = _rc
drop if id == 3
capture stcurve, survival
scalar rc_in = _rc
forvalues k = 1/5 {
    use c`k', clear
    unab names : _all
    local i 0
    foreach v of local names {
        local ++i
        quietly summarize `v'
        scalar s`k'`i' = r(sum)
        scalar n`k'`i' = r(N)
    }
}
* @OBSERVE
"#;
    run(
        DiffCase::new("aie314_stcurve_after_sort", script),
        &[
            "rc_out", "rc_in", "s11", "s12", "n11", "s21", "s22", "n21", "s31", "s32", "n31",
            "s41", "s42", "n41", "s51", "s52", "n51",
        ],
    );
}

#[test]
fn aie314_esttab_compound_quoted_file() {
    let script = r#"
clear
set obs 30
gen x = mod(_n*7, 11)
gen y = 2*x + mod(_n*3, 7)
regress y x
eststo m1
matrix M = (1, 2.25 \ 3, 4.5)
mkdir "sub dir"
esttab using `"q1.csv"', replace
esttab m1 using `"sub dir/q2.csv"', replace
estout using `"q3.txt"', replace
local f "q4.txt"
esttab `"m1"' using `"`f'"', append
esttab using `"`f'"', append
estout matrix(M, fmt(0 2)) using `"`c(pwd)'/q5.txt"', replace
capture confirm file "sub dir/q2.csv"
scalar rc_sub = _rc
capture esttab using `"q1.csv"'
scalar rc_exists = _rc
capture esttab using q 6.csv, replace
scalar rc_space = _rc
capture esttab using q"_7.csv", replace
scalar rc_glued = _rc
* @OBSERVE
"#;
    let case = DiffCase::new("aie314_esttab_compound_quoted_file", script)
        .with_reference_ssc_packages(["estout"])
        .capture_output_files(["q1.csv", "q3.txt", "q4.txt", "q5.txt"]);
    run(case, &["rc_sub", "rc_exists", "rc_space", "rc_glued"]);
}

const OUTREG_DATA: &str = r#"
clear
set obs 60
gen x = mod(_n*7, 11)/5
gen z = mod(_n*5, 7)/3
gen byte d = mod(_n, 4) == 0
gen byte b = mod(_n*3 + (x > 1), 5) > 2
gen y = x + mod(_n*3, 7)/2 - d
label variable x "Var x"
label variable d "Dummy"
"#;

#[test]
fn aie314_outreg_marginal_and_stats() {
    let script = format!(
        r#"{OUTREG_DATA}
logit b x z d
capture outreg using none.tex, tex marginal
scalar rc_none = _rc
mfx
outreg using m1.tex, replace tex marginal
outreg using m1.tex, merge tex marginal se squarebrack
outreg using m1.tex, merge tex stats(b_dfdx p_dfdx) varlabels
outreg using m2.doc, replace marginal starlevels(90 30)
outreg using s1.tex, replace tex stats(b t)
outreg using s1.tex, merge tex stats(b, t_abs) sq
outreg using s2.tex, replace tex stats(t)
outreg using s3.tex, replace tex stats(se) sdec(4)
outreg using s4.tex, replace tex stats(p) keep(_cons x)
outreg using s5.tex, replace tex stats(ci)
outreg using s6.tex, replace tex annotate(b) asymbol(+)
mfx, varlist(x d)
outreg using m3.tex, replace tex marginal
mfx, eyex
outreg using m4.tex, replace tex marg
regress y x z d if _n > 5
mfx
outreg using m5.tex, replace tex marginal
dprobit b x z d
outreg using m6.tex, replace tex marginal
matrix R = J(1, 14, .)
local i 0
foreach o in nobracket brackets sdbl addtc nointer subtitles(a) eq_merge page rotate font(fs9) substat(1) texfrag stats(foo) "stats(b \ se)" {{
    local ++i
    capture outreg using bad.tex, replace tex `o'
    matrix R[1, `i'] = _rc
}}
capture confirm file bad.tex
scalar rc_file = _rc
* @OBSERVE
"#
    );
    let case = DiffCase::new("aie314_outreg_marginal_and_stats", script)
        .require_matrices(["R"])
        .capture_output_files([
            "m1.tex", "m2.doc", "m3.tex", "m4.tex", "m5.tex", "m6.tex", "s1.tex", "s2.tex",
            "s3.tex", "s4.tex", "s5.tex", "s6.tex",
        ]);
    run(with_package(case, "outreg"), &["rc_none", "rc_file"]);
}

/// A lone statistic takes stars with `starloc(1)`; `marginal` never goes with `stats()`.
#[test]
fn aie314_outreg_stars_on_statistics() {
    let script = format!(
        r#"{OUTREG_DATA}
regress y x z d
outreg using a1.tex, replace tex stats(se) starloc(1)
outreg using a2.tex, replace tex stats(ci) starloc(1)
outreg using a3.tex, replace tex stats(p) starloc(1) keep(x _cons) starlevels(10 5 1)
outreg using a4.tex, replace tex stats(t) starloc(1) nostars
outreg using a5.tex, replace tex stats(se) starloc(1) nolegend
outreg using a6.tex, replace tex stats(b) starloc(1)
logit b x z d
mfx
outreg using a7.tex, replace tex stats(b_dfdx se_dfdx)
matrix R = J(1, 9, .)
local i 0
foreach o in "marginal stats(b_dfdx se)" "stats(b_dfdx se) marginal" "marginal stats(b se)" "stats(b se) marginal" "stats(b_dfdx) marginal" "marginal stats(b_dfdx se_dfdx)" "marginal stats(se)" "marg stats(b)" "annotate" {{
    local ++i
    capture outreg using bad.tex, replace tex `o'
    matrix R[1, `i'] = _rc
}}
capture confirm file bad.tex
scalar rc_file = _rc
* @OBSERVE
"#
    );
    let case = DiffCase::new("aie314_outreg_stars_on_statistics", script)
        .require_matrices(["R"])
        .capture_output_files([
            "a1.tex", "a2.tex", "a3.tex", "a4.tex", "a5.tex", "a6.tex", "a7.tex",
        ]);
    run(with_package(case, "outreg"), &["rc_file"]);
}

#[test]
fn aie314_frmttable_varlabels_and_symbols() {
    let script = format!(
        r#"{OUTREG_DATA}
matrix M = (1.5, .25, 3.5, .75 \ 4.5, 1.25, -5.5, 2.25 \ 1, 2, 3, 4)
matrix rownames M = x z _cons
matrix N = (1, 2, 0, 0 \ 0, 0, 1, 2 \ 0, 0, 0, 1)
frmttable using v1.tex, statmat(M) substat(1) replace tex varlabels
frmttable using v2.doc, statmat(M) replace varl
frmttable using v3.tex, statmat(M) substat(1) replace tex varlabels rtitles("A" \ "" \ "B" \ "" \ "C" \ "")
frmttable using n1.tex, statmat(M) substat(1) replace tex annotate(N) asymbol(a,b)
frmttable using n2.tex, statmat(M) substat(1) replace tex annotate(N) asymbol(a,b) squarebrack
matrix rownames M = q:x q:d r:x
frmttable using v4.tex, statmat(M) replace tex varlabels
matrix R = J(1, 12, .)
local i 0
foreach o in nobracket brackets sdbl starlevels(5) sigsymbols(a) starloc(1) nostars level(90) find(x) texfrag subtitles(a) font(fs9) {{
    local ++i
    capture frmttable using bad.tex, statmat(M) replace tex `o'
    matrix R[1, `i'] = _rc
}}
* @OBSERVE
"#
    );
    let case = DiffCase::new("aie314_frmttable_varlabels_and_symbols", script)
        .require_matrices(["R"])
        .capture_output_files(["v1.tex", "v2.doc", "v3.tex", "v4.tex", "n1.tex", "n2.tex"]);
    run(with_package(case, "outreg"), &[]);
}

/// Stata carries these out. Rustata does not, and says so instead of writing another table.
#[test]
fn table_options_without_support_are_refused() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("t.tex");
    std::fs::write(&file, "keep\n").unwrap();
    let mut session = rustata_kernel::StataSession::new(dir.path());
    let setup = format!("{OUTREG_DATA}\nmatrix M = (1, 2 \\ 3, 4)\nquietly regress y x");
    assert_eq!(session.run_script(&setup).unwrap().rc, 0);
    let outreg = "outreg using t.tex, replace tex";
    let frmttable = "frmttable using t.tex, statmat(M) replace tex";
    for (command, rc) in [
        ("table (d) (result), command(regress y x)".to_string(), 199),
        (
            "table d, statistic(mean y) command(r(mean): summarize y)".to_string(),
            199,
        ),
        (format!(r#"{outreg} addcols("a" \ "b")"#), 198),
        (format!("{outreg} brackets(<,>)"), 198),
        (format!("{outreg} multicol(1,1,2)"), 198),
        (format!("{outreg} pretext(a)"), 198),
        (format!("{outreg} posttext(a)"), 198),
        (format!("{outreg} stats(b se t)"), 198),
        (format!("{outreg} stats(b ci_l ci_u)"), 198),
        (format!("{outreg} annotate(M) asymbol(a)"), 198),
        (format!("{outreg} annotate(M) asymbol(a) nostars"), 198),
        (
            format!("{outreg} se starloc(1) annotate(M) asymbol(a)"),
            198,
        ),
        (format!("{outreg} stats(se) starloc(1) annotate(M)"), 198),
        (format!(r#"{frmttable} addcols("a" \ "b")"#), 198),
        (format!("{frmttable} brackets(<,>)"), 198),
        (format!("{frmttable} multicol(1,1,2)"), 198),
        (format!("{frmttable} pretext(a)"), 198),
        (format!("{frmttable} sfmt(e)"), 198),
        (format!("{frmttable} doubles(0,1)"), 198),
        (format!("{frmttable} dbl(0,1)"), 198),
    ] {
        let run = session.run_script(&format!("capture {command}")).unwrap();
        assert_eq!(run.rc, rc, "{command}");
        assert_eq!(std::fs::read(&file).unwrap(), b"keep\n", "{command}");
    }
}
