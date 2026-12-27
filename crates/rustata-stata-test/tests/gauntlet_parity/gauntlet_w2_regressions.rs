//! Papers 11-30 gauntlet: engine gaps found by the live 1-pass run, each pinned
//! by a regression.
//!
//! - slot #19 (`Calonico-Cattaneo-Farrell-Titiunik_2018_RESTAT.do:16`): `postfile` accepts the
//!   grouped newvarlist `type(name ...)` (`str30(application)`, `double(Ntr Nco ...)`), with or
//!   without a space before the parenthesis, an empty group, and a name glued to the closing
//!   parenthesis; a dangling type is `r(198)`, a duplicate `r(110)`, `strL` `r(109)`;
//! - slot #24 (the gauntlet's own observable dump after `ivcrc`): `confirm matrix` accepts the
//!   stored-result matrices `e(b)` / `e(V)` / `r(table)` and a list of names, and still rejects
//!   `e(N)`, `e(cmd)` and a missing name with `r(111)`;
//! - slot #27 (`sregplot.ado:52`): `twoway rcap y1 y2 x, horizontal` draws the intervals
//!   sideways instead of failing `r(199)`; other horizontal plot types stay `r(199)`.
//! - slots #11-#30 do-file and community-ado idioms: nested global references, `: set`,
//!   `: subinstr` quoting, inline `` `: di fmt exp' ``, `index()` and `date()` time masks,
//!   `marksample` / `markout` option abbreviations, variable abbreviations and wildcards across
//!   plots, data and estimation commands, native `testparm`, `xtreg ..., i()` and `r()` clearing,
//!   `use ... if` with a failing condition, `mata {` blocks, `tabstat, columns()`,
//!   `syntax` options written `opt (arg)` and repeated / duplicated option declarations,
//!   `graph rename`, temporary-name cleanup at program exit (variables, scalars, matrices,
//!   `_estimates hold` / `_return hold`), case-preserving `program define`, trailing text after
//!   an `if {` header, and `///` before a `*` comment line.
//! - `xtivreg2` drops names repeated within and across its variable lists (`e(dups)`) before building any matrix, `use ... if`
//!   evaluates its condition with the caller's scalars / matrices / `r()` / `e()` and keeps or
//!   empties memory exactly as Stata does on error, and `testparm` accepts explicit factor
//!   levels, base / omitted operators and interactions. The `xtivreg2` reference runs the pinned
//!   SSC `xtivreg2.ado` 01.0.17 from the isolated ado tree (staged for Stata only, never
//!   committed; see [`pinned_xtivreg2_ado`]).
//! - `ivreg2` / `ivreghdfe` compare `c.<var>` and abbreviated names on the variable they name when dropping duplicates,
//!   and `xtivreg2` rejects factor-variable operators with the SSC ado's return codes;
//!   `testparm` expands `g##h` / `g#h` and honours `ib(2).g`-style bases; `use ... if ... in`
//!   numbers each tested observation as the next one kept (`_n`, `x[k]`) and accepts the
//!   compact `if(...)`; `graph dir` filters by its pattern and `memory` / `gph` options.
//! - `ivreg2` keeps `o.u` / `co.u` omitted through the duplicate canonicalization; `testparm` merges explicit levels
//!   beside `ib(last)` / `ib(2)`-style bases, rejects conflicting bases and narrows
//!   interactions by Stata's rules (`ib(last).g 1.g` is 1 df); `use ... if sum(exp)` keeps a
//!   running sum over every tested observation; `testparm i.région` no longer panics, and
//!   names with letters of any script work from `generate` through `testparm` / `test`.
//! - `ivreg2` drops the omission mark of every `##` main effect however it is spelled (`co.u##c.r`, `oc.u##c.r`, `c.u##co.r`)
//!   and omits an interaction only when all its variables are marked; `testparm` merges the
//!   listings of one interaction (`1.g#1.h 1.g#i.h` is `1.g#1.h`, `1.g#i.h i.g#1.h` tests
//!   nothing) and counts a numeric base inside an interaction as Stata does.
//! - `ivreg2` keeps each omission mark on its own component and kind of variable (`i.u#co.u` and `1.u#co.u` keep every cell) and
//!   expands mixed `#` / `##` left to right (`co.u##c.r#co.w` is `(co.u##c.r)#co.w`, with no
//!   active `u`).
//!
//! The differential cases are recorded black-box from Stata/SE 19.5 (`RUSTATA_STATA_MODE=live`;
//! goldens `tests/differential/golden/gauntlet_w2_*.json`, re-recorded with
//! `RUSTATA_UPDATE_GOLDEN=1`): only return codes, scalars and the final dataset are compared.
//! Each probe case writes its observations with `file write` to `__probe.txt`, which is read
//! back into the string scalar `probe_text`. The rcap geometry is checked in-process on
//! Rustata's own SVG export.

use std::fs;

use rustata_kernel::StataSession;
use rustata_stata_test::{
    DiffCase, ExecutionMode, GoldenStore, run_case_from_env, scalar_key, sha256_hex,
};

use crate::common::{counted, script_scalars};

fn run(case: DiffCase) {
    if let Err(err) = run_case_from_env(&case, &GoldenStore::workspace_default()) {
        panic!(
            "{}: Stata/SE 19.5 and Rustata must agree: {err}",
            case.case_id
        );
    }
}

/// `count` is the number of scalars `script` defines.
#[track_caller]
fn scalars_case(case_id: &str, count: usize, script: &str, dataset: bool) -> DiffCase {
    DiffCase::new(case_id, script)
        .require_scalars(counted(count, script_scalars(script)))
        .compare_dataset(dataset)
}

/// Reads the probe's own `__probe.txt` (written with `file write`) back into the string scalar
/// `probe_text`, one `|` after each line.
const READ_PROBE: &str = r#"
capture file close _all
local zzall
capture confirm file "__probe.txt"
if _rc == 0 {
    tempname zzin
    file open `zzin' using "__probe.txt", read text
    file read `zzin' zzline
    while r(eof) == 0 {
        local zzall `"`macval(zzall)'`macval(zzline)'|"'
        file read `zzin' zzline
    }
    file close `zzin'
}
scalar probe_text = `"`macval(zzall)'"'
"#;

/// `ivc <tag> <rc>` writes the coefficients of `d` and `w` and the main `e()` results of `ivreg2`.
const IVC_WRITER: &str = r###"capture program drop ivc
program ivc
	args tag rc
	tempname o
	file open `o' using "__probe.txt", write text append
	if `rc' != 0 {
		file write `o' "`tag' rc `rc'" _n
		file close `o'
		exit
	}
	file write `o' "`tag' rc 0 N " (e(N)) " b" %14.8g (_b[d]) " se" %14.8g (_se[d]) " b" %14.8g (_b[w]) " se" %14.8g (_se[w])
	foreach s in df_m df_r rankzz exexog_ct inexog_ct endog_ct j jdf idstat cdf {
		file write `o' " `s'=" %14.8g (e(`s'))
	}
	file write `o' " dups=[`e(dups)']" _n
	file close `o'
end"###;

/// `rw <tag> <rc>` writes the `r()` results of `testparm`.
const TESTPARM_WRITER: &str = r###"capture program drop rw
program rw
	args tag rc
	tempname o
	file open `o' using "__probe.txt", write text append
	if `rc' == 0 {
		file write `o' "`tag' rc 0 F " %15.9g (r(F)) " p " %15.9g (r(p)) " df " (r(df)) " df_r " (r(df_r)) " drop " (r(drop)) _n
	}
	else {
		file write `o' "`tag' rc `rc'" _n
	}
	file close `o'
end"###;

/// `uw <tag> <rc>` writes `_N`, the variables and the values of `id`.
const USE_IF_WRITER: &str = r###"capture program drop uw
program uw
	args tag rc
	tempname o
	file open `o' using "__probe.txt", write text append
	local vl
	capture ds
	if _rc == 0 local vl `r(varlist)'
	local xs
	if _N > 0 {
		capture confirm variable id
		if _rc == 0 {
			forvalues i = 1/`=_N' {
				local xs `xs' `=id[`i']'
			}
		}
	}
	file write `o' "`tag' rc `rc' N " (_N) " vars `vl' id: `xs'" _n
	file close `o'
end"###;

/// Data for the `ivreg2` probes: 12 panels of 8, one endogenous regressor `d`.
const IVREG2_DATA: &str = r###"clear
set obs 96
gen id = ceil(_n/8)
gen z = mod(5*_n,11)
gen q = mod(3*_n,7)
gen u = mod(13*_n,17)
gen w = mod(7*_n,13) + sin(_n)
gen d = z + u + cos(3*_n)
gen e2 = q + mod(_n, 5) + cos(_n)
gen r = mod(11*_n, 19)
gen y = d + 2*u + q + 0.5*w + e2"###;

/// `probe` with every `@WRITER@` replaced by its text, for probes whose braces rule out `format!`.
fn with_writers(probe: &str) -> String {
    probe
        .replace("@IVC_WRITER@", IVC_WRITER)
        .replace("@TESTPARM_WRITER@", TESTPARM_WRITER)
        .replace("@USE_IF_WRITER@", USE_IF_WRITER)
        .replace("@IVREG2_DATA@", IVREG2_DATA)
}

/// A black-box probe that records its observations as text lines: the whole text is compared
/// as the scalar `probe_text`. `inputs` are helper do-files staged next to the probe.
#[track_caller]
fn probe_case(case_id: &str, probe: &str, inputs: &[(&str, &str)]) -> DiffCase {
    probe_scalars_case(case_id, 0, probe, inputs)
}

/// [`probe_case`] for a probe that also defines `count` scalars of its own.
#[track_caller]
fn probe_scalars_case(
    case_id: &str,
    count: usize,
    probe: &str,
    inputs: &[(&str, &str)],
) -> DiffCase {
    let mut keys = counted(count, script_scalars(probe));
    keys.push(scalar_key::scalar("probe_text"));
    let mut case = DiffCase::new(case_id, format!("{probe}\n{READ_PROBE}")).require_scalars(keys);
    for (path, content) in inputs {
        case = case.with_input_file(*path, content.as_bytes().to_vec());
    }
    case
}

/// `postfile` lines declaring `spec` into `<tag>.dta` and recording the return code and, when
/// it succeeded, each posted variable's name and storage type.
fn postfile_probe(tag: &str, spec: &str) -> String {
    format!(
        r#"capture postfile h_{tag} {spec} using "{tag}.dta", replace
scalar rc_{tag} = _rc
capture postclose h_{tag}
scalar vars_{tag} = ""
if rc_{tag} == 0 {{
    use "{tag}.dta", clear
    local desc ""
    foreach v of varlist _all {{
        local t : type `v'
        local desc "`desc' `v':`t'"
    }}
    scalar vars_{tag} = "`desc'"
}}
"#
    )
}

#[test]
fn postfile_grouped_newvarlist_matches_stata() {
    let mut script = String::from("clear\n");
    for (tag, spec) in [
        ("grouped", "str30(app) double(a b  c) str20(case)"),
        ("spaced", "double (a b)"),
        ("mixed", "double(a) b int(c d) str5 e"),
        ("empty", "double() a"),
        ("glued", "double(a b)c"),
        ("alltypes", "byte(a) long(b) float(c) str1(d)"),
        ("unclosed", "double(a"),
        ("badtype", "foo(a)"),
        ("dup", "double(a a)"),
        ("dupacross", "a double(a)"),
        ("strl", "strL(a)"),
        ("dangling", "double(a b) str3"),
        ("twotypes", "double float a"),
        ("bare", "(a b)"),
        ("typeingroup", "str10(a) double(float)"),
    ] {
        script.push_str(&postfile_probe(tag, spec));
    }
    // The slot #19 shape end to end: a grouped declaration, posts, and the committed file.
    script.push_str(
        r#"postfile fp str30(application) ///
         double(Ntr Nco h b) str20(case) ///
         using "slot19.dta", replace
post fp ("headstart") (10) (20) (0.5) (1.25) ("main")
post fp ("other") (11) (21) (0.25) (.) ("alt")
postclose fp
use "slot19.dta", clear
"#,
    );
    run(scalars_case(
        "gauntlet_w2_postfile_grouped_newvarlist",
        30,
        &script,
        true,
    ));
}

#[test]
fn confirm_matrix_accepts_stored_result_matrices() {
    let script = r#"clear
set obs 50
gen x = _n
gen y = 2*x + mod(_n, 7)
quietly regress y x
capture confirm matrix e(b)
scalar rc_eb = _rc
capture confirm matrix e(V)
scalar rc_eV = _rc
capture confirm matrix e(N)
scalar rc_eN = _rc
capture confirm matrix e(cmd)
scalar rc_ecmd = _rc
capture confirm matrix e(nosuch)
scalar rc_enosuch = _rc
capture confirm matrix E(b)
scalar rc_Eb = _rc
capture confirm matrix e()
scalar rc_eempty = _rc
capture confirm matrix r(table)
scalar rc_rtable = _rc
capture confirm matrix e(b) e(V)
scalar rc_two = _rc
matrix A = I(2)
capture confirm matrix A e(b)
scalar rc_named_and_e = _rc
capture confirm matrix A nosuch
scalar rc_named_and_missing = _rc
quietly summarize x
capture confirm matrix r(table)
scalar rc_rtable_after_sum = _rc
* The gauntlet's observable dump after an estimation command.
capture confirm matrix e(b)
scalar dumped = 0
if _rc == 0 {
    matrix bb = e(b)
    scalar dumped = colsof(bb)
}
"#;
    run(scalars_case(
        "gauntlet_w2_confirm_matrix_stored_results",
        13,
        script,
        false,
    ));
}

#[test]
fn twoway_horizontal_rcap_return_codes_match_stata() {
    let script = r#"clear
set obs 2
gen double effect = _n/3
gen double se = .1
gen double arm = _n
gen double lower = effect - se
gen double upper = effect + se
gen str40 annotation = string(effect, "%6.2f")
capture twoway (rcap lower upper arm, horizontal lcolor(teal))
scalar rc_rcap_h = _rc
capture twoway rcap lower upper arm, horiz
scalar rc_rcap_horiz = _rc
capture twoway (rcap lower upper arm)
scalar rc_rcap_v = _rc
capture twoway (rcap lower upper arm, horizontal lcolor(teal)) (scatter arm effect, msymbol(D) mlabel(annotation) mlabposition(12)), ylabel(1 "Program A" 2 "Program B", angle(0) grid) yscale(reverse range(.5 2.5)) xlabel(, grid) title("Estimated") xtitle("ATE") ytitle("") legend(off) xline(0, lpattern(dash))
scalar rc_sregplot = _rc
"#;
    run(scalars_case(
        "gauntlet_w2_twoway_horizontal_rcap",
        4,
        script,
        false,
    ));
}

/// The `<line>` elements of the `rs-rcap` layer group in `svg`, as `(x1, y1, x2, y2)`.
fn rcap_lines(svg: &str) -> Vec<(f64, f64, f64, f64)> {
    let start = svg
        .find("rs-layer rs-rcap")
        .unwrap_or_else(|| panic!("no rcap layer in {svg}"));
    let group = &svg[start..];
    let group = &group[..group.find("</g>").expect("rcap group closes")];
    let attr = |line: &str, name: &str| -> f64 {
        let key = format!("{name}=\"");
        let at = line.find(&key).unwrap() + key.len();
        line[at..at + line[at..].find('"').unwrap()]
            .parse()
            .unwrap()
    };
    group
        .split("<line ")
        .skip(1)
        .map(|l| (attr(l, "x1"), attr(l, "y1"), attr(l, "x2"), attr(l, "y2")))
        .collect()
}

fn export_svg(code: &str) -> String {
    let dir = tempfile::tempdir().unwrap();
    let mut session = StataSession::new(dir.path());
    let script = format!(
        "clear\nset obs 3\ngen double arm = _n\ngen double lower = _n\ngen double upper = _n + 2\n\
         {code}\ngraph export \"g.svg\", replace\n"
    );
    session
        .run_script(&script)
        .unwrap_or_else(|err| panic!("{script}: {err}"));
    fs::read_to_string(dir.path().join("g.svg")).unwrap()
}

#[test]
fn horizontal_rcap_draws_its_intervals_sideways() {
    let vertical = rcap_lines(&export_svg("twoway rcap lower upper arm"));
    let horizontal = rcap_lines(&export_svg("twoway rcap lower upper arm, horizontal"));
    assert_eq!(vertical.len(), 9, "3 intervals x (spike + 2 caps)");
    assert_eq!(horizontal.len(), 9, "3 intervals x (spike + 2 caps)");
    for spike in vertical.iter().step_by(3) {
        assert_eq!(spike.0, spike.2, "a vertical spike keeps x: {spike:?}");
        assert_ne!(spike.1, spike.3);
    }
    for spike in horizontal.iter().step_by(3) {
        assert_eq!(spike.1, spike.3, "a horizontal spike keeps y: {spike:?}");
        assert_ne!(spike.0, spike.2);
    }
    // Arm 1 sits at the bottom, arm 3 at the top (SVG y grows downwards); each spans
    // `[arm, arm + 2]` along x, so the three spikes share their length.
    let ys: Vec<f64> = horizontal.iter().step_by(3).map(|l| l.1).collect();
    assert!(ys[0] > ys[1] && ys[1] > ys[2], "{ys:?}");
    let lens: Vec<f64> = horizontal
        .iter()
        .step_by(3)
        .map(|l| (l.2 - l.0).abs())
        .collect();
    assert!((lens[0] - lens[2]).abs() < 1e-6, "{lens:?}");
}

#[test]
fn other_horizontal_plots_stay_not_yet_implemented() {
    let dir = tempfile::tempdir().unwrap();
    let mut session = StataSession::new(dir.path());
    session
        .run_script(
            "clear\nset obs 3\ngen double x = _n\ngen double a = _n\ngen double b = _n + 1\n",
        )
        .unwrap();
    let code = "twoway rcapsym a b x, horizontal";
    let err = session
        .run_script(code)
        .expect_err("horizontal is not implemented for this plot");
    assert_eq!(err.rc(), 199, "{code}: {err}");
}

/// slot #17 (`$`control'` in `Tables_Appendix.do`): `$` before a local reference names the global the
/// local's contents begin, and global names starting with `_` follow Stata's rules.
#[test]
fn nested_global_local_references_match_stata() {
    run(probe_case(
        r###"gauntlet_w2_nested_global_refs"###,
        r###"file open __pf using "__probe.txt", write replace
global timecontrol4 " a_t b_t"
global g1 "abc"
global g12 "long"
global gx "X"
local control "timecontrol4"
local n "g1"
local m "1"
file write __pf "1 [$`control']" _n
file write __pf "2 [$`n']" _n
file write __pf "3 [$g`m']" _n
file write __pf "4 [${`n'}]" _n
file write __pf "5 [$`n'2]" _n
file write __pf "6 [${g`m'}2]" _n
file write __pf "7 [$`n'`m']" _n
local e ""
file write __pf "8 [$`e'gx]" _n
file write __pf "9 [x$`n'y]" _n
local k "nosuch"
file write __pf "10 [$`k'|]" _n
foreach control in "timecontrol4" "g1" {
    file write __pf "11 `control' [$`control']" _n
}
local cmd `"display "$`n'""'
file write __pf `"12 [`cmd']"' _n
file close __pf
file open __pf using "__probe.txt", write append
foreach g in "__x" "_x" "_" "x_" "a__b" "X1" "1x" "abcdefghijklmnopqrstuvwxyz1234567" "abcdefghijklmnopqrstuvwxyz12345" {
    capture global `g' 1
    file write __pf "global `g' rc " (_rc) _n
}
capture global __y = 2+3
file write __pf "global __y = rc " (_rc) _n
capture macro drop __x
file write __pf "drop __x rc " (_rc) _n
capture local __z 1
file write __pf "local __z rc " (_rc) _n
file close __pf"###,
        &[],
    ));
}

/// `: set <setting>`, a final unclosed `"` in `: subinstr` / `: word`, and inline
/// `` `: di %fmt exp' `` (slot #13 `iebaltab`, slot #17 `ksmirnov` tables).
#[test]
fn macro_extended_functions_match_stata() {
    run(probe_case(
        r###"gauntlet_w2_macro_extended_functions"###,
        r###"capture erase __probe.txt
tempname o
file open `o' using "__probe.txt", write text append
foreach s in more type varabbrev level maxvar matsize pagesize dp {
	capture local v : set `s'
	file write `o' "`s' rc " (_rc) " [`v'] c=[`c(`s')']" _n
}
capture local v : set nosuch
file write `o' "nosuch rc " (_rc) " [`v']" _n
capture local v : set
file write `o' "empty rc " (_rc) " [`v']" _n
file close `o'
tempname o
file open `o' using "__probe.txt", write text append
local stats "n mean sum sd"
capture local s1 : subinstr local stats "sum" "Sum
file write `o' "s1 rc " (_rc) " [`s1']" _n
capture local s2 : subinstr local stats "sum" "Sum x
file write `o' "s2 rc " (_rc) " [`s2']" _n
capture local s3 : subinstr local stats "sum "Sum"
file write `o' "s3 rc " (_rc) " [`s3']" _n
capture local s4 : subinstr local stats "sum" "Sum" "
file write `o' "s4 rc " (_rc) " [`s4']" _n
capture local w1 : word count a "b c
file write `o' "w1 rc " (_rc) " [`w1']" _n
capture local w2 : word 2 of a "b c
file write `o' "w2 rc " (_rc) " [`w2']" _n
capture local s5 : subinstr local stats "sum" "Sum", all
file write `o' "s5 rc " (_rc) " [`s5']" _n
capture local s6 : subinstr local stats "sum" "Sum, all
file write `o' "s6 rc " (_rc) " [`s6']" _n
file close `o'
clear
set obs 50
gen arm = mod(_n,3)+1
gen pcase = mod(_n*7, 50)/50 + arm*0.1
tempname o
file open `o' using "__probe.txt", write text append
ksmirnov pcase if inlist(arm, 1, 2), by(arm)
foreach s in D_1 p_1 D_2 p_2 D p p_cor p_exact {
	file write `o' "`s' " %20.15g (r(`s')) _n
}
file write `o' "g1 `r(group1)' g2 `r(group2)'" _n
local ks12 = "`r(group1)' < `r(group2)' p=`: di %3.2fc r(p_1)'"
file write `o' "ks12 `ks12'" _n
local a = "`: di %9.3f 1234.56789'|`: display %-8.2f 3.14159'|`: di "abc" 12'"
file write `o' "a `a'" _n
local b : di %3.2fc 12345.678
file write `o' "b `b'" _n
file close `o'"###,
        &[],
    ));
}

/// `index()` (the old name of `strpos()`) and `date()` with `h`/`m`/`s`/`#` mask characters.
#[test]
fn index_and_date_masks_match_stata() {
    run(probe_case(
        r###"gauntlet_w2_index_and_date_masks"###,
        r###"capture erase __probe.txt
tempname o
file open `o' using "__probe.txt", write text append
local k = 0
foreach s in "2024-01-02 10:11:12" "2024-01-02T10:11:12Z" "2024-01-02T10:11:12" "2024/01/02 10:11:12.5" "2024-01-02 10:11:12+03" "2024-01-02 10:11" "20240102 101112" "2024-01-02  10:11:12" "2024-01-02 10:11:12 X" "2024-01-02 10:11:12 XY" "2024-01-02x10:11:12" "2024-01-0210:11:12" {
	local ++k
	file write `o' "`k' [`s']"
	foreach m in "YMD#hms#" "YMDhms" "YMD#hms" "YMDhms#" "YMD##hms" {
		file write `o' " `m'=" %20.0f (clock("`s'", "`m'")) " d=" %9.0f (date("`s'", "`m'"))
	}
	file write `o' _n
}
foreach s in "2024-01-02" "2024-01-02 junk" "2024 01 02" "x2024-01-02" {
	local ++k
	file write `o' "`k' [`s']"
	foreach m in "YMD#" "YMD" "#YMD" "YMD##" {
		file write `o' " `m'=" %9.0f (date("`s'", "`m'"))
	}
	file write `o' _n
}
file close `o'
tempname o
file open `o' using "__probe.txt", write text append
foreach p in `""abcabc" "bc""' `""abc" """' `""" """' `""" "a""' `""abc" "z""' `""a.b" ".""' {
	local a : word 1 of `p'
	local b : word 2 of `p'
	file write `o' "[`a'][`b'] index " (index("`a'", "`b'")) " strpos " (strpos("`a'", "`b'")) _n
}
capture noisily display index("abc")
file write `o' "one-arg rc " (_rc) _n
capture noisily display index(1, "a")
file write `o' "num rc " (_rc) _n
clear
set obs 3
gen str5 s = cond(_n==1, "x_y", cond(_n==2, "xy", ""))
gen i = index(s, "_")
file write `o' "gen " (i[1]) " " (i[2]) " " (i[3]) _n
file close `o'"###,
        &[],
    ));
}

/// `marksample` / `markout` option abbreviations (`novarl`, `str`, `zerow`, `sysm`, ...).
#[test]
fn mark_option_abbreviations_match_stata() {
    run(probe_case(
        r###"gauntlet_w2_mark_option_abbreviations"###,
        r###"capture erase __probe.txt
clear
set obs 5
gen x = _n
replace x = . in 2
gen str3 s = "a"
capture program drop mtest
program mtest
	syntax [varlist] [if] [in], opt(string)
	marksample touse, `opt'
	quietly count if `touse'
	c_local cnt = r(N)
end
capture program drop motest
program motest
	syntax [varlist], opt(string)
	tempvar t
	gen byte `t' = 1
	markout `t' `varlist', `opt'
	quietly count if `t'
	c_local cnt = r(N)
end
tempname o
file open `o' using "__probe.txt", write text append
foreach a in novarlist novarl novar nova nov no n strok stro str st s zeroweight zerow zero zer ze z noby nob {
	local cnt = -1
	capture mtest x s, opt(`a')
	file write `o' "marksample `a' rc " (_rc) " n `cnt'" _n
}
foreach a in strok stro str st s sysmissok sysmiss sysm sys {
	local cnt = -1
	capture motest x s, opt(`a')
	file write `o' "markout `a' rc " (_rc) " n `cnt'" _n
}
file close `o'"###,
        &[],
    ));
}

/// Variable abbreviations in `twoway` plots and data commands, and `set varabbrev off`.
#[test]
fn graph_and_data_varlist_abbreviations_match_stata() {
    run(probe_case(
        r###"gauntlet_w2_varlist_abbreviations"###,
        r###"file open __pf using "__probe.txt", write replace
matrix results = (0.1 \ 0.3 \ 0.2)
matrix ci_low = results - J(3,1,.05)
matrix ci_high = results + J(3,1,.05)
clear
svmat results, name(beta)
svmat ci_low, name(ci_l)
svmat ci_high, name(ci_h)
gen question = _n
unab vl : _all
file write __pf "vars `vl'" _n
capture twoway (bar beta question, barwidth(0.5) color(blue%40)) (rcap ci_h ci_l question, lcolor(black)), legend(off)
file write __pf "bar abbrev rc " (_rc) _n
capture twoway scatter beta question
file write __pf "scatter abbrev rc " (_rc) _n
capture twoway rcap ci_h ci_l question
file write __pf "rcap abbrev rc " (_rc) _n
capture twoway line beta quest
file write __pf "line abbrev both rc " (_rc) _n
capture graph twoway bar beta question
file write __pf "graph twoway bar rc " (_rc) _n
capture scatter beta question
file write __pf "scatter cmd rc " (_rc) _n
gen beta2 = 1
capture twoway scatter beta question
file write __pf "ambiguous rc " (_rc) _n
set varabbrev off
capture twoway scatter ci_l question
file write __pf "varabbrev off rc " (_rc) _n
file close __pf
file open __pf using "__probe.txt", write append
clear
set obs 5
gen beta1 = _n
gen question = _n^2
gen zz_long = 1
foreach cmd in "summarize bet" "regress quest bet" "list bet in 1" "gen q2 = bet*2" "tabulate bet" "keep bet quest zz_l" "drop zz" "order quest" "sort quest" "rename bet b1x" "label variable b1x \"x\"" "egen m = mean(quest)" "collapse (mean) b1x, by(ques)" {
    capture `cmd'
    file write __pf "`cmd' | rc " (_rc) _n
}
file close __pf"###,
        &[],
    ));
}

/// `: subinstr` needs quoted `from`/`to` strings (bare or stray-quote words r(198), extra token
/// r(101)) while `: word` keeps stray quotes.
#[test]
fn subinstr_quoting_matches_stata() {
    run(probe_case(
        r###"gauntlet_w2_subinstr_quoting"###,
        r###"capture erase __probe.txt
tempname o
file open `o' using "__probe.txt", write text append
local stats "n mean sum sd"
capture local w1 : word count a"b c
file write `o' "w1 rc " (_rc) `" [`w1']"' _n
capture local w2 : word count a"b" c
file write `o' "w2 rc " (_rc) `" [`w2']"' _n
capture local w3 : word count "a "b"
file write `o' "w3 rc " (_rc) `" [`w3']"' _n
capture local w4 : word 2 of "a "b" c
file write `o' "w4 rc " (_rc) `" [`w4']"' _n
capture local w5 : word count "a" b"c d
file write `o' "w5 rc " (_rc) `" [`w5']"' _n
capture local s7 : subinstr local stats "sum" Sum"x
file write `o' "s7 rc " (_rc) `" [`s7']"' _n
capture local s8 : subinstr local stats sum"y Sum
file write `o' "s8 rc " (_rc) `" [`s8']"' _n
capture local w6 : word count `"a"b"' c
file write `o' "w6 rc " (_rc) `" [`w6']"' _n
capture local s3 : subinstr local stats "sum "Sum"
file write `o' "s3 rc " (_rc) `" [`s3']"' _n
capture local s9 : subinstr local stats "sum" "S"um"
file write `o' "s9 rc " (_rc) `" [`s9']"' _n
capture local s10 : subinstr local stats "sum"
file write `o' "s10 rc " (_rc) `" [`s10']"' _n
capture local s11 : subinstr local stats
file write `o' "s11 rc " (_rc) `" [`s11']"' _n
capture local s12 : subinstr local stats "sum" "Sum" "
file write `o' "s12 rc " (_rc) `" [`s12']"' _n
capture local s13 : subinstr local stats a b c d
file write `o' "s13 rc " (_rc) `" [`s13']"' _n
file close `o'
tempname o
file open `o' using "__probe.txt", write text append
local stats "n mean sum sd"
capture local t1 : subinstr local stats "sum" b c
file write `o' "t1 rc " (_rc) `" [`t1']"' _n
capture local t2 : subinstr local stats sum "b" c
file write `o' "t2 rc " (_rc) `" [`t2']"' _n
capture local t3 : subinstr local stats sum b "c"
file write `o' "t3 rc " (_rc) `" [`t3']"' _n
capture local t4 : subinstr local stats "sum" "b" c
file write `o' "t4 rc " (_rc) `" [`t4']"' _n
capture local t5 : subinstr local stats sum Sum
file write `o' "t5 rc " (_rc) `" [`t5']"' _n
capture local t6 : subinstr local stats "sum" Sum
file write `o' "t6 rc " (_rc) `" [`t6']"' _n
capture local t7 : subinstr local stats sum "Sum"
file write `o' "t7 rc " (_rc) `" [`t7']"' _n
capture local t8 : subinstr local stats "sum" "b" "c"
file write `o' "t8 rc " (_rc) `" [`t8']"' _n
capture local t9 : subinstr local stats `"sum"' `"b"' c
file write `o' "t9 rc " (_rc) `" [`t9']"' _n
file close `o'"###,
        &[],
    ));
}

/// A backtick with no closing `'` stays literal text in strings, `: length`, `: subinstr` and
/// `: word count` (slot #17 `outreg2` `addtext()` labels).
#[test]
fn lone_backtick_stays_literal_matches_stata() {
    run(probe_scalars_case(
        r###"gauntlet_w2_lone_backtick"###,
        1,
        r###"capture erase __probe.txt
tempname o
file open `o' using "__probe.txt", write text append
local line "a`b c"
local n1 : length local line
file write `o' "n1 [`n1']" _n
local line2 "p'q"
capture local t2 : subinstr local line2 "'" "<q>", all
file write `o' "t2 rc " (_rc) " [`t2']" _n
capture local t3 : subinstr local line "`" "<bq>"
file write `o' "t3 rc " (_rc) " [`t3']" _n
local n : word count "`" x
file write `o' "n [`n']" _n
scalar s5 = strlen("x`y")
file write `o' "s5 " (s5) _n
file close `o'"###,
        &[],
    ));
}

/// Abbreviated and wildcard varlists (depvar, regressors, `cluster()`, `absorb()`, time-series
/// operators) across the estimation commands.
#[test]
fn estimation_abbreviations_and_wildcards_match_stata() {
    run(probe_case(
        r###"gauntlet_w2_estimation_abbreviations"###,
        r###"file open __pf using "__probe.txt", write replace
clear
set obs 200
gen idvar = ceil(_n/10)
gen tvar = mod(_n-1, 10) + 1
xtset idvar tvar
gen xlong1 = mod(_n*7, 13)/3
gen wlong = mod(_n*5, 11)/4
gen grp = mod(_n, 4)
gen zinst = mod(_n*11, 17)
gen yout = 1 + .5*xlong1 - .3*wlong + .2*grp + mod(_n*13, 19)/5
gen ybin = yout > 4
gen ycnt = round(yout)
gen amb1 = 1
gen amb2 = 2
foreach cmd in "regress yout xlong wlo" "regress yo xlong i.gr" "regress yout c.xlong#c.wlo" "regress yout L.xlong wlong" "regress D.yo xlong" "regress yout i.grp#c.xlo" "regress yout amb" "regress yout xlong1-wlo" "xtreg yo xlong wlo, fe" "areg yo xlong, absorb(idv)" "qreg yo xlong wlo" "probit ybi xlong" "logit ybi xlong wlo" "rreg yo xlong" "glm ycn xlong, family(poisson)" "ivregress 2sls yo wlo (xlong = zins)" "summarize amb" "regress yout xlong, cluster(idv)" "regress yout xlong if gr==1" {
    capture `cmd'
    local rc = _rc
    local k = .
    local b1 = .
    if `rc' == 0 {
        local k = colsof(e(b))
        matrix __b = e(b)
        local b1 = __b[1,1]
        local names : colfullnames __b
    }
    else local names
    file write __pf "`cmd' | rc `rc' k `k' " %10.6g (`b1') " `names'" _n
}
file close __pf
file open __pf using "__probe.txt", write append
clear
set obs 200
gen id = ceil(_n/10)
gen t = mod(_n-1, 10) + 1
xtset id t
gen x1 = mod(_n*7, 13)/3
gen x2 = mod(_n*5, 11)/4
gen x3 = mod(_n*3, 7)
gen z1 = mod(_n*11, 17)
gen y = 1 + .5*x1 - .3*x2 + .2*x3 + mod(_n*13, 19)/5
gen yb = y > 4
gen yc = round(y)
foreach cmd in "xtreg y x* , fe" "xtreg y x1-x3, fe cluster(id)" "areg y x?, absorb(id)" "qreg y x*" "probit yb x*" "logit yb x1-x3" "rreg y x*" "glm yc x*, family(poisson)" "ivregress 2sls y x2 x3 (x1 = z*)" "xtreg F.y x* L.x1, fe" {
    capture `cmd'
    local rc = _rc
    local k = .
    local b1 = .
    if `rc' == 0 {
        local k = colsof(e(b))
        matrix __b = e(b)
        local b1 = __b[1,1]
    }
    file write __pf "`cmd' | rc `rc' k `k' " %10.6g (`b1') _n
}
file close __pf"###,
        &[],
    ));
}

/// Native `testparm` (slot #17 `Tables_Appendix.do`): `_I*` wildcards, `i.var`, unused and unknown
/// names, `equal`.
#[test]
fn testparm_matches_stata() {
    run(probe_case(
        r###"gauntlet_w2_testparm"###,
        r###"capture erase __probe.txt
capture program drop rw
program rw
	args tag
	tempname o
	file open `o' using "__probe.txt", write text append
	local rc = _rc
	if `rc' == 0 {
		file write `o' "`tag' rc 0 p " %18.12g (r(p)) " F " %18.12g (r(F)) " df " (r(df)) " df_r " (r(df_r)) " drop " (r(drop)) " chi2 " %18.12g (r(chi2)) _n
	}
	else {
		file write `o' "`tag' rc `rc'" _n
	}
	file close `o'
end
clear
set obs 60
gen g = mod(_n, 4) + 1
gen x1 = sin(_n)
gen x2 = cos(_n*3)
gen x3 = x1 + x2
gen notused = _n
gen y = 1 + x1 - 0.5*x2 + 0.3*g + sin(_n*7)
xi: reg y x1 x2 i.g, r
cap noi testparm x1 x2
rw t1
cap noi testparm _Ig*
rw t2
cap noi testparm x1 _Ig_2
rw t3
cap noi testparm notused
rw t4
cap noi testparm nosuchvar
rw t5
cap noi testparm x1 x2, equal
rw t6
reg y x1 x2 i.g
cap noi testparm x1 x2
rw t7
cap noi testparm i.g
rw t8
cap noi testparm x2
rw t9
"###,
        &[],
    ));
}

/// `xtreg ..., i(var)` sets the panel variable, and `xtreg` clears `r()`.
#[test]
fn xtreg_i_option_and_r_clearing_match_stata() {
    run(probe_case(
        r###"gauntlet_w2_xtreg_i_option"###,
        r###"capture erase __probe.txt
capture program drop rw
program rw
	args tag
	tempname o
	local rc = _rc
	file open `o' using "__probe.txt", write text append
	file write `o' "`tag' rc `rc' ivar `e(ivar)' N_g " (e(N_g)) " b1 " %18.12g (_b[x]) " se " %18.12g (_se[x])
	capture xtset
	file write `o' " xtset_rc " (_rc) " panel `r(panelvar)' time `r(timevar)'" _n
	file close `o'
end
clear
set obs 60
gen facid = mod(_n,6)
gen g = mod(_n,4)
gen t = _n
gen x = sin(_n) + facid/3
gen y = _n/7 + x + cos(_n*3)
cap noi xtreg y x, fe i(facid)
rw a1
cap noi xtreg y x, fe i(facid) cluster(facid)
rw a2
xtset g
cap noi xtreg y x, fe i(facid)
rw a3
cap noi xtreg y x, fe
rw a4
xtset g t
cap noi xtreg y x, fe i(facid)
rw a5
cap noi xtreg y x, fe i(nosuch)
rw a6
cap noi xtreg y x, fe i(facid g)
rw a7
cap noi xtreg y x, fe ivar(facid)
rw a8
tempname o
file open `o' using "__probe.txt", write text append
clear
set obs 60
gen facid = mod(_n,6)
gen x = sin(_n) + facid/3
gen y = _n/7 + x + cos(_n*3)
xtset facid
summarize x
xtreg y x, fe
file write `o' "c1 rN " (r(N)) " rmean " %18.12g (r(mean)) " rpanel `r(panelvar)'" _n
summarize x
xtreg y x, fe vce(cluster facid)
file write `o' "c2 rN " (r(N)) " rmean " %18.12g (r(mean)) _n
summarize x
cap xtreg y x, fe i(nosuch)
file write `o' "c3 rc " (_rc) " rN " (r(N)) _n
summarize x
cap xtreg y nosuch, fe
file write `o' "c4 rc " (_rc) " rN " (r(N)) _n
summarize x
regress y x
file write `o' "c5 rN " (r(N)) _n
file close `o'"###,
        &[],
    ));
}

/// `use file if exp` (also quoted / macro file names, and a failing qualifier leaving memory
/// empty) and a single-line `if` whose command half is a string literal.
#[test]
fn use_if_and_if_string_match_stata() {
    run(probe_case(
        r###"gauntlet_w2_use_if"###,
        r###"capture erase __probe.txt
clear
set obs 10
gen arm = mod(_n,5)
gen v = _n
save t1, replace
global f "t1"
capture noisily use "$f" if inlist(arm, 1, 2, 3), clear
local r1 = _rc
local n1 = _N
capture noisily use "t1.dta" if inlist(arm,1,2,3), clear
local r2 = _rc
local n2 = _N
capture noisily use t1 if arm==1, clear
local r3 = _rc
local n3 = _N
capture noisily use v if arm == 2 using t1, clear
local r4 = _rc
local n4 = _N
file open fh using "__probe.txt", write text append
file write fh "`r1' `n1' `r2' `n2' `r3' `n3' `r4' `n4'" _n
file close fh
local ex 0
capture noisily if 0==1 "trends2002", replace
local r1 = _rc
capture noisily if 1 "trends2002", replace
local r2 = _rc
capture noisily if 0 `"a b"' x
local r3 = _rc
capture noisily if "a" == "a" "b"
local r4 = _rc
file open fh using "__probe.txt", write text append
file write fh "`r1' `r2' `r3' `r4'" _n
file close fh"###,
        &[],
    ));
}

/// One-shot brace-delimited `mata{ ... }` statements in programs and do-files.
#[test]
fn mata_brace_blocks_match_stata() {
    run(probe_scalars_case(
        r###"gauntlet_w2_mata_brace_blocks"###,
        1,
        r###"capture erase __probe.txt
capture program drop tmb
program tmb
	mata{
	x = 21
	st_numscalar("s1", x*2)
	} // mata
	scalar s3 = s1 + 1
end
tmb
mata{
y = 5
st_numscalar("s2", y)
}
mata  {
st_numscalar("s4", 7)
}
file open fh using "__probe.txt", write text replace
file write fh "s1 " (s1) " s2 " (s2) " s3 " (s3) " s4 " (s4) _n
file close fh"###,
        &[],
    ));
}

/// `tabstat ..., columns(statistics)` (any abbreviation) posts the same results (`r()` name
/// lists sorted: their order is not stable in Stata).
#[test]
fn tabstat_columns_match_stata() {
    run(probe_case(
        r###"gauntlet_w2_tabstat_columns"###,
        r###"capture erase __probe.txt
clear
set obs 20
gen x = _n
gen y = mod(_n, 7) - 2.5
gen g = mod(_n, 3)
capture program drop dumpr
program dumpr
	args tag
	file open fh using "__probe.txt", write text append
	local rs : r(scalars)
	local rm : r(macros)
	local rmat : r(matrices)
	local rs : list sort rs
	local rm : list sort rm
	local rmat : list sort rmat
	file write fh "`tag' scalars[`rs'] macros[`rm'] matrices[`rmat']" _n
	foreach m of local rmat {
		tempname M
		matrix `M' = r(`m')
		local rn : rownames `M'
		local cn : colnames `M'
		file write fh "  `m' " (rowsof(`M')) "x" (colsof(`M')) " rows[`rn'] cols[`cn'] 11=" (`M'[1,1]) " 12=" (`M'[1,2]) _n
	}
	file close fh
end
tabstat x y, stats(N sum mean min max sd) columns(statistics)
dumpr a
tabstat x y, stats(N sum mean min max sd) columns(statistics) save
dumpr b
tabstat x y, stats(N mean) columns(s) save by(g)
dumpr c
tabstat x, stats(mean sd) c(stat) save
dumpr d
capture noisily tabstat x, stats(mean) columns(foo)
file open fh using "__probe.txt", write text append
file write fh "bad rc `=_rc'" _n
file close fh"###,
        &[],
    ));
}

/// A stray `)` in a `syntax` specification.
#[test]
fn syntax_stray_parenthesis_matches_stata() {
    run(probe_case(
        r###"gauntlet_w2_syntax_stray_paren"###,
        r###"capture erase __probe.txt
capture program drop sp1
program sp1
	syntax [anything] [, xlabel(string) xscale(string)) name(string) *]
	file open fh using "__probe.txt", write text append
	file write fh `"xlabel=[`xlabel'] xscale=[`xscale'] name=[`name'] options=[`options'] anything=[`anything']"' _n
	file close fh
end
capture noisily sp1 a b, xscale(log) name(nm) xlabel(1 2) other(3)
file open fh using "__probe.txt", write text append
file write fh "rc1 `=_rc'" _n
file close fh
capture noisily sp1, name(only)
file open fh using "__probe.txt", write text append
file write fh "rc2 `=_rc'" _n
file close fh
capture noisily sp1
file open fh using "__probe.txt", write text append
file write fh "rc3 `=_rc'" _n
file close fh
capture program drop sp2
program sp2
	syntax [, a(string)) ) b(integer 1) ]
	file open fh using "__probe.txt", write text append
	file write fh `"a=[`a'] b=[`b']"' _n
	file close fh
end
capture noisily sp2, a(x) b(4)
file open fh using "__probe.txt", write text append
file write fh "rc4 `=_rc'" _n
file close fh
capture program drop sp3
program sp3
	syntax [, a(string) (b) ]
	file open fh using "__probe.txt", write text append
	file write fh `"a=[`a']"' _n
	file close fh
end
capture noisily sp3, a(x)
file open fh using "__probe.txt", write text append
file write fh "rc5 `=_rc'" _n
file close fh
capture program drop sp4
program sp4
	syntax varlist) [, a(string)]
	file open fh using "__probe.txt", write text append
	file write fh `"v=[`varlist'] a=[`a']"' _n
	file close fh
end
clear
set obs 2
gen x = 1
capture noisily sp4 x, a(y)
file open fh using "__probe.txt", write text append
file write fh "rc6 `=_rc'" _n
file close fh"###,
        &[],
    ));
}

/// `graph rename [old] new [, replace]`.
#[test]
fn graph_rename_matches_stata() {
    run(probe_case(
        r###"gauntlet_w2_graph_rename"###,
        r###"capture erase __probe.txt
clear
set obs 10
gen x = _n
gen y = x^2
capture program drop gexist
program gexist
	args tag
	local out ""
	foreach g in Graph A B C D {
		capture graph display `g'
		local out "`out' `g'=`=_rc==0'"
	}
	file open fh using "__probe.txt", write text append
	file write fh "`tag':`out'" _n
	file close fh
end
twoway scatter y x, name(A)
twoway scatter y x, name(B)
gexist start
capture noisily graph rename A C
file open fh using "__probe.txt", write text append
file write fh "rename A C rc `=_rc'" _n
file close fh
gexist r1
capture noisily graph rename C B
file open fh using "__probe.txt", write text append
file write fh "rename C B rc `=_rc'" _n
file close fh
gexist r2
capture noisily graph rename C B, replace
file open fh using "__probe.txt", write text append
file write fh "rename C B replace rc `=_rc'" _n
file close fh
gexist r3
capture noisily graph rename Z D
file open fh using "__probe.txt", write text append
file write fh "rename Z D rc `=_rc'" _n
file close fh
twoway scatter y x
gexist r4
capture noisily graph rename D
file open fh using "__probe.txt", write text append
file write fh "rename D rc `=_rc'" _n
file close fh
gexist r5
capture noisily graph rename B B
file open fh using "__probe.txt", write text append
file write fh "rename B B rc `=_rc'" _n
file close fh
capture noisily graph rename B Graph
file open fh using "__probe.txt", write text append
file write fh "rename B Graph rc `=_rc'" _n
file close fh
gexist r6
capture noisily graph rename
file open fh using "__probe.txt", write text append
file write fh "rename none rc `=_rc'" _n
file close fh
twoway scatter y x, name(A)
capture noisily graph rename A B C
file open fh using "__probe.txt", write text append
file write fh "rename 3 rc `=_rc'" _n
file close fh
gexist r7"###,
        &[],
    ));
}

/// Frame exit drops variables merely prefixed by a temporary name once the frame made three or
/// more `tempvar`/`tempname` allocations (slot #17 `weakivtest`: `orthog, gen(`Zs'*)`).
#[test]
fn temporary_name_cleanup_by_count_matches_stata() {
    run(probe_case(
        r###"gauntlet_w2_temp_cleanup_count"###,
        r###"capture erase __probe.txt
capture program drop k1
program k1
	tempname a b
	tempvar t
	gen `t'1 = 1
end
capture program drop k2
program k2
	tempvar a b c
	gen `a'1 = 1
end
capture program drop k3
program k3
	tempvar a b
	gen `a'1 = 1
end
capture program drop k4
program k4
	tempvar a b c d
	gen `a'1 = 1
	gen `d'1 = 1
end
capture program drop k5
program k5
	tempvar a
	tempvar b
	tempvar c
	gen `a'1 = 1
end
capture program drop k6
program k6
	tempname a b c
	gen `a'1 = 1
end
capture program drop k7
program k7
	tempvar a b c
	gen `a' = 1
	gen `a'1 = 1
end
capture program drop k8
program k8
	tempvar a b c
	gen `c'1 = 1
end
capture program drop k9
program k9
	tempvar a b c
	gen zz1 = 1
	gen __0000099 = 1
end
capture program drop k10
program k10
	tempname s
	gen `s'1 = 1
	tempvar t
	gen `t'1 = 2
	tempvar w
	gen `w' = 1
end
capture program drop k11
program k11
	tempname s
	gen `s'1 = 1
	tempvar t
	gen `t'1 = 2
end
capture program drop k12
program k12
	tempvar a b c
	gen `a'1 = 1
	gen `b'1 = 1
end
capture program drop k13
program k13
	tempvar a b
	gen `a'1 = 1
	gen `b'1 = 1
end
capture program drop k14
program k14
	tempvar a
	gen `a'1 = 1
	gen `a'2 = 1
	gen `a'3 = 1
end
local res
forvalues i = 1/14 {
	clear
	set obs 3
	k`i'
	local v
	capture ds
	if !_rc local v `r(varlist)'
	local res `res' k`i'=[`v']
}
tempname h
file open `h' using "__probe.txt", write text append
file write `h' "`res'" _n
file close `h'"###,
        &[],
    ));
}

/// Temporary-name cleanup per frame, base-36 names (`__00000A`), tempfiles not counted,
/// matrices dropped, and `confirm variable ..., exact`.
#[test]
fn temporary_name_cleanup_scope_matches_stata() {
    run(probe_case(
        r###"gauntlet_w2_temp_cleanup_scope"###,
        r###"capture erase __probe.txt
capture program drop in2
program in2
	tempvar a b
	gen `a'1 = 1
	c_local an `a'
end
capture program drop in3
program in3
	tempvar a b c
	gen `a'1 = 1
	c_local an `a'
end
capture program drop m1
program m1
	tempname o1 o2 o3 o4 o5
	in2
	capture confirm variable `an'1, exact
	c_local r1 `an'=`=_rc'
end
capture program drop m2
program m2
	tempname o1 o2 o3 o4 o5
	in3
	capture confirm variable `an'1, exact
	c_local r2 `an'=`=_rc'
end
capture program drop m3
program m3
	tempvar a
	tempfile f g
	gen `a'1 = 1
end
capture program drop m4
program m4
	tempname m
	matrix `m'x = (1)
	c_local mn `m'
end
capture program drop m5
program m5
	tempname n0 n1 n2 n3 n4 n5 n6 n7 n8 n9 n10 n11 n12
	c_local names `n9' `n10' `n11' `n12'
end
capture program drop m6
program m6
	tempvar a
	gen `a'1 = 1
	sub2
end
capture program drop sub2
program sub2
	tempname x y
end
capture program drop m7
program m7
	tempvar a
	gen `a'1 = 1
	tempvar a
	tempvar a
end
capture program drop m8
program m8
	tempname m
	matrix `m'x = (1)
	tempname n o
	c_local mn8 `m'
end
local res
clear
set obs 3
m1
clear
set obs 3
m2
local res `res' m1:`r1' m2:`r2'
clear
set obs 3
m3
capture ds
local res `res' m3=[`r(varlist)']
clear
set obs 3
m4
capture confirm matrix `mn'x
local res `res' m4=`=_rc'
m5
local res `res' m5=[`names']
clear
set obs 3
m6
capture ds
local res `res' m6=[`r(varlist)']
clear
set obs 3
m7
capture ds
local res `res' m7=[`r(varlist)']
m8
capture confirm matrix `mn8'x
local res `res' m8=`=_rc'
tempname h
file open `h' using "__probe.txt", write text append
file write `h' "`res'" _n
file close `h'"###,
        &[],
    ));
}

/// Scalars and matrices prefixed by any temporary name are dropped; an auto-restored snapshot
/// follows the same rule; a failing `ds` clears `r()`.
#[test]
fn temporary_scalars_matrices_and_ds_match_stata() {
    run(probe_case(
        r###"gauntlet_w2_temp_scalars_matrices"###,
        r###"capture erase __probe.txt
capture program drop q1
program q1
	tempvar t
	scalar `t'9 = 1
	matrix `t'8 = (1)
	scalar `t' = 2
	c_local qn `t'
end
capture program drop q2
program q2
	tempname s
	scalar `s'9 = 1
	matrix `s' = (1)
	c_local qn `s'
end
capture program drop q3
program q3
	tempvar a b c
	gen `a' = 1
	gen `a'x = 1
	preserve
	gen `b'1 = 1
	c_local qn `a'
end
clear
set obs 3
q1
local res
foreach n in `qn'9 `qn' {
	capture confirm scalar `n'
	local res `res' s:`n'=`=_rc'
}
capture confirm matrix `qn'8
local res `res' m:`qn'8=`=_rc'
q2
capture confirm scalar `qn'9
local res `res' s:`qn'9=`=_rc'
capture confirm matrix `qn'
local res `res' m:`qn'=`=_rc'
clear
set obs 3
q3
capture ds
local res `res' q3=[`r(varlist)']
clear
set obs 2
gen x = 1
summarize x
capture ds zzz*
local res `res' ds_rc=`=_rc' rN=[`r(N)'] rvl=[`r(varlist)']
tempname h
file open `h' using "__probe.txt", write text append
file write `h' "`res'" _n
file close `h'"###,
        &[],
    ));
}

/// `_estimates hold` / `_return hold` under a `tempname` are dropped at frame exit (slot #17
/// `weakiv` runs twice).
#[test]
fn temporary_holds_match_stata() {
    run(probe_case(
        r###"gauntlet_w2_temp_holds"###,
        r###"capture erase __probe.txt
clear
set obs 30
gen x = _n
gen y = 2*_n + mod(_n, 4)
capture program drop eh1
program eh1
	tempname m
	quietly regress y x
	_estimates hold `m'
	c_local mn `m'
end
capture program drop eh2
program eh2
	quietly regress y x
	_estimates hold zzheld
end
capture program drop eh3
program eh3
	tempname a b c
	quietly regress y x
	_estimates hold `a'
	c_local an `a'
end
capture program drop rh1
program rh1
	tempname r
	quietly summarize x
	_return hold `r'
	c_local rn `r'
end
local res
capture rh1
local res `res' r1=`=_rc'
capture rh1
local res `res' r2=`=_rc'
capture _return restore `rn'
local res `res' rrestore=`=_rc'
capture eh1
local res `res' c1=`=_rc'
capture eh1
local res `res' c2=`=_rc'
capture _estimates unhold `mn'
local res `res' unhold_tmp=`=_rc'
capture confirm variable `mn'
local res `res' var_tmp=`=_rc'
capture eh2
local res `res' c3=`=_rc'
capture _estimates unhold zzheld
local res `res' unhold_named=`=_rc' ecmd=`e(cmd)'
capture eh3
local res `res' c4=`=_rc'
capture _estimates unhold `an'
local res `res' unhold_tmp3=`=_rc'
tempname h
file open `h' using "__probe.txt", write text append
file write `h' "`res'" _n
file close `h'"###,
        &[],
    ));
}

/// A two-temp program keeps `\`t'1` (and reuses its names); `scalar list name` of a dropped
/// scalar is r(111).
#[test]
fn temporary_leak_and_scalar_list_match_stata() {
    run(probe_case(
        r###"gauntlet_w2_temp_leak"###,
        r###"capture erase __probe.txt
tempname o
file open `o' using "__probe.txt", write text append
capture program drop leak
program leak
	tempvar t
	gen `t' = 1
	gen `t'1 = 2
	tempname s
	scalar `s'9 = 5
	c_local tn `t'
	c_local sn `s'
end
clear
set obs 3
leak
local first `tn'
local firsts `sn'
capture ds __*
local after1 `r(varlist)'
capture leak
local rc2 = _rc
local second `tn'
capture ds __*
local after2 `r(varlist)'
tempname a b
capture scalar list `firsts'9
local srest = _rc
file write `o' "first `first' second `second' rc2 `rc2' a `a' b `b'" _n
file write `o' "after1 [`after1'] after2 [`after2'] scalar9_rc `srest'" _n
file close `o'"###,
        &[],
    ));
}

/// Program names keep their case (`program caseA` runs as `caseA`).
#[test]
fn mixed_case_program_names_match_stata() {
    run(probe_case(
        r###"gauntlet_w2_program_name_case"###,
        r###"capture erase __probe.txt
capture program drop tn2
program tn2
	tempname s
	gen `s'1 = 1
	scalar `s'9 = 5
	tempvar t
	gen `t'1 = 2
	tempvar w
	gen `w' = 1
	gen `w'1 = 1
	tempname m
	matrix `m'x = (1)
	c_local sn `s'
	c_local tn `t'
	c_local wn `w'
	c_local mn `m'
end
capture program drop chk
program chk
	local out
	foreach x in `0' {
		capture confirm variable `x', exact
		local out `out' `x'=`=_rc'
	}
	c_local res `out'
end
capture program drop caseA
program caseA
	tempname o
	scalar `o' = 1
	gen __0000091 = 1
	tn2
	chk `sn'1 `tn'1 `wn' `wn'1 __0000091
	capture confirm scalar `sn'9
	local sc = _rc
	capture confirm matrix `mn'x
	c_local resA o=`o' `res' sc=`sc' mx=`=_rc'
end
capture program drop caseB
program caseB
	gen __0000091 = 1
	tn2
	chk `sn'1 `tn'1 `wn' `wn'1 __0000091
	capture confirm scalar `sn'9
	local sc = _rc
	capture confirm matrix `mn'x
	c_local resB `res' sc=`sc' mx=`=_rc'
end
capture program drop caseC
program caseC
	tempname o
	tn2
	chk `sn'1 `tn'1 `wn' `wn'1
	capture confirm scalar `sn'9
	local sc = _rc
	c_local resC o=`o' `res' sc=`sc'
end
clear
set obs 3
caseA
capture ds __*
local leftA `r(varlist)'
clear
set obs 3
caseB
capture ds __*
local leftB `r(varlist)'
clear
set obs 3
caseC
capture ds __*
local leftC `r(varlist)'
clear
set obs 3
gen __0000071 = 1
tn2
chk `sn'1 `tn'1 `wn' `wn'1 __0000071
local resD `res'
tempname h
file open `h' using "__probe.txt", write text append
file write `h' "A `resA' left [`leftA']" _n
file write `h' "B `resB' left [`leftB']" _n
file write `h' "C `resC' left [`leftC']" _n
file write `h' "D `resD'" _n
file close `h'"###,
        &[],
    ));
}

/// `syntax` options: blanks before `(` (slot #17 `weakiv`: `touse (`touse')`), repeated options,
/// and an option declared twice binding one occurrence each.
#[test]
fn syntax_option_spacing_and_repeats_match_stata() {
    run(probe_case(
        r###"gauntlet_w2_syntax_option_repeats"###,
        r###"capture erase __probe.txt
capture program drop ps
program ps
	syntax [, touse(varname ts) n(integer 0) Flag str(string) VList(varlist)]
	c_local pt `touse'
	c_local pn `n'
	c_local pf `flag'
	c_local ps `str'
	c_local pv `vlist'
end
clear
set obs 10
gen x = _n
gen y = 2*_n + mod(_n,3)
local res
capture noisily ps, touse (x) n (3) str (a b) vlist (x y)
local res `res' rc1=`=_rc' t=[`pt'] n=[`pn'] s=[`ps'] v=[`pv']
capture noisily ps, touse    (x)
local res `res' rc2=`=_rc' t=[`pt']
capture noisily ps, flag (x)
local res `res' rc3=`=_rc' f=[`pf']
capture noisily regress y x, vce (robust)
local res `res' rc4=`=_rc' vce=[`e(vce)']
capture noisily summarize x, format
capture noisily ps, n(2)(3)
local res `res' rc5=`=_rc' n=[`pn']
tempname h
file open `h' using "__probe.txt", write text append
file write `h' "`res'" _n
file close `h'
capture program drop zpr
program zpr
	syntax [, touse(varname ts) s(string) v(varlist) n(integer 0) Flag w(varlist ts) r(real 0) nm(name) ]
	c_local pt `touse'
	c_local ps `s'
	c_local pv `v'
	c_local pn `n'
	c_local pf `flag'
	c_local pw `w'
	c_local pr `r'
	c_local pm `nm'
end
clear
set obs 10
gen x = _n
gen y = 2*_n
gen z = 3
local res
foreach call in "touse(x)" "s(a)" "r(1)" "nm(a)" "touse(x) touse(x)" "touse(x) touse(y)" "s(a) s(b)" "v(x) v(y)" "n(1) n(2)" "flag flag" "w() w(x)" "w(x) w()" "r(1) r(2)" "nm(a) nm(b)" "s(a) s()" {
	foreach m in pt ps pv pn pf pw pr pm {
		local `m'
	}
	capture zpr, `call'
	local res `res' [`call']rc=`=_rc':t=`pt',s=`ps',v=`pv',n=`pn',f=`pf',w=`pw',r=`pr',m=`pm'
}
tempname h
file open `h' using "__probe.txt", write text append
file write `h' `"`res'"' _n
file close `h'
capture program drop zss
program zss
	syntax [, a(string) a(string) ]
	c_local pa `a'
end
capture program drop zvs
program zvs
	syntax [, a(varlist) a(string) ]
	c_local pa `a'
end
capture program drop zsv
program zsv
	syntax [, a(string) b(string) a(varlist) ]
	c_local pa `a'
	c_local pb `b'
end
capture program drop zint
program zint
	syntax [, n(integer 1) n(integer 2) ]
	c_local pa `n'
end
clear
set obs 3
gen x = 1
gen y = 2
local res
foreach call in "zss, a(p) a(q)" "zss, a(p)" "zss" "zss, a(p) a(q) a(r)" "zvs, a(x) a(junk words)" "zvs, a(junk words) a(x)" "zvs, a(x)" "zvs, a(junk w)" "zsv, a(x) b(k) a(y)" "zsv, a(junk w) a(x)" "zsv, a(x) a(junk w)" "zint" "zint, n(5)" "zint, n(5) n(6)" {
	local pa
	local pb
	capture `call'
	local res `res' [`call']rc=`=_rc':a=<`pa'>,b=<`pb'>
}
tempname h
file open `h' using "__probe.txt", write text append
file write `h' `"`res'"' _n
file close `h'
capture program drop zst
program zst
	syntax [, a(string) Flag * ]
	c_local pa `a'
	c_local pf `flag'
	c_local po `options'
end
capture program drop zabb
program zabb
	syntax [, ALpha(string) ALpha(string) ]
	c_local pa `alpha'
end
local res
foreach call in "zst, a(p) a(q)" "zst, a(p) other(1) a(q)" "zst, flag flag" "zst, f fl" "zabb, al(p) alpha(q)" "zabb, alp(p)" {
	local pa
	local pf
	local po
	capture `call'
	local res `res' [`call']rc=`=_rc':a=<`pa'>,f=<`pf'>,o=<`po'>
}
tempname h
file open `h' using "__probe.txt", write text append
file write `h' `"`res'"' _n
file close `h'"###,
        &[],
    ));
}

/// Text after the `{` of an `if` block is ignored (slot #17 `weakiv.ado:808`: `/// note` continued onto
/// a `*** ... ***` line); `else {`, `foreach`, `forvalues`, `while` reject it.
#[test]
fn if_block_trailing_text_matches_stata() {
    let inputs: &[(&str, &str)] = &[
        (
            r###"frags_br/f1.do"###,
            r###"if 1 { scalar s1 = 3
scalar s1 = s1 + 10
}
"###,
        ),
        (
            r###"frags_br/f2.do"###,
            r###"if 1 { this is junk
scalar s2 = 4
}
"###,
        ),
        (
            r###"frags_br/f3.do"###,
            r###"foreach v in a { junk
scalar s3 = 4
}
"###,
        ),
        (
            r###"frags_br/f4.do"###,
            r###"if 0 {
}
else { junk
scalar s4 = 4
}
"###,
        ),
        (
            r###"frags_br/f5.do"###,
            r###"local k 1
while `k' { junk
scalar s5 = 4
local k 0
}
"###,
        ),
        (
            r###"frags_br/f6.do"###,
            r###"if 1 {junk
scalar s6 = 4
}
"###,
        ),
        (
            r###"frags_br/f7.do"###,
            r###"forvalues i=1/1 { junk
scalar s7 = 4
}
"###,
        ),
        (
            r###"frags_br/f9.do"###,
            r###"capture program drop pb
program pb
	if 1 { junk words
		scalar s9 = 4
	}
end
pb
"###,
        ),
        (
            r###"frags_br/f11.do"###,
            r###"if 0 {
}
else if 1 { junk
scalar s11 = 4
}
"###,
        ),
        (
            r###"frags_br/f12.do"###,
            r###"capture noisily if 1 { /* c */
scalar s12 = 4
}
"###,
        ),
    ];
    run(probe_scalars_case(
        r###"gauntlet_w2_if_brace_trailing"###,
        10,
        r###"capture erase __probe.txt
local res
scalar s1 = -1
capture do frags_br/f1.do
local rc = _rc
local res `res' f1:rc=`rc',s=`=s1'
scalar s2 = -1
capture do frags_br/f2.do
local rc = _rc
local res `res' f2:rc=`rc',s=`=s2'
scalar s3 = -1
capture do frags_br/f3.do
local rc = _rc
local res `res' f3:rc=`rc',s=`=s3'
scalar s4 = -1
capture do frags_br/f4.do
local rc = _rc
local res `res' f4:rc=`rc',s=`=s4'
scalar s5 = -1
capture do frags_br/f5.do
local rc = _rc
local res `res' f5:rc=`rc',s=`=s5'
scalar s6 = -1
capture do frags_br/f6.do
local rc = _rc
local res `res' f6:rc=`rc',s=`=s6'
scalar s7 = -1
capture do frags_br/f7.do
local rc = _rc
local res `res' f7:rc=`rc',s=`=s7'
scalar s9 = -1
capture do frags_br/f9.do
local rc = _rc
local res `res' f9:rc=`rc',s=`=s9'
scalar s11 = -1
capture do frags_br/f11.do
local rc = _rc
local res `res' f11:rc=`rc',s=`=s11'
scalar s12 = -1
capture do frags_br/f12.do
local rc = _rc
local res `res' f12:rc=`rc',s=`=s12'
tempname h
file open `h' using "__probe.txt", write text append
file write `h' "`res'" _n
file close `h'"###,
        inputs,
    ));
}

/// `///` continued onto a `*` comment line.
#[test]
fn continuation_onto_comment_lines_matches_stata() {
    let inputs: &[(&str, &str)] = &[
        (
            r###"frags_cc/f1.do"###,
            r###"scalar s1 = 1 + ///
*** comment ***
2
"###,
        ),
        (
            r###"frags_cc/f2.do"###,
            r###"if 1 {			/// trailing
*** comment ***

	scalar s2 = 5
}
"###,
        ),
        (
            r###"frags_cc/f3.do"###,
            r###"scalar s3 = 10 + ///
* another
	3
"###,
        ),
        (
            r###"frags_cc/f4.do"###,
            r###"capture program drop pc
program pc
	if 1 {			/// trailing
*** comment ***

		scalar s4 = 5
	}
end
pc
"###,
        ),
        (
            r###"frags_cc/f5.do"###,
            r###"scalar s5 = 4 + ///
	// slashes comment
	5
"###,
        ),
        (
            r###"frags_cc/f6.do"###,
            r###"scalar s6 = 4 + ///

	5
"###,
        ),
        (
            r###"frags_cc/f7.do"###,
            r###"scalar s7 = 4 + ///
* c1
* c2
	5
"###,
        ),
        (
            r###"frags_cc/f8.do"###,
            r###"scalar s8 = 4 + /// 
  * indented
	5
"###,
        ),
    ];
    run(probe_scalars_case(
        r###"gauntlet_w2_continuation_comment"###,
        8,
        r###"capture erase __probe.txt
local res
scalar s1 = -1
capture do frags_cc/f1.do
local rc = _rc
local res `res' f1:rc=`rc',s=`=s1'
scalar s2 = -1
capture do frags_cc/f2.do
local rc = _rc
local res `res' f2:rc=`rc',s=`=s2'
scalar s3 = -1
capture do frags_cc/f3.do
local rc = _rc
local res `res' f3:rc=`rc',s=`=s3'
scalar s4 = -1
capture do frags_cc/f4.do
local rc = _rc
local res `res' f4:rc=`rc',s=`=s4'
scalar s5 = -1
capture do frags_cc/f5.do
local rc = _rc
local res `res' f5:rc=`rc',s=`=s5'
scalar s6 = -1
capture do frags_cc/f6.do
local rc = _rc
local res `res' f6:rc=`rc',s=`=s6'
scalar s7 = -1
capture do frags_cc/f7.do
local rc = _rc
local res `res' f7:rc=`rc',s=`=s7'
scalar s8 = -1
capture do frags_cc/f8.do
local rc = _rc
local res `res' f8:rc=`rc',s=`=s8'
tempname h
file open `h' using "__probe.txt", write text append
file write `h' "`res'" _n
file close `h'"###,
        inputs,
    ));
}

// ---------------------------------------------------------------------------------------------
// Adversarial Review #1 (kernel P1 #2, #6, #7)
// ---------------------------------------------------------------------------------------------

/// SHA-256 of the unmodified SSC `xtivreg2.ado` 01.0.17 the reference Stata runs.
const XTIVREG2_ADO_SHA256: &str =
    "39cc983b484f7c4c61d876d0af013931f7efd6ae9fb798140fc69982bf87b985";
/// Explicit path to that `xtivreg2.ado` (default: the isolated ado tree).
const ENV_XTIVREG2_ADO: &str = "RUSTATA_XTIVREG2_ADO";
/// Where the case stages it (an adopath directory of the probe).
const XTIVREG2_STAGE: &str = "zzado/xtivreg2.ado";

/// The pinned SSC `xtivreg2.ado` bytes for the reference Stata, which has no `xtivreg2` of its
/// own (Rustata answers natively and never loads it): `$RUSTATA_XTIVREG2_ADO`, else
/// `$HOME/.cache/rustata-wave2-ado/aie82/home/ado/plus/x/xtivreg2.ado`. A live run fails closed
/// without it or on a digest mismatch; an offline (golden) run without it stages nothing.
fn pinned_xtivreg2_ado() -> Option<Vec<u8>> {
    let live = matches!(ExecutionMode::from_env(), Ok(ExecutionMode::Live));
    let path = std::env::var_os(ENV_XTIVREG2_ADO)
        .filter(|v| !v.is_empty())
        .map(std::path::PathBuf::from)
        .or_else(|| {
            std::env::var_os("HOME").map(|home| {
                std::path::Path::new(&home)
                    .join(".cache/rustata-wave2-ado/aie82/home/ado/plus/x/xtivreg2.ado")
            })
        });
    let bytes = path.as_deref().and_then(|p| fs::read(p).ok());
    match bytes {
        Some(bytes) => {
            let sha = sha256_hex(&bytes);
            assert_eq!(
                sha,
                XTIVREG2_ADO_SHA256,
                "{} is not the pinned SSC xtivreg2.ado 01.0.17 (fail closed)",
                path.unwrap_or_default().display()
            );
            Some(bytes)
        }
        None if live => panic!(
            "RUSTATA_STATA_MODE=live requires the pinned SSC xtivreg2.ado ({ENV_XTIVREG2_ADO} or \
             $HOME/.cache/rustata-wave2-ado/aie82/home/ado/plus/x/xtivreg2.ado); fail closed"
        ),
        None => None,
    }
}

/// Records each `xtivreg2` fit: return code, `e(b)` stripe, `_b` / `_se`, and (unless `short`)
/// the variable lists and fit statistics.
const XTIVREG2_WRITER: &str = r###"capture program drop ivw
program ivw
	args tag rc short
	tempname o bb VV
	file open `o' using "__probe.txt", write text append
	if `rc' != 0 {
		file write `o' "`tag' rc `rc'" _n
		file close `o'
		exit
	}
	matrix `bb' = e(b)
	matrix `VV' = e(V)
	local names : colfullnames `bb'
	file write `o' "`tag' rc 0 N " (e(N)) " [`names']"
	local k = colsof(`bb')
	forvalues j = 1/`k' {
		file write `o' " b" %15.9g (`bb'[1,`j']) " se" %15.9g (sqrt(`VV'[`j',`j']))
	}
	file write `o' _n
	if "`short'" == "" {
		foreach m in dups collin instd instd1 inexog inexog1 exexog exexog1 {
			file write `o' " `m'=[`e(`m')']"
		}
		file write `o' _n
		foreach s in df_m rankxx rankzz exexog_ct inexog_ct endog_ct j jdf idstat cdf {
			file write `o' " `s'=" %15.9g (e(`s'))
		}
		file write `o' _n
	}
	file close `o'
end
"###;

/// `xtivreg2` drops names repeated within and across the regressor, endogenous and
/// instrument lists before building any matrix (`e(dups)`): a name both exogenous and
/// endogenous is exogenous, an excluded instrument that is also a regressor is dropped, and
/// the fit equals the fit without the duplicates (the review's `(d = z q d)` repro). Covers the
/// `e(dups)` order, the typed and `1` lists, `fe` / `fd`, `small` / `robust` / `cluster()`,
/// `if`, the r(481) left after dropping (`(d = d)`) and the exogenous-only fit (`d (d = d)`).
#[test]
fn xtivreg2_cross_list_duplicates_match_stata() {
    let probe = format!(
        r###"capture erase __probe.txt
* Both engines run this line; `adopath +` appends after PLUS so only reference Stata (which has no
* xtivreg2 in PLUS) loads the staged xtivreg2.ado while Rustata exercises its native xtivreg2.
quietly adopath + "`c(pwd)'/zzado"
{XTIVREG2_WRITER}
clear
set obs 48
gen id = ceil(_n/6)
gen z = mod(5*_n,11)
gen q = mod(3*_n,7)
gen u = mod(13*_n,17)
gen d = z + u
gen y = d + 2*u + q
xtset id
capture xtivreg2 y (d = z q), fe
ivw repro0 `=_rc' short
capture xtivreg2 y (d = z q d), fe
ivw repro1 `=_rc'
clear
set obs 48
gen id = ceil(_n/6)
gen t = mod(_n-1,6)+1
gen z = mod(5*_n,11)
gen q = mod(3*_n,7)
gen u = mod(13*_n,17)
gen w = mod(7*_n,13) + sin(_n)
gen d = z + u
gen e2 = q + mod(_n, 5) + cos(_n)
gen r = mod(11*_n, 19)
gen y = d + 2*u + q + 0.5*w + e2
xtset id
capture xtivreg2 y w (d = z q), fe
ivw base1 `=_rc' short
capture xtivreg2 y w d, fe
ivw base2 `=_rc' short
capture xtivreg2 y w (d e2 = z q r), fe
ivw base3 `=_rc' short
local i 0
foreach cmd in "y w (d = z q w)" "y w d (d = z q)" "y w (d = z q w d)" "y w d (d = z q w)" "y w (d e2 = z q d)" "y w (d = d z)" "y w (d = d)" "y w d (d = d)" "y w e2 (d = z q e2 w d)" "y w w d (d = z q)" "y w (d d = z q w)" "y w (d = w z z q)" "y d w (d = z q d)" "y w (d e2 = e2 z q d r)" "y d w (d = z q)" "y w d (e2 d = z q r)" "y w d d (d e2 = z q r d w)" "y w (d e2 d = z q r e2 z)" "y w w (d d = z z q)" "y w (e2 e2 d d = z z q q r)" "y e2 d w (d e2 = z q r)" "y w (d = d z w q)" "y w e2 e2 w (e2 d = z z w q r)" "y q z w (d = z q r)" "y w (d = z q w w)" "y w (d e2 = z q r w)" {{
    local ++i
    capture xtivreg2 `cmd', fe
    ivw "fe`i' `cmd'" `=_rc'
}}
capture xtivreg2 y w (d = z q d) if id <= 6, fe
ivw if1 `=_rc'
capture xtivreg2 y w (d = z q d), fe small robust
ivw small1 `=_rc'
capture xtivreg2 y w d (d = z q r), fe cluster(id)
ivw clus1 `=_rc'
capture xtivreg2 y w (d = z q d), fe cluster(id)
ivw clus2 `=_rc'
xtset id t
capture xtivreg2 y w (d = z q r), fd
ivw fdbase `=_rc' short
capture xtivreg2 y w (d = z q r d), fd
ivw fd1 `=_rc'
capture xtivreg2 y w d (d e2 = z q r), fd
ivw fd2 `=_rc'
capture xtivreg2 y w (d = z q r w w), fd small
ivw fd3 `=_rc'
"###
    );
    let mut case = probe_case(r###"gauntlet_w2_xtivreg2_cross_list_dups"###, &probe, &[])
        .with_reference_ssc_packages(["ivreg2", "ranktest"]);
    if let Some(bytes) = pinned_xtivreg2_ado() {
        case = case.with_input_file(XTIVREG2_STAGE, bytes).with_pinned_community_ado(
            XTIVREG2_STAGE,
            XTIVREG2_ADO_SHA256,
            "AIE-106 Wave 2-Final Review #1: unmodified SSC xtivreg2.ado 01.0.17 from the AIE-82 \
             isolated ado tree, for the reference Stata only (Rustata's xtivreg2 is native); \
             never committed",
        );
    }
    run(case);
}

/// `use ... if` evaluates its condition on the incoming data with the caller's whole
/// environment (scalars, matrices, `scalar()` / `el()`, `r()`, `e()`, `_b[]`, macros; a variable
/// beats a same-named scalar), with qualifiers before or after `using <file>`. Errors before the
/// file is read (a repeated qualifier, a malformed / negative / zero / reversed `in` range, a
/// missing file, unsaved data without `clear`) keep memory; errors once it is read (an unknown or
/// invalid varlist name, an empty or failing `if`, an `in` range past the end) leave it empty.
#[test]
fn use_if_session_environment_and_memory_match_stata() {
    run(probe_scalars_case(
        r###"gauntlet_w2_use_if_environment"###,
        2,
        r###"capture erase __probe.txt
capture program drop uw
program uw
	args tag rc
	tempname o
	file open `o' using "__probe.txt", write text append
	local vl
	capture ds
	if _rc == 0 local vl `r(varlist)'
	local xs
	if _N > 0 {
		capture confirm variable x
		if _rc == 0 {
			forvalues i = 1/`=_N' {
				local xs `xs' `=x[`i']'
			}
		}
	}
	file write `o' "`tag' rc `rc' N " (_N) " k " (c(k)) " changed " (c(changed)) " vars `vl' x: `xs'" _n
	file close `o'
end
capture program drop reset
program reset
	clear
	set obs 3
	gen keepme = _n
	gen x = 10 + _n
	save keep3, replace
end
clear
set obs 6
gen x = _n
gen s = 10*_n
save sample, replace
scalar cutoff = 3
matrix M = (2, 4)
global G 4
local L 5
capture use sample if x > cutoff, clear
uw a1 `=_rc'
capture use sample if x > M[1,2], clear
uw a2 `=_rc'
capture use sample if x > M[1,1] & x < cutoff + 3, clear
uw a3 `=_rc'
capture use sample if x >= $G, clear
uw a4 `=_rc'
capture use sample if x >= `L', clear
uw a5 `=_rc'
capture use x if x > cutoff in 2/5 using sample, clear
uw a6 `=_rc'
capture use sample if x > cutoff in 1/4, clear
uw a7 `=_rc'
quietly summarize x
capture use sample if x > r(mean), clear
uw a8 `=_rc'
quietly regress s x
capture use sample if x > e(N) - 3, clear
uw a9 `=_rc'
capture use sample if x > _b[x], clear
uw a10 `=_rc'
scalar define x = 100
capture use sample if x > 3, clear
uw a11 `=_rc'
scalar drop x
scalar sx = 2
capture use sample if s > sx * 20, clear
uw a12 `=_rc'
capture use sample if _N == 6 & x < cutoff, clear
uw a13 `=_rc'
capture use sample if x > scalar(cutoff), clear
uw a14 `=_rc'
capture use sample if x > el(M,1,2), clear
uw a15 `=_rc'
capture use sample if x > M[1,3], clear
uw a16 `=_rc'
capture use x s* using sample if s > cutoff * 10, clear
uw a17 `=_rc'
capture use x using sample in 2/3, clear
uw a18 `=_rc'
capture use x using sample if x > 4, clear
uw a19 `=_rc'
capture use sample in 3/6 if x > 2, clear
uw a20 `=_rc'
capture use x x using sample, clear
uw a21 `=_rc'
capture use x-s using sample, clear
uw a22 `=_rc'
capture use x if x > M[1,1] using sample, clear
uw a23 `=_rc'
capture use sample if x > cutoff, clear
uw a24 `=_rc'
capture use sample if x > nosuchname, clear
uw b1 `=_rc'
reset
capture use sample if x > nosuchname, clear
uw b2 `=_rc'
reset
capture use sample if x == "a", clear
uw b3 `=_rc'
reset
capture use sample if x >, clear
uw b4 `=_rc'
reset
capture use nosuchfile if x > 1, clear
uw b5 `=_rc'
reset
gen byte dirty = 1
capture use sample if x > nosuchname
uw b6 `=_rc'
reset
capture use sample if x > nosuchname
uw b7 `=_rc'
reset
capture use sample if x > cutoff
uw b8 `=_rc'
reset
capture use sample if x > cutoff & keepme == 1, clear
uw b9 `=_rc'
reset
capture use sample if x > 99, clear
uw b10 `=_rc'
reset
capture use x if s > 20 using sample, clear
uw b11 `=_rc'
reset
capture use nosuch using sample, clear
uw b13 `=_rc'
reset
capture use 1x using sample, clear
uw b14 `=_rc'
reset
capture use x using nosuchfile, clear
uw b15 `=_rc'
reset
capture use sample if x > cutoff, clear bogus
uw b16 `=_rc'
reset
gen byte dirty = 1
capture use sample in -1
uw b17 `=_rc'
foreach q in "in 3" "in l" "in f" "in -1" "in 4/2" "in 2/-1" "in f/3" "in 3/l" "in 1/6" "in 6/7" "in 7" "in 0" "in -2/l" "in 0/2" "in 10/20" "in 2/3 in 3/4" "if x > 3 if x < 5" "if" "in" "in 2/" "in a/b" "in 1/2/3" "in -6/-5" "in l/l" "in f/f" "in -1/-1" "if x > cutoff in 5/8" "if x > cutoff in f/l" "if x > cutoff in -2/l" {
	reset
	capture use sample `q', clear
	uw "`q'" `=_rc'
}
reset
capture use sample if x > 2 using sample, clear
uw c1 `=_rc'
reset
capture use x if x > 2 using sample if x < 5, clear
uw c2 `=_rc'
reset
capture use x in 2/4 using sample in 1/2, clear
uw c3 `=_rc'
reset
capture use x if x > 2 using sample in 1/4, clear
uw c4 `=_rc'
reset
capture use sample if x > 2, nolabel clear
uw c5 `=_rc'
clear
set obs 4
gen x = mod(_n, 2)
label define yn 0 "no" 1 "yes"
label values x yn
save labelled, replace
capture use labelled if x == 1, clear nolabel
local urc = _rc
local lab : value label x
local def
capture local def : label yn 1
tempname o
file open `o' using "__probe.txt", write text append
file write `o' "nolabel rc `urc'" " N " (_N) " [`lab'] [`def'] changed " (c(changed)) _n
file close `o'
capture use labelled if x == 1, clear
local urc = _rc
local lab : value label x
local def
capture local def : label yn 1
file open `o' using "__probe.txt", write text append
file write `o' "label rc `urc'" " N " (_N) " [`lab'] [`def'] changed " (c(changed)) _n
file close `o'"###,
        &[],
    ));
}

/// `testparm` with explicit factor levels and base / omitted operators, `i(numlist)`,
/// `(g h)` groups, interactions in either component order, `##`, `equal`, `df()`, mixed plain
/// and factor terms, and unknown or invalid terms, across main-effect, interaction,
/// cell-means and base-shifted fits.
#[test]
fn testparm_factor_levels_match_stata() {
    run(probe_case(
        r###"gauntlet_w2_testparm_factor_levels"###,
        r###"capture erase __probe.txt
capture program drop rw
program rw
	args tag rc
	tempname o
	file open `o' using "__probe.txt", write text append
	if `rc' == 0 {
		file write `o' "`tag' rc 0 F " %17.11g (r(F)) " p " %17.11g (r(p)) " df " (r(df)) " df_r " (r(df_r)) " drop " (r(drop)) _n
	}
	else {
		file write `o' "`tag' rc `rc'" _n
	}
	file close `o'
end
clear
set obs 40
gen g = mod(_n,4)
gen h = mod(_n,3)
gen x = cos(_n)
gen y = g + sin(_n)
gen y2 = y + x*g + h + sin(_n*5)
gen gg = g
regress y i.g
foreach t in "1.g 2.g" i.g 0.g 0b.g 1b.g 3b.g b1.g b2.g "1.g 0.g" 99.g "1.g 99.g" "1.g 1.g" 3.g 0bn.g 1bn.g 0o.g 1o.g 2o.g o1.g ib1.g ibn.g "i(1 3).g" "1.(g h)" "i.(g h)" 1.nosuch 1.x 1.g-3.g c.g g "1.g x" "2.g 1.g" "1.g 0.5" 2.gg i.gg 1.g#c.x i.g##c.x {
	cap testparm `t'
	rw "a `t'" `=_rc'
}
cap testparm 1.g 2.g 3.g, equal
rw a_eq3 `=_rc'
cap testparm 1.g, equal
rw a_eq1 `=_rc'
cap testparm 99.g, equal
rw a_eq0 `=_rc'
cap testparm 1.g 2.g, df(10)
rw a_df `=_rc'
regress y2 i.g##c.x
foreach t in 1.g#c.x i.g#c.x c.x#1.g 0.g#c.x "1.g 1.g#c.x" c.x x 1.g#x c.x#i.g i.g##c.x "i(2 3).g#c.x" {
	cap testparm `t'
	rw "b `t'" `=_rc'
}
cap testparm 1.g#c.x 2.g#c.x, equal
rw b_eq `=_rc'
regress y2 i.g##i.h
foreach t in 1.g#1.h i.g#i.h 1.g#i.h 1.h#1.g "1.g#1.h 2.g#2.h" 0.g#1.h 1.h i.h 1.g#h g#h {
	cap testparm `t'
	rw "c `t'" `=_rc'
}
cap testparm 1.g#1.h 3.g#2.h, equal
rw c_eq `=_rc'
regress y ib2.g x
foreach t in "0.g 1.g" 2.g 2b.g i.g ib3.g {
	cap testparm `t'
	rw "d `t'" `=_rc'
}
regress y ibn.g, noconstant
foreach t in "0.g 1.g" i.g 0bn.g {
	cap testparm `t'
	rw "e `t'" `=_rc'
}
regress y i.g i.gg
foreach t in 1.gg "1.g 1.gg" i.gg {
	cap testparm `t'
	rw "f `t'" `=_rc'
}
regress y2 c.x#i.g
foreach t in i.g#c.x 1.g#c.x c.x#i.g 0.g#c.x {
	cap testparm `t'
	rw "g `t'" `=_rc'
}
regress y2 i.g#i.h
foreach t in i.h#i.g 0.g#1.h 0.g#0.h 1.g i.g {
	cap testparm `t'
	rw "h `t'" `=_rc'
}
regress y2 c.x##c.x i.g
foreach t in c.x#c.x x#x "c.x c.x#c.x" {
	cap testparm `t'
	rw "u `t'" `=_rc'
}
cap testparm 1.g c.x#c.x, equal
rw u_eq1 `=_rc'
cap testparm i.g, equal
rw u_eq2 `=_rc'
"###,
        &[],
    ));
}

// ---------------------------------------------------------------------------------------------
// Native `ivreg2` / `ivreghdfe` duplicates, `bootstrap` e()/r(),
// graph-command r() clearing
// ---------------------------------------------------------------------------------------------

/// Records each `ivreg2` / `ivreghdfe` fit: return code, `e(b)` stripe, `_b` / `_se`, every
/// variable-list macro and the fit / identification / overidentification scalars.
const IVREG2_WRITER: &str = r###"capture program drop ivw
program ivw
	args tag rc
	tempname o bb VV
	file open `o' using "__probe.txt", write text append
	if `rc' != 0 {
		file write `o' "`tag' rc `rc'" _n
		file close `o'
		exit
	}
	matrix `bb' = e(b)
	matrix `VV' = e(V)
	local names : colfullnames `bb'
	file write `o' "`tag' rc 0 N " (e(N)) " [`names']"
	local k = colsof(`bb')
	forvalues j = 1/`k' {
		file write `o' " b" %14.8g (`bb'[1,`j']) " se" %14.8g (sqrt(`VV'[`j',`j']))
	}
	file write `o' _n
	foreach m in dups collin ecollin instd instd0 instd1 inexog inexog0 inexog1 exexog exexog0 exexog1 insts insts0 insts1 depvar0 depvar1 {
		file write `o' " `m'=[`e(`m')']"
	}
	file write `o' _n
	foreach s in df_m df_r rankxx rankzz rankS exexog_ct inexog_ct endog_ct j jdf jp sargan sargandf idstat cdf widstat F Fdf2 r2 rmse N_clust {
		file write `o' " `s'=" %14.8g (e(`s'))
	}
	file write `o' _n
	file close `o'
end
"###;

/// Native `ivreg2` drops names repeated within and across the
/// regressor, endogenous and instrument lists before building any matrix, by the `xtivreg2`
/// rule (a name both exogenous and endogenous is exogenous, an instrument that is also a
/// regressor leaves the instruments): `ivreg2 y w (d = z q d), small` is `ivreg2 y w (d = z q),
/// small` (it was `_b[d] = 2.562`, `d` instrumenting itself), and `ivreg2 y w d (d = z q)` has
/// no endogenous regressor left (stripe `w d _cons`, not `o.d w d _cons`). Covers the `e(dups)`
/// order, the typed / `0` / `1` lists, `e(collin)` / `e(ecollin)`, the no-endogenous model's
/// overidentification test (iid, `small`, `robust`, `cluster()`, `noconstant`), `if`, r(481)
/// after dropping (`(d = d)`), and `ivreghdfe` with and without `absorb()`.
#[test]
fn ivreg2_cross_list_duplicates_match_stata() {
    let probe = format!(
        r###"capture erase __probe.txt
{IVREG2_WRITER}
clear
set obs 48
gen id = ceil(_n/6)
gen z = mod(5*_n,11)
gen q = mod(3*_n,7)
gen u = mod(13*_n,17)
gen w = mod(7*_n,13) + sin(_n)
gen w2 = 2*w
gen q2 = 2*q
gen d = z + u
gen d2 = 2*d
gen dz = z
gen e2 = q + mod(_n, 5) + cos(_n)
gen r = mod(11*_n, 19)
gen y = d + 2*u + q + 0.5*w + e2
capture ivreg2 y w (d = z q), small
ivw base1 `=_rc'
capture ivreg2 y w (d = z q d), small
ivw repro1 `=_rc'
capture ivreg2 y w d (d = z q)
ivw repro2 `=_rc'
capture ivreg2 y w d
ivw ols `=_rc'
local i 0
foreach cmd in "y w (d = z w)" "y w w (d = z z)" "y w (d = z q w)" "y w (d = z q w d)" "y w d (d = z q w)" "y w (d e2 = z q d)" "y w (d = d z)" "y w (d = d)" "y w d (d = d)" "y w e2 (d = z q e2 w d)" "y w w d (d = z q)" "y w (d d = z q w)" "y w (d = w z z q)" "y d w (d = z q d)" "y w (d e2 = e2 z q d r)" "y d w (d = z q)" "y w d (e2 d = z q r)" "y w d d (d e2 = z q r d w)" "y w (d e2 d = z q r e2 z)" "y w w (d d = z z q)" "y w (e2 e2 d d = z z q q r)" "y e2 d w (d e2 = z q r)" "y w (d = d z w q)" "y q z w (d = z q r)" "y w (d = z q w w)" "y w w (d d = z z w q)" "y w d (d e2 = z q r w2)" "y w (d e2 = z q dz r)" {{
    local ++i
    capture ivreg2 `cmd'
    ivw "c`i' `cmd'" `=_rc'
}}
capture ivreg2 y w (d = z q d), robust
ivw rob1 `=_rc'
capture ivreg2 y w d (d = z q r), cluster(id)
ivw clus1 `=_rc'
capture ivreg2 y w (d = z q d) if id <= 6, small
ivw if1 `=_rc'
capture ivreg2 y w (d = z q d), noconstant
ivw nocons1 `=_rc'
capture ivreg2 y w d (d = z q), small
ivw ne0s `=_rc'
capture ivreg2 y w d (d = z q), robust
ivw ne0r `=_rc'
capture ivreg2 y w d, small robust
ivw olssr `=_rc'
capture ivreg2 y w d (d = z q), noconstant
ivw ne0nc `=_rc'
capture ivreg2 y w w2 (d = z q)
ivw col1 `=_rc'
capture ivreg2 y w (d = z q q2)
ivw col2 `=_rc'
capture ivreg2 y w (d d2 = z q r)
ivw col3 `=_rc'
capture ivreg2 y w (dz = z q)
ivw col4 `=_rc'
capture ivreg2 y w w2 (d d2 = z q q2 r)
ivw col5 `=_rc'
capture ivreg2 y w2 w (d2 d = q2 z q r)
ivw col6 `=_rc'
capture ivreg2 y w w2 (dz d = z q r)
ivw col7 `=_rc'
capture ivreghdfe y w (d = z q), absorb(id)
ivw hd0 `=_rc'
capture ivreghdfe y w (d = z q d), absorb(id)
ivw hd1 `=_rc'
capture ivreghdfe y w d (d = z q), absorb(id)
ivw hd2 `=_rc'
capture ivreghdfe y w d (d = z q), noabsorb
ivw hd3 `=_rc'
"###
    );
    run(
        probe_case(r###"gauntlet_w2_ivreg2_cross_list_dups"###, &probe, &[])
            .with_reference_ssc_packages(["ivreghdfe", "reghdfe", "ftools", "ivreg2", "ranktest"]),
    );
}

/// Records the `r()` scalar / matrix names, `e(version)` / `e(bs_version)`, `e(cmd)`,
/// `c(version)` and the sorted `e()` scalar names.
const BOOTSTRAP_WRITER: &str = r###"capture program drop dmp
program dmp
	args tag
	local rs : r(scalars)
	local rx : r(matrices)
	local es : e(scalars)
	local rs : list sort rs
	local rx : list sort rx
	local es : list sort es
	local ver = e(version)
	local bsv = e(bs_version)
	local cv = c(version)
	tempname o
	file open `o' using "__probe.txt", write text append
	file write `o' "`tag' ; rs=[`rs'] rx=[`rx'] ; version=`ver' bs_version=`bsv' cmd=[`e(cmd)'] cver=`cv' ; es=[`es']" _n
	file close `o'
end
"###;

/// Pre-Review #2 (slot #24, `ivcrc`'s `bootstrap:` under `version 10`): `bootstrap` posts
/// `e(version) = 3` instead of `e(bs_version)` under version control before 11, whether set by
/// `version #:`, a program's `version` statement or a do-file's; `version` is local to the
/// program / do-file that sets it (callees inherit it, `c(version)` comes back on return);
/// `_bs_display` leaves only `r(is_svysum) = 0` (`notable` leaves `r()` alone) and
/// `bootstrap, notable` leaves `r(is_svysum) = 0`, while a table display leaves `r(table)`,
/// `r(level)` and `r(k_eform)`; `_coef_table_header` leaves only `r(is_svysum) = 0`, and
/// `r()` untouched under `quietly`.
#[test]
fn bootstrap_version_and_bs_display_r_match_stata() {
    let probe = format!(
        r###"capture erase __probe.txt
{BOOTSTRAP_WRITER}
capture program drop pv10
program pv10, eclass
	version 10
	quietly bootstrap _b, reps(5): regress y x
	ereturn local cmd "pv10"
	global G_in = c(version)
end
capture program drop pinner
program pinner, eclass
	quietly bootstrap _b, reps(5): regress y x
	ereturn local cmd "pinner"
	global G_inner = c(version)
end
capture program drop pouter
program pouter, eclass
	version 9
	pinner
	global G_outer = c(version)
end
clear
set obs 60
gen x = mod(7*_n, 13)
gen y = x + mod(5*_n, 11)
set seed 1
pv10
dmp "pv10 in=$G_in"
pouter
dmp "pouter inner=$G_inner outer=$G_outer"
do v10.do
dmp "dofile in=$G_do"
run v10.do
dmp "runfile in=$G_do"
foreach v in 9 10 10.1 11 14 {{
	quietly version `v': bootstrap _b, reps(5): regress y x
	dmp "v`v'"
	capture noisily version `v': bootstrap m=r(mean), reps(5) nodots notable: summarize x
	dmp "v`v' notable"
}}
quietly bootstrap _b, reps(5): regress y x
foreach o in "" "noheader" "notable" "noheader notable" "nolegend" {{
	summarize x
	capture noisily _bs_display, `o'
	dmp "bsd [`o'] rc=`=_rc'"
	summarize x
	capture noisily quietly _bs_display, `o'
	dmp "qbsd [`o'] rc=`=_rc'"
}}
foreach o in "notable" "noheader notable" {{
	summarize x
	capture noisily quietly bootstrap _b, reps(5) `o': regress y x
	dmp "qbs [`o'] rc=`=_rc'"
	summarize x
	capture noisily bootstrap _b, reps(5) nodots `o': regress y x
	dmp "bs [`o'] rc=`=_rc'"
}}
summarize x
capture noisily quietly bootstrap _b, reps(5) noheader: regress y x
dmp "qbs [noheader] rc=`=_rc'"
foreach q in "noisily" "quietly" {{
	summarize x
	capture noisily `q' _coef_table_header
	dmp "cth [`q'] rc=`=_rc'"
}}
"###
    );
    run(probe_case(
        r###"gauntlet_w2_bootstrap_version_bs_display_r"###,
        &probe,
        &[(
            "v10.do",
            "version 10\nquietly bootstrap _b, reps(5): regress y x\nglobal G_do = c(version)\n",
        )],
    ));
}

/// Stata's drawing commands (`twoway` and its plottype shorthands, `histogram`, `graph bar`,
/// `graph combine`, `graph use`) clear `r()` first, even when they fail; `graph display` clears
/// it once the graph is found, and `graph save` once the file is written, or as soon as it
/// makes a named graph that is not the current one current (so a later `r(602)` / `r(603)`
/// still leaves `r()` empty; a bad option or a missing graph leaves it alone); `graph dir`
/// leaves only `r(list)` (the graphs in memory, a space, the `.gph` files, each group in byte
/// order); `graph export`, `graph rename`, `graph drop` and `graph close` leave
/// `r()` alone. Only the scalar names and `r(N)` are compared for the drawing commands: Stata
/// also leaves the internal graph-object handles `r(key)` / `r(name)` after some of them
/// (`nodraw`, `saving()`, `graph save`), which differ on every run.
#[test]
fn graph_commands_clear_r_like_stata() {
    run(probe_case(
        r###"gauntlet_w2_graph_r_clearing"###,
        r###"capture erase __probe.txt
capture program drop gw
program gw
	args tag rc
	local rs : r(scalars)
	local rx : r(matrices)
	local rs : list sort rs
	local rx : list sort rx
	local nn = r(N)
	local ll = strlen(`"`r(list)'"')
	tempname o
	file open `o' using "__probe.txt", write text append
	file write `o' "`tag' rc=`rc' ; rs=[`rs'] rx=[`rx'] N=`nn' list=[`r(list)'] len=`ll'" _n
	file close `o'
end
clear
set obs 30
gen x = mod(7*_n, 13)
gen y = x + mod(5*_n, 11)
gen g = mod(_n, 3)
quietly summarize x
capture noisily graph dir
gw "graph dir none" `=_rc'
quietly summarize x
capture noisily twoway scatter y x, name(g1, replace)
gw "twoway scatter" `=_rc'
quietly summarize x
capture noisily scatter y x, name(g2, replace)
gw "scatter" `=_rc'
quietly summarize x
capture noisily line y x, sort name(g3, replace)
gw "line" `=_rc'
quietly summarize x
capture noisily graph twoway (scatter y x) (lfit y x), name(g4, replace)
gw "graph twoway lfit" `=_rc'
quietly summarize x
capture noisily twoway scatter y x, nodraw name(g5, replace)
gw "twoway nodraw" `=_rc'
quietly summarize x
capture noisily twoway scatter y x if g == 1, by(g) name(by1, replace)
gw "twoway by" `=_rc'
quietly summarize x
capture noisily twoway scatter nosuch x
gw "twoway error" `=_rc'
quietly summarize x
capture noisily graph combine g1 g2, name(gc, replace)
gw "graph combine" `=_rc'
quietly summarize x
capture noisily graph combine g1 g2, nodraw name(gc2, replace)
gw "graph combine nodraw" `=_rc'
quietly summarize x
capture noisily graph combine g1 nosuch2
gw "combine error" `=_rc'
quietly summarize x
capture noisily histogram x, name(h1, replace)
gw "histogram" `=_rc'
quietly summarize x
capture noisily graph bar y, over(g) name(b1, replace)
gw "graph bar" `=_rc'
capture noisily graph dir
gw "graph dir memory only" `=_rc'
twoway scatter y x
twoway scatter y x, name(B2, replace)
twoway scatter y x, name(_z, replace)
twoway scatter y x, name(Zed, replace)
quietly summarize x
capture noisily graph display g1
gw "graph display" `=_rc'
quietly summarize x
capture noisily graph display nosuch
gw "graph display error" `=_rc'
quietly summarize x
capture noisily graph export "e1.svg", replace
gw "graph export" `=_rc'
quietly summarize x
capture noisily graph export "e2.svg", name(nosuch) replace
gw "graph export error" `=_rc'
quietly summarize x
capture noisily graph save "s1.gph", replace
gw "graph save" `=_rc'
quietly summarize x
capture noisily graph save g2 "s2.gph", replace
gw "graph save name" `=_rc'
graph save B2 "Bfile.gph", replace
quietly summarize x
capture noisily graph save g2 "s2.gph"
gw "graph save exists" `=_rc'
quietly summarize x
capture noisily graph save nosuch "s3.gph", replace
gw "graph save error" `=_rc'
quietly summarize x
capture noisily graph use "s1.gph", name(u1, replace)
gw "graph use" `=_rc'
quietly summarize x
capture noisily graph use "nosuch.gph"
gw "graph use error" `=_rc'
quietly summarize x
capture noisily graph rename g5 g5b, replace
gw "graph rename" `=_rc'
quietly summarize x
capture noisily graph drop g5b
gw "graph drop" `=_rc'
quietly summarize x
capture noisily graph dir
gw "graph dir" `=_rc'
quietly summarize x
capture noisily graph close _all
gw "graph close" `=_rc'
quietly summarize x
capture noisily graph drop _all
gw "graph drop all" `=_rc'
quietly summarize x
capture noisily graph dir
gw "graph dir empty" `=_rc'
twoway scatter y x, name(h1, replace)
twoway line y x, sort name(h2, replace)
quietly summarize x
capture noisily graph save h2 "a.gph"
gw "save current new" `=_rc'
quietly summarize x
capture noisily graph save h2 "a.gph"
gw "save current exists" `=_rc'
quietly summarize x
capture noisily graph save h1 "a.gph"
gw "save other exists" `=_rc'
quietly summarize x
capture noisily graph save h1 "a.gph"
gw "save now current exists" `=_rc'
quietly summarize x
capture noisily graph save "a.gph"
gw "save unnamed exists" `=_rc'
quietly summarize x
capture noisily graph save h2 "a.gph", bogus
gw "save other bad option" `=_rc'
quietly summarize x
capture noisily graph save h2 "a.gph"
gw "save other exists after bad option" `=_rc'
quietly summarize x
capture noisily graph save h1 "nodir/a.gph"
gw "save other bad directory" `=_rc'
quietly summarize x
capture noisily graph save h1 "a.gph"
gw "save now current exists 2" `=_rc'
quietly summarize x
capture noisily graph display
gw "display current" `=_rc'
"###,
        &[],
    ));
}

#[test]
fn tab_new_clears_r_while_layout_methods_preserve_r() {
    run(probe_case(
        "gauntlet_w2_tab_new_clears_r",
        r###"capture erase __probe.txt
capture program drop snap_r
program define snap_r
    args label
    local rs : r(scalars)
    local rm : r(macros)
    local rs : list sort rs
    local rm : list sort rm
    local has_n = ("`r(N)'" != "")
    tempname o
    file open `o' using "__probe.txt", write text append
    file write `o' "`label':rs=[`rs']:rm=[`rm']:has_n=`has_n'" _n
    file close `o'
end
clear
set obs 10
generate x = _n

quietly summarize x
snap_r "before"
tempname t
.`t' = ._tab.new, col(2)
snap_r "after_new"

quietly summarize x
.`t'.width 10 10
snap_r "after_width"

quietly summarize x
.`t'.sep, top
snap_r "after_sep"

quietly summarize x
.`t'.titles "a" "b"
snap_r "after_titles"

quietly summarize x
.`t'.row "x" 1.0
snap_r "after_row"
"###,
        &[],
    ));
}

// ---------------------------------------------------------------------------------------------
// Adversarial Review #2 (kernel P1 #3, #4, #5, #6)
// ---------------------------------------------------------------------------------------------

/// Native `ivreg2` / `ivreghdfe` find within- and cross-list duplicates on the canonical
/// name: `c.d`, `c.(d)` and the abbreviation `dl` are the variables they name, `c.(d w)` is
/// `d w`, an omitted `o.d` / `co.d` is no duplicate, and an interaction (`c.w##c.w`,
/// `d##c.w`, `id##c.w`) keeps a main effect dropped from its list. Covers `_b` / `_se`, the
/// `e(dups)` order, the typed / `0` / `1` lists, `e(collin)` / `e(ecollin)` and the
/// `e(*_ct)` counts, factor terms that are no duplicates (`i.id`, `2.id`, `2b.id`), time-series
/// terms (`c.L.d`, `cL.d`) and `ivreghdfe ..., absorb()`.
#[test]
fn ivreg2_canonical_duplicates_match_stata() {
    let probe = format!(
        r###"capture erase __probe.txt
{IVREG2_WRITER}
clear
set obs 48
gen id = ceil(_n/6)
gen z = mod(5*_n,11)
gen q = mod(3*_n,7)
gen u = mod(13*_n,17)
gen w = mod(7*_n,13) + sin(_n)
gen d = z + u
gen dlong = d
gen e2 = q + mod(_n, 5) + cos(_n)
gen r = mod(11*_n, 19)
gen y = d + 2*u + q + 0.5*w + e2
local i 0
foreach cmd in "y w (d = z q c.d)" "y c.w (d = z q w)" "y w c.d (d = z q)" "y w (c.d = z q d)" "y w (d = z q c.z)" "y c.w w (d = z q)" "y w (d c.d = z q r)" "y w (d = z q c.w)" "y w (c.d = z q)" "y c.w (c.d = c.z c.q)" "y w (d = z q c.(d w))" "y w (d = z q dl)" "y w (dl = z q d)" "y w (d = z c.q q)" "y w (d = z q co.d)" "y w (d = z q o.d)" "y w (e2 d = z q r c.e2)" "y c.w##c.w (d = z q)" "y w (d = z q d##c.w)" "y w (d = z q L0.d)" "y w (d = z q 1.d)" {{
    local ++i
    capture ivreg2 `cmd', small
    ivw "a`i' `cmd'" `=_rc'
}}
local i 0
foreach cmd in "y w c.w##c.w (d = z q)" "y c.w##c.w w (d = z q)" "y w (d = z q i.id)" "y w (d = z q i.id i.id)" "y w (d = z q 2.id)" "y w (d = z q i.id c.d)" "y w (d = z q id##c.w)" "y c.(w d) (d = z q)" "y w (d = z q c.L.d)" "y w (d = z q cL.d)" "y w (d = z q L.c.d)" "y w (d = z c.q c.q)" "y w (d d = z q c.d)" "y w c.w (c.d d = z q c.z)" "y w (d = z q 2.id 2.id)" "y w (d = z q i.id##c.w i.id)" "y w (d = z q 2.id i.id)" "y w i.id (d = z q)" "y w 2.id 2.id (d = z q)" "y w (d = z q 2b.id)" "y w (d = z q i.(id))" "y w c.(w) (d = z q)" "y w (d = z q c.(z q))" "y w (c.(d) = z q)" "y w (d = z q c.w#c.w c.w#c.w)" {{
    local ++i
    capture ivreg2 `cmd', small
    ivw "b`i' `cmd'" `=_rc'
}}
capture ivreg2 y w (d = z q c.d), robust
ivw rob1 `=_rc'
capture ivreghdfe y w (d = z q c.d), absorb(id)
ivw hd1 `=_rc'
capture ivreghdfe y w c.d (d = z q), absorb(id)
ivw hd2 `=_rc'
gen t = _n
tsset t
capture ivreg2 y w (d = z q c.L.d), small
ivw ts1 `=_rc'
capture ivreg2 y w (d = z q L.d c.L.d), small
ivw ts2 `=_rc'
capture ivreg2 y w (d = z q cL.d L.d), small
ivw ts3 `=_rc'
"###
    );
    run(
        probe_case(r###"gauntlet_w2_ivreg2_canonical_dups"###, &probe, &[])
            .with_reference_ssc_packages(["ivreghdfe", "reghdfe", "ftools", "ivreg2", "ranktest"]),
    );
}

/// `xtivreg2` accepts no factor-variable operator (the SSC ado's own rule): `c.` / `co.` /
/// `cL.` / a level `2.id` / `2b.id` / `c.w#c.d` / `c.w##c.w` are r(198), `i.` / `o.` / `ib2.` /
/// `bn.` / a bare `#` r(101), an unknown variable behind any operator r(111) first; a
/// time-series operator without a time variable is r(111). Abbreviations are canonicalized
/// before the duplicate check (`dl` is `dlong`). A fit that drops nothing is compared on its
/// stripe, `_b` and `_se` only: with the staged ivreg2 04.1.12 the reference sets the `0` / `1`
/// lists after every fit, which Rustata (like the recorded Stata of
/// `gauntlet_w2_native_community`) sets only after a drop.
#[test]
fn xtivreg2_operators_and_abbreviations_match_stata() {
    let probe = format!(
        r###"capture erase __probe.txt
* Both engines run this line; `adopath +` appends after PLUS so only reference Stata (which has no
* xtivreg2 in PLUS) loads the staged xtivreg2.ado while Rustata exercises its native xtivreg2.
quietly adopath + "`c(pwd)'/zzado"
{XTIVREG2_WRITER}
clear
set obs 48
gen id = ceil(_n/6)
gen t = mod(_n-1,6)+1
gen z = mod(5*_n,11)
gen q = mod(3*_n,7)
gen u = mod(13*_n,17)
gen w = mod(7*_n,13) + sin(_n)
gen d = z + u
gen dlong = d + mod(_n,2)
gen e2 = q + mod(_n, 5) + cos(_n)
gen r = mod(11*_n, 19)
gen y = d + 2*u + q + 0.5*w + e2
xtset id
local i 0
foreach cmd in "y (d = z q c.d)" "y w (d = z q c.d)" "y c.w (d = z q w)" "y w c.d (d = z q)" "y w (c.d = z q d)" "y w (d = z q c.z)" "y w (c.d = z q)" "y w (d = z q o.d)" "y w (d = z q i.id)" "y c.(w) (d = z q)" "y w (d = z q L.d)" "y w (d = z q 2.id)" "y w (d = z q dl dlong)" "y w (d dl = z q r dlong)" {{
    local ++i
    capture xtivreg2 `cmd', fe small
    ivw "x`i' `cmd'" `=_rc'
}}
foreach cmd in "y w (d = z q dl)" "y w (dl = z q d)" {{
    capture xtivreg2 `cmd', fe small
    ivw "s `cmd'" `=_rc' short
}}
xtset id t
local i 0
foreach cmd in "y w (d = z q ib2.id)" "y w (d = z q io.d)" "y w (d = z q co.d)" "y w (d = z q cL.d)" "y w (d = z q L.c.d)" "y w (d = z q w#d)" "y w (d = z q c.w#c.d)" "y w (d = z q 2b.id)" "y w (d = z q bn.id)" "y w (d = z q c.nosuch)" "y w (d = z q i.nosuch)" "y i.w (d = z c.q)" "y c.w (d = z i.q)" "y w (i.d = z q)" "y w (c.d = z i.q)" "y w (d = z q 2.d)" "y w (d = z q cD.d)" "y w (d = z q id#id)" "y c.w##c.w (d = z q)" "c.y w (d = z q)" "i.y w (d = z q)" "y w (d = z q o(1).id)" {{
    local ++i
    capture xtivreg2 `cmd', fe small
    ivw "y`i' `cmd'" `=_rc'
}}
"###
    );
    let mut case = probe_case(r###"gauntlet_w2_xtivreg2_operators"###, &probe, &[])
        .with_reference_ssc_packages(["ivreg2", "ranktest"]);
    if let Some(bytes) = pinned_xtivreg2_ado() {
        case = case.with_input_file(XTIVREG2_STAGE, bytes).with_pinned_community_ado(
            XTIVREG2_STAGE,
            XTIVREG2_ADO_SHA256,
            "AIE-106 Wave 2-Final Review #2: unmodified SSC xtivreg2.ado 01.0.17 from the AIE-82 \
             isolated ado tree, for the reference Stata only (Rustata's xtivreg2 is native); \
             never committed",
        );
    }
    run(case);
}

/// `testparm` expands `g##h` to both main effects and the interaction (11 df; `equal`
/// 10), `g#h` / `g##c.x` / `c.x##g` likewise, and takes the base of `ib(2).g`, `ib(first)`,
/// `ib(last)`, `ib(freq)`, `ib(#k)`, `b2.g`, `1b.g#h` and `i(1 2).g` from the term (no
/// coefficient of the fitted base level is tested); a fully explicit level list beside an
/// every-level term of the same factors narrows it (`i.g 1.g` is `1.g`). Covers `rc`,
/// `r(df)`, `r(df_r)`, `r(F)`, `r(p)` and `r(drop)` for each, and the r(198) / r(111) /
/// r(101) forms (`ib()`, `ib(a)`, `g##`, `##h`, `g###h`, `I.g`, `ib(2)o.g`, ...).
#[test]
fn testparm_interactions_and_bases_match_stata() {
    run(probe_case(
        r###"gauntlet_w2_testparm_interactions_bases"###,
        r###"capture erase __probe.txt
capture program drop rw
program rw
	args tag rc
	tempname o
	file open `o' using "__probe.txt", write text append
	if `rc' == 0 {
		file write `o' "`tag' rc 0 F " %18.12g (r(F)) " p " %18.12g (r(p)) " df " (r(df)) " df_r " (r(df_r)) " drop " (r(drop)) _n
	}
	else {
		file write `o' "`tag' rc `rc'" _n
	}
	file close `o'
end
clear
set obs 60
gen g = mod(_n,4)
gen h = mod(_n,3)
gen k = mod(_n,2)
gen x = cos(_n)
gen y = g + sin(_n)
gen y2 = y + x*g + h + sin(_n*5) + 0.3*g*h
regress y2 i.g##i.h
foreach t in g##h g#h i.g##i.h i.g#i.h g##i.h i.g##h "g##h, equal" "g#h, equal" "i.g##i.h, equal" h##g "g##h g" "g h" "i.g i.h" g##1.h 1.g##h "g##h##k" "g##k" ib1.g##h "(g h)##k" "c.g##h" "g##c.h" {
	cap testparm `t'
	rw "a `t'" `=_rc'
}
foreach t in "ib(2).g##h" "b(1).g##i.h" "ib(freq).g#h" "ib(2).g#ib(2).h" "bn.g##h" "ib(2).g, equal" "g##h, equal df(10)" "i(1 2).g##h" "1b.g##h" "g##ib(last).h" "g ## h" "g##" "##h" "g###h" {
	cap testparm `t'
	rw "e `t'" `=_rc'
}
foreach t in 1b.g#h 1b.g#i.h 0b.g#1.h 2b.g#1.h 1b.g##1.h b1.g#h ib1.g#h 1b.g 2b.g 1bn.g#h i2b.g#h 2b.g##h 1b.g#1b.h 1b.g#2b.h i.g#1b.h 2b.g#c.x i2.g#h 2i.g#h o2.g#h {
	cap testparm `t'
	rw "f `t'" `=_rc'
}
foreach t in "i.g 1.g#1.h" "i.g#i.h 1.g#1.h" "ib(2).g 1.g#1.h" "ib(2).g#h 1.g" "i.g 1.g" "i.h 1.g" {
	cap testparm `t'
	rw "m `t'" `=_rc'
}
regress y2 i.g##c.x
foreach t in g##c.x c.x##g i.g##c.x c.x##i.g "g##c.x, equal" g#c.x c.x#g "c.x##g, equal" g##x x##g g {
	cap testparm `t'
	rw "b `t'" `=_rc'
}
regress y i.g
foreach t in ib(2).g ib2.g ib(first).g ib(last).g ib(freq).g ibn.g b2.g "i(1 2).g" "i(1/2).g" o.g b(2).g ib(#2).g ib(#1).g ib(9).g ib(none).g "i(1 2).g, equal" "ib(2).g, equal" i(2).g i(9).g io.g ib.g i0.g "ib(2).g 1.g" bn.g 2bn.g {
	cap testparm `t'
	rw "c `t'" `=_rc'
}
foreach t in i1.g i2.g i3.g io.g oi.g ib.g b.g bn.g nb.g ib02.g i2b.g 2i.g i2o.g o2.g ibn2.g ib2n.g "ib(2)" "ib(2).(g)" "b(2).(g h)" "ib(#3).g" "ib(-1).g" "ib(1.5).g" "ib(a).g" "ib().g" "i().g" "i(a).g" "ib(2 3).g" "ib(first)" "I.g" "IB(2).g" "B(2).g" "Ib(First).g" "i(1 2)b.g" "ib(2)o.g" "oib(2).g" {
	cap testparm `t'
	rw "o `t'" `=_rc'
}
foreach t in "i.g 1.g" "1.g i.g" "ib(2).g 1.g" "ib(3).g 1.g" "1.g ib(2).g" "i.g 2.g 3.g" "i(1 2).g 3.g" "ib(first).g 2.g" "bn.g 1.g" "1b.g 2.g" "ib2.g 1.g" "b3.g 1.g" "ibn.g 2.g" "i.g i(1 2).g" "i(2 3).g i.g" "ib(2).g i.g" "i.g ib(2).g" "ib(2).g 2.g" "ib(2).g 3.g" "ib(2).g 0.g" "i.g 0.g" "ib(2).g 1.g, equal" "1.g ib(3).g 2.g" {
	cap testparm `t'
	rw "n `t'" `=_rc'
}
regress y ib2.g
foreach t in ib(2).g i.g ib(first).g b(1).g 2.g 2b.g "i(1 2).g" {
	cap testparm `t'
	rw "d `t'" `=_rc'
}
"###,
        &[],
    ));
}

/// `use ... if ... in` tests each observation of the file's `in` range, in order, as the
/// next observation of the data kept so far: `_n` is one more than the number kept and `_N` the
/// file's count (`if _n <= 3 in 6/15` keeps 6-8, `if _n > 3` nothing, `if id == _n + 5 in 6/15`
/// all ten, `if _N >= 5 in 6/15` all ten), and `x[k]` reads the `k`th kept observation
/// (`if s[1] == 101 in 6/15` keeps nothing). The compact `if(...)` opens the condition anywhere
/// a qualifier may stand (`use id if(id>5) using f`, `use if(id>5) using f`, `use f in 6/15
/// if(id>5)`); `in(6/8)` is an invalid range, r(198).
// Good test, 2026-12-23: a parsing change made `use f if (x>2)in 1/4` return r(133) where Stata
// gives r(198).
#[test]
fn use_if_sequential_observation_numbers_match_stata() {
    run(probe_scalars_case(
        r###"gauntlet_w2_use_if_sequential"###,
        1,
        &with_writers(
            r###"capture erase __probe.txt
@USE_IF_WRITER@
clear
set obs 30
gen id = _n
gen s = 100 + _n
save sample, replace
scalar cutoff = 3
local i 0
foreach q in "if _n<=3 in 6/15" "if _n<=cutoff in 6/15" "if _n>3" "if _n>3 in 6/15" "if mod(id,2)==0 & _n<=3 in 5/20" "if id > _N/2 in 1/30" "if id > _N/2 in 11/30" "if id > _N/2" "if _N==30" "if _N==10 in 6/15" "if _N>=5 in 6/15" "if _n==_N in 6/15" "if _n==_N" "if _n==1 in 6/15" "if _n==2" "if id==_n in 6/15" "if id==_n+5 in 6/15" "if s[_n]>110" "if s[1]==101 in 6/15" "if s[_n-1]>105 in 6/15" "if mod(_n,2)==0 in 6/15" "if _n<=3 | id>28" "if id>=10 & _n<=2" "if(id>5)" "if(id>5) in 6/15" "in 6/15 if(id>5)" "if(_n<=2) in 6/15" "in 6/8" "in 28/l" "if id==3 in 1/2" {
	local ++i
	clear
	capture use sample `q', clear
	uw "u`i' `q'" `=_rc'
}
clear
capture use id if(id>5) using sample, clear
uw v1 `=_rc'
clear
capture use if(id>5) using sample, clear
uw v2 `=_rc'
clear
capture use id if(id>5) in 6/15 using sample, clear
uw v3 `=_rc'
clear
capture use id if _n<=3 in 6/15 using sample, clear
uw v4 `=_rc'
clear
capture use id using sample if _n<=3 in 6/15, clear
uw v5 `=_rc'
clear
capture use id using sample if(id<4), clear
uw v6 `=_rc'
clear
capture use id in(6/8) using sample, clear
uw v7 `=_rc'
clear
capture use sample in(6/8), clear
uw v8 `=_rc'
clear
capture use sample if(id>27)in 1/29, clear
uw v10 `=_rc'
clear
capture use sample if(id>27)&(id<30), clear
uw v11 `=_rc'
clear
capture use sample if (id>27), clear
uw v12 `=_rc'
clear
capture use sample if _n==_N in 6/15, clear
uw v15 `=_rc'
"###,
        ),
        &[],
    ));
}

/// `graph dir [pattern] [, memory gph detail]` filters both groups by one case-sensitive
/// `*` / `?` pattern (a file's name includes `.gph`): `graph dir a*, memory` leaves
/// `r(list) = "aa ab2 "`, `graph dir review*` `" review_g.gph"`; `memory` / `gph` keep one group
/// (both: all), `detail` changes nothing, each abbreviable to one letter; a second pattern is
/// r(101), an unknown or repeated option or an option argument r(198), and `r()` is cleared even
/// then.
#[test]
fn graph_dir_pattern_and_options_match_stata() {
    run(probe_case(
        r###"gauntlet_w2_graph_dir_filters"###,
        r###"capture erase __probe.txt
capture program drop gw
program gw
	args tag rc
	local l `"`r(list)'"'
	local m : r(macros)
	local s : r(scalars)
	local n `"`r(N)'"'
	tempname o
	file open `o' using "__probe.txt", write text append
	file write `o' `"`tag' rc `rc' list [`l'] macros [`m'] scalars [`s'] N [`n']"' _n
	file close `o'
end
clear
set obs 5
gen x = _n
gen y = x^2
twoway scatter y x, name(aa)
twoway scatter y x, name(bb)
twoway scatter y x, name(ab2)
twoway scatter y x
graph save review_g, replace
graph save aa ab.gph, replace
graph save bb zz.gph, replace
quietly summarize x
capture graph dir
gw g0 `=_rc'
quietly summarize x
capture graph dir "a*"
gw gq `=_rc'
quietly summarize x
capture gr dir a*
gw gr `=_rc'
local i 0
foreach q in "a*" "review*" "*.gph" ", memory" "a*, memory" "a* b*" ", bogus" ", gph" ", detail" "a*, gph" "aa" "ab" "Graph" "*" ", memory gph" "zzz*" "?b" "a*, mem" "*, memory" "A*" "ab.gph" "z*" "review_g" ", mem detail" "a* review*" "a*,memory" ", gph memory" "a*, detail" "*b*" "ab*" "a?" "a*, memory memory" "(a*)" ", m" ", me" ", memo" ", g" ", gp" ", d" ", de" ", det" ", deta" ", memory detail gph" ", gph gph" ", detail detail" "ab.*" "*.txt" "__probe*" "*.GPH" ", memory()" ", gph(x)" "a*, memory bogus" "a* ," ", memories" "*a" "a**" "[a]*" " , memory" {
	local ++i
	quietly summarize x
	capture graph dir `q'
	gw "g`i' `q'" `=_rc'
}
graph drop _all
quietly summarize x
capture graph dir
gw h0 `=_rc'
local i 0
foreach q in ", memory" "a*" {
	local ++i
	quietly summarize x
	capture graph dir `q'
	gw "h`i' `q'" `=_rc'
}
erase review_g.gph
erase ab.gph
erase zz.gph
quietly summarize x
capture graph dir
gw k0 `=_rc'
twoway scatter y x, name(only1)
quietly summarize x
capture graph dir
gw kn `=_rc'
local i 0
foreach q in ", memory" ", gph" "q*" {
	local ++i
	quietly summarize x
	capture graph dir `q'
	gw "k`i' `q'" `=_rc'
}
"###,
        &[],
    ));
}

// ---------------------------------------------------------------------------------------------
// Adversarial Review #3 (kernel P1 #1, #2, #3, #4)
// ---------------------------------------------------------------------------------------------

/// Native `ivreg2` keeps the omission mark of `o.u` / `co.u` / `oc.u` through the
/// Duplicate canonicalization: an omitted regressor or instrument is no column of the
/// model (`ivreg2 y w (d = z q o.u), small` is `ivreg2 y w (d = z q), small` with `o.u` in the
/// instrument stripe, not `u` instrumenting `d`), the first plain occurrence of a name decides
/// whether it is omitted across the lists (`(d = z q o.u u)` omits it, `(d = z q u o.u)` does
/// not, `e(dups)` names it `o.u`), and an interaction keeps its own components (`o.u#c.r` is
/// `c.u#c.r`, `io.u#c.r` r(198), `i.id#c.u` beside `o.u` keeps every cell). `c.d` / `c.(d w)`
/// stay duplicates of `d` / `w`. Covers `_b` / `_se`, the `e(dups)` order, the typed / `0` /
/// `1` lists, `e(collin)` / `e(ecollin)`, the `e(*_ct)` counts, `robust`, the large-sample
/// fit and `ivreghdfe ..., absorb()`.
#[test]
fn ivreg2_omitted_terms_match_stata() {
    let probe = format!(
        r###"capture erase __probe.txt
{IVREG2_WRITER}
{IVREG2_DATA}
local i 0
foreach cmd in "y w (d = z q o.u)" "y w (d = z q co.u)" "y w (d = z q)" "y w (d = z q u)" "y o.w (d = z q)" "y w o.u (d = z q)" "y w (d = z q o.w)" "y w (d = o.z q u)" "y w (d = z q o.z)" "y w (d = z q o.u u)" "y w (d = z q u o.u)" "y w u (d = z q o.u)" "y w o.u (d = z q u)" "y w (d = z q c.d)" "y w (d = z q c.(d w))" "y w (d = z q o.d)" "y w (d = z q co.d)" "y o.w (d = z q w)" "y w (d = z q o.u r)" "y o.w w (d = z q)" "y w o.w (d = z q)" "y w (d = z q o.u c.u)" "y w (d = z q o.u o.u)" "y w (d = z q c.u o.u)" "y w (d = z q co.u u)" "y w (o.d = z q)" "y w (d o.u = z q r)" "y w (d = z q o.r o.u)" "y w (d = z o.q)" "y w c.d (d = z q o.u)" "y w (d = z q i.id o.u)" "y w (d = z q o.u i.id)" "y w (d = z q o.(u r))" "y w (d = z q o.L0.u)" "y w (d = z q oc.u)" "y o.u w (d = z q u)" "y w (d = z q r co.u)" {{
    local ++i
    capture ivreg2 `cmd', small
    ivw "a`i' `cmd'" `=_rc'
}}
local i 0
foreach cmd in "y w (d = z q o.u i.id#c.u)" "y w (d = z q i.id#c.u o.u)" "y w o.u i.id#c.u (d = z q)" "y w i.id#c.u o.u (d = z q)" "y w (d = z q o.u#c.r)" "y w (d = z q c.r#o.u)" "y w (d = z q o.u##c.r)" "y w (d = z q io.u#c.r)" "y w (d = z q O.u#c.r)" "y w o.u#c.r (d = z q)" "y w (d = z q o.u c.u#c.r)" "y w (d = z q o.u i.id##c.u)" "y w (d = z q i.id##c.u) o.u" "y w o.u (d = z q i.id##c.u)" "y w (o.u = z q i.id#c.u)" {{
    local ++i
    capture ivreg2 `cmd', small
    ivw "c`i' `cmd'" `=_rc'
}}
capture ivreg2 y w (d = z q o.u), robust
ivw rob1 `=_rc'
capture ivreg2 y w (d = z q o.u)
ivw nos1 `=_rc'
capture ivreghdfe y w (d = z q o.u), absorb(id)
ivw hd1 `=_rc'
capture ivreghdfe y w (d = z q co.u u), absorb(id)
ivw hd2 `=_rc'
"###
    );
    run(
        probe_case(r###"gauntlet_w2_ivreg2_omitted_terms"###, &probe, &[])
            .with_reference_ssc_packages(["ivreghdfe", "reghdfe", "ftools", "ivreg2", "ranktest"]),
    );
}

/// `testparm` merges a factor listed at explicit levels and at every level exactly as
/// Stata does (see `merge_testparm_terms`): `regress y i.g` then `testparm ib(last).g 1.g` is
/// `testparm 1.g` (1 df, it was 2), a named base adds no level (`ib(first)`, `ib(freq)`,
/// `ib(#k)`, `ibn`), a numeric base adds its own (`ib(2).g 1.g`, `b3.g 1.g`, `0b.g 1.g`) unless
/// the factor's first mention is an interaction (`i.g#i.h ib(2).g 1.g`), an explicit level that
/// is the numeric base restricts nothing (`ib(2).g 2.g`), two different base operators for one
/// factor are r(198), and an interaction narrows to the explicit levels of its only factor
/// listed with some (`i.g##i.h 1.g`, `i.g#i.h 1.g 1.k`; not `i.g#i.h 1.g 1.h`, not with a
/// numeric base, never with a continuous component). `g##h` (11 df), `g##h, equal` (10 df) and
/// `ib(2).g` (3 df) are unchanged. Covers `rc`, `r(df)`, `r(df_r)`, `r(F)`, `r(p)`, `r(drop)`
/// under the fitted bases `i.g`, `ib2.g` and `ib(last).g`, with `equal` (r(111) before r(102)).
#[test]
fn testparm_explicit_levels_beside_bases_match_stata() {
    run(probe_case(
        r###"gauntlet_w2_testparm_level_base_merges"###,
        &with_writers(
            r###"capture erase __probe.txt
@TESTPARM_WRITER@
clear
set obs 120
gen g = mod(_n,4)
replace g = 2 if inlist(_n, 1, 5, 9, 13, 17, 21)
gen h = mod(_n,3)
gen x = cos(_n)
gen y = g + sin(_n) + 0.4*(g==3)
gen k = mod(_n,5)>2
local T1 `""ib(last).g" "ib(last).g 1.g" "1.g ib(last).g" "ib(first).g 1.g" "ib(2).g" "ib(2).g 1.g" "ib2.g 1.g" "b3.g 1.g" "ib(freq).g" "ib(freq).g 1.g" "ib(last).g 2.g, equal" "ib(last).g 2.g" "ib(last).g 3.g" "ib(last).g 0.g" "ib(first).g 0.g" "ib(first).g 2.g" "i.g 1.g" "i.g 2.g" "i.g 0.g" "ib(#1).g 1.g" "ib(#2).g 1.g" "ib(#3).g 1.g" "ib(#4).g 1.g" "ib(none).g 1.g" "bn.g 1.g" "ibn.g 1.g""'
local T2 `""b(last).g 1.g" "b(first).g 2.g" "b(freq).g 1.g" "ib(last).g i(1 2).g" "i(1 2).g ib(last).g" "ib(last).g ib(2).g 1.g" "1.g ib(last).g 2.g" "3b.g 1.g" "0b.g 1.g" "ib0.g 1.g" "ib(0).g 1.g" "ib3.g 1.g" "ib(3).g 1.g" "2b.g 1.g" "ib(last).g 1.g, equal" "ib(first).g 1.g 2.g" "ib(last).g ib(first).g 1.g" "1.g 2.g ib(freq).g" "i.g ib(2).g 1.g" "ib(2).g i.g 1.g" "ib(LAST).g 1.g" "IB(last).g 1.g" "ib(last).g 1.g 1.g" "ib(#9).g 1.g" "ib(9).g 1.g""'
foreach m in "i.g" "ib2.g" "ib(last).g" {
	quietly regress y `m'
	foreach t of local T1 {
		cap testparm `t'
		rw "[`m'] `t'" `=_rc'
	}
	foreach t of local T2 {
		cap testparm `t'
		rw "[`m'] `t'" `=_rc'
	}
}
quietly regress y i.g
foreach t in "ib(last).g ib(2).g" "ib(2).g ib(3).g" "ib(2).g 1b.g" "1b.g 2b.g" "ib(first).g 0b.g 1.g" "ib(2).g ib(2).g 1.g" "ib(last).g b(last).g 1.g" "ib(2).g b2.g" "ib(2).g 2b.g 1.g" "ib(#2).g ib(2).g" "ib(freq).g ib(2).g" "ibn.g ib(2).g" "bn.g ib(2).g" "ib(none).g ib(2).g" "ib(none).g ibn.g" "ib(last).g ib(last).g" "ib(#1).g ib(#2).g" "ib(first).g ib(#1).g" "ib(last).g 3b.g" "i.g ib(last).g ib(first).g" "ib(2).g i.g ib(3).g" "i(1 2).g ib(2).g ib(3).g" "ib(last).g 1b.g 2.g" "ib(first).g ib(first).g 1.g" "ib(2).g b(2).g" "ib(2).g ib02.g" "ib(first).g i(1 2).g" "ib(first).g i(2 3).g" "ib(last).g i(2 3).g" "ib(freq).g i(1 3).g" "ib(last).g i(0 3).g" "ib(first).g i(0 3).g" "ib(2).g i(1 3).g" "ib(2).g i(2 3).g" "ib(2).g 2.g 3.g" "ib(2).g 2.g, equal" "ib(2).g 2.g 3.g, equal" "ib(last).g 1.g 2.g, equal" "ib(#3).g i(1 2).g" "ib(none).g i(1 2).g" "ib(last).g 1.g 3.g" "ib(first).g 0.g 2.g" "ib(1).g i(1 2).g" "1b.g i(1 2).g" "2b.g 1.g 3.g" {
	cap testparm `t'
	rw "[c] `t'" `=_rc'
}
gen y3 = y + x*g + h + sin(_n*5) + 0.3*g*h
quietly regress y3 i.g##i.h
foreach t in "ib(last).g##i.h" "ib(last).g##i.h 1.g" "ib(2).g##i.h 1.g" "ib(last).g#i.h" "ib(last).g#i.h 1.g#1.h" "g##h" "g##h, equal" "ib(2).g" "ib(last).g 1.g" "ib(last).g##ib(last).h" "i.g##ib(last).h 1.h" "ib(first).g##i.h 2.g" "ib(last).g##i.h 1.g, equal" "ib(last).g 1.g#1.h" "ib(last).g#ib(last).h 1.g#1.h" "ib(3).g#i.h 1.g#1.h" "ib(freq).g##i.h 1.g" "1.g i.h 1.g#i.h" "i.g i.h" "ib(last).g#i.h 1.g" "ib(last).g#h 1.g" "i.g#ib(last).h 1.h" "ib(freq).g#i.h 1.g" "i.g 1.h i.g#1.h" "2.g i.h 2.g#i.h" "ib(first).g#i.h 2.g" "i.g##i.h 1.g" "i.g#i.h 1.g" "g##h 1.g" "ib(1).g##i.h 1.g" "ib(3).g##i.h 1.g" "1.g 2.g i.h i.g#i.h" "ib(last).g##i.h 1.g 2.g" "ib(last).g##i.h i(1 2).g" "ib(last).g##ib(last).h 1.g 1.h" "i.g##i.h 1.g 1.h" "1.g##i.h" "ib(last).g##i.h 1.h" "ib(2).g##i.h 1.h" "ib(2).g##i.h 2.g" "ib(2).g##i.h 3.g" "i.g#i.h 1.g 2.g" "ib(2).g#i.h 1.g" "ib(2).g#i.h 1.h" "i.g##i.h i(1 2).g" "ib(2).g##i.h i(1 3).g" "1.g ib(last).g##i.h" "ib(last).g i.g#i.h 1.g" "i.g#i.h ib(last).g 1.g" "i.g##i.h ib(last).g 1.g" "ib(2).g i.g#i.h 1.g" "ib(2).g#i.h ib(3).g" "ib(2).g##i.h ib(3).g" "ib(last).g#1.h 1.g" "ib(last).g##1.h 1.g" "i.g##i.h ib(2).g 1.g" "ib(none).g##i.h 1.g" "ibn.g##i.h 1.g" "i.g 1.g#1.h" "ib(2).g 1.g#1.h" "i.h 1.g" "i.g#i.h 1.g#1.h" "ib(2).g#h 1.g" "i.g##i.h 1.h" "i.g#i.h 1.h" "i.g##i.h 1.g 2.h" "i.g#i.h 1.g 1.h" "i.g##i.h 1.g#1.h" "i.g##i.h 1.g 1.g#1.h" "1b.g##h 2.g" "i.g##i.h i(1 2).h" "i.g##i.h 1.g i(1 2).h" {
	cap testparm `t'
	rw "[gh] `t'" `=_rc'
}
gen y2 = y + x*g + h + sin(_n*5) + 0.3*g*h + 0.5*k*g + cos(7*_n)*k
quietly regress y2 i.g##i.h i.g##i.k
foreach t in "i.g#i.h 1.g 1.k" "i.g#i.h 1.g i.k" "i.g#i.h 1.g ib(1).k" "i.g#i.h 1.g ib(0).k" "i.g#i.h 1.g ib(last).k" "i.g#i.h 1.g b1.k" "i.g#i.h ib(2).g 1.g" "i.g#i.h 1.g ib(2).h" "i.g#i.h ib(last).h 1.g" "i.g#i.h 1.g 2.g 1.k" "i.g#i.h i.k#i.g 1.g" "i.g#i.k i.g#i.h 1.g" "ib(3).g#i.h 1.g" "i.g#ib(1).h 1.g" "i.g#ib(last).h 1.g" "i.g#i.h 1.g ib(#1).k" "i.g#i.h 1.g ib(none).k" "i.g#i.h 2b.g 1.g" "i.g#i.h 1.g 1.g#1.k" "i.g#i.h i.g#i.k 1.g 1.k" "i.g#i.h 1.g 0b.k" "i.g#i.h 1.g 1b.k" "i.g#i.k 1.g 1.h" "i.g#i.k 1.g i(1 2).h" "i.g#i.h 1.g ib(1).h" "i.g#i.h 1.g ib(last).g" "i.g#i.h 1.g ib(0).g" "i.g#i.h 1.g ib(1).g" "i.g#i.h 1.g 1b.g" "i.g#i.h 1.g ib(first).h" "i.g#i.k ib(2).h 1.g" "ib(2).g i.g#i.h 1.g" "i.g ib(2).g 1.g" "ib(2).g 1.g" "ib(last).g 1.g" "ib(2).g 2.g" "ib(2).g 1.g 2.g" "ib(2).g 2b.g" "i.g##i.h 1.g" "i.g##i.h 1.g 1.h" "ib(2).g##i.h 1.h" "i.g##i.h 1.g#1.h" "ib(last).g##1.h 1.g" "i.h ib(2).g 1.g" "1.g i.g#i.h ib(2).g" "i.g i.g#i.h ib(2).g 1.g" {
	cap testparm `t'
	rw "[ghk] `t'" `=_rc'
}
quietly regress y2 i.g##i.h i.g##i.k i.g#c.x
foreach t in "i.g#i.h ib(2).g 1.g" "i.g#i.h 1.g ib(2).g" "i.h#i.g ib(2).g 1.g" "i.h i.g#i.h ib(2).g 1.g" "i.k i.g#i.h ib(2).g 1.g" "i.g#i.k ib(2).g 1.g" "i.g#i.h ib(3).g 1.g" "i.g#i.h ib(2).g 1.g 3.g" "ib(2).g#i.h i.g 1.g" "i.g#c.x 1.g" "i.g#c.x 1.g 1.h" "i.g#c.x i.g#i.h 1.g" "i.g#c.x ib(2).g 1.g" "i.g#c.x ib(last).g 1.g" "1.g#i.h 2.g" "1.g#i.h i.g 2.g" "i.g#i.h 1.g#i.h" "i.g#i.h 1.g#i.h 2.g" "i.g#i.h i.g 1.g#1.h" "c.x#i.g 2.g" "i.g#i.h#i.k 1.g" "ib(last).g 1.g i.g#i.h" "i.g 1.g i.g#i.h" {
	cap testparm `t'
	rw "[ghkx] `t'" `=_rc'
}
"###,
        ),
        &[],
    ));
}

/// `testparm` walks its terms by character, so a name with a multi-byte letter no longer
/// panics (`capture testparm i.région` without such a variable is r(111) and the do-file goes
/// on), and names of any script work end to end like Stata: `generate région = ...`, an
/// expression or `if` naming one (`0.1*région`, `if élan | région != 7`), `regress y
/// i.région`, `testparm i.région` / `1.région 2.région` / `ib(2).région` / `i(1 2).région` /
/// `rég*` / `i.(région élan)` / `région##g`, `test 1.région = 2.région` and `_b[2.région]`.
#[test]
fn testparm_unicode_names_match_stata() {
    run(probe_case(
        r###"gauntlet_w2_testparm_unicode_names"###,
        &with_writers(
            r###"capture erase __probe.txt
@TESTPARM_WRITER@
clear
set obs 120
gen g = mod(_n,4)
gen x = cos(_n)
gen y = g + sin(_n) + 0.4*(g==3) + 0.2*mod(_n,3) + 0.3*x
quietly regress y i.g
foreach t in "i.région" "1.région" "rég*" "ib(2).région" "i.région#i.g" "région##g" "c.région" "i.élan" {
	cap testparm `t'
	rw "[nov] `t'" `=_rc'
}
gen région = mod(_n, 3)
gen élan = mod(_n,5) > 1
gen régional = sin(_n) + 0.1*région
quietly regress y i.région
foreach t in "i.région" "1.région 2.région" "1.région" "rég*" "ib(2).région" "ib(last).région 1.région" "ib(2).région ib(1).région" "i.région, equal" "i(1 2).région" "i.régio" "i.élan" "2.région" {
	cap testparm `t'
	rw "[reg] `t'" `=_rc'
}
cap test 1.région
rw "[reg] test 1.région" `=_rc'
cap test 1.région = 2.région
rw "[reg] test 1.région = 2.région" `=_rc'
cap test _b[2.région] = 0
rw "[reg] test _b[2.région] = 0" `=_rc'
quietly regress y i.région##i.g c.régional i.élan if élan | région != 7
foreach t in "i.région#i.g" "région##g" "i.région 1.région i.région#i.g" "c.régional" "régional" "rég*" "i.élan" "élan" "1.élan#c.x" "i.(région élan)" {
	cap testparm `t'
	rw "[int] `t'" `=_rc'
}
"###,
        ),
        &[],
    ));
}

/// a running `sum(exp)` in `use ... if` adds `exp` of every observation tested, kept or
/// not, from the first observation of the `in` range: `use sample if sum(event)<=2 & _n<=10`
/// keeps ids 1-8 (it was 1-2), `if sum(1)<=7 in 6/30` ids 6-17, and `if sum(1)>=3` nothing,
/// while the Review #2 rules for `_n` / `_N` / `x[k]` stand. Covers missing values (`sum(.)`,
/// a missing `ev2`), nested and repeated `sum()`, explicit subscripts, `in` ranges (`f`, `l`,
/// negative, a single observation), `use varlist ... using` and a data-in-memory `sum()`.
#[test]
fn use_if_running_sum_matches_stata() {
    run(probe_case(
        r###"gauntlet_w2_use_if_running_sum"###,
        &with_writers(
            r###"capture erase __probe.txt
@USE_IF_WRITER@
clear
set obs 30
gen id = _n
gen event = mod(id,3)==0
gen ev2 = event
replace ev2 = . if mod(id,5)==0
gen s = 100 + _n
gen odd = mod(id,2)==1
save sample, replace
local i 0
foreach q in "if sum(event)<=2 & _n<=10" "if sum(event)<=2" "if sum(event)<=2 in 6/15" "if sum(event)<=2 & _n<=10 in 6/15" "if sum(ev2)<=2" "if sum(ev2)<=2 & _n<=10" "if sum(event)<=2 & odd" "if odd & sum(event)<=2" "if sum(event)<=2 & mod(_n,2)==1" "if sum(event)<=2 & _n<=3" "if sum(event)<=2 & id[_n]>0" "if sum(event)<=2 & s[_n-1]>100" "if sum(1)<=5" "if sum(1)<=5 & _n<=3" "if sum(_n)<=10" "if sum(_n)<=10 in 6/15" "if sum(odd)<=3 & _n<=2" "if sum(event)+sum(odd)<=5 & _n<=10" "if sum(sum(1))<=10 & _n<=20" "if sum(event)<=2 & odd in 6/20" "if _n<=5 & sum(event)<=1" "if sum(event)==_n" "if sum(id)<=_N" "if sum(id>3)<=_n" "if sum(.)==0 & _n<=4" "if sum(s[_n])<=330" "if sum(s[1])<=330 & _n<=10" "if sum(_N)<=60" "if sum(1)<=7 in 6/30" "if sum(1)<=7 in 3/30" "if sum(1)<=7 & id!=11 in 6/30" "if sum(1)<=3 in 6/15" "if sum(1)<=7 in -10/l" "if sum(1)<=7 in 2/30" "if sum(1)<=7 in 6/l" "if sum(1)<=7 in f/30" "if sum(1)<=7 & s[_n]>0 in 6/30" "if sum(1)<=7 & id[1]>0 in 6/30" "if sum(1)+sum(event)<=9 in 6/30" "if sum(event)>=2" "if sum(1)>=3" "if sum(1)>=3 in 6/30" "if sum(event)>=2 in 2/30" "if sum(1)<=2 | id>=20 in 6/30" "if sum(1)<=7 & _n<=20 in 6/30" "if sum(1)<=1 | id>=5" "if sum(1)<=1 | id>=5 in 2/30" "if sum(1)<=3 | id>=5 in 3/30" "if sum(1)==1 | id==28" "if sum(1)==3 & _n<=1" "if sum(1)>=4 in 3/30" "if sum(event)>=1 in 1/30" "if sum(1)<=7 in 1/l" "if sum(1)<=7 in 6" "if sum(1)<=7 in 30/30" "if mod(id,4)==0 & sum(1)<=40 in 2/30" {
	local ++i
	clear
	capture use sample `q', clear
	uw "u`i' `q'" `=_rc'
}
clear
capture use id event using sample if sum(event)<=2 & _n<=10, clear
uw v1 `=_rc'
clear
capture use id if sum(event)<=2 & _n<=10 in 6/30 using sample, clear
uw v2 `=_rc'
clear
gen x = 1
set obs 5
replace x = sum(x)
capture use sample if sum(1)<=3 in 6/15, clear
uw w1 `=_rc'
"###,
        ),
        &[],
    ));
}

/// `ivreg2` drops the omission mark of every `##` main effect, whatever its
/// spelling: `(d = z q co.u##c.r c.u#c.r)` instruments with `z q u r c.u#c.r` (5 excluded
/// instruments, `_b[d] = 2.418139`; it was 4 and `2.271835`), as do `oc.u##c.r`, `CO.u##c.r`,
/// `c.u##co.r`, `c.r##oc.u` and `oL.u##c.r` (which no longer fail r(198) / r(199)). An
/// interaction is omitted only when every variable in it carries the mark: `co.u#co.r`,
/// `o.u##o.r`'s interaction and `co.u#c.u` are listed `co.u#co.r` / `co.u#co.u` and not counted,
/// while `co.u#c.r` and `i.id#co.u` are `c.u#c.r` / `i.id#c.u`; an interaction repeated with
/// and without the mark is listed once, as first written (`co.u#co.r c.u#c.r` lists
/// `co.u#co.r`). A plain `u` / `o.u` beside the `##` still decides by its first plain mention
/// (`co.u##c.r o.u` keeps `u`, `o.u co.u##c.r` omits it). Covers `_b` / `_se`, `e(dups)`, the
/// typed / `0` / `1` lists, `e(*_ct)`, the regressor and endogenous lists, `robust`, the
/// large-sample fit, time-series operators and `ivreghdfe ..., absorb()`.
#[test]
fn ivreg2_omitted_interaction_terms_match_stata() {
    let probe = format!(
        r###"capture erase __probe.txt
{IVREG2_WRITER}
{IVREG2_DATA}
local i 0
foreach t in "co.u##c.r c.u#c.r" "co.u##c.r" "oc.u##c.r" "o.u##c.r" "c.u##co.r" "co.u##co.r" "co.u#c.r" "co.u##c.r u" "u co.u##c.r" "o.u##c.r u" "oc.u##c.r c.u#c.r" "c.r##co.u" "c.r##oc.u" "c.u##oc.r" "o.u##o.r" "oc.u##oc.r" "co.u#co.r" {{
    local ++i
    capture ivreg2 y w (d = z q `t'), small
    ivw "a`i' `t'" `=_rc'
}}
foreach t in "oc.u#oc.r" "co.u##c.r o.u" "o.u co.u##c.r" "co.u##c.r##c.w" "i.id##co.u" "co.u##c.u" "o.u##c.u" "co.u#c.u" "co.u##c.r c.u" "co.u##c.r##co.w" "co.u#co.r c.u#c.r" "c.u#c.r co.u#co.r" "co.u#c.u c.u#c.u" "c.u#c.u co.u#c.u" "co.u##co.r c.u#c.r" "o.u#o.r" "co.u#co.r#c.w" {{
    local ++i
    capture ivreg2 y w (d = z q `t'), small
    ivw "a`i' `t'" `=_rc'
}}
foreach t in "co.u#co.r#co.w" "co.u#co.u" "co.u#co.r co.u#co.r" "co.u#co.r u r" "i.id#co.u" "co.u##co.u" "o.u#o.u" "co.u#co.r o.u" "o.u co.u#co.r" "co.u#co.r i.id" "co.(u r)#c.w" "c.w#co.(u r)" "co.u##co.r##co.w" "c.u#c.r co.u##co.r" "co.u#co.r co.u#c.r" "co.u#c.r co.u#co.r" "o.u#o.r c.u#c.r" "CO.u##c.r" "cO.u##c.r" "Oc.u##c.r" "O.u##c.r" {{
    local ++i
    capture ivreg2 y w (d = z q `t'), small
    ivw "a`i' `t'" `=_rc'
}}
local i 0
foreach t in "co.u##c.r" "oc.u##c.r" "o.u##c.r" "c.u##co.r" "co.u#c.r" "co.u##c.r u" "u co.u##c.r" "co.u##c.r##c.z" "co.u#co.r" "co.u##co.r" {{
    local ++i
    capture ivreg2 y q `t' (d = z u), small
    ivw "x`i' `t'" `=_rc'
}}
capture ivreg2 y w (d co.u##c.r = z q e2 id), small
ivw n1 `=_rc'
capture ivreg2 y w (d co.u#co.r = z q e2 id), small
ivw n2 `=_rc'
capture ivreg2 y w (d = z q co.u#co.r), robust
ivw rob1 `=_rc'
capture ivreg2 y w (d = z q co.u##c.r)
ivw nos1 `=_rc'
capture ivreghdfe y w (d = z q co.u##c.r c.u#c.r), absorb(id)
ivw hd1 `=_rc'
capture ivreghdfe y w (d = z q co.u##co.r), absorb(id)
ivw hd2 `=_rc'
capture ivreghdfe y w (d = z q co.u#co.r c.u#c.r), absorb(id)
ivw hd3 `=_rc'
gen t = _n
tsset t
local i 0
foreach t in "co.L.u##c.r" "oL.u##c.r" "coL.u##c.r" "co.u##cL.r" "o.L.u##c.r" "oL.u#c.r" "coL.u#coL.u" "co.L.u#co.r" "ocL.u##c.r" {{
    local ++i
    capture ivreg2 y w (d = z q `t'), small
    ivw "ts`i' `t'" `=_rc'
}}
"###
    );
    run(probe_case(
        r###"gauntlet_w2_ivreg2_omitted_interactions"###,
        &probe,
        &[],
    )
    .with_reference_ssc_packages(["ivreghdfe", "reghdfe", "ftools", "ivreg2", "ranktest"]));
}

/// `testparm` merges the listings of one interaction by Stata's rule (see
/// `most_specific_listings`): `regress y3 i.g##i.h` then `testparm 1.g#1.h 1.g#i.h` tests the
/// `1.g#1.h` cell only (1 df, F = 0.469696; it was 2 df), in either order and with
/// `ib(last).h`, `i.g#1.h`, `2.g#i.h`, `i.g#2.h` or `i.g#i.h` beside it; the listings whose
/// explicitly-levelled factors are all those any listing restricts are kept and united
/// (`1.g#1.h 2.g#2.h i.g#i.h` 2 df, `1.g#i.h 2.g#i.h` 4 df), and an interaction with no such
/// listing tests nothing (`1.g#i.h i.g#1.h` r(111), `1.g 1.g#i.h i.g#1.h` tests `1.g`). A
/// numeric base or `o#.` component inside the interaction stands for its level once another
/// listing restricts that factor (`1.g#ib(2).h 2.g#1.h` tests `1.g#2.h 2.g#1.h`, alone
/// `1.g#ib(2).h` every `h` level), and adds its level to the factor's explicit main-effect
/// levels when the factor is first named as a main effect (`1.g ib(2).g#1.h` tests `1.g 2.g`
/// and three cells, `ib(2).g#1.h 1.g` only `1.g`; `2.g ib(2).g#1.h` every `g` level).
/// Continuous interactions merge alike (`1.g#1.h#c.x 1.g#i.h#c.x` 1 df), as do three-way ones
/// (`1.g#1.h#i.k 1.g#i.h#1.k` r(111)). Covers `rc`, `r(df)`, `r(df_r)`, `r(F)`, `r(p)` and
/// `r(drop)` under `i.g##i.h`, `i.g##i.h##c.x`, `i.g##i.h##i.k` and `i.g##i.h i.g##i.k`.
#[test]
fn testparm_interaction_listing_merges_match_stata() {
    run(probe_case(
        r###"gauntlet_w2_testparm_interaction_merges"###,
        &with_writers(
            r###"capture erase __probe.txt
@TESTPARM_WRITER@
clear
set obs 120
gen g = mod(_n,4)
replace g = 2 if inlist(_n, 1, 5, 9, 13, 17, 21)
gen h = mod(_n,3)
gen x = cos(_n)
gen y = g + sin(_n) + 0.4*(g==3)
gen k = mod(_n,5)>2
gen y3 = y + x*g + h + sin(_n*5) + 0.3*g*h
quietly regress y3 i.g##i.h
foreach t in "1.g#1.h 1.g#i.h" "1.g#i.h 1.g#1.h" "1.g#1.h i.g#1.h" "i.g#1.h 1.g#1.h" "1.g#1.h 2.g#i.h" "1.g#1.h i.g#2.h" "1.g#1.h i.g#i.h" "1.g#1.h 2.g#2.h i.g#i.h" "1.g#1.h 1.g#2.h 1.g#i.h" "1.g#i.h i.g#1.h" "1.g#i.h 2.g#i.h" "1.g#ib(last).h 1.g#1.h" "i.g#i.h 1.g#i.h" "i.g#i.h 1.g#1.h" "1.g#i.h" "1.g#1.h 2.g#2.h" "1.g#i.h 2.g#1.h" "i.g#1.h 1.g#i.h" "1.g#i.h 1.g#1.h 2.g#i.h" "1.g#2.h 1.g#i.h i.g#i.h" "i(1 2).g#1.h 1.g#i.h" "i(1 2).g#i.h 1.g#1.h" "1.g#i(1 2).h 1.g#1.h" "1.g#1.h 1.g#i.h 1.g" "1.g#1.h 1.g#i.h i.g" "1.g#1.h 1.g##i.h" "1.g##1.h 1.g#i.h" "1.g#h 1.g#1.h" "1.g#1.h 1.h#i.g" "1.h#1.g 1.g#i.h" {
	cap testparm `t'
	rw "[gh] `t'" `=_rc'
}
foreach t in "i.g#i.h 1.g#i.h 1.g#1.h" "i.g#i.h 1.g#1.h 1.g#i.h" "1.g#i.h 1.g#1.h, equal" "1.g#1.h 1.g#i.h, equal" "2.g#i.h 1.g#1.h 1.g#i.h" "1.g#ib(2).h 1.g#1.h" "1.g#ib(last).h 1.g#2.h" "1.g#2b.h 1.g#1.h" "1.g#1.h 1.g#2b.h" "i.g#2.h 1.g#i.h 3.g#1.h" "1.g#1.h 2.g#i.h i.g#2.h" "1.g#i.h i.g#1.h i.g#i.h" "i(1 2).g#i.h i(2 3).g#1.h" "i(1 2).g#1.h i(2 3).g#2.h" "1.g#1.h 1.g#1.h" "1.g#i.h 1.g#i.h" "1.g 1.g#1.h 1.g#i.h" "1.g#1.h 1.g#i.h 1.h" "1.g#1.h ib(2).g#i.h" "ib(2).g#i.h 1.g#1.h" "1.g#1.h i.g##i.h" "i.g##i.h 1.g#1.h 1.g#i.h" "1.g#1.h 2.g#1.h i.g#i.h" "1.g#i.h 2.g#i.h i.g#1.h" "3.g#i.h 1.g#1.h" "1.g#1.h 3.g#i.h" "1.g#i.h i.g#2.h" "2.g#i.h i.g#1.h" "i(1 2).g#i.h 1.g#i.h" "1.g#i.h i(1 2).g#i.h" {
	cap testparm `t'
	rw "[gh] `t'" `=_rc'
}
foreach t in "i(1 2).g#i.h 1.g#1.h 3.g#2.h" "i.g#i(1 2).h 1.g#i.h" "1.g#ib(2).h 2.g#1.h" "ib(2).g#ib(2).h 1.g#1.h" "1.g#ib(2).h i.g#1.h" "ib(2).g#i.h 1.g#i.h" "1.g#ib(last).h 2.g#1.h" "i.g#2b.h 1.g#1.h" "1.g#2b.h 2.g#1.h" "1.g#ib(1).h 1.g#1.h" "1.g#ib(1).h 2.g#1.h" "1.g#ib(0).h 2.g#1.h" "1.g#b(2).h 2.g#1.h" "1.g#ib2.h 2.g#1.h" "ib(2).g#1.h 1.g#1.h" "ib(2).g#1.h 3.g#2.h" "ib(2).g#ib(1).h 3.g#2.h" "1.g#ib(2).h" "1.g#ib(2).h 1.g#ib(2).h" "1.g#ib(2).h 1.g#i.h" "i.g#ib(2).h 1.g#i.h" "ib(2).g#i.h 1.g#ib(2).h" "1.g 1.g#i.h i.g#1.h" "1.g#i.h i.g#1.h 1.g" "1.g#i.h i.g#1.h i.h" "1.g#i.h i.g#1.h, equal" "1.g#i.h i.g#1.h i.g#i.h 1.g" "1.g i.g#1.h 1.g#i.h" "1.h 1.g#i.h i.g#1.h" "1.g#ib(freq).h 2.g#1.h" {
	cap testparm `t'
	rw "[gh] `t'" `=_rc'
}
foreach t in "1.g#ib(#2).h 2.g#1.h" "1.g#ibn.h 2.g#1.h" "1.g#bn.h 2.g#1.h" "1.g#ib(none).h 2.g#1.h" "1.g#ib(first).h 2.g#1.h" "1.g#1b.h 2.g#1.h" "1.g#0b.h 2.g#1.h" "i(1 2).g#2b.h 3.g#i.h" "2.g 1.g#i.h i.g#i.h" "1.g 2.g#1.h 1.g#i.h" "1.g#1.h 2.g" "1.g#1.h i.g#1.h 2.g" "i.g#i.h 1.g#i.h 2.h" "ib(2).g 1.g#1.h 1.g#i.h" "1.g#i.h ib(2).g#1.h" "ib(2).g 1.g#i.h i.g#1.h" "1.g#i(1 2).h i(1 2).g#1.h" "o1.g#1.h 1.g#i.h" "1o.g#1.h 1.g#i.h" "1.g#o2.h 1.g#1.h" "g#1.h 1.g#h" "1.g#h g#1.h" "1.g ib(2).g#1.h" "1.g ib(2).g#i.h" "1.g 1.g#ib(2).h" "1.h 1.g#ib(2).h" "ib(2).g#1.h" "ib(2).g#i.h 2.g#i.h" "2.g#1.h ib(2).g#1.h" "o1.g#1.h 2.g#1.h" {
	cap testparm `t'
	rw "[gh] `t'" `=_rc'
}
foreach t in "o1.g#i.h 2.g#1.h" "o1.g#i.h 1.g#i.h" "o2.g#h" "1.g#ib(2).h 1.g#ib(3).h" "ib(2).g#1.h 1.g#ib(2).h" "1.g#1.h ib(2).g" "2.g#1.h ib(2).g" "1.g#i.h, equal" "1.g#1.h 2.g#i.h, equal" "i.g#i.h 1.g#1.h 2.g#2.h, equal" "1.g#i.h i.g#1.h 2.h" "b(2).g#1.h 1.g#1.h" "1.g#1.h 2b.g#i.h" "2b.g#i.h 1.g#1.h" "i2b.g#i.h 1.g#i.h" "ib(2).g#2.h 2.g#ib(2).h" "1.g#1.h 1.g#1.h 1.g#i.h" "1.g#i.h 1.g#1.h 1.h#1.g" "ib(2).g#1.h 1.g" "2.g ib(2).g#1.h" "1.g 2.g ib(2).g#1.h" "1.g ib(3).g#1.h" "1.g i.h ib(2).g#1.h" "1.h ib(2).g#1.h" "1.g b(2).g#1.h" "1.g 2b.g#1.h" "1.g o2.g#1.h" "1.g ib(last).g#1.h" "i.h 1.g ib(2).g#i.h" "1.g ib(2).g#1.h ib(2).g" {
	cap testparm `t'
	rw "[gh] `t'" `=_rc'
}
foreach t in "1.g ib(2).h#1.g" "1.g ib2.g#1.h" "1.g ib(2).g#1.h 1.g#1.h" "1.g ib(2).g#1.h 2.g#1.h" "1.g ib(1).g#1.h" "1.g ib(0).g#1.h" "1.g 3.g ib(2).g#1.h" "ib(2).g#i.h 1.g 3.g" "1.g ib(2).g#ib(2).h 1.h" "1.g i.g#1.h" "1.g ib(2).g#i.h, equal" "ib(2).g#1.h 1.g ib(2).g" "1.g ib(2).g#1.h ib(3).g#2.h" "1.g ib(#2).g#1.h" "2b.g#1.h 1.g" "1.g 2b.g#i.h" "2b.g#i.h 1.g" "1.g 1b.g#1.h" "1.g 0b.g#1.h" "ib(2).g#1.h 2.g" "ib(1).g#1.h 1.g" "2.g 2b.g#1.h" "2b.g#1.h 2.g" "2.g ib(2).g#1.h 3.g" "2.g ib(2).g#i.h, equal" "2.g ib(2).h#1.g" "1.h 1.g#ib(1).h" "i(1 2).g ib(2).g#1.h" "ib(2).g#1.h i(1 2).g" "1.g ib(2).g#1.h i.g" {
	cap testparm `t'
	rw "[gh] `t'" `=_rc'
}
foreach t in "2.g ib(2).g#1.h i.g" "i.g 1.g ib(2).g#1.h" "2.g 2b.g#i.h" "1.g 2.g 2b.g#1.h" "2.g i.g#1.h" "2.g ib(last).g#1.h" "2.g o2.g#1.h" "1.g ib(2).g##i.h" {
	cap testparm `t'
	rw "[gh] `t'" `=_rc'
}
quietly regress y3 i.g##i.h##c.x
foreach t in "1.g#1.h#c.x 1.g#i.h#c.x" "1.g#i.h#c.x 1.g#1.h#c.x" "i.g#i.h#c.x 1.g#1.h#c.x" "1.g#i.h#c.x i.g#1.h#c.x" "1.g#1.h#c.x i.g#i.h#c.x" "1.g#1.h#c.x" "1.g#i.h#c.x" "i.g#1.h#c.x" "i.g#i.h#c.x" "1.g#1.h#c.x 2.g#i.h#c.x" "i.g#i.h#c.x 1.g#i.h#c.x" "1.g#1.h 1.g#i.h" "1.g#1.h#c.x 1.g#i.h" "1.g#c.x 1.g#i.h#c.x" "c.x#1.g#1.h c.x#1.g#i.h" "1.g#i.h#c.x i.g#1.h#c.x i.g#i.h#c.x" "1.g#i.h#c.x i.g#1.h#c.x 1.g#1.h#c.x" "1.g#ib(2).h#c.x 2.g#1.h#c.x" "1.g#i.h#c.x i.g#1.h#c.x 1.g#1.h" "1.g#i.h#c.x 1.g#c.x" "1.g#c.x i.g#c.x" "i.g#c.x 1.g#c.x" "1.g#c.x 2.g#c.x" "1.g#c.x i.g#c.x 1.g" "ib(2).g#c.x 1.g#c.x" "1.g#1.h#c.x i.g#i.h#c.x 1.g#c.x" "c.x#1.g c.x#i.g" "c.x#1.g i.g#c.x" "1.g#c.x i.h#c.x" "1.g#1.h#c.x c.x#i.h#1.g" {
	cap testparm `t'
	rw "[ghx] `t'" `=_rc'
}
foreach t in "i.g#c.x 1.g" "1.g#c.x 1.g" "2.g i.g#c.x 1.g#c.x" "1.g ib(2).g#c.x" "1.g ib(2).g#1.h#c.x" "ib(2).g#c.x 1.g" {
	cap testparm `t'
	rw "[ghx] `t'" `=_rc'
}
gen y4 = y3 + 0.7*k*g + 0.2*k*h*g + cos(9*_n)
quietly regress y4 i.g##i.h##i.k
foreach t in "1.g#1.h#1.k 1.g#i.h#i.k" "1.g#1.h#i.k 1.g#i.h#1.k" "1.g#1.h#i.k 1.g#i.h#i.k" "1.g#i.h#i.k i.g#1.h#i.k" "1.g#i.h#i.k 1.g#1.h#1.k" "1.g#1.h#1.k i.g#i.h#i.k" "1.g#i.h#1.k i.g#1.h#i.k" "1.g#i.h#i.k" "1.g#1.h#i.k" "i.g#i.h#i.k" "1.g#1.h 1.g#i.h" "1.g#i.h#1.k 1.g#1.h#i.k 1.g#i.h#i.k" "1.g#1.h#i.k 1.g#i.h#1.k 1.g#1.h#1.k" "1.g#1.h#i.k i.g#i.h#1.k" "1.g#i.h#i.k i.g#i.h#1.k 1.g#1.h#1.k" "1.g#1.h#i.k i.g#1.h#i.k" "1.g#1.h#i.k 1.g#1.h#1.k" "1.g#i.h#i.k i.g#1.h#i.k 1.g#1.h 1.g#i.h" "1.g#i.h#i.k i.g#1.h#i.k 1.g" "1.g#1.h 1.g#i.h#i.k i.g#1.h#i.k" "1.g#i.h#i.k 1.g#1.h#i.k 1.g#i.h#1.k" "1.g#ib(2).h#i.k 2.g#1.h#1.k" {
	cap testparm `t'
	rw "[ghk] `t'" `=_rc'
}
gen y2 = y + x*g + h + sin(_n*5) + 0.3*g*h + 0.5*k*g + cos(7*_n)*k
quietly regress y2 i.g##i.h i.g##i.k
foreach t in "1.g#i.h i.g#1.h 1.g#1.k" "1.g#1.k 1.g#i.h i.g#1.h" "1.g#i.h i.g#1.h i.g#i.k" "1.g#1.k" "1.g#1.h 1.g#i.h 1.g#i.k i.g#1.k" "1.g#1.h 1.g#i.h 1.g#1.k" "1.g#i.h 1.g#i.k i.g#1.k" "1.g#1.h 1.g#i.h 1.g#i.k" "i.g#1.k 1.g#i.h i.g#1.h 1.g#1.h" {
	cap testparm `t'
	rw "[g2] `t'" `=_rc'
}
"###,
        ),
        &[],
    ));
}

/// `ivreg2` expands and marks an interaction token exactly as `fvexpand`
/// does (see `interaction_token_terms`). P1 #1: an omission mark belongs to one component and
/// one kind of variable, so `(d = z q i.u#co.u)` keeps its 17 cells (18 excluded instruments,
/// `_b[d] = 2.413430`, se 0.128671; it was 2 and 0.944165) and `1.u#co.u` is `1.u#c.u`, while
/// `co.u#c.u` / `c.u#co.u` stay `co.u#co.u`; a continuous mark covers the variable in every term
/// of its token (`c.(u r)#co.(u w)` omits `c.u#co.w`) but not across tokens
/// (`co.u#c.r c.u#co.r` is `c.u#c.r`); a factor component is marked by its own `#o.` / explicit
/// `#b.` (`1o.u#co.r` omitted, `1o.u#c.r` / `1b.u#c.r` are `1.u#c.r`, `1b.u#1b.id` is
/// `1o.u#1o.id`), and a `##` main effect drops `o` but keeps an explicit base (`1o.u##c.r` lists
/// `1.u`, `1b.u##c.r` `1b.u`). P1 #2: `#` and `##` associate left to right at equal precedence,
/// so `(d = z q co.u##c.r#co.w)` is `(co.u##c.r)#co.w` = `co.u#co.w c.r#c.w c.u#c.r#c.w`
/// (4 excluded instruments, `_b[d] = 2.102195`, se 0.160841; it listed an active `u`: 5 and
/// 2.418043), checked over every mark position and three- and four-operand mixes, while
/// `co.u##c.r c.u#c.r` still keeps 5 (`2.418139`) and `o.u` still omits `u`. An omitted
/// continuous interaction still structures the list (`i.id##co.u#co.r` omits
/// `1b.id#co.u#co.r`), and an interaction repeated in another component order is the same term
/// (`co.u#co.r c.r#c.u` lists `co.u#co.r` only). The `f` fits, whose lists Rustata still names
/// continuous-first (`c.u#1b.id`), record counts, `_b` / `_se` and `e(dups)` only. Covers the
/// typed / `0` / `1` lists, `e(*_ct)`, the regressor and endogenous lists, `robust`, the
/// large-sample fit, time-series operators and `ivreghdfe ..., absorb()`.
#[test]
fn ivreg2_interaction_omission_kinds_and_precedence_match_stata() {
    let probe = format!(
        r###"capture erase __probe.txt
{IVREG2_WRITER}
{IVC_WRITER}
{IVREG2_DATA}
local i 0
foreach t in "i.u#co.u" "1.u#co.u" "io.u#co.u" "1o.u#co.u" "co.u#co.u" "co.u#c.u" "c.u#co.u" "i.u##co.u" "1.u##co.u" "o.u#c.r" "i.u#c.r" "i.u#co.r" "1.u#co.r" "i.u#co.u#co.r" "1.u#co.u#co.r" "1o.u#co.u#c.r" "1o.u#co.r#co.u" "co.u#c.u#c.r" "co.u#c.u#co.r" "i.u#co.(u r)" {{
	local ++i
	capture ivreg2 y w (d = z q `t'), small
	ivw "k`i' `t'" `=_rc'
}}
foreach t in "1o.u#c.r" "1o.u#c.u" "1o.u#co.r" "1b.u#c.r" "1b.u#co.r" "1o.u##c.r" "1o.u##co.r" "1b.u##c.r" "1b.u##co.r" "1o.u#1.id" "1o.u#1o.id" "1b.u#1.id" "1b.u#1b.id" "1o.u#i.id" "1b.u#i.id" "1o.u#co.r 1.u#c.r" "1.u#c.r 1o.u#co.r" "1b.u#c.r 1.u#c.r" {{
	local ++i
	capture ivreg2 y w (d = z q `t'), small
	ivw "k`i' `t'" `=_rc'
}}
local i 0
foreach t in "o.u#i.u" "co.u#i.u" "co.r#i.u" "co.u#co.r##i.id" "co.u##co.r#i.id" "o.u##o.r#i.id" "co.u##c.r#i.id" "co.u#co.r c.u##c.r#i.id" "u##c.r#c.w" "c.r#c.w##u" {{
	local ++i
	capture ivreg2 y w (d = z q `t'), small
	ivc "f`i' `t'" `=_rc'
}}
local i 0
foreach t in "co.u##c.r#co.w" "c.r#co.w##co.u" "co.u#c.r##co.w" "c.u##co.r#c.w" "co.u##co.r#co.w" "co.u##c.r##co.w" "o.u##c.r#o.w" "co.u##c.r c.u#c.r" "o.u" "c.u##c.r#c.w" "c.u#c.r##c.w" "co.u##c.r#c.w" "c.u##c.r#co.w" "co.u#co.r##c.w" "co.u#co.r##co.w" "c.u##co.r##co.w" "co.u##co.r##c.w" "co.u#c.r#co.w" "oc.u##c.r#oc.w" "O.u##c.r#Oc.w" {{
	local ++i
	capture ivreg2 y w (d = z q `t'), small
	ivw "m`i' `t'" `=_rc'
}}
foreach t in "c.u#c.r##c.w#c.z" "c.u##c.r#c.w##c.z" "c.u##c.r##c.w#c.z" "c.u#c.r#c.w##c.z" "c.u##c.r#c.w#c.z" "c.u#c.r##c.w##c.z" "co.u#c.r##co.w#c.z" "co.u##c.r#co.w##co.z" "co.u##co.r#co.w##c.z" "co.u#co.r##c.w#co.z" {{
	local ++i
	capture ivreg2 y w (d = z q `t'), small
	ivw "m`i' `t'" `=_rc'
}}
local i 0
foreach t in "c.(u r)#co.(u w)" "co.(u r)#co.(u w)" "c.u##co.u#co.r" "co.(u r)#co.w" "co.(u r)#c.w" "c.w#co.(u r)" "co.(u)#co.w" "co.(u r)##co.w" "o.(u r)#o.w" "c.(u r)##c.w#c.z" "co.u#c.r c.u#co.r" "o.u c.u#co.r" "c.u#co.r o.u" "co.u#c.w c.u#co.r" "co.u##c.r#co.w o.u" "o.u co.u##c.r#co.w" "c.u#c.w co.u##c.r#co.w" "co.u#co.w co.u##c.r#co.w" "co.u##c.r#co.w c.u#c.w" "co.u##c.r#co.w u" "u co.u##c.r#co.w" {{
	local ++i
	capture ivreg2 y w (d = z q `t'), small
	ivw "g`i' `t'" `=_rc'
}}
foreach t in "co.u#co.r i.id#c.u#c.r" "i.id#c.u#c.r co.u#co.r" "co.u#co.r i.id#co.u#co.r" "i.id#co.u#co.r" "i.id#co.u##co.r" "i.id##c.u#co.r" "co.u#c.u i.id#c.u#c.u" "i.id##co.u#co.r" {{
	local ++i
	capture ivreg2 y w (d = z q `t'), small
	ivw "g`i' `t'" `=_rc'
}}
foreach t in "co.u#co.r c.r#c.u" "c.r#c.u co.u#co.r" "co.u##co.r c.r#c.u" "c.u#c.r co.r#co.u" "co.u#co.r#co.w c.w#c.r#c.u" "co.r#co.u i.id#c.u#c.r" "c.u#c.r c.r#c.u" "c.u#c.u#c.r c.u#c.r#c.u" "i.id#c.u c.u#i.id" "c.r##c.u c.u#c.r" "c.u##c.r#c.w c.w#c.r" "1o.u#co.r co.r#1.u" {{
	local ++i
	capture ivreg2 y w (d = z q `t'), small
	ivw "g`i' `t'" `=_rc'
}}
local i 0
foreach t in "co.u##c.r#co.w" "c.u##co.r#c.w" "co.u##co.r#co.w" "i.u#co.u" "1.u#co.u" "1o.u#c.r" "c.(u r)#co.(u w)" "co.(u r)#co.w" "co.u#co.r i.id#c.u#c.r" "co.u##c.r#co.w o.u" "co.u#co.r c.r#c.u" "i.id#c.u c.u#i.id" {{
	local ++i
	capture ivreg2 y q `t' (d = z e2), small
	ivw "x`i' `t'" `=_rc'
}}
capture ivreg2 y w (d co.u##c.r#co.w = z q e2 id), small
ivw n1 `=_rc'
capture ivreg2 y w (d c.u##co.r#c.w = z q e2 id), small
ivw n2 `=_rc'
capture ivreg2 y w (d 1.u#co.u = z q e2 id), small
ivw n3 `=_rc'
capture ivreg2 y w c.u#c.r (d = z q c.r#c.u), small
ivw n4 `=_rc'
capture ivreg2 y w (d = z q co.u##c.r#co.w), robust
ivw rob1 `=_rc'
capture ivreg2 y w (d = z q i.u#co.u), robust
ivw rob2 `=_rc'
capture ivreg2 y w (d = z q co.u##c.r#co.w)
ivw nos1 `=_rc'
capture ivreg2 y w (d = z q 1.u##co.u)
ivw nos2 `=_rc'
capture ivreghdfe y w (d = z q co.u##c.r#co.w), absorb(id)
ivw hd1 `=_rc'
capture ivreghdfe y w (d = z q 1.u#co.u), absorb(id)
ivw hd2 `=_rc'
capture ivreghdfe y w (d = z q c.(u r)#co.(u w)), absorb(id)
ivw hd3 `=_rc'
gen t = _n
tsset t
local i 0
foreach t in "co.L.u##c.r#co.w" "c.L.u##coL.r#c.w" "coL.u#c.u" "coL.u#cL.u" "c.L.u#co.L.u#co.r" "co.L.u##co.u#co.r" "oL.u##c.r#oL.w" {{
	local ++i
	capture ivreg2 y w (d = z q `t'), small
	ivw "ts`i' `t'" `=_rc'
}}
"###
    );
    run(probe_case(
        r###"gauntlet_w2_ivreg2_interaction_precedence"###,
        &probe,
        &[],
    )
    .with_reference_ssc_packages(["ivreghdfe", "reghdfe", "ftools", "ivreg2", "ranktest"]));
}

/// `ivreg2` collapses repeated occurrences of the same categorical variable within
/// an interaction and preserves explicit base/omission marks matching StataNow/SE 19.5
/// (`1.u#1b.u` -> `1b.u`, 2 instruments, `_b[d] = 0.944165`, `_se[d] = 0.365801`;
/// `1.u#1o.u#co.r` -> `1o.u#co.r`, 2 instruments; `1.u#1o.u` -> `1.u`, 3 instruments;
/// `1.u#co.r#1b.u` -> `1.u#c.r`, 3 instruments; `1b.u#co.r#1.u` -> `1o.u#co.r`, 2 instruments;
/// `1.u#co.r#1b.u#co.w` -> `1o.u#co.r#co.w`, 2 instruments; `1.u#co.r#co.w#1b.u` -> `1.u#c.r#c.w`,
/// 3 instruments; duplicate marks on the same factor `1o.u#1b.u` / `1b.u#1b.u` / `ib2.u#1b.u` ->
/// `r(198)`; cross-token single-level merges `1.u 1.u#1b.u` -> `1b.u`; `##` and `i.u#1b.u`
/// combinations; and multi-level `1.u#2.u` / `1.u#2b.u`).
#[test]
fn ivreg2_repeated_factor_interaction_marks_match_stata() {
    let probe = format!(
        r###"capture erase __probe.txt
{IVREG2_WRITER}
{IVC_WRITER}
{IVREG2_DATA}
local i 0
foreach t in "1.u#1b.u" "1b.u#1.u" "1.u#1o.u" "1o.u#1.u" "1.u#1.u" "1.u#1o.u#co.r" "1o.u#1.u#co.r" "1.u#1b.u#co.r" "1b.u#1.u#co.r" "1.u#co.r#1o.u" "1o.u#co.r#1.u" "1.u#co.r#1b.u" "1b.u#co.r#1.u" "1.u#1b.u#c.r" "1.u#1o.u#c.r" "1.u#1b.u#1.id" "1.u#1b.u#1b.id" "1.u#1o.u#1o.id" "1.u#1b.id#1b.u" "1.u#1o.id#1o.u" "1.u#1b.u#c.u" "1.u#1b.u#co.u" "1.u#1o.u#co.u" "1b.u#1.u#co.u" "1.u#co.u#1b.u" "1.u#co.u#1o.u" "1b.u#co.u#1.u" "1o.u#co.u#1.u" {{
	local ++i
	capture ivreg2 y w (d = z q `t'), small
	ivw "r`i' `t'" `=_rc'
}}
local i 0
foreach t in "1.u#co.r#1b.u#co.w" "1.u#co.r#co.w#1b.u" "1b.u#co.r#co.w#1.u" "1.u#1.id#co.r#1b.u#1b.id" "1.u#1b.u#co.r#1.id#1b.id" "1.u#1b.u#1.id#1b.id#co.r" "1.u#1b.id#co.r#1b.u" "1.u#1b.id#1b.u#co.r" "1.u#co.r#1b.id#1b.u" "1.u#co.r#1b.u#1b.id" "1.u#1o.u#c.r#co.r" "1.u#1o.u#co.r#c.r" "1.u#c.r#1o.u#co.r" "1.u#co.r#1o.u#c.r" "1o.u#c.r#1.u#co.r" "1o.u#c.r#co.r#1.u" "1o.u#co.r#1.u#c.r" "1o.u#c.r#co.r" "1o.u#co.r#c.r" {{
	local ++i
	capture ivreg2 y w (d = z q `t'), small
	ivc "p`i' `t'" `=_rc'
}}
local i 0
foreach t in "co.r#1.u#1o.u" "co.r#1o.u#1.u" "co.r#1.u#1b.u" "co.r#1b.u#1.u" "c.r#1o.u#co.r" "c.r#co.r#1o.u" "co.r#1o.u#c.r" "co.r#c.r#1o.u" "co.r#1.u#1b.u#1b.id" "co.r#1.u#1b.id#1b.u" "co.r#i.u#1b.u" "co.r#i.u#1o.u" "co.r#1b.u#i.u" "co.r#1o.u#i.u" "c.(u r)#1o.id#co.(u w)" "co.(u w)#1o.id#c.(u r)" "1.u#co.r##co.w#1b.u" {{
	local ++i
	capture ivreg2 y w (d = z q `t'), small
	ivc "c`i' `t'" `=_rc'
}}
local i 0
foreach t in "1.u##1b.u" "1b.u##1.u" "1.u##1o.u" "1o.u##1.u" "1.u##1b.u#co.r" "1.u#1b.u##co.r" "1.u##1o.u#co.r" "1.u#1o.u##co.r" "1b.u##1.u#co.r" "1o.u##1.u#co.r" "1b.u#1.u##co.r" "1o.u#1.u##co.r" "1.u##co.r#1b.u" "1b.u##co.r#1.u" "1.u##co.r#1o.u" "1o.u##co.r#1.u" "1.u#co.r##1b.u" "1.u#co.r##1o.u" "1b.u#co.r##1.u" "1o.u#co.r##1.u" "1.u#co.r##1b.u#co.w" "1.u##1b.id#1b.u" "1.u##1o.id#1o.u" "1.u##1.id#1b.u" {{
	local ++i
	capture ivreg2 y w (d = z q `t'), small
	ivw "h`i' `t'" `=_rc'
}}
local i 0
foreach t in "i.u#1b.u" "1b.u#i.u" "i.u#1o.u" "1o.u#i.u" "i.u#1.u" "1.u#i.u" "i.u#1b.u#co.r" "1b.u#i.u#co.r" "i.u#1o.u#co.r" "1o.u#i.u#co.r" "i.u#co.r#1b.u" "i.u#co.r#1o.u" "1b.u#co.r#i.u" "1o.u#co.r#i.u" "ib2.u#2.u" "2.u#ib2.u" "ib2.u#2.u#co.r" "i.u#i.u" "ib2.u#i.u" "i.u#ib2.u" "ib(last).u#1o.u" "(1.u 1b.u)#co.r" "(1b.u 1.u)#co.r" "(1.u 1o.u)#co.r" "(1o.u 1.u)#co.r" {{
	local ++i
	capture ivreg2 y w (d = z q `t'), small
	ivw "f`i' `t'" `=_rc'
}}
local i 0
foreach t in "1.u#2.u" "1.u#2b.u" "2b.u#1.u" "1.u#2o.u" "1o.u#2.u" "1.u#2.u#co.r" "1.u#2b.u#co.r" "1.u#2o.u#co.r" "1.u#co.r#2b.u" "1.u#co.r#2o.u" "ibn.u#1.u" "ibn.u#1o.u" {{
	local ++i
	capture ivreg2 y w (d = z q `t'), small
	ivc "m`i' `t'" `=_rc'
}}
local i 0
foreach t in "1.u#1b.u 1.u#1.u" "1.u#1.u 1.u#1b.u" "1.u#1b.u 1.u" "1.u 1.u#1b.u" "1.u 1b.u" "1b.u 1.u" "1.u 1o.u" "1o.u 1.u" "1.u 1.u#1o.u" "1.u#1o.u 1.u" "1.u#1o.u#co.r 1.u#c.r" "1.u#c.r 1.u#1o.u#co.r" "1.u#1b.u#co.r 1.u#c.r" "1.u#c.r 1.u#1b.u#co.r" "1b.u 1o.u" "1o.u 1b.u" {{
	local ++i
	capture ivreg2 y w (d = z q `t'), small
	ivw "t`i' `t'" `=_rc'
}}
local i 0
foreach t in "1o.u#1b.u" "1b.u#1o.u" "1b.u#1b.u" "1o.u#1o.u" "1o.u#2o.u" "1b.u#2b.u" "1o.u#2b.u" "1b.u#2o.u" "1.u#1o.u#1o.u" "1.u#1b.u#1b.u" "1.u#1o.u#1b.u" "1o.u#c.r#1o.u" "1o.u##1o.u" "ib2.u#ib3.u" "ib2.u#2b.u" "ib2.u#1b.u" "ib2.u#1o.u" "ib(first).u#1b.u" "ib(last).u#ib(first).u" "ibn.u#1b.u" "1b.u#ibn.u" "(1o.u 2o.u)#co.r" {{
	local ++i
	capture ivreg2 y w (d = z q `t'), small
	ivw "e`i' `t'" `=_rc'
}}
capture ivreg2 y q 1.u#1b.u (d = z e2), small
ivw x1 `=_rc'
capture ivreg2 y q 1.u#1o.u#co.r (d = z e2), small
ivw x2 `=_rc'
capture ivreghdfe y w (d = z q 1.u#1b.u), absorb(id)
ivw hd1 `=_rc'
capture ivreghdfe y w (d = z q 1.u#1o.u#co.r), absorb(id)
ivw hd2 `=_rc'
"###
    );
    run(probe_case(
        r###"gauntlet_w2_ivreg2_repeated_factor_marks"###,
        &probe,
        &[],
    )
    .with_reference_ssc_packages(["ivreghdfe", "reghdfe", "ftools", "ivreg2", "ranktest"]));
}

/// Multi-level single-level factors with lower-order structural omission
/// (`1.u##co.r##2b.u` -> 5 instruments, `_b[d] = 1.456902`, `_se[d] = 0.258054`; `2.u##co.r##1b.u`
/// -> 5 instruments; `1.u##co.r#2b.u` / `1.u#co.r##2b.u` without main-effect `r` keep both
/// interactions active; `1.u##c.r##2b.u#c.w` omits `2b.u#co.r#co.w` while keeping `2b.u#c.w`) and
/// explicit `#bn.` single-level no-base markers (`1bn.u##2bn.u` -> 4 instruments,
/// `_b[d] = 1.716247`, `_se[d] = 0.214663`, while unmarked `1.u##2.u` stays 3 instruments,
/// `_b[d] = 1.330636`; `1bn.u#1b.u` / `1bn.u 1b.u` / `1b.u 2b.u` -> `r(198)`; `1bn.u#1o.u#co.r`
/// and `ibn.u#1o.u#co.r` still omit explicit `o.`).
#[test]
fn ivreg2_multilevel_nobase_and_structural_omission_match_stata() {
    let probe = &with_writers(
        r###"capture erase __probe.txt
@IVC_WRITER@
@IVREG2_DATA@
local i 0
foreach t in "1.u##co.r##2b.u" "2.u##co.r##1b.u" "1.u##co.r##2o.u" "2.u##co.r##1o.u" "1.u##co.r##2.u" "1b.u##co.r##2.u" "1o.u##co.r##2.u" "1.u##c.r##2b.u" "2.u##c.r##1b.u" "1.u##c.r##2.u" "1.u##c.r##2o.u" "1.u##co.r#2b.u" "2.u##co.r#1b.u" "1.u##co.r#2o.u" "1.u#co.r##2b.u" "2.u#co.r##1b.u" "1.u#co.r##2o.u" "1.u##2b.u##co.r" "1.u##2o.u##co.r" "1.u#2b.u##co.r" "1.u#2o.u##co.r" "1.u##2b.u##c.r" "1.u#2b.u##c.r" "1.u#2.u##c.r" "1.u##co.r##1b.u" "1.u##co.r##1o.u" "1b.u##co.r##1.u" "1o.u##co.r##1.u" "1.u##c.r##1b.u" "1b.u##c.r##1.u" {
	local ++i
	capture ivreg2 y w (d = z q `t'), small
	ivc "s`i' `t'" `=_rc'
}
local i 0
foreach t in "1.u#co.r##2b.u#co.w" "1.u#co.r##co.w#2b.u" "1.u##c.r##2b.u#c.w" "1.u##co.r##2b.u#co.w" "1.u##c.r##2b.u##c.w" "1.u#c.r##2b.u#c.w" "1.u##2b.u#co.r" "2.u##1b.u#co.r" "1.u##1.id##2b.u" "1.u##1.id##2.u" "1.u##2.u##1.id##2.id" "1.u##2b.u##1.id##2b.id" "1.u#co.r##1b.u##co.w" "1.u##co.r##1b.u##co.w" {
	local ++i
	capture ivreg2 y w (d = z q `t'), small
	ivc "m`i' `t'" `=_rc'
}
local i 0
foreach t in "1bn.u##2bn.u" "1bn.u#2bn.u" "1bn.u##2.u" "1.u##2bn.u" "1bn.u#2.u" "1.u#2bn.u" "1bn.u##1bn.u" "1bn.u#1bn.u" "1bn.u#1.u" "1.u#1bn.u" "1bn.u#1o.u" "1o.u#1bn.u" "1bn.u#2o.u" "2o.u#1bn.u" "1bn.u##2o.u" "1bn.u##1o.u" "1bn.u#2bn.u#3.u" "1bn.u#2.u#3.u" "1.u#2bn.u#3.u" "1.u#2.u#3bn.u" "1bn.u#co.r" "1bn.u##co.r" "1bn.u#2bn.u#co.r" "1bn.u##co.r##2bn.u" "1bn.u##c.r##2bn.u" "1bn.u##c.r##2.u" "1bn.u#i.u" "i.u#1bn.u" "1bn.u#ibn.u" "ibn.u#1bn.u" "1bn.u#1o.u#co.r" "1bn.u#2o.u#co.r" "1o.u#1bn.u#co.r" "2o.u#1bn.u#co.r" "ibn.u#1o.u#co.r" "1o.u#ibn.u#co.r" "1bn.u##2bn.u##1bn.id##2bn.id" {
	local ++i
	capture ivreg2 y w (d = z q `t'), small
	ivc "b`i' `t'" `=_rc'
}
local i 0
foreach t in "1.u##2.u" "1.u#2.u" "1.u##2b.u" "1.u##2o.u" "1b.u##2.u" "1o.u##2.u" "1.u 2.u" "1.u 2b.u" "2b.u 1.u" "1.u 2o.u" "1o.u 2.u" "1bn.u 2.u" "1.u 2bn.u" "1bn.u 2o.u" "1.u 2o.u 3.u" "1o.u 2o.u" "1b.u 2o.u" "1o.u 2b.u" "1.u 2b.u r 1.u#c.r 2b.u#c.r" "1.u 2.u r 1.u#c.r 2.u#c.r" "1bn.u 2.u r 1.u#c.r 2.u#c.r" "1.u 2bn.u r 1.u#c.r 2.u#c.r" "1.u 2b.u o.r 1.u#c.r 2b.u#c.r" "1.u 2.u o.r 1.u#c.r 2.u#c.r" "1.u 2b.u r 2b.u#c.r" "1.u 2.u r 1.u#c.r" "1.u 2b.u r 1.u#c.r" "r 1.u#c.r 2.u#c.r" "r 1.u#c.r 2b.u#c.r" "1.u 2.u 1.u#c.r 2.u#c.r" "1.u 2b.u 1.u#c.r 2b.u#c.r" "1b.u r 1.u#c.r" "1b.u r 1b.u#c.r" "1.u 2.u 1.u#1.id 2.u#1.id 1.id" "1.u 2b.u 1.u#1.id 2b.u#1.id 1.id" {
	local ++i
	capture ivreg2 y w (d = z q `t'), small
	ivc "k`i' `t'" `=_rc'
}
local i 0
foreach t in "1bn.u#1b.u" "1b.u#1bn.u" "1bn.u#2b.u" "2b.u#1bn.u" "1bn.u##2b.u" "1bn.u##1b.u" "1bn.u#ib2.u" "ib2.u#1bn.u" "1bn.u 1b.u" "1b.u 1bn.u" "1b.u 2b.u" {
	local ++i
	capture ivreg2 y w (d = z q `t'), small
	ivc "e`i' `t'" `=_rc'
}
capture ivreg2 y w 1.u##co.r##2b.u (d = z e2), small
ivc x1 `=_rc'
capture ivreg2 y w 1bn.u##2bn.u (d = z e2), small
ivc x2 `=_rc'
capture ivreghdfe y w (d = z q 1.u##co.r##2b.u), absorb(id)
ivc hd1 `=_rc'
capture ivreghdfe y w (d = z q 1bn.u##2bn.u), absorb(id)
ivc hd2 `=_rc'
"###,
    );
    run(
        probe_case(r###"gauntlet_w2_ivreg2_multilevel_nobase"###, probe, &[])
            .with_reference_ssc_packages(["ivreghdfe", "reghdfe", "ftools", "ivreg2", "ranktest"]),
    );
}

/// P1 #1-#3:
/// - List-wide explicit `ib*.` bases (`1.u 2.u ib3.u` -> 4 instruments, `_b[d] = 1.7162475`;
///   `ib3.u 1.u 2.u`; `1.u 2.u ib2.u`; `1.u 2.u ib(last).u`; `1.u 2.u ib(freq).u`; `ib1.u 1.u`;
///   `1.u 2.u ib3.u r 1.u#c.r 2.u#c.r`; `1.u 2.u ib3.u#c.r`; `1.u 2.u ib3.u 2b.u` r(198);
///   `1.u 2.u ib3.u ibn.u` r(198)).
/// - Default multi-level bases are assigned once across the full list so cross-token and
///   `##`-collapsed `bn.`/`ibn.` markers always suppress default base selection regardless of order
///   (`1bn.u 1.u#c.r##2.u` and `1.u#c.r##2.u 1bn.u` -> 6 instruments, `_b[d] = 1.7178634`;
///   `ibn.u#1.u##2.u`, `1.u##2.u#ibn.u`, `1.u##2.u ibn.u`, `1.u##2.u 1bn.u` -> 4 instruments).
/// - Sibling `#b.`/`#o.` marks inside a grouped operand propagate to that operand's other
///   combinations (`1.u#(2b.u co.r)` -> 4 instruments, `_b[d] = 1.4477876`; `1.u#(2b.u c.r)` -> 5
///   instruments, `_b[d] = 1.6645812`; `1.u#(2o.u co.r)`, `(2b.u co.r)#1.u`, `1.u#(co.r 2b.u)`,
///   `1.u#(1b.u co.r)`, `1.u#(2b.u co.w)#co.r`, `(2b.u c.w)#1.u#co.r`, `1.u#co.r#(2b.u c.w)`).
#[test]
fn ivreg2_factor_base_override_and_grouped_marks_match_stata() {
    let probe = &with_writers(
        r###"capture erase __probe.txt
@IVC_WRITER@
@IVREG2_DATA@
local i 0
foreach t in "1.u 2.u ib3.u" "ib3.u 1.u 2.u" "1.u 2.u ib1.u" "1.u 2.u ib2.u" "1.u 2.u ib0.u" "ib0.u 1.u 2.u" "1.u 2.u i.u" "i.u 1.u 2.u" "1.u 2.u ibn.u" "ibn.u 1.u 2.u" "1.u 2.u ib(last).u" "ib(last).u 1.u 2.u" "1.u 2.u ib(first).u" "1.u 2.u ib(freq).u" "ib(freq).u 1.u 2.u" "i.u 1.u" "1.u i.u" "ib3.u 1.u" "1.u ib3.u" "ib1.u 1.u" "1.u ib1.u" "ibn.u 1.u" "1.u ibn.u" "ib(last).u 1.u" "1.u ib(last).u" "1.u 2.u ib3.u 3.u" "1.u 2.u ib3.u 3b.u" "1.u 2.u ib3.u r 1.u#c.r 2.u#c.r" "1.u 2.u ib2.u r 1.u#c.r 2.u#c.r" "1.u 2.u ib(last).u r 1.u#c.r 2.u#c.r" "1.u 2.u ib3.u#c.r" "1.u 2.u r ib3.u#c.r" {
	local ++i
	capture ivreg2 y w (d = z q `t'), small
	ivc "f`i' `t'" `=_rc'
}
local i 0
foreach t in "1bn.u 1.u#c.r##2.u" "1.u#c.r##2.u 1bn.u" "2bn.u 1.u#c.r##2.u" "1.u#c.r##2.u 2bn.u" "ibn.u#1.u##2.u" "1.u##2.u#ibn.u" "1.u##ibn.u#2.u" "ibn.u##1.u#2.u" "ibn.u 1.u##2.u" "1.u##2.u ibn.u" "1bn.u 1.u##2.u" "1.u##2.u 1bn.u" "1bn.u 1.u##co.r##2.u" "1.u##co.r##2.u 1bn.u" "1.u##2.u" {
	local ++i
	capture ivreg2 y w (d = z q `t'), small
	ivc "n`i' `t'" `=_rc'
}
local i 0
foreach t in "1.u#(2b.u co.r)" "1.u#(2b.u c.r)" "1.u#(2o.u co.r)" "1.u#(2o.u c.r)" "1.u#(2.u co.r)" "1.u#(2.u c.r)" "(2b.u co.r)#1.u" "(2o.u co.r)#1.u" "1.u#(co.r 2b.u)" "1.u#(co.r 2o.u)" "1b.u#(2.u co.r)" "1o.u#(2.u co.r)" "1.u##(2b.u co.r)" "1.u##(2o.u co.r)" "1.u##(2.u co.r)" "1.u#(2b.u c.w)#co.r" "1.u#co.r#(2b.u c.w)" "1.u#(2b.u co.w)#co.r" "(2b.u c.w)#1.u#co.r" "(2b.u co.w)#1.u#co.r" "1.u#(2b.u co.r)#c.w" "1.u#(2b.u co.r)#co.w" "1.u#(1b.u co.r)" "1.u#(1o.u co.r)" "1.u#(co.r 1b.u)" "1.u#(co.r 1o.u)" {
	local ++i
	capture ivreg2 y w (d = z q `t'), small
	ivc "g`i' `t'" `=_rc'
}
local i 0
foreach t in "1.u 2.u ib3.u 2b.u" "1.u 2.u ib3.u ibn.u" "1.u 2.u ibn.u ib3.u" {
	local ++i
	capture ivreg2 y w (d = z q `t'), small
	ivc "e`i' `t'" `=_rc'
}
capture ivreg2 y w 1.u 2.u ib3.u (d = z e2), small
ivc x1 `=_rc'
capture ivreg2 y w 1bn.u 1.u#c.r##2.u (d = z e2), small
ivc x2 `=_rc'
capture ivreg2 y w 1.u#(2b.u co.r) (d = z e2), small
ivc x3 `=_rc'
capture ivreghdfe y w (d = z q 1.u#(2b.u co.r)), absorb(id)
ivc hd1 `=_rc'
capture ivreghdfe y w (d = z q 1bn.u 1.u#c.r##2.u), absorb(id)
ivc hd2 `=_rc'
"###,
    );
    run(probe_case(
        r###"gauntlet_w2_ivreg2_factor_base_and_grouped_marks"###,
        probe,
        &[],
    )
    .with_reference_ssc_packages(["ivreghdfe", "reghdfe", "ftools", "ivreg2", "ranktest"]));
}

/// P1 #1 & #2:
/// - Bare parenthesized groups `(...)` start a new Stata binding block while ungrouped
///   tokens after `)` stay in that block, so `ib1.u (1.u 2.u)` and `ib1.u (1.u ib2.u)` both keep
///   all 18 instruments (`_b[d] = 2.4134297`, `_se[d] = 0.1286710`, and `noconstant` too), while
///   ungrouped `ib1.u 1.u 2.u` and reversed `(1.u 2.u) ib1.u` keep 3 (`1.3306364`), `(1.u 2.u)
///   ib3.u` keeps 4, `ib3.u (1.u 2.u)` / `i.u (1.u 2.u)` / `ib1.u (2b.u)` / `ib1.u (1bn.u 2.u)` /
///   `(1.u 2.u) (ib3.u)` return `r(198)`, `i.u (1.u 2.u)` under `if u>=1` succeeds (17 instruments),
///   `1.u (2.u 3.u)` makes `2b.u` base, `(1.u) (2.u)` keeps both active, and `1.u (1b.u 2.u)`
///   keeps Block 1's active `1.u`.
/// - `ib(freq).` counts unweighted observations inside the active estimation sample
///   (`in 1/35`, `if _n<=35`, missing values in `y`, `if u!=5`, and `[fw|aw|pw]` weights), so
///   `3.u 5.u ib(freq).u` selects base `3` under `in 1/35` and `if _n<=35` (`_b[d] = 1.4815508`,
///   `_se[d] = 0.5711113`) while selecting base `5` on the unrestricted 96-row sample (`1.1650388`).
#[test]
fn ivreg2_grouped_binding_blocks_and_sample_freq_base_match_stata() {
    let probe = &with_writers(
        r###"capture erase __probe.txt
@IVC_WRITER@
@IVREG2_DATA@
local i 0
foreach t in "ib1.u (1.u 2.u)" "(1.u 2.u) ib1.u" "ib1.u 1.u 2.u" "1.u 2.u ib1.u" "ib1.u (1.u ib2.u)" "(1.u ib2.u) ib1.u" "ib1.u (ib2.u)" "(ib2.u) ib1.u" "i.u (1.u 2.u)" "(1.u 2.u) i.u" "ib3.u (1.u 2.u)" "(1.u 2.u) ib3.u" "(1.u 2.u) (3.u)" "(1.u 2.u) (2b.u)" "(1.u) (2.u)" "(1.u) (2b.u)" "1b.u (2b.u)" "(1b.u) (2b.u)" "(1b.u) 2b.u" "(1bn.u) 1b.u" "1b.u (1bn.u)" "ib1.u (1bn.u 2.u)" "(1bn.u 2.u) ib1.u" "ib1.u (2b.u)" "(2b.u) ib1.u" "(1.u 2.u) (ib3.u)" "(ib3.u) (1.u 2.u)" "(1.u 2.u) (ib1.u)" "1.u (ib1.u)" "ib1.u (1.u) (2.u)" "1.u (2.u) ib3.u" "(1.u 2.u) ib(last).u" "ib(last).u (1.u 2.u)" "1.u (2.u 3.u)" "(1.u 2.u) 3.u" "(1.u 2b.u) (1.u 2.u)" "1.u (1b.u 2.u)" "(1.u 2.u) (1.u 2.u)" "1.u 2.u (1.u#c.r 2.u#c.r) r" "ib1.u (1.u 2.u) r" "ib1.u (1.u 2.u) 3.u" "ib1.u (1.u 2.u) ib3.u" "1.u (2.u) 3.u" "ib1.u (1.u ib2.u) 3.u" "(1.u 2.u) (ib2.u 3.u)" "ib1.u (2.u 3.u) 1.u" "((ib1.u) (1.u 2.u))" "(1.u (2.u 3.u))" "ib1.u (1.u (2.u 3.u))" "ib1.u#c.r (ib2.u#c.r)" "ib2.u#c.r (1.u 2.u)" "ib1.u (ib2.u#c.r)" "ib1.u (ibn.u#c.r)" "ib1.u#c.r (ib2.u)" "1.u 2.u (ib2.u#c.r)" "(1.u 2.u) (ib2.u#c.r)" "1.u (2.u 1.id 2.id) ib3.id" "ib1.u (ib2.u 3.u)" "ib1.u (3.u ib2.u)" {
	local ++i
	capture ivreg2 y w (d = z q `t'), small
	ivc "g`i' `t'" `=_rc'
}
capture ivreg2 y w (d = z q ib1.u (1.u ib2.u)), small noconstant
ivc nc1 `=_rc'
capture ivreg2 y w (d = z q ib1.u (1.u 2.u)), small noconstant
ivc nc2 `=_rc'
capture ivreg2 y w (d = z q i.u (1.u 2.u)) if u>=1, small
ivc sc1 `=_rc'
capture ivreg2 y w (d = z q ib1.u (1.u 2.u)) if u!=1, small
ivc sc2 `=_rc'
capture ivreg2 y w (d = z q 3.u 5.u ib(freq).u) in 1/35, small
ivc f1 `=_rc'
capture ivreg2 y w (d = z q 3.u 5.u ib(freq).u) if _n<=35, small
ivc f2 `=_rc'
capture ivreg2 y w (d = z q 3.u 5.u ib(freq).u), small
ivc f3 `=_rc'
capture ivreg2 y w (d = z q 3.u 5.u ib(freq).u) if u!=5 | _n<=25, small
ivc f4 `=_rc'
gen double miss_y = y
replace miss_y = . if _n > 35
capture ivreg2 miss_y w (d = z q 3.u 5.u ib(freq).u), small
ivc f5 `=_rc'
gen byte wt = cond(u==3, 10, 1)
capture ivreg2 y w (d = z q 3.u 5.u ib(freq).u) [fw=wt], small
ivc f6 `=_rc'
capture ivreg2 y w (d = z q 3.u 5.u ib(freq).u) [aw=wt], small
ivc f7 `=_rc'
capture ivreg2 y w (d = z q 3.u 5.u ib(freq).u) [pw=wt], small
ivc f8 `=_rc'
capture ivreg2 y w (d = z q 3.u 5.u ib(freq).u) if u!=5, small
ivc f9 `=_rc'
capture ivreg2 y w (d = z q 3.u 5.u ib(last).u) if u!=5, small
ivc f10 `=_rc'
capture ivreg2 y w (d = z q 3.u 5.u ib(first).u) if u!=3, small
ivc f11 `=_rc'
capture ivreg2 y w 3.u 5.u ib(freq).u (d = z e2) in 1/35, small
ivc x1 `=_rc'
capture ivreghdfe y w (d = z q 3.u 5.u ib(freq).u) in 1/35, absorb(id)
ivc hd1 `=_rc'
capture ivreghdfe y w (d = z q ib1.u (1.u 2.u)), absorb(id)
ivc hd2 `=_rc'
"###,
    );
    run(probe_case(
        r###"gauntlet_w2_ivreg2_grouped_blocks_and_sample_freq"###,
        probe,
        &[],
    )
    .with_reference_ssc_packages(["ivreghdfe", "reghdfe", "ftools", "ivreg2", "ranktest"]));
}

/// P1 #1–#3:
/// - Source-position ordering across binding blocks so trailing unparenthesized
///   duplicates do not override earlier parenthesized explicit omissions (`1.u#c.r (1o.u) 1.u` ->
///   3 instruments, `1.319147077`, while `1.u#c.r 1.u (1o.u)` and `1.u#c.r (1.u) 1o.u` keep 4).
/// - Per-block lower-order structural
///   omission across all term signatures (including `SingleLevel`, `#bn.`, `o.`, and lower-order
///   interactions) matches Stata without leaking across parenthesized binding blocks:
///   `i.g#i.h 1.g` -> 7 (`1.855996152`), `i.g#i.h 1bn.g` -> 7, `ibn.g#i.h 1.g` -> 7,
///   `i.g#i.h#i.k 1.g` -> 16, `i.g#i.h#i.k 1.g 1.h` -> 17 (`2.024710079`),
///   `i.g#i.h#i.k 1.g#1.h` -> 10, `i.g#i.h#c.r 1.g#c.r` -> 7,
///   `i.u#i.id (2b.u) 1.u` -> 91, `i.u#i.id (1b.u) 1.u 3.u` -> 90,
///   `i.g#c.r 1.g (i.g#i.h)` -> 11 (`1.159696977`), `i.u#c.r (2b.u) 1.u` -> 20 (`2.295136821`).
/// - Cross-block base validation covers
///   `#bn.` inside interactions when a single-level interaction atom carries the smallest observed
///   sample level OR a level absent from the sample (`i.g#c.r (2b.g) 1.g (3bn.g#c.r)`,
///   `3bn.g#c.r (i.g)`, `0bn.g#c.r (i.g) if g>=1`, `0bn.u#c.r (0b.u)`,
///   `0.u#c.r 1bn.u#c.r (i.u)`, `1bn.u#c.r (i.u) if u>=1` -> `r(198)`, while observed non-min
///   `1bn.u#c.r (i.u)` and `1bn.u#c.r 2.u#c.r (i.u)` succeed!), and explicit `#b.` marks on
///   multi-level interactions.
/// - Per-block expansion with source-order
///   first-occurrence-wins cell deduplication preserves earlier omitted interaction cells across
///   blocks (`1o.g#co.r (i.g#c.r)` -> 2, `1.320571332`; `1o.g#co.r (i.g#c.r r)` -> 2;
///   `1o.u#co.r (i.u#c.r) if u<2` -> 3; `i.u#c.r (1o.u#co.r) if u<2` -> 4;
///   `1o.u (i.u) if u<2` -> 2, `0.630982729`; `i.u (1o.u) if u<2` -> 3, `0.778910803`) while
///   keeping cross-block lower-order omissions isolated (`1o.g#co.r (i.g#c.r) r` -> 3,
///   `1.213751847`; `1.g (i.g#c.r o.r) i.k#c.r` -> 4; `i.k#c.r 1.g (i.g#c.r o.r)` -> 5).
/// - `ivreghdfe` drops absorbed singletons BEFORE resolving sample-dependent
///   factor bases (`ib(freq).`, `i.`, `ib(first).`, `ib(last).`), matching Stata on
///   `fe = cond(u==3, 100+_n, id)` (`3.u 5.u ib(freq).u in 1/35` -> base 5, 2 instruments,
///   `1.207739195`).
#[test]
fn ivreg2_review10_block_ordering_interaction_bases_and_singletons_match_stata() {
    let probe = &with_writers(
        r###"capture erase __probe.txt
capture program drop ivc
program ivc
	args tag rc
	tempname o
	file open `o' using "__probe.txt", write text append
	if `rc' != 0 {
		file write `o' "`tag' rc `rc'" _n
		file close `o'
		exit
	}
	file write `o' "`tag' rc 0 N " (e(N)) " b" %14.8g (_b[d]) " se" %14.8g (_se[d])
	foreach s in df_m df_r rankzz exexog_ct inexog_ct endog_ct j jdf idstat cdf {
		file write `o' " `s'=" %14.8g (e(`s'))
	}
	file write `o' " dups=[`e(dups)']" _n
	file close `o'
end
@IVREG2_DATA@
gen fe = cond(u==3, 100+_n, id)
gen fe5 = cond(u==5, 200+_n, id)
gen fe0 = cond(u==0, 300+_n, id)
gen u_small = mod(_n, 3)
gen fe_s = cond(u_small==0, 400+_n, id)
gen g = mod(u, 3)
gen h = mod(id, 3)
gen k = mod(r, 2)
local i 0
foreach t in "1.u#c.r (1o.u) 1.u" "1.u#c.r 1.u (1o.u)" "1.u#c.r (1.u) 1o.u" "1o.u (1.u)" "1.u (1o.u)" "1o.u (1.u 2.u)" "1.u (1o.u 2.u)" "2o.u (1.u 2.u)" "1.u#c.r (2.u 3.u) 1.u" "1.u#c.r (1o.u) 1.u 2.u" "i.u#c.r (1o.u) 1.u" "i.u#c.r (2b.u) 1.u" "i.u#c.r (2b.u)" "i.u#c.r 1.u (2b.u)" "ib0.u#c.r (2b.u) 1.u" "ib1.u#c.r (2b.u) 1.u" "i.u#c.r (1.u 2.u)" "i.u#c.r (1.u 2.u) 3.u" "i.u#c.r (ib2.u) 1.u" "ib(last).u#c.r (2b.u) 1.u" "i.u#c.r (2b.u) 1.u 3.u" "i.u#c.r 2.u 3.u (2b.u)" "ib2.u#c.r 1.u 3.u" "i.u#c.r 1.u 3.u" "0bn.u#c.r (0b.u)" "0bn.u#c.r (1b.u)" "0bn.u#c.r (ib1.u)" "0bn.u#c.r (1.u 2.u)" "0bn.u#c.r (0b.u#c.r)" "0bn.u#c.r (1.u#c.r 2.u#c.r)" "0bn.u#c.r (1b.u#c.r 2.u#c.r)" "1bn.u#c.r (i.u)" "1bn.u#c.r (0b.u)" "1bn.u#c.r (1b.u)" "1bn.u#c.r 2.u#c.r (i.u)" "0.u#c.r 1bn.u#c.r (i.u)" "1bn.u#c.r 1.u (i.u)" "1bn.u (i.u)" "ibn.u#c.r (i.u)" "1.u (2b.u#c.r) 1b.u#c.r" "1b.u (2b.u#c.r) 1.u#c.r" "1.u 2.u (2b.u#c.r) 1.u#c.r" "1.u 1b.u#c.r (2b.u#c.r)" "1.u (2b.u#c.r) 1.u#c.r" "1b.u (2b.u#c.r 3.u#c.r)" "1b.u (2.u#c.r 3.u#c.r)" "1b.u#c.r (2b.u#c.r 3.u#c.r)" "2b.u#c.r 3.u#c.r (1b.u)" "1b.u (2b.u#c.r) (1.u#c.r)" "(1.u) (2b.u#c.r) 1b.u#c.r" "1o.u (i.u)" "1o.u (ib0.u)" "1o.u (ib1.u)" "ib0.u (1o.u)" {
	local ++i
	capture ivreg2 y w (d = z q `t'), small
	ivc "m`i' `t'" `=_rc'
}
capture ivreg2 y (d = i.g#i.h#i.k 1.g 1.h)
ivc r11_1 `=_rc'
capture ivreg2 y (d = i.g#c.r 1.g (i.g#i.h))
ivc r11_2 `=_rc'
capture ivreg2 y (d = 1bn.u#c.r (i.u))
ivc r11_3a `=_rc'
capture ivreg2 y w (d = z q 1bn.u#c.r (i.u)) if u>=1, small
ivc r11_3b `=_rc'
capture ivreg2 y (d = 1o.g#co.r (i.g#c.r) r)
ivc r11_4 `=_rc'
capture ivreg2 y (d = i.g#c.r (2b.g) 1.g (3bn.g#c.r))
ivc r12_1a `=_rc'
capture ivreg2 y (d = 3bn.g#c.r (i.g))
ivc r12_1b `=_rc'
capture ivreg2 y (d = 0bn.g#c.r (i.g)) if g>=1
ivc r12_1c `=_rc'
capture ivreg2 y (d = 1bn.g#c.r (i.g))
ivc r12_1d `=_rc'
capture ivreg2 y (d = i.g#i.h 1.g)
ivc r12_2a `=_rc'
capture ivreg2 y (d = i.g#i.h 1bn.g)
ivc r12_2b `=_rc'
capture ivreg2 y (d = ibn.g#i.h 1.g)
ivc r12_2c `=_rc'
capture ivreg2 y (d = i.g#i.h#i.k 1.g)
ivc r12_2d `=_rc'
capture ivreg2 y (d = i.g#i.h#i.k 1.g#1.h)
ivc r12_2e `=_rc'
capture ivreg2 y (d = i.g#i.h#c.r 1.g#c.r)
ivc r12_2f `=_rc'
capture ivreg2 y w (d = z q i.u#i.id (2b.u) 1.u), small
ivc r12_2g `=_rc'
capture ivreg2 y w (d = z q i.u#i.id (1b.u) 1.u 3.u), small
ivc r12_2h `=_rc'
capture ivreg2 y (d = 1o.g#co.r (i.g#c.r))
ivc r12_3a `=_rc'
capture ivreg2 y (d = 1o.g#co.r (i.g#c.r r))
ivc r12_3b `=_rc'
capture ivreg2 y w (d = z q 1o.u#co.r (i.u#c.r)) if u<2, small
ivc r12_3c `=_rc'
capture ivreg2 y w (d = z q i.u#c.r (1o.u#co.r)) if u<2, small
ivc r12_3d `=_rc'
capture ivreg2 y (d = 1.g (i.g#c.r o.r) i.k#c.r)
ivc r12_3e `=_rc'
capture ivreg2 y (d = i.k#c.r 1.g (i.g#c.r o.r))
ivc r12_3f `=_rc'
capture ivreg2 y (d = 1.g (i.g#c.r i.h#c.r r))
ivc r12_3g `=_rc'
capture ivreg2 y w (d = z q 1o.u (i.u)) if u<2, small
ivc o1 `=_rc'
capture ivreg2 y w (d = z q i.u (1o.u)) if u<2, small
ivc o2 `=_rc'
capture ivreg2 y w (d = z q 1o.u (i.u)) if u<2, small noconstant
ivc o3 `=_rc'
capture ivreg2 y w (d = z q 1o.u (ibn.u)) if u<2, small
ivc o4 `=_rc'
capture ivreg2 y w (d = z q 1o.u (ib1.u)) if u<2, small
ivc o5 `=_rc'
capture ivreghdfe y w (d = z q 3.u 5.u ib(freq).u) in 1/35, absorb(fe)
ivc h1 `=_rc'
capture ivreghdfe y w (d = z q ib(freq).u) in 1/35, absorb(fe)
ivc h3 `=_rc'
capture ivreghdfe y w (d = z q ib(freq).u (5.u 6.u)) in 1/35, absorb(fe)
ivc h4 `=_rc'
capture ivreghdfe y w (d = z q 3.u 5.u ib(freq).u) in 1/35, absorb(fe5)
ivc h5 `=_rc'
capture ivreghdfe y w (d = z q i.u (1.u 2.u)) in 1/35, absorb(fe0)
ivc h6 `=_rc'
capture ivreghdfe y w (d = z q i.u_small (1.u_small 2.u_small)), absorb(fe_s)
ivc h7 `=_rc'
capture ivreghdfe y w (d = z q ib(first).u_small (1.u_small 2.u_small)), absorb(fe_s)
ivc h8 `=_rc'
capture ivreghdfe y w 3.u 5.u ib(freq).u (d = z e2) in 1/35, absorb(fe)
ivc h9 `=_rc'
capture ivreghdfe y w (d = z q 1o.u (i.u)) if u<2, absorb(id)
ivc h10 `=_rc'
* Review #16 unified fvexpand / ivreghdfe pre-FE collinearity & r(2001) boundary:
gen g_u = mod(u, 3)
gen h_fe = mod(id, 3)
capture ivreghdfe y w (d = z q 0.h_fe 2.h_fe (0b.h_fe ib1.g_u)) in 1/35, absorb(fe0)
ivc h11 `=_rc'
capture ivreghdfe y w (d = z q i.u#c.r ib(first).g_u ib(last).h_fe ib(first).u) in 1/35, absorb(id)
ivc h12 `=_rc'
* Review #13 P1 #1-#4 (first-owner binding across all vars, continuous interaction dedup, savefirst column order):
clear
set obs 36
gen g = mod(_n,3)
gen h = mod(floor((_n-1)/3),3)
gen k = mod(floor((_n-1)/9),2)
gen r = mod(5*_n,11)
gen d = r + g + cos(_n)
gen y = d + g + 2*h + sin(_n)
gen a = h==1
gen b = g==2
capture ivreg2 y (d = 1.g (i.g#c.r) o.r)
ivc r13_1a `=_rc'
capture ivreg2 y (d = o.r 1.g (i.g#c.r))
ivc r13_1b `=_rc'
capture ivreg2 y (d = 1.g (i.g#c.r) (i.h#c.r) o.r)
ivc r13_1c `=_rc'
capture ivreg2 y (d = 1.g (i.g#i.h) 1.h)
ivc r13_1d `=_rc'
capture ivreg2 y (d = r (1.h#c.r) i.g#i.h#c.r)
ivc r13_2a `=_rc'
capture ivreg2 y (d = r 1.h#c.r i.g#i.h#c.r)
ivc r13_2b `=_rc'
capture ivreg2 y (d = (1.h#c.r) i.g#i.h#c.r)
ivc r13_2c `=_rc'
capture ivreg2 y (d = r (i.h#c.r) i.g#i.h#c.r)
ivc r13_2d `=_rc'
capture ivreg2 y (d = 1.g (co.r#co.r 1.g) c.r#c.r)
ivc r13_3a `=_rc'
capture ivreg2 y (d = 1.g (c.r#c.r 1.g) co.r#co.r)
ivc r13_3b `=_rc'
capture ivreg2 y (d = r (co.r#co.r) c.r#c.r)
ivc r13_3c `=_rc'
capture ivreg2 y (d = r (c.r#c.r) co.r#co.r)
ivc r13_3d `=_rc'
capture ivreg2 y (d = 1.g (a 1.h 1.g)), savefirst
ivc r13_4a `=_rc'
local sf_ex1 = strtrim(e(exexog1))
estimates restore _ivreg2_d
tempname o
file open `o' using "__probe.txt", write text append
file write `o' "r13_4a_sf ex1=[`sf_ex1'] ba=" %14.8g (_b[a]) " bh=" %14.8g (_b[1.h]) _n
file close `o'
capture ivreg2 y (d = 1.g (1.h a 1.g)), savefirst
local sf_ex1 = strtrim(e(exexog1))
estimates restore _ivreg2_d
file open `o' using "__probe.txt", write text append
file write `o' "r13_4b_sf ex1=[`sf_ex1'] ba=" %14.8g (_b[a]) " bh=" %14.8g (_b[1.h]) _n
file close `o'
capture ivreg2 y (d = 1.g (a 2.g 1.h)), savefirst
local sf_ex1 = strtrim(e(exexog1))
estimates restore _ivreg2_d
file open `o' using "__probe.txt", write text append
file write `o' "r13_4c_sf ex1=[`sf_ex1'] ba=" %14.8g (_b[a]) " bh=" %14.8g (_b[1.h]) _n
file close `o'
capture ivreg2 y (d = 1.g (b 2.g)), savefirst
local sf_ex1 = strtrim(e(exexog1))
estimates restore _ivreg2_d
file open `o' using "__probe.txt", write text append
file write `o' "r13_4d_sf ex1=[`sf_ex1'] bb=" %14.8g (_b[b]) _n
file close `o'
capture ivreg2 y (d = 1.g b 2.g), savefirst
local sf_ex1 = strtrim(e(exexog1))
estimates restore _ivreg2_d
file open `o' using "__probe.txt", write text append
file write `o' "r13_4e_sf ex1=[`sf_ex1'] bb=" %14.8g (_b[b]) _n
file close `o'
* Review #14 P1 #1-#3 (cross-block duplicate plain structural_only, transitive paren sep_vars, separate factor/continuous namespaces):
capture ivreg2 y (d = o.r (i.g##c.r))
ivc r14_1a `=_rc'
capture ivreg2 y (d = r (i.g##c.r))
ivc r14_1b `=_rc'
capture ivreg2 y (d = o.r (i.g#c.r r))
ivc r14_1c `=_rc'
capture ivreg2 y o.r (i.g##c.r) (d = h k)
ivc r14_1d `=_rc'
capture ivreg2 y (d = 1.g (1.g#c.r i.h#c.r) o.r)
ivc r14_2a `=_rc'
capture ivreg2 y (d = 1.g (1.g#c.r) (i.h#c.r) o.r)
ivc r14_2b `=_rc'
capture ivreg2 y (d = (1.g) (1.g#c.r i.h#c.r) o.r)
ivc r14_2c `=_rc'
capture ivreg2 y (d = 1.g (1.g#1.h) (1.h#c.r i.k#c.r) o.r)
ivc r14_2d `=_rc'
capture ivreg2 y (d = o.h (i.g#i.h) 1.h), savefirst
ivc r14_3a `=_rc'
estimates restore _ivreg2_d
file open `o' using "__probe.txt", write text append
file write `o' "r14_3a_sf b1h=" %14.8g (_b[1.h]) _n
file close `o'
capture ivreg2 y (d = h (i.g#i.h) 1.h)
ivc r14_3b `=_rc'
capture ivreg2 y (d = 1.h (i.g#c.h) o.h)
ivc r14_3c `=_rc'
capture ivreg2 y (d = o.h (i.g#c.h) 1.h)
ivc r14_3d `=_rc'
* Review #15 P1 #1-#2 (continuous-only paren transitive closure + shared outer base scope for new factor vars):
capture ivreg2 y (d = 1.g (h#g ibn.g 1o.h))
ivc r15_1a `=_rc'
capture ivreg2 y (d = i.k (g#k ib2.g) 0b.g#k)
ivc r15_1b `=_rc'
capture ivreg2 y (d = h#k (g#k ib2.g) h#g)
ivc r15_1c `=_rc'
capture ivreg2 y (d = c.g#h (g#h) ib2.g g#h)
ivc r15_2a `=_rc'
capture ivreg2 y (d = h#c.g (1o.g#h) 1b.g h#0b.g)
ivc r15_2b `=_rc'
capture ivreg2 y (d = h#g ibn.g 1o.h)
ivc r15_3a `=_rc'
capture ivreg2 y (d = 1.g (h#g ib2.g 1o.h))
ivc r15_3b `=_rc'
capture ivreg2 y (d = 1.g (h#g 1o.h))
ivc r15_3c `=_rc'
capture ivreg2 y (d = 1.g (h#g ib2.h) 1.h)
ivc r15_3d `=_rc'
capture ivreg2 y (d = 1.g (h#g 1.h) 2.h)
ivc r15_3e `=_rc'
capture ivreg2 y (d = h#k (g#k ib2.g) 1.g)
ivc r15_3f `=_rc'
capture ivreg2 y (d = h#k (g#k) (ib2.g) h#g)
ivc r15_3g `=_rc'
capture ivreg2 y (d = h#k (g#k ib2.g) (h#g))
ivc r15_3h `=_rc'
capture ivreg2 y (d = r (1.h#c.r ib2.h) i.g#i.h#c.r)
ivc r15_3i `=_rc'
capture ivreg2 y (d = r (2b.h#c.r) i.g#i.h#c.r)
ivc r15_3j `=_rc'
capture ivreg2 y (d = 1.k (1.g#k 1.g) h#g)
ivc r15_3k `=_rc'
capture ivreg2 y (d = 1.g (h#g ibn.g 1o.h) i.k#h)
ivc r15_3l `=_rc'
capture ivreg2 y (d = i.k (g#k 1.g ib2.g) 0b.g#k)
ivc r15_3m `=_rc'
capture ivreg2 y (d = i.k (g#k 1.g ib2.g) h#g)
ivc r15_3n `=_rc'
* Unified Stata fvexpand + ivreg2 reconciliation (12 baseline counterexamples + 2000-case fuzzer classes):
capture ivreg2 y (d = (i.g##i.h) (1.g##i.h 2b.g#k ib2.g##c.h) (o.g) 0.g)
ivc f003 `=_rc'
capture ivreg2 y (d = i.g##c.h co.h#0b.g)
ivc f029 `=_rc'
capture ivreg2 y (d = (i.h##c.h i.h#c.r) (ibn.h#co.g 3bn.h) (0.h) 0o.h)
ivc f040 `=_rc'
capture ivreg2 y (d = (co.g#1o.h) (ibn.h o.g) (1bn.h c.g#ibn.k ib1.g) 1bn.k#2b.h)
ivc f056 `=_rc'
capture ivreg2 y (d = (2bn.g) (1o.k#i.g 1.g##i.h ib0.g#0o.k) ibn.k#0bn.k#co.r)
ivc f063 `=_rc'
capture ivreg2 y (d = ib2.g#co.h i.h#2.h (2o.g#co.g) ib0.k)
ivc f072 `=_rc'
capture ivreg2 y (d = (o.g) 1.g##c.r (1o.g#c.h 0b.g 1o.k#ib0.k) 1.k)
ivc f143 `=_rc'
capture ivreg2 y (d = (2.h#g) 0o.g#ib0.k)
ivc f145 `=_rc'
capture ivreg2 y (d = (0o.k#2o.h 0.h) 1b.k#ib2.h (i.h 1bn.h))
ivc f180 `=_rc'
capture ivreg2 y (d = 2.h (ib1.k#co.g))
ivc f184 `=_rc'
capture ivreg2 y (d = ib2.g##i.h 1o.h#ib2.g)
ivc f211 `=_rc'
capture ivreg2 y (d = 2b.g#co.r 1.g##c.r (ib1.h) ib2.g##co.r)
ivc f235 `=_rc'
* Double-hash single-level base omission & interaction merging:
capture ivreg2 y (d = (ibn.g##1b.k#co.r 1o.k) co.h#c.r#k g#i.k#2o.g c.h#(2.k i.h)) if g!=0 | h==2
ivc f_dh1 `=_rc'
capture ivreg2 y (d = (1b.g##i.k#0o.h) i.h#ibn.h (i.k#k ib0.k) (co.g))
ivc f_dh2 `=_rc'
capture ivreg2 y (d = (ib(last).g 1o.h)##ibn.k 1o.g#2bn.k 2o.h)
ivc f_dh3 `=_rc'
capture ivreg2 y (d = co.g##h#1b.k 0.h#2.h i.(k h))
ivc f_dh4 `=_rc'
capture ivreg2 y (d = 2.g#g h ib(last).k##1b.g 1.g#0.k) if g>=1
ivc f_dh5 `=_rc'
capture ivreg2 y (d = ibn.k#1o.h#2bn.h 1o.g##3.g 3bn.h#3.g#2.k 0.g##i.h a)
ivc f_dh6 `=_rc'
capture ivreg2 y oc.h##c.r (d = i.(k g) 0.k##i.g##ibn.k r)
ivc f_dh7 `=_rc'
capture ivreg2 y (d = (b ibn.h) 2.k##i.g 2.g##ibn.k##i.g)
ivc f_dh8 `=_rc'
capture ivreg2 y (d = co.r#0.h#1o.k 3o.g##ibn.k##0o.k a c.r#c.a##0.k i.g##0o.k)
ivc f_dh9 `=_rc'
* Next-paren scratch-slot seeding & pre-token guard:
capture ivreg2 y (d = (1o.h i.k)##i.g 1o.h##co.g#3.h c.r (ib0.h c.r#(3o.g 2.g)) (0o.g)) if _n<=28
ivc f_sd1 `=_rc'
capture ivreg2 y (d = (ib1.h 1o.k)#1.h c.(g r) (c.g i.k#1o.k#c.h) (co.r#co.h 2.h#1b.h#ib1.k) 0.h##c.g (i.h#i.k (1.g ib(first).h)#0o.k))
ivc f_sd2 `=_rc'
capture ivreg2 y (d = (ibn.g#co.g ib1.k##co.r#i.k) 1.g#i.g ((ibn.h#i.h) c.g#g)) if h!=2
ivc f_sd3 `=_rc'
capture ivreg2 y (d = (o.(g r) ib1.g#1.h##1b.h co.h) (3.g i.h)) if k==1 | g!=2
ivc f_sd4 `=_rc'
* Repeated-factor narrowing, grouped marks, oc. in interactions, bn. tagging, swapped-order canonicalization, savefirst omitted cols:
capture ivreg2 y (d = c.h#co.h o.(g r) i.h#(2b.h k) 1b.g co.r) if g>=1
ivc f_gr1 `=_rc'
capture ivreg2 y (d = (co.g) (i.h 2bn.k)#(0.h oc.h)) if _n<=28, noconstant
ivc f_gr2 `=_rc'
capture ivreg2 y (d = ibn.k#(i.g 1bn.k) 1.g#2.h h 0.h#ibn.g##ib(first).h c.r h), noconstant
ivc f_gr3 `=_rc'
capture ivreg2 y (d = ((i.g 3bn.g)##(c.h 0.k))) if g!=0 | h==2
ivc f_gr4 `=_rc'
capture ivreg2 y (d = (i.h) (2bn.k i.k)#(2bn.h co.r)) if k==1 | g!=2
ivc f_gr5 `=_rc'
capture ivreg2 y (d = 1.g#2.k (i.k#i.g) r)
ivc f_sw1 `=_rc'
capture ivreg2 y (d = 1.h#0.k (1o.k#3o.h) r)
ivc f_sw2 `=_rc'
capture ivreg2 y (d = (c.r#ibn.k a) 2o.h 0o.k), savefirst
ivc f_sf1 `=_rc'
local sf_ex1 = strtrim(e(exexog1))
estimates restore _ivreg2_d
file open `o' using "__probe.txt", write text append
file write `o' "f_sf1_sf ex1=[`sf_ex1'] ba=" %14.8g (_b[a]) _n
file close `o'
capture ivreg2 y (d = (b 1.h) 2.h#1bn.h (o.a 0b.k)), savefirst
ivc f_sf2 `=_rc'
local sf_ex1 = strtrim(e(exexog1))
estimates restore _ivreg2_d
file open `o' using "__probe.txt", write text append
file write `o' "f_sf2_sf ex1=[`sf_ex1'] ba=" %14.8g (_b[a]) " bb=" %14.8g (_b[b]) _n
file close `o'
"###,
    );
    run(probe_case(
        r###"gauntlet_w2_ivreg2_review10_blocks_and_singletons"###,
        probe,
        &[],
    )
    .with_reference_ssc_packages(["ivreghdfe", "reghdfe", "ftools", "ivreg2", "ranktest"]));
}

#[test]
fn ivreg2_review16_fw_crosslist_weakid_absent_base_savefirst_parens_match_stata() {
    // Pins all 6 P1 findings + 2 extra observables +
    // neighboring controls against live StataNow/SE 19.5 (`ivreg2` / `ivreghdfe`):
    // - P1 #1: `[fw]`/`[aw]`/`[pw]` observation counts in `ivreghdfe`/`ivreg2` `r(2001)` checks,
    //   post-FE physical rank exhaustion (`rankzz`), and exact-fit `e(F) = .` (+ `keepsing` r(198)).
    // - P1 #2 + Extra #1: cross-list shared factors & swapped interaction ordering across
    //   `(exog, endog, inst)` (`i.g#i.h (d 1.g = q r)`, `1.g#2.h (d 2.h#1.g = r q)` -> `_b[2.h#1.g]`),
    //   `e(b)` stripe canonicalization, and cross-list base propagation/conflict rules.
    // - `ivreghdfe` weak-ID `e(cdf)`/`e(widstat)`/`e(rkf)`/`e(idp)`/`e(j)` scaling when
    //   FE-collinear instruments/exog vanish after FE absorption, plus singular-VCE `invsym` `e(F)`.
    // - Absent base level in `##` under `if` (`ib0.g##h (i.g) if g!=0`) and `i(numlist).var`.
    // - P1 #5 + Extra #2: `savefirst` restored `_ivreg2_<endog>` colnames (`2o.g` not `2bno.g`),
    //   `_b[2.g]`, active non-collinear `e(df_m)`, and `partial()` macro filtering.
    // - Arbitrarily nested parentheses on interaction operands (`((g))#h`, `(((g)))##((h))`,
    //   `((g h))#k`, `((g#h))#k`, `((o.r))#g`, `()#h`, unbalanced/invalid -> `r(198)`) plus
    //   single-list FV edge cases (`A025`, `A166`, `A198`, `A210`, `A262`, `A290`, `A354`).
    let probe = r###"
clear
set obs 36
gen t  = _n
gen g  = mod(t,3)
gen h  = mod(floor((t-1)/3),3)
gen k  = mod(floor((t-1)/9),2)
gen fe = ceil(t/4)
gen fe2 = mod(t,6)
gen fe_sing = cond(t==1 | t==5, 100+t, fe)
gen r  = mod(5*t,11)
gen q  = mod(7*t,13)
gen d  = r + g + cos(t)
gen d2 = q + h + sin(2*t)
gen y  = d + g + 2*h + sin(t)
gen b  = g==2
gen a  = h==1
gen z1 = r + 0.3*sin(t)
gen z2 = q + 0.4*cos(2*t)
gen z3 = g + 0.5*sin(3*t)
gen z4 = h + 0.6*cos(4*t)
gen wfv = 1 + mod(t,3)
gen wa = 1.5 + mod(t,4)
gen g_copy = g

capture program drop r16_iv
program r16_iv
    args tag want_cn cmd
    capture `cmd'
    local rc = _rc
    tempname o
    file open `o' using "__probe.txt", write text append
    if `rc' != 0 {
        file write `o' "`tag' rc=`rc'" _n
        file close `o'
        exit
    }
    local bd = .
    capture local bd = _b[d]
    local sed = .
    capture local sed = _se[d]
    if !missing(`sed') & abs(`sed') < 1e-12 local sed = 0
    file write `o' "`tag' rc=0 N=" (e(N)) " bd=" %12.7g (`bd') " sed=" %12.7g (`sed')
    foreach s in endog_ct inexog_ct exexog_ct df_m df_r df_a rankxx rankzz cdf widstat rkf idstat idp sargan sarganp j jp F {
        local v = e(`s')
        local vs : di %11.6g (`v')
        file write `o' " `s'=`=trim("`vs'")'"
    }
    file write `o' " in0=[`=strtrim("`e(inexog0)'")'] end0=[`=strtrim("`e(instd0)'")'] ex0=[`=strtrim("`e(exexog0)'")'] col=[`=strtrim("`e(collin)'")'] ecol=[`=strtrim("`e(ecollin)'")'] dup=[`=strtrim("`e(dups)'")']"
    if `want_cn' == 1 {
        local cn : colnames e(b)
        file write `o' " cn=[`=strtrim("`cn'")']"
        matrix __b = e(b)
        file write `o' " bv=["
        forvalues j = 1/`=colsof(__b)' {
            local bv : di %10.5g __b[1,`j']
            if `j' > 1 file write `o' " "
            file write `o' "`=trim("`bv'")'"
        }
        file write `o' "]"
    }
    file write `o' _n
    file close `o'
end

capture program drop r16_sf
program r16_sf
    args tag probe_coef cmd
    estimates clear
    capture `cmd'
    local rc = _rc
    tempname o
    file open `o' using "__probe.txt", write text append
    if `rc' != 0 {
        file write `o' "`tag' rc=`rc'" _n
        file close `o'
        exit
    }
    local in0 = strtrim("`e(inexog0)'")
    estimates restore _ivreg2_d
    local cn : colnames e(b)
    local dfm : di %9.4g (e(df_m))
    local dfr : di %9.4g (e(df_r))
    local sfn : di %9.4g (e(N))
    file write `o' "`tag' rc=0 in0=[`in0'] df_m=`=trim("`dfm'")' df_r=`=trim("`dfr'")' N=`=trim("`sfn'")' cn=[`=strtrim("`cn'")']"
    if "`probe_coef'" != "NONE" {
        capture local pv = _b[`probe_coef']
        local prc = _rc
        if `prc' == 0 {
            local pvs : di %11.6g (`pv')
            file write `o' " pb(`probe_coef')=0:`=trim("`pvs'")'"
        }
        else {
            file write `o' " pb(`probe_coef')=`prc'"
        }
    }
    file write `o' _n
    file close `o'
end

* --- P1 #1: [fw]/[aw]/[pw] r(2001) boundaries, post-FE rankzz, exact-fit F=. ---
r16_iv p1_repro_fw2  0 `"ivreghdfe y (d = r i.t) in 1/8 [fw=2], absorb(fe)"'
r16_iv p1_repro_unw  0 `"ivreghdfe y (d = r i.t) in 1/8, absorb(fe)"'
r16_iv p1_fw1        0 `"ivreghdfe y (d = r i.t) in 1/8 [fw=1], absorb(fe)"'
r16_iv p1_aw         0 `"ivreghdfe y (d = r i.t) in 1/8 [aw=wa], absorb(fe)"'
r16_iv p1_pw         0 `"ivreghdfe y (d = r i.t) in 1/8 [pw=wa], absorb(fe)"'
r16_iv p1_n6_wfv     0 `"ivreghdfe y (d = r i.t) in 1/6 [fw=wfv], absorb(fe)"'
r16_iv p1_n4_fw2     0 `"ivreghdfe y (d = r q h g) in 1/4 [fw=2], absorb(fe)"'
r16_iv p1_n4_fw1     0 `"ivreghdfe y (d = r q h g) in 1/4 [fw=1], absorb(fe)"'
r16_iv p1_n5_sing    0 `"ivreghdfe y (d = r i.t) in 1/5 [fw=2], absorb(fe)"'
r16_iv p1_exact_fit  0 `"ivreghdfe y (d = r) in 1/2 [fw=5], absorb(fe)"'
r16_iv p1_rankzz_fw  0 `"ivreghdfe y z1 z2 (d = r z3 z4) in 1/6 [fw=2], absorb(fe)"'
r16_iv p1_rankzz_aw  0 `"ivreghdfe y z1 z2 (d = r z3 z4) in 1/6 [aw=wa], absorb(fe)"'
r16_iv p1_rankzz_pw  0 `"ivreghdfe y z1 z2 (d = r z3 z4) in 1/6 [pw=wa], absorb(fe)"'
r16_iv p1_iv_n4_unw  0 `"ivreg2 y (d = r i.t) in 1/4"'
r16_iv p1_iv_n4_fw2  0 `"ivreg2 y (d = r i.t) in 1/4 [fw=2]"'
r16_iv p1_iv_n4_nc   0 `"ivreg2 y (d = r z1 z2) in 1/4, noconstant"'
r16_iv p1_iv_n4_c    0 `"ivreg2 y (d = r z1 z2) in 1/4"'

* --- P1 #2 + Extra #1: cross-list shared factors & swapped interaction ordering ---
r16_iv p2_repro_a    1 `"ivreg2 y i.g#i.h (d 1.g = q r)"'
r16_iv p2_repro_b    1 `"ivreg2 y 1.g#2.h (d 2.h#1.g = r q)"'
r16_iv p2_repro_a_fe 1 `"ivreghdfe y i.g#i.h (d 1.g = q r), absorb(k)"'
r16_iv p2_repro_b_fe 1 `"ivreghdfe y 1.g#2.h (d 2.h#1.g = r q), absorb(k)"'
r16_iv p2_swap_1inst 1 `"ivreg2 y 1.g#2.h (d 2.h#1.g = r)"'
r16_iv p2_swap_cont  1 `"ivreg2 y c.r#c.q (d c.q#c.r = g h)"'
r16_iv p2_2en        1 `"ivreg2 y i.g#i.h (d 1.g 2.g = q r d2)"'
r16_iv p2_ig_1g      1 `"ivreg2 y i.g (d 1.g = q r)"'
r16_iv p2_ib2_01     1 `"ivreg2 y ib2.g (d 0.g 1.g = q r)"'
r16_iv p2_base_prop1 1 `"ivreg2 y 1.g#i.h (d 1.g 2.g = q r d2 t), robust"'
r16_iv p2_base_prop2 1 `"ivreg2 y 1.g 2.g (d 1.g#2.h = q r d2 t), robust"'
r16_iv p2_inst_b072  1 `"ivreg2 y ib0.g (d 2.g = q r d2 t i.g)"'
r16_iv p2_inst_b112  1 `"ivreg2 y i.g##i.h (d 2.h#1.g = q r d2 t i.g#i.h), noconstant"'
r16_iv p2_inst_b279  1 `"ivreg2 y i.g##i.h (d (1.g) = q r d2 t ib2.g)"'
r16_iv p2_inst_b295  1 `"ivreg2 y 1o.g (d i.g = q r d2 t (ib2.g))"'
r16_iv p2_joint_b095 1 `"ivreg2 y 1.g#2.h (d i.h#1.g = q r d2 t (i.g)) if h!=2, noconstant"'
r16_iv p2_empty_b148 1 `"ivreg2 y 2.h#1.g (d 2.g#i.h = q r d2 t) if h!=2"'
r16_iv p2_conf_198a  0 `"ivreg2 y (d ib0.g = (ib2.g) r q d2)"'
r16_iv p2_conf_198b  0 `"ivreg2 y 2.g (d ib0.g = q r d2 t (i.g)) if g!=0, small"'
r16_iv p2_conf_198c  0 `"ivreg2 y ib0.g (d 0.g = q r d2 t (ib2.g)) if h!=2"'
r16_iv p2_conf_ok1   0 `"ivreg2 y 1.g 2.g (d 0b.g = q r d2 t (i.g)) if g!=0, small"'
r16_iv p2_conf_ok2   0 `"ivreg2 y i.g#c.r (d ib0.g = q r d2 t (ib2.g))"'
r16_iv p2_gcopy      1 `"ivreg2 y g (d g_copy = r q)"'

* --- P1 #3: ivreghdfe weak-ID scaling when FE-collinear vars vanish + singular-VCE invsym F ---
r16_iv p3_repro      0 `"ivreghdfe y (d = r i.fe), absorb(fe) cluster(fe)"'
r16_iv p3_iid        0 `"ivreghdfe y (d = r i.fe), absorb(fe)"'
r16_iv p3_rob        0 `"ivreghdfe y (d = r i.fe), absorb(fe) robust"'
r16_iv p3_clg        0 `"ivreghdfe y (d = r i.fe), absorb(fe) cluster(g)"'
r16_iv p3_clfe2      0 `"ivreghdfe y (d = r i.fe), absorb(fe) cluster(fe2)"'
r16_iv p3_cl2way     0 `"ivreghdfe y (d = r i.fe), absorb(fe) cluster(fe fe2)"'
r16_iv p3_exog_fe    0 `"ivreghdfe y i.fe (d = r q), absorb(fe) cluster(fe)"'
r16_iv p3_2fe_ife    0 `"ivreghdfe y (d = r q i.fe), absorb(fe g) cluster(fe)"'
r16_iv p3_2endog     0 `"ivreghdfe y (d d2 = r q z1 i.fe), absorb(fe) cluster(fe)"'
r16_iv p3_fw2        0 `"ivreghdfe y (d = r i.fe) [fw=2], absorb(fe) cluster(fe)"'
r16_iv p3_aw         0 `"ivreghdfe y (d = r i.fe) [aw=wa], absorb(fe) robust"'
r16_iv p3_pw         0 `"ivreghdfe y (d = r i.fe) [pw=wa], absorb(fe)"'
r16_iv p3_sing_v_f1  0 `"ivreghdfe y ib(freq).g (d = r q) if t>=4, absorb(fe_sing) cluster(g)"'
r16_iv p3_sing_v_f2  0 `"ivreghdfe y i.g (d = r q) if t>=4, noabsorb cluster(g)"'

* --- P1 #4: absent base level in ## under if + i(numlist).var ---
r16_iv p4_repro      0 `"ivreg2 y (d = ib0.g##h (i.g)) if g!=0"'
r16_iv p4_stand_198  0 `"ivreg2 y (d = ib0.g (i.g) r q) if g!=0"'
r16_iv p4_0b_198     0 `"ivreg2 y (d = 0b.g##h (i.g) r q) if g!=0"'
r16_iv p4_0bn_198    0 `"ivreg2 y (d = 0bn.g##h (i.g) r q) if g!=0"'
r16_iv p4_stand_then 0 `"ivreg2 y (d = ib0.g ib0.g##h r q) if g!=0"'
r16_iv p4_dh_cont    0 `"ivreg2 y (d = ib0.g##c.r (i.g) r q) if g!=0"'
r16_iv p4_ig_first   0 `"ivreg2 y (d = i.g ib0.g (i.g) r q) if g!=0"'
r16_iv p4_ib9        0 `"ivreg2 y (d = ib9.g##h (i.g) r q) if g!=0"'
r16_iv p4_g1         0 `"ivreg2 y (d = ib0.g##h (i.g) r q) if g==1"'
r16_iv p4_both       0 `"ivreg2 y (d = ib0.g##ib0.h (i.g) (i.h) r q) if g!=0 & h!=0"'
r16_iv p4_numlist1   0 `"ivreg2 y (d = i(0 1).g r q) if g!=0"'
r16_iv p4_numlist2   0 `"ivreg2 y (d = i(0 1).g##h r q) if g!=0"'

* --- P1 #5 + Extra #2: savefirst restored colnames, _b[...], e(df_m), partial() ---
r16_sf p5_repro_a    2.g     `"ivreg2 y (d = r 2bn.g) if g==1, savefirst"'
r16_sf p5_repro_b    2.g     `"ivreg2 y (d = 2.g b r), savefirst"'
r16_sf p5_present    2.g     `"ivreg2 y (d = r 2bn.g) if g!=0, savefirst"'
r16_sf p5_mult_bn    1.g     `"ivreg2 y (d = r 0bn.g 1.g) if g!=0, savefirst"'
r16_sf p5_ibn_c      0.g     `"ivreg2 y (d = r ibn.g), savefirst"'
r16_sf p5_ibn_nc     0.g     `"ivreg2 y (d = r ibn.g), savefirst noconstant"'
r16_sf p5_inter_abs  2.g#c.q `"ivreg2 y (d = r 2bn.g#c.q) if g==1, savefirst"'
r16_sf p5_exog_col   b       `"ivreg2 y 2.g b (d = r q), savefirst"'
r16_sf p5_partial    k       `"ivreg2 y h k (d = r q), savefirst partial(h)"'
r16_sf p5_partial_nc k       `"ivreg2 y h k (d = r q), savefirst partial(h) noconstant"'
r16_sf p5_d082       NONE    `"ivreg2 y i.h (d = r o.h (i.g#i.h) 1.h) if g!=0, noconstant savefirst"'
r16_sf p5_2endog     b       `"ivreg2 y (d d2 = 2.g b r q), savefirst"'
r16_sf p5_rob        b       `"ivreg2 y (d = 2.g b r), savefirst robust"'
r16_sf p5_cl         b       `"ivreg2 y (d = 2.g b r), savefirst cluster(fe)"'
r16_sf p5_small      b       `"ivreg2 y (d = 2.g b r), savefirst small"'

* --- P1 #6: nested parentheses on interaction operands + single-list FV edge cases ---
r16_iv p6_repro      0 `"ivreg2 y (d = ((g))#h)"'
r16_iv p6_triple     0 `"ivreg2 y (d = (((g)))##((h)) r q)"'
r16_iv p6_multi_in   0 `"ivreg2 y (d = ((g h))#k r q)"'
r16_iv p6_sib_in     0 `"ivreg2 y (d = ((g) (h))#k r q)"'
r16_iv p6_lvls       0 `"ivreg2 y (d = ((1.g 2.g))##(h) r q)"'
r16_iv p6_3way       0 `"ivreg2 y (d = ((g))#((h))#((k)) r q)"'
r16_iv p6_prefix1    0 `"ivreg2 y (d = i.((g)) r q)"'
r16_iv p6_prefix2    0 `"ivreg2 y (d = (i.(g)) r q)"'
r16_iv p6_prefix3    0 `"ivreg2 y (d = i.((g h))#k r q)"'
r16_iv p6_cont       0 `"ivreg2 y (d = c.((r q))#g)"'
r16_iv p6_ib2        0 `"ivreg2 y (d = ib2.((g))#h r q)"'
r16_iv p6_omit1      0 `"ivreg2 y (d = ((o.r))#g r q)"'
r16_iv p6_omit2      0 `"ivreg2 y (d = ((co.r))#g r q)"'
r16_iv p6_nest_h1    0 `"ivreg2 y (d = ((g#h))#k r q)"'
r16_iv p6_nest_h2    0 `"ivreg2 y (d = ((g##h))#k r q)"'
r16_iv p6_nest_h3    0 `"ivreg2 y (d = g#(h##k) r q)"'
r16_iv p6_empty_p    0 `"ivreg2 y (d = ()#h r q)"'
r16_iv p6_io_198     0 `"ivreg2 y (d = ((io.g))#h r q)"'
r16_iv p6_unbal1     0 `"ivreg2 y (d = ((g)#h r q)"'
r16_iv p6_unbal2     0 `"ivreg2 y (d = (g))#h r q)"'
r16_iv p6_hash3      0 `"ivreg2 y (d = g###h r q)"'
r16_iv p6_fv_a025    0 `"ivreg2 y (d = (i.k) g##ib2.g (g#co.h oc.g##2b.g) (2o.h#i.g) r q)"'
r16_iv p6_fv_a166    0 `"ivreg2 y (d = (oc.h##1.g#1bn.h co.q##0.h#g) r q) if g!=0, small"'
r16_iv p6_fv_a198    0 `"ivreg2 y (d = co.h##k i.g##1b.k r q) if g!=0, noconstant"'
r16_iv p6_fv_a210    0 `"ivreg2 y (d = g##1bn.k 2.g#2.k (ib1.g##c.q i.g) r q) if g>=1"'
r16_iv p6_fv_a262    0 `"ivreg2 y (d = (c.h#k 2b.g) 0o.g##g oc.g##0.g g#ib(last).h r q) if g>=1"'
r16_iv p6_fv_a290    0 `"ivreg2 y (d = i.k ib(freq).k#co.r#k 1.k##oc.g#co.r r q), noconstant"'
r16_iv p6_fv_a354    0 `"ivreg2 y (d = 2.g#c.h ib2.g##h#1b.h r q) if h!=2"'
"###;
    run(
        probe_case(r###"gauntlet_w2_ivreg2_review16_p1_fixes"###, probe, &[])
            .with_reference_ssc_packages(["ivreghdfe", "reghdfe", "ftools", "ivreg2", "ranktest"]),
    );
}

#[test]
fn ivreg2_review17_cluster_f_overlap_crosslist_fe_numlist_a123_match_stata() {
    // Covers:
    // - Singular clustered VCE `e(F)`/`e(Fp)` + KP `e(widstat)`/`e(idstat)` via
    //   complete-diagonal-pivoting `invsym` (unit-variance-normalized `Z` for ranktest),
    //   2-way cluster `psd0`/`psda`, `cluster(fe#fe2)` -> `r(101)`, and `ivreghdfe` 1-way
    //   cluster overlapping a plain model variable -> `r(198)`.
    // - Overlapping factor/interaction specs across `exog`, `endog`, `inst`, including
    //   jointly reclassified interactions and `ccev[0] == 1.0` with `k1 >= 2` (IID/robust/cluster).
    // - Unified cross-list factor base conflict (`r(198)`) and valid instrument base
    //   acceptance (`rc=0`, base `2b.g`).
    // - `ivreghdfe` redundant multi-way FE physical rank (`df_a + df_a_nested`) and
    //   un-clamped negative/zero/positive weak-ID DOF numerator.
    // - Full `i(numlist).var`, `i(numlist)o/bn.var`, `o(numlist).var`, `ib(#/none).var`
    //   parsing and exact `r(111)`/`r(198)` error codes.
    // - A1: `partial()`/`endog()`/`orthog()` existence & role validation error precedence.
    // - A2: 1-physical-row `[fw >= 2]` IID support (`rc=0, e(N)=fw`) and robust/cluster `r(504)`.
    // - A3: `savefirst` + `partial()` omitting collinear/base instruments from restored `e(b)`.
    let probe = r###"
clear
set obs 36
gen t  = _n
gen g  = mod(t,3)
gen h  = mod(floor((t-1)/3),3)
gen k  = mod(floor((t-1)/9),2)
gen fe = ceil(t/4)
gen fe2 = mod(t,6)
gen fe_sing = cond(t==1 | t==5, 100+t, fe)
gen r  = mod(5*t,11)
gen q  = mod(7*t,13)
gen d  = r + g + cos(t)
gen d2 = q + h + sin(2*t)
gen y  = d + g + 2*h + sin(t)
gen z1 = r + 0.3*sin(t)
gen z2 = q + 0.4*cos(2*t)
gen z3 = g + 0.5*sin(3*t)
gen z4 = h + 0.6*cos(4*t)
gen wfv = 1 + mod(t,3)
gen wa = 1.5 + mod(t,4)
gen same = r
gen same2 = q
gen w1 = 1
gen w2 = 2
gen w3 = 3

capture program drop r17_iv
program r17_iv
    args tag cmd
    capture `cmd'
    local rc = _rc
    tempname o
    file open `o' using "__probe.txt", write text append
    if `rc' != 0 {
        file write `o' "`tag' rc=`rc'" _n
        file close `o'
        exit
    }
    local bd = .
    capture local bd = _b[d]
    local sed = .
    capture local sed = _se[d]
    if !missing(`sed') & abs(`sed') < 1e-12 local sed = 0
    local wid = e(widstat)
    if !missing(`wid') & abs(`wid') < 1e-12 local wid = 0
    local cdf = e(cdf)
    if !missing(`cdf') & abs(`cdf') < 1e-12 local cdf = 0
    local id = e(idstat)
    if !missing(`id') & abs(`id') < 1e-12 local id = 0
    mat __b = e(b)
    local cn : colnames __b
    local cn : list retokenize cn
    local dups `"`e(dups)'"'
    local dups : list retokenize dups
    local col `"`e(collin)'"'
    local col : list retokenize col
    local ecol `"`e(ecollin)'"'
    local ecol : list retokenize ecol
    file write `o' "`tag' rc=0 N=" (e(N)) " end=" (e(endog_ct)) " in=" (e(inexog_ct)) " ex=" (e(exexog_ct)) ///
        " bd=" %12.7g (`bd') " sed=" %12.7g (`sed') ///
        " F=" %12.7g (e(F)) " Fp=" %12.7g (e(Fp)) ///
        " wid=" %12.7g (`wid') " cdf=" %12.7g (`cdf') ///
        " id=" %12.7g (`id') " idp=" %12.7g (e(idp)) ///
        " j=" %12.7g (e(j)) " jp=" %12.7g (e(jp)) ///
        " dfa=" (e(df_a)) " dfr=" (e(df_r)) ///
        " dup=[`dups'] col=[`col'] ecol=[`ecol'] cn=[`cn']" _n
    file close `o'
end

capture program drop r17_sf
program r17_sf
    args tag pref cmd
    capture `cmd'
    local rc = _rc
    tempname o
    file open `o' using "__probe.txt", write text append
    if `rc' != 0 {
        file write `o' "`tag' rc=`rc'" _n
        file close `o'
        exit
    }
    capture estimates restore `pref'd
    local sfrc = _rc
    if `sfrc' != 0 {
        file write `o' "`tag' rc=0 sfrc=`sfrc'" _n
        file close `o'
        exit
    }
    mat __sfb = e(b)
    local sfcn : colnames __sfb
    local sfcn : list retokenize sfcn
    file write `o' "`tag' rc=0 sfdfm=" (e(df_m)) " sfb1=" %12.7g (__sfb[1,1]) " sfcn=[`sfcn']" _n
    file close `o'
end

* --- P1 #1: Singular clustered VCE e(F)/e(Fp) + singular cluster KP widstat/idstat + psd0/psda ---
r17_iv p1_repro       `"ivreg2 y h k t (d = r), cluster(k)"'
r17_iv p1_repro_sm    `"ivreg2 y h k t (d = r), cluster(k) small"'
r17_iv p1_repro_nc    `"ivreg2 y h k t (d = r), cluster(k) noconstant"'
r17_iv p1_cl_g        `"ivreg2 y h k t (d = r), cluster(g)"'
r17_iv p1_cl_h_2end   `"ivreg2 y h k (d d2 = r q z1 z2), cluster(h)"'
r17_iv p1_cl_k_3z     `"ivreg2 y h (d = r q z1), cluster(k)"'
r17_iv p1_cl_k_2end   `"ivreg2 y h (d d2 = r q z1), cluster(k)"'
r17_iv p1_cl_gk_neg   `"ivreg2 y h (d = r q z1), cluster(g k)"'
r17_iv p1_cl2_nc      `"ivreg2 y i.g (d = r q z1), cluster(fe fe2) noconstant"'
r17_iv p1_cl2_psd0    `"ivreg2 y h (d = r q z1), cluster(fe fe2) psd0"'
r17_iv p1_cl2_psda    `"ivreg2 y h (d = r q z1), cluster(fe fe2) psda"'
r17_iv p1_fe_cl_k     `"ivreghdfe y h t (d = r), absorb(fe) cluster(k)"'
r17_iv p1_fe2_cl2     `"ivreghdfe y h (d = r q z1), absorb(fe fe2) cluster(fe fe2)"'
r17_iv p1_fe_cl_ov    `"ivreghdfe y h t (d = r), absorb(fe) cluster(h)"'
r17_iv p1_cl_hash     `"ivreg2 y (d = r q), cluster(fe#fe2)"'

* --- P1 #2: Overlapping factor/interaction specs across exog/endog/inst ---
r17_iv p2_repro_nc    `"ivreg2 y 2.g#i.h (d 2.g#k = r q z1), noconstant"'
r17_iv p2_2g_ck       `"ivreg2 y 2.g#i.h (d 2.g#c.k = r q z1)"'
r17_iv p2_2g_main     `"ivreg2 y 2.g (d 2.g#k = r q z1)"'
r17_iv p2_k_inst      `"ivreg2 y (d 2.g#k = r q z1 2.g)"'
r17_iv p2_k_inst_nc   `"ivreg2 y (d 2.g#k = r q z1 2.g), noconstant"'
r17_iv p2_k_inst_aw   `"ivreg2 y (d 2.g#k = r q z1 2.g) [aw=wa]"'
r17_iv p2_k_inst_awr  `"ivreg2 y (d 2.g#k = r q z1 2.g) [aw=wa], robust"'
r17_iv p2_k_inst_fwr  `"ivreg2 y (d 2.g#k = r q z1 2.g) [fw=wfv], robust"'
r17_iv p2_k_inst_fwc  `"ivreg2 y (d 2.g#k = r q z1 2.g) [fw=wfv], cluster(fe)"'
r17_iv p2_ih_1g       `"ivreg2 y i.g#i.h (d 1.g = r q)"'
r17_iv p2_swap        `"ivreg2 y 1.g#2.h (d 2.h#1.g = r q)"'
r17_iv p2_2gh_2g1h    `"ivreg2 y 2.g#i.h (d 2.g#1.h = r q)"'
r17_iv p2_b095_rob    `"ivreg2 y (d 1.g#i.h = q r d2 t i.g) if g!=0, robust"'
r17_iv p2_b095_cl     `"ivreg2 y (d 1.g#i.h = q r d2 t i.g) if g!=0, cluster(fe)"'

* --- P1 #3 & #4: Unified cross-list factor base conflict & valid instrument base ---
r17_iv p3_repro       `"ivreg2 y i.g (d 1.g 2.g = r i.g)"'
r17_iv p4_repro       `"ivreg2 y i.g (d 0.g = r ib2.g)"'
r17_iv p34_0g_ib1     `"ivreg2 y i.g (d 0.g = r ib1.g)"'
r17_iv p34_0g_ibn     `"ivreg2 y i.g (d 0.g = r ibn.g)"'
r17_iv p34_0g_ig      `"ivreg2 y i.g (d 0.g = r i.g)"'
r17_iv p34_12g_ib2    `"ivreg2 y i.g (d 1.g 2.g = r ib2.g)"'
r17_iv p34_ib2_2g     `"ivreg2 y ib2.g (d 2.g = r i.g)"'
r17_iv p34_ib2_01g    `"ivreg2 y ib2.g (d 0.g 1.g = r ib2.g)"'
r17_iv p34_0bg_ib2    `"ivreg2 y i.g (d 0b.g = r ib2.g)"'
r17_iv p34_2bg_ib2    `"ivreg2 y i.g (d 2b.g = r ib2.g)"'
r17_iv p34_ibn_ok     `"ivreg2 y ibn.g (d 0.g = r ibn.g)"'
r17_iv p34_ibn_bad    `"ivreg2 y ibn.g (d 1.g 2.g = r i.g)"'
r17_iv p34_0g_1g_ib2  `"ivreg2 y 0.g (d 1.g = r ib2.g)"'
r17_iv p34_paren_ok   `"ivreg2 y (i.g) (d 0.g = r ib2.g)"'
r17_iv p34_paren_bad  `"ivreg2 y (i.g) (d 1.g 2.g = r i.g)"'

* --- P1 #5 & #6: Redundant multi-way FEs in rank check & un-clamped weak-ID scaling ---
r17_iv p5_repro       `"ivreghdfe y (d = r) in 1/14, absorb(fe fe2 g)"'
r17_iv p5_n12         `"ivreghdfe y (d = r) in 1/12, absorb(fe fe2 g)"'
r17_iv p5_n15         `"ivreghdfe y (d = r) in 1/15, absorb(fe fe2 g)"'
r17_iv p5_dup_fe      `"ivreghdfe y (d = r) in 1/14, absorb(fe fe)"'
r17_iv p5_fe_g        `"ivreghdfe y (d = r) in 1/14, absorb(fe g)"'
r17_iv p5_rob         `"ivreghdfe y (d = r) in 1/14, absorb(fe fe2 g) robust"'
r17_iv p5_cl          `"ivreghdfe y (d = r) in 1/14, absorb(fe fe2 g) cluster(fe)"'
r17_iv p5_fw          `"ivreghdfe y (d = r) in 1/14 [fw=w2], absorb(fe fe2 g)"'
r17_iv p6_repro       `"ivreghdfe y k (d = r q i.fe) in 1/14, absorb(fe fe2)"'
r17_iv p6_n11_cl      `"ivreghdfe y k (d = r q i.fe) in 1/11, absorb(fe fe2) cluster(fe)"'
r17_iv p6_n13         `"ivreghdfe y k (d = r q i.fe) in 1/13, absorb(fe fe2)"'
r17_iv p6_n15_zero    `"ivreghdfe y k (d = r q i.fe) in 1/15, absorb(fe fe2)"'
r17_iv p6_n16_pos     `"ivreghdfe y k (d = r q i.fe) in 1/16, absorb(fe fe2)"'
r17_iv p6_n14_rob     `"ivreghdfe y k (d = r q i.fe) in 1/14, absorb(fe fe2) robust"'
r17_iv p6_n14_clfe    `"ivreghdfe y k (d = r q i.fe) in 1/14, absorb(fe fe2) cluster(fe)"'
r17_iv p6_n14_clfe2   `"ivreghdfe y k (d = r q i.fe) in 1/14, absorb(fe fe2) cluster(fe2)"'
r17_iv p6_n14_fw      `"ivreghdfe y k (d = r q i.fe) in 1/14 [fw=w2], absorb(fe fe2)"'
r17_iv p6_n6_aw_exh   `"ivreghdfe y z1 z2 (d = r z3 z4) in 1/6 [aw=wa], absorb(fe)"'
r17_iv p6_n8_cl       `"ivreghdfe y z1 z2 (d = r z3 z4) in 1/8, absorb(fe) cluster(fe)"'

* --- P1 #7: i(numlist).var, o(numlist).var, ib(#/none).var parser ---
r17_iv p7_repro_a     `"ivreg2 y (d = r i(0(2)2).g) if g!=0"'
r17_iv p7_repro_b     `"ivreg2 y (d = r i(+1).g) if g!=0"'
r17_iv p7_desc        `"ivreg2 y (d = r i(2(-1)0).g) if g!=0"'
r17_iv p7_neg_step    `"ivreg2 y (d = r i(0(-2)2).g) if g!=0"'
r17_iv p7_slash       `"ivreg2 y (d = r i(0/2).g) if g!=0"'
r17_iv p7_slash_desc  `"ivreg2 y (d = r i(2/0).g) if g!=0"'
r17_iv p7_comma       `"ivreg2 y (d = r i(0,2).g) if g!=0"'
r17_iv p7_trail_com   `"ivreg2 y (d = r i(0 2,).g) if g!=0"'
r17_iv p7_neg_zero    `"ivreg2 y (d = r i(-0).g) if g!=0"'
r17_iv p7_io          `"ivreg2 y (d = r i(0 1)o.g) if g!=0"'
r17_iv p7_ibn         `"ivreg2 y (d = r i(0 1)bn.g) if g!=0"'
r17_iv p7_o0          `"ivreg2 y (d = r o(0).g) if g!=0"'
r17_iv p7_o02         `"ivreg2 y (d = r o(0 2).g) if g!=0"'
r17_iv p7_ostep       `"ivreg2 y (d = r o(0(2)2).g) if g!=0"'
r17_iv p7_ib2         `"ivreg2 y (d = r ib(2).g) if g!=0"'
r17_iv p7_ib_none     `"ivreg2 y (d = r ib(none).g) if g!=0"'
r17_iv p7_inter_h     `"ivreg2 y (d = r i(0(2)2).g#h) if g!=0"'
r17_iv p7_inter_dh    `"ivreg2 y (d = r i(0 2).g##i.h) if g!=0"'
r17_iv p7_bad_neg     `"ivreg2 y (d = r i(-1).g) if g!=0"'
r17_iv p7_bad_float   `"ivreg2 y (d = r i(1.5).g) if g!=0"'
r17_iv p7_bad_step0   `"ivreg2 y (d = r i(0(0)2).g) if g!=0"'
r17_iv p7_bad_colon   `"ivreg2 y (d = r i(0:2).g) if g!=0"'
r17_iv p7_bad_to      `"ivreg2 y (d = r i(0 to 2).g) if g!=0"'
r17_iv p7_bad_empty   `"ivreg2 y (d = r i().g) if g!=0"'
r17_iv p7_bad_ibplus  `"ivreg2 y (d = r ib(+1).g) if g!=0"'

* --- A1: Error precedence for partial() / endog() / orthog() ---
r17_iv a1_repro       `"ivreg2 y (d = i.t), partial(h)"'
r17_iv a1_n0_role     `"ivreg2 y (d = r) if t>999, partial(h)"'
r17_iv a1_n0_notvar   `"ivreg2 y (d = r) if t>999, partial(notavar)"'
r17_iv a1_n0_cons     `"ivreg2 y (d = r) if t>999, partial(_cons) noconstant"'
r17_iv a1_it_endog    `"ivreg2 y h (d = i.t), endog(h)"'
r17_iv a1_it_orthog   `"ivreg2 y h (d = i.t), orthog(d)"'
r17_iv a1_481_orthog  `"ivreg2 y h (d d2 = r), orthog(d)"'
r17_iv a1_n1_orthog   `"ivreg2 y h (d = r) in 1/1, orthog(d)"'

* --- A2: [fw] with 1 physical row across ivreg2 & ivreghdfe ---
r17_iv a2_repro       `"ivreg2 y (d = r) in 1/1 [fw=w3]"'
r17_iv a2_small       `"ivreg2 y (d = r) in 1/1 [fw=w3], small"'
r17_iv a2_nocons      `"ivreg2 y (d = r) in 1/1 [fw=w3], noconstant"'
r17_iv a2_rob_504     `"ivreg2 y (d = r) in 1/1 [fw=w3], robust"'
r17_iv a2_cl_504      `"ivreg2 y (d = r) in 1/1 [fw=w3], cluster(fe)"'
r17_iv a2_fw1_2001    `"ivreg2 y (d = r) in 1/1 [fw=w1]"'
r17_iv a2_fe_2001     `"ivreghdfe y (d = r) in 1/1 [fw=w3], absorb(fe)"'
r17_iv a2_noabs_ok    `"ivreghdfe y (d = r) in 1/1 [fw=w3], noabsorb"'
r17_iv a2_n2_fe_rob   `"ivreghdfe y (d = r) in 1/2 [fw=w3], absorb(fe) robust"'

* --- A3: savefirst + partial() + collinearity ---
r17_sf a3_repro       _ivreg2_ `"ivreg2 y h (d = r same q), savefirst partial(h)"'
r17_sf a3_same_first  _ivreg2_ `"ivreg2 y h (d = same r q), savefirst partial(h)"'
r17_sf a3_same2       _ivreg2_ `"ivreg2 y h (d = r q same2), savefirst partial(h)"'
r17_sf a3_ig          _ivreg2_ `"ivreg2 y h (d = r i.g), savefirst partial(h)"'
r17_sf a3_small       _ivreg2_ `"ivreg2 y h (d = r same q), savefirst partial(h) small"'
r17_sf a3_rob         _ivreg2_ `"ivreg2 y h (d = r same q), savefirst partial(h) robust"'
r17_sf a3_cl          _ivreg2_ `"ivreg2 y h (d = r same q), savefirst partial(h) cluster(fe)"'
r17_sf a3_cons        _ivreg2_ `"ivreg2 y h (d = r same q), savefirst partial(_cons)"'
r17_sf a3_pref        p1_      `"ivreg2 y h (d = r same q), savefirst savefprefix(p1_) partial(h)"'
r17_sf a3_ctrl_nopart _ivreg2_ `"ivreg2 y h (d = r same q), savefirst"'
"###;
    run(
        probe_case(r###"gauntlet_w2_ivreg2_review17_p1_fixes"###, probe, &[])
            .with_reference_ssc_packages(["ivreghdfe", "reghdfe", "ftools", "ivreg2", "ranktest"]),
    );
}

#[test]
fn ivreg2_review18_p1_1_through_9_match_stata() {
    // Verified live against StataNow/SE 19.5 (zero Rustata-only overrides):
    // - Cross-list interaction collinearity (`recompute_joint_endog_2sls` in Stata's
    //   `[endog..., exog..., _cons?]` column order with `stata_invsym`): verifies ALL invariant
    //   quantities of `ivreg2 y 2.g#i.h (d 2.g#k = r q z1)` (with constant, where `2.g#0b.k` is
    //   identically in `span(2.g#1.k, 2.g#0b.h, 2.g#1.h, 2.g#2.h)` so Stata's own `F`/`widstat`
    //   are non-invariant `0/0` IEEE-754 noise: scaling `y` by 10 shifts Stata's `F` 6x and
    //   `e(first)` reports `sheapr2=1.245>1`) LIVE against Stata 19.5, plus full-`e()` LIVE
    //   parity on `noconstant`, `i.g#i.h (d 2.g#k)` with constant, non-overlapping cross-lists,
    //   and cross-list interactions in `inst`.
    // - `ivreghdfe` 1-way `cluster(var)` overlap check only rejects ACTIVE (non-omitted)
    //   plain model variables (so `o.h`, `co.h`, `0b.h`, `1o.h`, `i.h`, `o.h c.h`, `(d o.h = ...)`
    //   succeed while active `h`/`c.h`/`cluster(y)` return `r(198)`).
    // - Singular 2-way cluster covariance with `psd0`/`psda`/plain returns `e(j)=.` even
    //   when exactly identified (`rankS < L`), while full-rank `psda` returns `e(j)=0`; plus
    //   `rankS` via `stata_invsym` on all non-IID VCEs with deterministic per-mask CGM sums.
    // - Scale-invariant eigensolver (`faer::Mat::self_adjoint_eigen` with `max_abs`
    //   normalization) and scaled `aux3` in 2-way PSD repair across scales `1e-10..1e12`.
    // - Stata's exact `1e-19` absolute `invsym` pivot floor for `e(F)`, `e(Fp)`, `e(rankV)`
    //   (on `V_unadj`), and `e(rankS)` across scales `1e-10..1e4` with/without `small`.
    // - Post-`partial()` non-IID VCE (`robust`, 1-way & 2-way `cluster`, `psd0`/`psda`)
    //   computes `V`, `rankS`, `rankV`, `j`/`jp`, `F`/`Fp` directly on the partialled system.
    // - `ranktest` partialled-`Z` scaling uses unweighted sample SD across `[fw]`/`[aw]`/`[pw]`
    //   and 1-way/2-way clusters in both cluster orders.
    // - `ivreghdfe` absorbed included/excluded regressors and redundant multi-way FEs:
    //   verifies ALL invariant quantities of `ivreghdfe y h (d = r q) in 1/14, absorb(g fe2 h)`
    //   LIVE against Stata 19.5 (where `reghdfe`'s iterative MAP leaves `8.5e-17` dust when `h`
    //   is non-first so `h+10` shifts Stata's `widstat` +28%), plus full-`e()` LIVE parity on
    //   mathematically identical `absorb(h g fe2)` (where Stata returns exact `widstat=4202.4394`
    //   matching Rustata to 10 digits) across IID/robust/cluster/weights/2-endog/`i.h`.
    // - Factor numlist parser rejects hyphen ranges (`1-0`, `0-1`) with `r(198)`, `>=5000`
    //   unique levels (`0/5000`, `0/9999`) with `r(907)`, and `>11000` raw items (`0/100000`)
    //   with `r(198)`, while accepting valid `0/2500`, `2/0`, `2(-1)0`, `0(2)2`, `1 -0`.
    let probe = r###"
clear
set obs 36
gen t = _n
gen g = mod(t,3)
gen h = mod(floor((t-1)/3),3)
gen k = mod(floor((t-1)/9),2)
gen fe = ceil(t/4)
gen fe2 = mod(t,6)
gen r = mod(5*t,11)
gen q = mod(7*t,13)
gen d = r + g + cos(t)
gen d2 = q + h + sin(2*t)
gen y = d + g + 2*h + sin(t)
gen z1 = r + 0.3*sin(t)
gen z2 = q + 0.4*cos(t)
gen w = 1 + mod(t,3)
gen w2 = 1 + (t > 18)*4
gen double wa = 0.5 + 0.25*mod(t,5)
gen double ym10 = 1e-10*y
gen double ym9  = 1e-9*y
gen double ys   = 1e-8*y
gen double ym78 = 1.5e-8*y
gen double ym75 = 2e-8*y
gen double ym7  = 1e-7*y
gen double ym4  = 1e-4*y
gen double yp4  = 1e4*y
gen double yp8  = 1e8*y
gen double yp12 = 1e12*y

capture program drop r18_iv
program r18_iv
    args tag cmd
    ereturn clear
    capture `cmd'
    local rc = _rc
    tempname o
    file open `o' using "__probe.txt", write text append
    if `rc' != 0 {
        file write `o' "`tag' rc=`rc'" _n
        file close `o'
        exit
    }
    local bd = .
    capture local bd = _b[d]
    local sed = .
    capture local sed = _se[d]
    if !missing(`sed') & abs(`sed') < 1e-12 local sed = 0
    local wid = e(widstat)
    if !missing(`wid') & abs(`wid') < 1e-12 local wid = 0
    local cdf = e(cdf)
    if !missing(`cdf') & abs(`cdf') < 1e-12 local cdf = 0
    local id = e(idstat)
    if !missing(`id') & abs(`id') < 1e-12 local id = 0
    local rkf = e(rkf)
    if !missing(`rkf') & abs(`rkf') < 1e-12 local rkf = 0
    mat __b = e(b)
    local cn : colnames __b
    local cn : list retokenize cn
    local col `"`e(collin)'"'
    local col : list retokenize col
    local ecol `"`e(ecollin)'"'
    local ecol : list retokenize ecol
    file write `o' "`tag' rc=0 N=" (e(N)) " end=" (e(endog_ct)) " in=" (e(inexog_ct)) " ex=" (e(exexog_ct)) ///
        " rxx=" (e(rankxx)) " rzz=" (e(rankzz)) " rS=" (e(rankS)) " rV=" (e(rankV)) ///
        " bd=" %12.7g (`bd') " sed=" %12.7g (`sed') ///
        " F=" %12.7g (e(F)) " Fp=" %12.7g (e(Fp)) " Fdf1=" (e(Fdf1)) " Fdf2=" (e(Fdf2)) ///
        " wid=" %12.7g (`wid') " cdf=" %12.7g (`cdf') " rkf=" %12.7g (`rkf') ///
        " id=" %12.7g (`id') " idp=" %12.7g (e(idp)) ///
        " j=" %12.7g (e(j)) " jp=" %12.7g (e(jp)) ///
        " Nc=" (e(N_clust)) " Nc1=" (e(N_clust1)) " Nc2=" (e(N_clust2)) ///
        " dfa=" (e(df_a)) " dfr=" (e(df_r)) ///
        " col=[`col'] ecol=[`ecol'] cn=[`cn']" _n
    file close `o'
end

capture program drop r18_p1_inv
program r18_p1_inv
    args tag check_all_se cmd
    ereturn clear
    capture `cmd'
    local rc = _rc
    tempname o
    file open `o' using "__probe.txt", write text append
    if `rc' != 0 {
        file write `o' "`tag' rc=`rc'" _n
        file close `o'
        exit
    }
    local c_kk = _b[2.g#0b.k] - _b[2.g#1.k]
    local c_h0 = _b[2.g#0b.k] + _b[2.g#0b.h]
    local c_h1 = _b[2.g#0b.k] + _b[2.g#1.h]
    local c_h2 = _b[2.g#0b.k] + _b[2.g#2.h]
    local col `"`e(collin)'"'
    local col : list retokenize col
    local ecol `"`e(ecollin)'"'
    local ecol : list retokenize ecol
    local instd0 `"`e(instd0)'"'
    local instd0 : list retokenize instd0
    local inex0 `"`e(inexog0)'"'
    local inex0 : list retokenize inex0
    file write `o' "`tag' rc=0 N=" (e(N)) " end=" (e(endog_ct)) " in=" (e(inexog_ct)) " ex=" (e(exexog_ct)) ///
        " rxx=" (e(rankxx)) " rzz=" (e(rankzz)) " rS=" (e(rankS)) ///
        " bd=" %12.7g (_b[d]) " bc=" %12.7g (_b[_cons]) ///
        " sed=" %12.7g (_se[d]) " sec=" %12.7g (_se[_cons]) ///
        " ckk=" %12.7g (`c_kk') " ch0=" %12.7g (`c_h0') " ch1=" %12.7g (`c_h1') " ch2=" %12.7g (`c_h2') ///
        " j=" %12.7g (e(j)) " jp=" %12.7g (e(jp)) ///
        " rss=" %12.7g (e(rss)) " mss=" %12.7g (e(mss)) " r2=" %12.7g (e(r2))
    if "`check_all_se'" == "1" {
        file write `o' " rV=" (e(rankV)) ///
            " sek0=" %12.7g (_se[2.g#0b.k]) " sek1=" %12.7g (_se[2.g#1.k]) ///
            " seh0=" %12.7g (_se[2.g#0b.h]) " seh1=" %12.7g (_se[2.g#1.h]) ///
            " seh2=" %12.7g (_se[2.g#2.h])
    }
    file write `o' " col=[`col'] ecol=[`ecol'] instd0=[`instd0'] inex0=[`inex0']" _n
    file close `o'
end

capture program drop r18_p8_inv
program r18_p8_inv
    args tag cmd
    ereturn clear
    capture `cmd'
    local rc = _rc
    tempname o
    file open `o' using "__probe.txt", write text append
    if `rc' != 0 {
        file write `o' "`tag' rc=`rc'" _n
        file close `o'
        exit
    }
    file write `o' "`tag' rc=0 N=" (e(N)) " dfa=" (e(df_a)) " dfai=" (e(df_a_initial)) ///
        " dfar=" (e(df_a_redundant)) " dfan=" (e(df_a_nested)) " dfr=" (e(df_r)) ///
        " rxx=" (e(rankxx)) " rzz=" (e(rankzz)) " rS=" (e(rankS)) " rV=" (e(rankV)) ///
        " bd=" %12.7g (_b[d]) " sed=" %12.7g (_se[d]) ///
        " F=" %12.7g (e(F)) " Fp=" %12.7g (e(Fp)) ///
        " j=" %12.7g (e(j)) " jp=" %12.7g (e(jp)) ///
        " rss=" %12.7g (e(rss)) " r2=" %12.7g (e(r2)) _n
    file close `o'
end

* --- P1 #1: Cross-list interactions WITH and WITHOUT constant ---
r18_p1_inv p1_repro_cons  1 `"ivreg2 y 2.g#i.h (d 2.g#k = r q z1)"'
r18_p1_inv p1_repro_small 1 `"ivreg2 y 2.g#i.h (d 2.g#k = r q z1), small"'
r18_p1_inv p1_repro_rob   0 `"ivreg2 y 2.g#i.h (d 2.g#k = r q z1), robust"'
r18_p1_inv p1_repro_clfe  0 `"ivreg2 y 2.g#i.h (d 2.g#k = r q z1), cluster(fe)"'
r18_iv p1_nc_iid          `"ivreg2 y 2.g#i.h (d 2.g#k = r q z1), noconstant"'
r18_iv p1_nc_small        `"ivreg2 y 2.g#i.h (d 2.g#k = r q z1), small noconstant"'
r18_iv p1_nc_rob          `"ivreg2 y 2.g#i.h (d 2.g#k = r q z1), robust noconstant"'
r18_iv p1_nc_clfe         `"ivreg2 y 2.g#i.h (d 2.g#k = r q z1), cluster(fe) noconstant"'
r18_iv p1_ig_2gk_cons     `"ivreg2 y i.g#i.h (d 2.g#k = r q z1)"'
r18_iv p1_ig_2gk_rob      `"ivreg2 y i.g#i.h (d 2.g#k = r q z1), robust"'
r18_iv p1_ig_2gk_clfe     `"ivreg2 y i.g#i.h (d 2.g#k = r q z1), cluster(fe)"'
r18_iv p1_noov_1gk        `"ivreg2 y 2.g#i.h (d 1.g#k = r q z1)"'
r18_iv p1_noov_1gk_rob    `"ivreg2 y 2.g#i.h (d 1.g#k = r q z1), robust"'
r18_iv p1_noov_2gk        `"ivreg2 y 1.g#i.h (d 2.g#k = r q z1)"'
r18_iv p1_inst_2gk        `"ivreg2 y 2.g#i.h (d = r q z1 2.g#k)"'
r18_iv p1_single_base     `"ivreg2 y 2.g#i.h (d 2.g#0b.k = r q z1)"'

* --- P1 #2: Omitted/factor regressor sharing cluster() var in ivreghdfe ---
r18_iv p2_repro_oh        `"ivreghdfe y o.h (d = r), absorb(fe) cluster(h)"'
r18_iv p2_coh             `"ivreghdfe y co.h (d = r), absorb(fe) cluster(h)"'
r18_iv p2_0bh             `"ivreghdfe y 0b.h (d = r), absorb(fe) cluster(h)"'
r18_iv p2_1oh             `"ivreghdfe y 1o.h (d = r), absorb(fe) cluster(h)"'
r18_iv p2_1h              `"ivreghdfe y 1.h (d = r), absorb(fe) cluster(h)"'
r18_iv p2_ih_fe           `"ivreghdfe y i.h (d = r), absorb(fe) cluster(h)"'
r18_iv p2_ih_fe2_exact    `"ivreghdfe y i.h (d = r), absorb(fe2) cluster(h)"'
r18_iv p2_ih_fe2_over     `"ivreghdfe y i.h (d = r q), absorb(fe2) cluster(h)"'
r18_iv p2_oh_ch           `"ivreghdfe y o.h c.h (d = r), absorb(fe) cluster(h)"'
r18_iv p2_oh_h            `"ivreghdfe y o.h h (d = r), absorb(fe) cluster(h)"'
r18_iv p2_endog_oh        `"ivreghdfe y (d o.h = r q), absorb(fe) cluster(h)"'
r18_iv p2_inst_oh         `"ivreghdfe y (d = r o.h), absorb(fe) cluster(h)"'
r18_iv p2_2way_oh         `"ivreghdfe y o.h (d = r), absorb(fe) cluster(h fe)"'
r18_iv p2_err_h           `"ivreghdfe y h (d = r), absorb(fe) cluster(h)"'
r18_iv p2_err_ch          `"ivreghdfe y c.h (d = r), absorb(fe) cluster(h)"'
r18_iv p2_err_h_oh        `"ivreghdfe y h o.h (d = r), absorb(fe) cluster(h)"'
r18_iv p2_err_ch_oh       `"ivreghdfe y c.h o.h (d = r), absorb(fe) cluster(h)"'
r18_iv p2_err_end_ch      `"ivreghdfe y (d c.h = r q), absorb(fe) cluster(h)"'
r18_iv p2_err_ins_ch      `"ivreghdfe y (d = r c.h), absorb(fe) cluster(h)"'
r18_iv p2_err_cly         `"ivreghdfe y o.h (d = r), absorb(fe) cluster(y)"'

* --- P1 #3: Singular 2-way cluster covariance + psd0/psda/plain (exact & over-id) ---
r18_iv p3_repro_psd0      `"ivreg2 y h (d = r), cluster(fe fe2) psd0"'
r18_iv p3_exact_psda      `"ivreg2 y h (d = r), cluster(fe fe2) psda"'
r18_iv p3_exact_plain     `"ivreg2 y h (d = r), cluster(fe fe2)"'
r18_iv p3_exact_psd0_sm   `"ivreg2 y h (d = r), cluster(fe fe2) psd0 small"'
r18_iv p3_exact_psd0_nc   `"ivreg2 y h (d = r), cluster(fe fe2) psd0 noconstant"'
r18_iv p3_noex_psd0       `"ivreg2 y (d = r), cluster(fe fe2) psd0"'
r18_iv p3_kfe2_psd0       `"ivreg2 y h (d = r), cluster(k fe2) psd0"'
r18_iv p3_kfe2_psda       `"ivreg2 y h (d = r), cluster(k fe2) psda"'
r18_iv p3_kh_psd0         `"ivreg2 y h (d = r), cluster(k h) psd0"'
r18_iv p3_kh_psda         `"ivreg2 y h (d = r), cluster(k h) psda"'
r18_iv p3_over_psd0       `"ivreg2 y h (d = r q z1), cluster(fe fe2) psd0"'
r18_iv p3_over_psda       `"ivreg2 y h (d = r q z1), cluster(fe fe2) psda"'
r18_iv p3_c01_fe_fe2      `"ivreg2 y h g (d = r q), cluster(fe fe2)"'
r18_iv p3_c11_kh_sm       `"ivreg2 y h k t (d = r), cluster(k h) small"'
r18_iv p3_c11_fefe2       `"ivreg2 y h k t (d = r), cluster(fe fe2)"'

* --- P1 #4: Scale-invariant 2-way cluster PSD repair across 1e-10..1e12 ---
r18_iv p4_repro_ys_psda   `"ivreg2 ys h (d = r q z1), cluster(fe fe2) psda"'
r18_iv p4_ys_psd0         `"ivreg2 ys h (d = r q z1), cluster(fe fe2) psd0"'
r18_iv p4_ys_psda_sm      `"ivreg2 ys h (d = r q z1), cluster(fe fe2) psda small"'
r18_iv p4_ym10_psda       `"ivreg2 ym10 h (d = r q z1), cluster(fe fe2) psda"'
r18_iv p4_ym9_psda        `"ivreg2 ym9 h (d = r q z1), cluster(fe fe2) psda"'
r18_iv p4_ym4_psda        `"ivreg2 ym4 h (d = r q z1), cluster(fe fe2) psda"'
r18_iv p4_yp4_psda        `"ivreg2 yp4 h (d = r q z1), cluster(fe fe2) psda"'
r18_iv p4_yp8_psda        `"ivreg2 yp8 h (d = r q z1), cluster(fe fe2) psda"'
r18_iv p4_yp12_psda       `"ivreg2 yp12 h (d = r q z1), cluster(fe fe2) psda"'
r18_iv p4_yp12_psd0       `"ivreg2 yp12 h (d = r q z1), cluster(fe fe2) psd0"'

* --- P1 #5: Singular 1-way cluster & exact invsym 1e-19 pivot floor ---
r18_iv p5_repro_ys_clk    `"ivreg2 ys h (d = r q z1), cluster(k)"'
r18_iv p5_ys_clk_sm       `"ivreg2 ys h (d = r q z1), cluster(k) small"'
r18_iv p5_ym9_clk         `"ivreg2 ym9 h (d = r q z1), cluster(k)"'
r18_iv p5_ym9_clk_sm      `"ivreg2 ym9 h (d = r q z1), cluster(k) small"'
r18_iv p5_ym78_clk        `"ivreg2 ym78 h (d = r q z1), cluster(k)"'
r18_iv p5_ym75_clk        `"ivreg2 ym75 h (d = r q z1), cluster(k)"'
r18_iv p5_ym7_clk         `"ivreg2 ym7 h (d = r q z1), cluster(k)"'
r18_iv p5_yp4_clk         `"ivreg2 yp4 h (d = r q z1), cluster(k)"'
r18_iv p5_ys_clfe         `"ivreg2 ys h (d = r q z1), cluster(fe)"'
r18_iv p5_ys_clfe_sm      `"ivreg2 ys h (d = r q z1), cluster(fe) small"'
r18_iv p5_ys_rob          `"ivreg2 ys h (d = r q z1), robust"'
r18_iv p5_ys_iid          `"ivreg2 ys h (d = r q z1)"'
r18_iv p5_ys_clk_nc       `"ivreg2 ys h (d = r q z1), cluster(k) noconstant"'
r18_iv p5_ys_noex_clk     `"ivreg2 ys (d = r q z1), cluster(k)"'

* --- P1 #6: Clustered / robust / IID F, j, rankS after partial() ---
r18_iv p6_repro           `"ivreg2 y h (d = r q z1), cluster(k) partial(h)"'
r18_iv p6_clk_sm          `"ivreg2 y h (d = r q z1), cluster(k) partial(h) small"'
r18_iv p6_clk_nc          `"ivreg2 y h (d = r q z1), cluster(k) partial(h) noconstant"'
r18_iv p6_clk_cons        `"ivreg2 y h (d = r q z1), cluster(k) partial(_cons)"'
r18_iv p6_rob             `"ivreg2 y h (d = r q z1), robust partial(h)"'
r18_iv p6_iid             `"ivreg2 y h (d = r q z1), partial(h)"'
r18_iv p6_clfe            `"ivreg2 y h (d = r q z1), cluster(fe) partial(h)"'
r18_iv p6_cl2_plain       `"ivreg2 y h (d = r q z1), cluster(fe fe2) partial(h)"'
r18_iv p6_cl2_psd0        `"ivreg2 y h (d = r q z1), cluster(fe fe2) psd0 partial(h)"'
r18_iv p6_cl2_psda        `"ivreg2 y h (d = r q z1), cluster(fe fe2) psda partial(h)"'
r18_iv p6_cl2_psda_sm     `"ivreg2 y h (d = r q z1), cluster(fe fe2) psda partial(h) small"'
r18_iv p6_exact_clk       `"ivreg2 y h (d = r), cluster(k) partial(h)"'
r18_iv p6_exact_clk_sm    `"ivreg2 y h (d = r), cluster(k) partial(h) small"'
r18_iv p6_over_clk_hg     `"ivreg2 y h g (d = r q), cluster(k) partial(h g)"'
r18_iv p6_2end_clk        `"ivreg2 y h (d d2 = r q z1 z2), cluster(k) partial(h)"'
r18_iv p6_err_clh         `"ivreg2 y h (d = r q z1), cluster(h) partial(h)"'

* --- P1 #7: Frequency/analytic/probability-weighted clustered widstat ---
r18_iv p7_repro_fw_kh     `"ivreg2 y h (d = r q z1) [fw=w], cluster(k h)"'
r18_iv p7_fw_hk           `"ivreg2 y h (d = r q z1) [fw=w], cluster(h k)"'
r18_iv p7_fw_k            `"ivreg2 y h (d = r q z1) [fw=w], cluster(k)"'
r18_iv p7_fw_h            `"ivreg2 y h (d = r q z1) [fw=w], cluster(h)"'
r18_iv p7_fw_fe           `"ivreg2 y h (d = r q z1) [fw=w], cluster(fe)"'
r18_iv p7_fw_kh_sm        `"ivreg2 y h (d = r q z1) [fw=w], cluster(k h) small"'
r18_iv p7_fw_kh_nc        `"ivreg2 y h (d = r q z1) [fw=w], cluster(k h) noconstant"'
r18_iv p7_fw2_kh          `"ivreg2 y h (d = r q z1) [fw=w2], cluster(k h)"'
r18_iv p7_aw_kh           `"ivreg2 y h (d = r q z1) [aw=wa], cluster(k h)"'
r18_iv p7_aw_hk           `"ivreg2 y h (d = r q z1) [aw=wa], cluster(h k)"'
r18_iv p7_pw_kh           `"ivreg2 y h (d = r q z1) [pw=wa], cluster(k h)"'
r18_iv p7_pw_fe           `"ivreg2 y h (d = r q z1) [pw=wa], cluster(fe)"'
r18_iv p7_hdfe_fw_kh      `"ivreghdfe y g (d = r q z1) [fw=w], absorb(fe) cluster(k h)"'

* --- P1 #8: Redundant FEs with absorbed included/excluded regressors ---
r18_p8_inv p8_repro_gfe2h `"ivreghdfe y h (d = r q) in 1/14, absorb(g fe2 h)"'
r18_p8_inv p8_fe2hg       `"ivreghdfe y h (d = r q) in 1/14, absorb(fe2 h g)"'
r18_iv p8_hgfe2_iid       `"ivreghdfe y h (d = r q) in 1/14, absorb(h g fe2)"'
r18_iv p8_hgfe2_rob       `"ivreghdfe y h (d = r q) in 1/14, absorb(h g fe2) robust"'
r18_iv p8_hgfe2_clfe      `"ivreghdfe y h (d = r q) in 1/14, absorb(h g fe2) cluster(fe)"'
r18_iv p8_hgfe2_clfe2     `"ivreghdfe y h (d = r q) in 1/14, absorb(h g fe2) cluster(fe2)"'
r18_iv p8_hgfe2_fw        `"ivreghdfe y h (d = r q) in 1/14 [fw=w], absorb(h g fe2)"'
r18_iv p8_hgfe2_aw        `"ivreghdfe y h (d = r q) in 1/14 [aw=wa], absorb(h g fe2)"'
r18_iv p8_hgfe2_2end      `"ivreghdfe y h (d d2 = r q z1) in 1/14, absorb(h g fe2)"'
r18_iv p8_hgfe2_ih        `"ivreghdfe y i.h (d = r q) in 1/14, absorb(h g fe2)"'
r18_iv p8_hg_iid          `"ivreghdfe y h (d = r q) in 1/14, absorb(h g)"'
r18_iv p8_h_iid           `"ivreghdfe y h (d = r q) in 1/14, absorb(h)"'
r18_iv p8_inst_h_iid      `"ivreghdfe y (d = r q h), absorb(h)"'
r18_iv p8_full36_gfe2h    `"ivreghdfe y h (d = r q), absorb(g fe2 h)"'
r18_iv p8_c08_14_clfe     `"ivreghdfe y k (d = r q) in 1/14, absorb(fe) cluster(fe)"'

* --- P1 #9: Factor numlist parser hyphen/maxvar/raw-count limits ---
r18_iv p9_repro_hyphen    `"ivreg2 y (d = r i(1-0).g)"'
r18_iv p9_hyphen_01       `"ivreg2 y (d = r i(0-1).g)"'
r18_iv p9_hyphen_o        `"ivreg2 y (d = r o(1-0).g)"'
r18_iv p9_repro_9999      `"ivreg2 y (d = r i(0/9999).g)"'
r18_iv p9_5000            `"ivreg2 y (d = r i(0/5000).g)"'
r18_iv p9_o_9999          `"ivreg2 y (d = r o(0/9999).g)"'
r18_iv p9_100000          `"ivreg2 y (d = r i(0/100000).g)"'
r18_iv p9_o_100000        `"ivreg2 y (d = r o(0/100000).g)"'
r18_iv p9_colon           `"ivreg2 y (d = r i(1:2).g)"'
r18_iv p9_to              `"ivreg2 y (d = r i(1 to 2).g)"'
r18_iv p9_ok_100          `"ivreg2 y (d = r i(0/100).g)"'
r18_iv p9_ok_2500         `"ivreg2 y (d = r i(0/2500).g)"'
r18_iv p9_ok_desc         `"ivreg2 y (d = r i(2/0).g)"'
r18_iv p9_ok_step_desc    `"ivreg2 y (d = r i(2(-1)0).g)"'
r18_iv p9_ok_step_2       `"ivreg2 y (d = r i(0(2)2).g)"'
r18_iv p9_ok_space_neg0   `"ivreg2 y (d = r i(1 -0).g)"'
"###;
    run(
        probe_case(r###"gauntlet_w2_ivreg2_review18_p1_fixes"###, probe, &[])
            .with_reference_ssc_packages(["ivreghdfe", "reghdfe", "ftools", "ivreg2", "ranktest"]),
    );
}

#[test]
fn ivreg2_ivreghdfe_doc_fuzz_parity_and_metadata_match_stata() {
    // Regression suite pinning every parity & metadata gap closed against the live
    // `rustata-doc-fuzz --suite iv` harness:
    // - All-variable `1e-8` rescaling on `ivreg2` & `ivreghdfe` with 2-way `cluster` + `psd0`/`psda`
    //   and `rkf`/`widstat` (`compute_cluster_kp_invsym` dual `py`/`pz` SD normalization + scaled Gram).
    // - `ivreg2 ... small` on `N=4` returning `rc=2001` after posting `e(b)`, `e(V)`, `e(properties)`,
    //   vs `N=3, small` returning `rc=2001` without overwriting `e()`.
    // - Factor variables in `partial(...)` (`partial(i.grp)`, `partial(2.grp 3.grp)`, `ib2.grp`,
    //   `partial(i.grp x1) savefirst`, and `r(198)`/`r(111)` errors).
    // - `ivreghdfe` with `partial(...)`, `savefirst`, `endog()`, `orthog()`, 2-way `psd0`/`psda`,
    //   plus `keepsingletons`/`keepsing` staying `r(198)`.
    // - `ivreghdfe` `small_n_8` (`N - sdofminus - rankxx <= 0` -> `r(504)`) vs nested `cluster(firm)`.
    // - `[iw=...]` returning `r(101)` under `robust`/`cluster`/`bw`/`dkraay` (while unadjusted
    //   `[iw]` stays `r(199)` per `iv_exclusions.rs`).
    // - Complete `e()` metadata parity: `e(vce)` (`robust cluster`, `psd0`/`psda` suffixes),
    //   `e(wexp)` (`=aw`/`=fw`/`=pw`/`=iw`), `e(extended_absvars)`/`e(N_hdfe_extended)`,
    //   `e(S)` & `e(W)` values and stripes, and `savefirst` `e(S)` + `e(sample)` sum (`N` vs `0`).
    let probe = r###"
clear
set obs 60
gen int id = _n
gen byte firm = mod(_n - 1, 6) + 1
gen byte year = mod(floor((_n - 1) / 6), 5) + 1
gen byte grp = mod(_n - 1, 5) + 1
gen double t = year - 3.0
gen double x1 = mod(7 * _n, 11) * 0.4 + 0.3 * year + 0.05 * _n
gen double x2 = mod(5 * _n, 13) * 0.3 - 0.2 * firm + 0.1 * mod(_n * _n, 7)
gen double x_fe = 2.5 * firm
gen double z1 = mod(3 * _n, 13) * 0.5 + 0.4 * firm + 0.1 * mod(_n * _n, 11)
gen double z2 = mod(11 * _n, 17) * 0.35 - 0.25 * year + 0.15 * mod(2 * _n, 9)
gen double x_endog = 0.7 * z1 + 0.45 * z2 + 0.25 * x1 - 0.15 * x2 + 0.2 * mod(_n, 4)
gen double err_cell = 1.5 * (firm == year) - 0.8 * (firm != year) + 0.07 * mod(13 * _n, 9)
gen double y = 1.5 + 1.8 * x_endog - 0.75 * x1 + 0.4 * x2 + 0.5 * firm - 0.3 * year + 0.6 * (grp == 2) - 0.4 * (grp == 4) + err_cell
gen int fw = mod(_n, 3) + 1
gen double aw = 1.0 + 0.25 * mod(_n, 4)
gen double pw = 1.2 + 0.3 * mod(_n, 5)
gen double iw = 0.8 + 0.2 * mod(_n, 3)

gen double ys = y * 1e-8
gen double x1s = x1 * 1e-8
gen double x2s = x2 * 1e-8
gen double xes = x_endog * 1e-8
gen double z1s = z1 * 1e-8
gen double z2s = z2 * 1e-8

capture program drop df_iv
program df_iv
    args tag cmd
    ereturn clear
    capture `cmd'
    local rc = _rc
    tempname o
    file open `o' using "__probe.txt", write text append
    if `rc' != 0 {
        local hasb = 0
        capture confirm matrix e(b)
        if _rc == 0 local hasb = 1
        local hasv = 0
        capture confirm matrix e(V)
        if _rc == 0 local hasv = 1
        local binfo ""
        if `hasb' & `hasv' {
            mat __mb = e(b)
            mat __mv = e(V)
            local cn : colnames __mb
            local cn : list retokenize cn
            local binfo `" b1=`=string(__mb[1,1], "%12.7g")' v11=`=string(__mv[1,1], "%12.7g")' props=[`e(properties)'] cn=[`cn']"'
        }
        file write `o' "`tag' rc=`rc' hasb=`hasb' hasv=`hasv'`binfo'" _n
        file close `o'
        exit
    }
    mat __mb = e(b)
    mat __mv = e(V)
    local bcn : colnames __mb
    local bcn : list retokenize bcn
    local sinfo "noS"
    capture confirm matrix e(S)
    if _rc == 0 {
        mat __ms = e(S)
        local scn : colnames __ms
        local scn : list retokenize scn
        local sr = rowsof(__ms)
        local sd = 0
        forvalues i = 1/`sr' {
            local sd = `sd' + __ms[`i', `i']
        }
        local sinfo `"S(`sr')=`=string(__ms[1,1], "%12.7g")'/tr=`=string(`sd', "%12.7g")'/[`scn']"'
    }
    local winfo "noW"
    capture confirm matrix e(W)
    if _rc == 0 {
        mat __mw = e(W)
        local wcn : colnames __mw
        local wcn : list retokenize wcn
        local wr = rowsof(__mw)
        local wd = 0
        forvalues i = 1/`wr' {
            local wd = `wd' + __mw[`i', `i']
        }
        local winfo `"W(`wr')=`=string(__mw[1,1], "%12.7g")'/tr=`=string(`wd', "%12.7g")'/[`wcn']"'
    }
    local vce `"`e(vce)'"'
    local wexp `"`e(wexp)'"'
    local wtype `"`e(wtype)'"'
    local extabs `"`e(extended_absvars)'"'
    local part `"`e(partial)'"'
    local part : list retokenize part
    local in0 `"`e(inexog0)'"'
    local in0 : list retokenize in0
    local in1 `"`e(inexog1)'"'
    local in1 : list retokenize in1
    file write `o' "`tag' rc=0 N=" (e(N)) " b1=" %12.7g (__mb[1,1]) " v11=" %12.7g (__mv[1,1]) ///
        " F=" %12.7g (e(F)) " Fp=" %12.7g (e(Fp)) " Fdf1=" (e(Fdf1)) " Fdf2=" (e(Fdf2)) ///
        " rkf=" %12.7g (e(rkf)) " wid=" %12.7g (e(widstat)) " id=" %12.7g (e(idstat)) " idp=" %12.7g (e(idp)) ///
        " j=" %12.7g (e(j)) " jp=" %12.7g (e(jp)) " r2a=" %12.7g (e(r2_a)) ///
        " rxx=" (e(rankxx)) " rzz=" (e(rankzz)) " rS=" (e(rankS)) " rV=" (e(rankV)) ///
        " dfr=" (e(df_r)) " sdof=" (e(sdofminus)) " pct=" (e(partial_ct)) " pcons=" (e(partialcons)) ///
        " nhdfe=" (e(N_hdfe)) " nhdfe_ext=" (e(N_hdfe_extended)) ///
        " vce=[`vce'] wt=[`wtype'] we=[`wexp'] extabs=[`extabs'] part=[`part'] in0=[`in0'] in1=[`in1'] cn=[`bcn'] `sinfo' `winfo'" _n
    file close `o'
end

capture program drop df_sf
program df_sf
    args tag slot cmd
    ereturn clear
    capture `cmd'
    local rc = _rc
    tempname o
    file open `o' using "__probe.txt", write text append
    if `rc' != 0 {
        file write `o' "`tag' rc=`rc'" _n
        file close `o'
        exit
    }
    local feq `"`e(firsteqs)'"'
    local main_vce `"`e(vce)'"'
    local main_part `"`e(partial)'"'
    local main_part : list retokenize main_part
    local main_sdof = e(sdofminus)
    local main_pct = e(partial_ct)
    local main_pcons = e(partialcons)
    local main_F = e(F)
    local main_rkf = e(rkf)
    estimates restore `slot'
    qui count if e(sample)
    local esum = r(N)
    mat __fb = e(b)
    mat __fv = e(V)
    mat __fs = e(S)
    local fcn : colnames __fb
    local fcn : list retokenize fcn
    local fscn : colnames __fs
    local fscn : list retokenize fscn
    local fvce `"`e(vce)'"'
    local fcl `"`e(clustvar)'"'
    local fcl1 `"`e(clustvar1)'"'
    local fcl2 `"`e(clustvar2)'"'
    file write `o' "`tag' rc=0 feq=[`feq'] mvce=[`main_vce'] mpart=[`main_part'] msdof=`main_sdof' mpct=`main_pct' mpcons=`main_pcons'" ///
        " mF=" %12.7g (`main_F') " mrkf=" %12.7g (`main_rkf') ///
        " esum=`esum' fN=" (e(N)) " fdfr=" (e(df_r)) " fdfm=" (e(df_m)) " frmse=" %12.7g (e(rmse)) ///
        " fNc=" (e(N_clust)) " fNc1=" (e(N_clust1)) " fNc2=" (e(N_clust2)) ///
        " fvce=[`fvce'] fcl=[`fcl'] fcl1=[`fcl1'] fcl2=[`fcl2']" ///
        " fb1=" %12.7g (__fb[1,1]) " fv11=" %12.7g (__fv[1,1]) " fs11=" %12.7g (__fs[1,1]) ///
        " fcn=[`fcn'] fscn=[`fscn']" _n
    file close `o'
end

* --- Cluster 1: All-variable 1e-8 rescaling + psd0/psda + rkf/widstat ---
df_iv s1_hdfe_psda    `"ivreghdfe ys x1s (xes = z1s z2s), a(firm) cl(firm year) psda"'
df_iv s1_hdfe_psd0    `"ivreghdfe ys x1s (xes = z1s z2s), a(firm) cl(firm year) psd0"'
df_iv s1_iv_all_psd0  `"ivreg2 ys x1s x2s (xes = z1s z2s), cl(firm year) psd0 nocons"'
df_iv s1_iv_mix_sm    `"ivreg2 ys x1s x2 (xes = z1s z2s), cl(firm year) small"'
* Mixed 1e-8 + O(1) with psd0: verify rkf/widstat/idstat/b/vce (V/F are graded-dsyev noise in Stata itself)
ereturn clear
ivreg2 ys x1s x2 (xes = z1s z2s), cl(firm year) psd0
tempname o_mix
file open `o_mix' using "__probe.txt", write text append
file write `o_mix' "s1_iv_mix_psd0 rc=0 b1=" %12.7g (_b[xes]) " rkf=" %12.7g (e(rkf)) " wid=" %12.7g (e(widstat)) " id=" %12.7g (e(idstat)) " vce=[" (e(vce)) "]" _n
file close `o_mix'

* --- Cluster 2: N=4 small rc=2001 posting e(b)/e(V) vs N=3 small ---
df_iv s2_n4_small     `"ivreg2 y x1 (x_endog = z1 z2) in 1/4, small"'
df_iv s2_n4_nosmall   `"ivreg2 y x1 (x_endog = z1 z2) in 1/4"'
df_iv s2_n3_small     `"ivreg2 y x1 (x_endog = z1 z2) in 1/3, small"'

* --- Cluster 3: Factor variables inside partial(...) ---
df_iv s3_part_igrp    `"ivreg2 y x1 i.grp (x_endog = z1 z2), partial(i.grp) cluster(firm) small"'
df_iv s3_part_ib2     `"ivreg2 y x1 ib2.grp (x_endog = z1 z2), partial(i.grp) robust"'
df_iv s3_part_sub     `"ivreg2 y x1 i.grp (x_endog = z1 z2), partial(2.grp 3.grp)"'
df_sf s3_part_sf      _ivreg2_x_endog `"ivreg2 y x1 i.grp (x_endog = z1 z2), partial(i.grp x1) savefirst"'
df_iv s3_err_notexog  `"ivreg2 y x1 i.grp (x_endog = z1 z2), partial(i.firm)"'
df_iv s3_err_notvar   `"ivreg2 y x1 i.grp (x_endog = z1 z2), partial(i.nosuch)"'

* --- Cluster 4: ivreghdfe partial() + savefirst + endog()/orthog() + keepsingletons guard ---
df_sf s4_hdfe_psf     _ivreg2_x_endog `"ivreghdfe y x1 x2 (x_endog = z1 z2), a(firm) partial(x2) savefirst cluster(firm)"'
df_iv s4_hdfe_piid    `"ivreghdfe y x1 x2 (x_endog = z1 z2), a(firm) partial(x2)"'
df_iv s4_hdfe_pigrp   `"ivreghdfe y x1 i.grp (x_endog = z1 z2), a(firm) partial(i.grp) cluster(firm year) psda"'
df_sf s4_hdfe_2w_psd0 _ivreg2_x_endog `"ivreghdfe y x1 x2 (x_endog = z1 z2), a(firm) savefirst cluster(firm year) psd0"'
df_iv s4_hdfe_pcons   `"ivreghdfe y x1 x2 (x_endog = z1 z2), a(firm) partial(_cons)"'
df_iv s4_hdfe_cstats  `"ivreghdfe y x1 x2 (x_endog = z1 z2), a(firm) endog(x_endog) orthog(z1)"'

* --- Cluster 5: ivreghdfe small_n_8 rc=504 vs nested cluster(firm) ---
df_iv s5_n8_small     `"ivreghdfe y x1 (x_endog = z1 z2) in 1/8, absorb(firm) small"'
df_iv s5_n8_rob       `"ivreghdfe y x1 (x_endog = z1 z2) in 1/8, absorb(firm) robust"'
df_iv s5_n8_clyear    `"ivreghdfe y x1 (x_endog = z1 z2) in 1/8, absorb(firm) cluster(year)"'
df_iv s5_n8_clfirm_1x `"ivreghdfe y (x_endog = z1 z2) in 1/8, absorb(firm) cluster(firm)"'
* Exact-fit N=4 nested cluster(firm) with 2 regressors: verify rc=0, N=4, dfr=1, b1 (rss=0 dust in V/S/W)
ereturn clear
ivreghdfe y x1 (x_endog = z1 z2) in 1/8, absorb(firm) cluster(firm)
tempname o_n8
file open `o_n8' using "__probe.txt", write text append
file write `o_n8' "s5_n8_clfirm rc=0 N=" (e(N)) " dfr=" (e(df_r)) " dfa=" (e(df_a)) " sdof=" (e(sdofminus)) " b1=" %12.7g (_b[x_endog]) " vce=[" (e(vce)) "]" _n
file close `o_n8'

* --- Cluster 6: [iw] return codes with non-IID VCEs (r(101)) ---
df_iv s6_iw_cl2       `"ivreg2 y x1 (x_endog = z1 z2) [iw=iw], cluster(firm year)"'
df_iv s6_iw_rob       `"ivreg2 y x1 (x_endog = z1 z2) [iw=iw], robust"'
df_iv s6_iw_hdfe_cl   `"ivreghdfe y x1 (x_endog = z1 z2) [iw=iw], a(firm) cluster(firm)"'
df_iv s6_iw_hdfe_rob  `"ivreghdfe y x1 (x_endog = z1 z2) [iw=iw], a(firm) robust"'

* --- Cluster 8: Complete e() metadata parity (vce, wexp, extended_absvars, S/W, savefirst esample) ---
df_iv s8_vce_iid      `"ivreg2 y x1 (x_endog = z1 z2)"'
df_iv s8_vce_rob      `"ivreg2 y x1 (x_endog = z1 z2), robust"'
df_iv s8_vce_cl1      `"ivreg2 y x1 (x_endog = z1 z2), cluster(firm)"'
df_iv s8_vce_cl2      `"ivreg2 y x1 (x_endog = z1 z2), cluster(firm year)"'
df_iv s8_vce_psd0     `"ivreg2 y x1 (x_endog = z1 z2), psd0"'
df_iv s8_vce_rpsda    `"ivreg2 y x1 (x_endog = z1 z2), robust psda"'
df_iv s8_vce_cl1_p0   `"ivreg2 y x1 (x_endog = z1 z2), cluster(firm) psd0"'
df_iv s8_vce_cl2_p0   `"ivreg2 y x1 (x_endog = z1 z2), cluster(firm year) psd0"'
df_iv s8_vce_cl2_pa   `"ivreg2 y x1 (x_endog = z1 z2), cluster(firm year) psda"'
df_iv s8_pw_cl1       `"ivreg2 y x1 (x_endog = z1 z2) [pw=pw], cluster(firm)"'
df_iv s8_aw_iv        `"ivreg2 y x1 (x_endog = z1 z2) [aw=aw]"'
df_iv s8_fw_hdfe      `"ivreghdfe y x1 (x_endog = z1 z2) [fw=fw], a(firm)"'
df_iv s8_ext_1fe      `"ivreghdfe y x1 (x_endog = z1 z2), a(i.firm)"'
df_iv s8_ext_2fe      `"ivreghdfe y x1 (x_endog = z1 z2), a(firm year)"'
df_iv s8_ext_slope    `"ivreghdfe y x1 (x_endog = z1 z2), a(firm##c.t)"'
df_iv s8_ext_noabs    `"ivreghdfe y x1 (x_endog = z1 z2), noabsorb"'
df_iv s8_sw_igrp      `"ivreg2 y x1 i.grp (x_endog = z1 z2), robust"'
df_iv s8_sw_feabs     `"ivreghdfe y x1 x_fe (x_endog = z1 z2), a(firm)"'
df_sf s8_sf_plain     _ivreg2_x_endog `"ivreg2 y x1 x2 (x_endog = z1 z2), savefirst cluster(firm)"'
"###;
    run(
        probe_case(r###"gauntlet_w2_ivreg2_doc_fuzz_parity"###, probe, &[])
            .with_reference_ssc_packages(["ivreghdfe", "reghdfe", "ftools", "ivreg2", "ranktest"]),
    );
}

#[test]
fn aie131_ivreghdfe_keepsingletons_parity_match_stata() {
    // Full Stata SSC `ivreghdfe 1.1.4` parity for `keepsingletons` / `keepsin`..`keepsing`
    // across 1-way & 2-way cascading singletons, IID / robust / 1-way & 2-way cluster (nested and
    // non-nested, psd0/psda), small, [aw]/[pw]/[fw], partial(), savefirst (main + restored first
    // stage), endog(), orthog(), slope FE, bw(), noabsorb, FE-collinear instruments, and r(504)
    // boundaries (`all_sing` vs `almost_sing` nested cluster).
    let probe = r###"
clear all
set more off
set seed 13101

program define ks_iv
    args tag cmd
    ereturn clear
    capture `cmd'
    local rc = _rc
    tempname o
    file open `o' using "__probe.txt", write text append
    if `rc' != 0 {
        file write `o' "`tag' rc=`rc'" _n
        file close `o'
        exit
    }
    local scs "N N_full drop_singletons num_singletons df_a df_a_initial df_a_redundant df_a_nested df_m df_r sdofminus inexog_ct exexog_ct endog_ct partial_ct F Fp cdf widstat rkf idstat iddf j jdf cstat estat"
    file write `o' "`tag' rc=0"
    foreach s of local scs {
        local val = e(`s')
        if "`val'" != "" {
            if missing(`val') {
                file write `o' " `s'=."
            }
            else {
                local fmt : display %12.7g `val'
                file write `o' " `s'=`=trim("`fmt'")'"
            }
        }
    }
    capture local b_en = _b[x_endog]
    if _rc == 0 {
        if !missing(`b_en') & abs(`b_en') < 1e-12 local b_en = 0
        local fmt : display %12.7g `b_en'
        file write `o' " b_en=`=trim("`fmt'")'"
    }
    capture local se_en = _se[x_endog]
    if _rc == 0 {
        if !missing(`se_en') & abs(`se_en') < 1e-12 local se_en = 0
        local fmt : display %12.7g `se_en'
        file write `o' " se_en=`=trim("`fmt'")'"
    }
    capture local b_x1 = _b[x1]
    if _rc == 0 {
        if !missing(`b_x1') & abs(`b_x1') < 1e-12 local b_x1 = 0
        local fmt : display %12.7g `b_x1'
        file write `o' " b_x1=`=trim("`fmt'")'"
    }
    capture local se_x1 = _se[x1]
    if _rc == 0 {
        if !missing(`se_x1') & abs(`se_x1') < 1e-12 local se_x1 = 0
        local fmt : display %12.7g `se_x1'
        file write `o' " se_x1=`=trim("`fmt'")'"
    }
    capture confirm matrix e(dof_table)
    if _rc == 0 {
        tempname D
        matrix `D' = e(dof_table)
        local nr = rowsof(`D')
        local nc = colsof(`D')
        file write `o' " dof=`nr'x`nc'["
        forvalues r = 1/`nr' {
            if `r' > 1 file write `o' ";"
            forvalues c = 1/`nc' {
                if `c' > 1 file write `o' ","
                local dv = `D'[`r',`c']
                file write `o' "`dv'"
            }
        }
        file write `o' "]"
    }
    file write `o' _n
    file close `o'
end

program define ks_sf
    args tag eq cmd
    ereturn clear
    estimates clear
    capture `cmd'
    local rc = _rc
    tempname o
    file open `o' using "__probe.txt", write text append
    if `rc' != 0 {
        file write `o' "`tag' rc=`rc'" _n
        file close `o'
        exit
    }
    local mb : display %12.7g _b[x_endog]
    local mse : display %12.7g _se[x_endog]
    file write `o' "`tag' main_N=" (e(N)) " main_dfa=" (e(df_a)) " main_dfr=" (e(df_r)) " main_b=`=trim("`mb'")' main_se=`=trim("`mse'")'"
    capture estimates restore `eq'
    if _rc != 0 {
        file write `o' " sf_rc=" (_rc) _n
        file close `o'
        exit
    }
    local sF : display %12.7g e(F)
    local sb : display %12.7g _b[z1]
    local sse : display %12.7g _se[z1]
    file write `o' " sf_N=" (e(N)) " sf_dfr=" (e(df_r)) " sf_F=`=trim("`sF'")' sf_bz1=`=trim("`sb'")' sf_sez1=`=trim("`sse'")'" _n
    file close `o'
end

set obs 40
gen id = _n
gen firm = ceil(id / 4)
replace firm = 10 + (id - 36) if id >= 37
gen year = mod(id - 1, 6) + 1
replace year = 99 if id == 36
gen cl1 = ceil(firm / 2)
gen cl2 = mod(id, 5) + 1
gen double x1 = sin(id * 0.7) + 0.2 * mod(id, 5)
gen double x2 = cos(id * 0.5) - 0.1 * mod(id, 7)
gen double z1 = sin(id * 1.3) + 0.3 * x1
gen double z2 = cos(id * 1.1) - 0.2 * x2
gen double x_endog = 0.8 * z1 - 0.5 * z2 + 0.4 * x1 + 0.25 * sin(id * 2.1)
gen double y = 1.5 + 1.8 * x_endog - 0.7 * x1 + 0.4 * x2 + 0.3 * firm - 0.2 * year + 0.5 * cos(id * 1.7)
gen double aw = 1.0 + 0.3 * mod(id, 4)
gen int fw = 1 + mod(id, 3)
gen all_sing = _n
gen almost_sing = _n
replace almost_sing = 1 if _n == 2
gen cl_sing_own = cl1
replace cl_sing_own = 100 + id if id >= 37
gen cl_sing_one = cl1
replace cl_sing_one = 999 if id >= 37
gen fe_small = ceil(id / 3)
replace fe_small = 90 + id if id == 7 | id == 8

* Abbreviations, argument rejection, noabsorb
ks_iv abbrev_full   `"ivreghdfe y x1 (x_endog = z1 z2), absorb(firm) keepsingletons"'
ks_iv abbrev_7      `"ivreghdfe y x1 (x_endog = z1 z2), absorb(firm) keepsin"'
ks_iv abbrev_8      `"ivreghdfe y x1 (x_endog = z1 z2), absorb(firm) keepsing"'
ks_iv abbrev_6_err  `"ivreghdfe y x1 (x_endog = z1 z2), absorb(firm) keepsi"'
ks_iv arg_err       `"ivreghdfe y x1 (x_endog = z1 z2), absorb(firm) keepsingletons(1)"'
ks_iv noabs_keep    `"ivreghdfe y x1 (x_endog = z1 z2), noabsorb keepsingletons"'

* 1-way FE with singletons across VCEs & small
ks_iv fe1_iid_sm    `"ivreghdfe y x1 (x_endog = z1 z2), absorb(firm) keepsingletons small"'
ks_iv fe1_rob       `"ivreghdfe y x1 (x_endog = z1 z2), absorb(firm) robust keepsingletons"'
ks_iv fe1_rob_sm    `"ivreghdfe y x1 (x_endog = z1 z2), absorb(firm) robust small keepsingletons"'
ks_iv fe1_clfirm    `"ivreghdfe y x1 (x_endog = z1 z2), absorb(firm) cluster(firm) keepsingletons"'
ks_iv fe1_clfirm_sm `"ivreghdfe y x1 (x_endog = z1 z2), absorb(firm) cluster(firm) small keepsingletons"'
ks_iv fe1_cl1       `"ivreghdfe y x1 (x_endog = z1 z2), absorb(firm) cluster(cl1) keepsingletons"'
ks_iv fe1_cl2       `"ivreghdfe y x1 (x_endog = z1 z2), absorb(firm) cluster(cl2) keepsingletons"'
ks_iv fe1_2way      `"ivreghdfe y x1 (x_endog = z1 z2), absorb(firm) cluster(firm cl2) keepsingletons"'
ks_iv fe1_2way_psd0 `"ivreghdfe y x1 (x_endog = z1 z2), absorb(firm) cluster(firm cl2) psd0 keepsingletons"'
ks_iv fe1_2way_psda `"ivreghdfe y x1 (x_endog = z1 z2), absorb(firm) cluster(firm cl2) psda keepsingletons"'

* 2-way FE with cascading singletons
ks_iv fe2_iid       `"ivreghdfe y x1 (x_endog = z1 z2), absorb(firm year) keepsingletons"'
ks_iv fe2_rob       `"ivreghdfe y x1 (x_endog = z1 z2), absorb(firm year) robust keepsingletons"'
ks_iv fe2_cl1       `"ivreghdfe y x1 (x_endog = z1 z2), absorb(firm year) cluster(cl1) keepsingletons"'
ks_iv fe2_clfirm    `"ivreghdfe y x1 (x_endog = z1 z2), absorb(firm year) cluster(firm) keepsingletons"'
ks_iv fe2_2way      `"ivreghdfe y x1 (x_endog = z1 z2), absorb(firm year) cluster(firm year) keepsingletons"'
ks_iv fe2_2way_sm   `"ivreghdfe y x1 (x_endog = z1 z2), absorb(firm year) cluster(firm year) small keepsingletons"'

* Weights
ks_iv fe1_aw_iid    `"ivreghdfe y x1 (x_endog = z1 z2) [aw=aw], absorb(firm) keepsingletons"'
ks_iv fe1_aw_cl     `"ivreghdfe y x1 (x_endog = z1 z2) [aw=aw], absorb(firm) cluster(cl1) keepsingletons"'
ks_iv fe1_pw_rob    `"ivreghdfe y x1 (x_endog = z1 z2) [pw=aw], absorb(firm) keepsingletons"'
ks_iv fe1_pw_cl     `"ivreghdfe y x1 (x_endog = z1 z2) [pw=aw], absorb(firm) cluster(firm) keepsingletons"'
ks_iv fe1_fw_iid    `"ivreghdfe y x1 (x_endog = z1 z2) [fw=fw], absorb(firm) keepsingletons"'
ks_iv fe2_aw_cl     `"ivreghdfe y x1 (x_endog = z1 z2) [aw=aw], absorb(firm year) cluster(cl1) keepsingletons"'
ks_iv fe2_pw_cl     `"ivreghdfe y x1 (x_endog = z1 z2) [pw=aw], absorb(firm year) cluster(cl1) keepsingletons"'
ks_iv fe2_fw_iid    `"ivreghdfe y x1 (x_endog = z1 z2) [fw=fw], absorb(firm year) keepsingletons"'

* partial(), endog(), orthog(), savefirst, slope FE, vce(), bw(), FE-collinear inst
ks_iv fe1_part_iid  `"ivreghdfe y x1 x2 (x_endog = z1 z2), absorb(firm) partial(x2) keepsingletons"'
ks_iv fe1_part_cl   `"ivreghdfe y x1 x2 (x_endog = z1 z2), absorb(firm) partial(x2) cluster(firm) keepsingletons"'
ks_iv fe2_part_cl   `"ivreghdfe y x1 x2 (x_endog = z1 z2), absorb(firm year) partial(x2) cluster(cl1) keepsingletons"'
ks_iv fe1_cstats    `"ivreghdfe y x1 x2 (x_endog = z1 z2), absorb(firm) endog(x_endog) orthog(z1) keepsingletons"'
ks_iv fe2_cstats_cl `"ivreghdfe y x1 x2 (x_endog = z1 z2), absorb(firm year) endog(x_endog) orthog(z1) cluster(cl1) keepsingletons"'
ks_sf fe1_sf_iid    _ivreg2_x_endog `"ivreghdfe y x1 x2 (x_endog = z1 z2), absorb(firm) savefirst keepsingletons"'
ks_sf fe1_sf_part   _ivreg2_x_endog `"ivreghdfe y x1 x2 (x_endog = z1 z2), absorb(firm) partial(x2) savefirst cluster(firm) keepsingletons"'
ks_sf fe2_sf_cl     _ivreg2_x_endog `"ivreghdfe y x1 x2 (x_endog = z1 z2), absorb(firm year) savefirst cluster(cl1) keepsingletons"'
ks_iv slope_fe_iid  `"ivreghdfe y x1 (x_endog = z1 z2), absorb(firm##c.x2) keepsingletons"'
ks_iv slope_fe_cl   `"ivreghdfe y x1 (x_endog = z1 z2), absorb(firm##c.x2) cluster(cl1) keepsingletons"'
ks_iv vce_cl        `"ivreghdfe y x1 (x_endog = z1 z2), absorb(firm) vce(cluster cl1) keepsingletons"'
ks_iv fe_col_inst   `"ivreghdfe y x1 (x_endog = z1 z2 i.firm), absorb(firm) keepsingletons"'
ks_iv fe_col_cl     `"ivreghdfe y x1 (x_endog = z1 z2 i.firm), absorb(firm) cluster(firm) keepsingletons"'
tsset id
ks_iv bw2_keep      `"ivreghdfe y x1 (x_endog = z1 z2), absorb(firm) bw(2) robust keepsingletons"'

* Singleton cluster geometry, small-N, and r(504) boundaries
ks_iv sing_own_cl   `"ivreghdfe y x1 (x_endog = z1 z2), absorb(firm) cluster(cl_sing_own) keepsingletons"'
ks_iv sing_one_cl   `"ivreghdfe y x1 (x_endog = z1 z2), absorb(firm) cluster(cl_sing_one) keepsingletons"'
ks_iv small_n8_keep `"ivreghdfe y x1 (x_endog = z1 z2) in 1/8, absorb(fe_small) keepsingletons"'
ks_iv small_n8_cl   `"ivreghdfe y x1 (x_endog = z1 z2) in 1/8, absorb(fe_small) cluster(fe_small) keepsingletons"'
ks_iv all_sing_iid  `"ivreghdfe y x1 (x_endog = z1 z2), absorb(all_sing) keepsingletons"'
ks_iv all_sing_rob  `"ivreghdfe y x1 (x_endog = z1 z2), absorb(all_sing) robust keepsingletons"'
ks_iv all_sing_cl   `"ivreghdfe y x1 (x_endog = z1 z2), absorb(all_sing) cluster(cl1) keepsingletons"'
ks_iv alm_sing_iid  `"ivreghdfe y (x_endog = z1), absorb(almost_sing) keepsingletons"'
ks_iv alm_sing_cl   `"ivreghdfe y (x_endog = z1), absorb(almost_sing) cluster(cl1) keepsingletons"'
"###;
    run(
        probe_case(r###"aie131_ivreghdfe_keepsingletons"###, probe, &[])
            .with_reference_ssc_packages(["ivreghdfe", "reghdfe", "ftools", "ivreg2", "ranktest"]),
    );
}

/// Regressions against live StataNow/SE 19.5:
/// - `e(cd)` equals minimum canonical root (`0` on singular cross-list controls & absorbed
///   endogenous regressors), matching `e(cdf)` and `e(cdev)[1, K1]`.
/// - `e(cdev)`, `e(ccev)`, `e(cmdline)` on `ivreg2`/`ivreghdfe`; `e(dof_table)` (dims,
///   stripes, values) on `ivreghdfe, absorb(...)` (omitted on `noabsorb`); missing `e(condzz)` /
///   `e(condxx)` on absorbed regressors.
/// - small-N `partial(...)` (`ivreg2 y h (d=r q) in 1/4, small partial(h)` -> `rc=0`,
///   `df_r=1`, `F=309.86574`; `r(504)` when `small` exhausts `N - k - sdof`; `r(102)` when all
///   regressors are partialled out).
/// - `partial(...)` preserves exact interaction factor/continuous atom order
///   (`i.g#i.h` vs `partial(i.h#i.g)` -> `r(198)`, `c.h#c.k` vs `partial(c.k#c.h)` -> `r(198)`,
///   `c.r#i.g` vs `partial(i.g#c.r)` -> `rc=0`).
/// - `ivreghdfe ..., absorb(h) savefirst`/`first` returns `r(504)` and creates NO
///   `_ivreg2_*` stored estimate when an unpartialled first-stage regressor is absorbed by FEs.
/// - `ivreghdfe y h (d=r q), absorb(h) partial(h)` counts pre-FE non-collinear partialled
///   columns in `e(partial_ct)`, `e(sdofminus)`, `e(df_m)`, `e(df_r)`, `e(F)`, `e(V)`, `e(first)`.
/// - Restored `savefirst` `e(V)` under 2-way cluster + `psd0`/`psda` ALWAYS applies the
///   finite-sample multiplier regardless of `small` vs `nosmall`.
/// - Restored `savefirst` `e(V)` under `partial(...)` + multi-way cluster without
///   `psd0`/`psda` is zeroed when pairwise Cauchy-Schwarz is violated (and preserved when PD).
/// - `endog()` / `orthog()` C-statistics are scale-invariant under single-variable `1e-8` /
///   `1e8` rescaling (`ivreghdfe y hs (d=r q), absorb(fe) endog(d)` -> `e(estat) = 14.590106`).
/// - `endog()` / `orthog()` report `.` (present in `e(scalars)`, not `0`) when the main
///   model's moment covariance `S` is rank-deficient (e.g. `G=2` `cluster(k)` with `L=3`).
/// - `i(0/k).g` and `o(0/k).g` match Stata/SE `c(maxvar)=5000` (`nv + lvls > 4990` ->
///   `r(900)`, `lvls >= 5000` -> `r(907)`, `raw > 11000` -> `r(198)`).
#[test]
fn ivreg2_review19_p1_fixes_match_stata() {
    let probe = r###"capture erase __probe.txt
clear
set obs 36
gen g = mod(_n,3)
gen h = mod(floor((_n-1)/3),3)
gen k = mod(floor((_n-1)/9),2)
gen fe = ceil(_n/4)
gen r = mod(5*_n,11)
gen q = mod(7*_n,13)
gen d = r+g+cos(_n)
gen y = d+g+2*h+sin(_n)
gen z1 = r+0.3*sin(_n)
gen double hs = 1e-8*h
gen fe2 = mod(_n,6)
gen double d2 = q+h+sin(2*_n)
gen double d3 = z1+0.5*cos(3*_n)
gen double z2 = q+0.4*cos(2*_n)
gen double hb8 = 1e8*h
gen double qs = 1e-8*q
gen double rs = 1e-8*r
gen int fw1 = 1 + mod(_n, 3)

capture program drop r19_iv
program r19_iv
    args tag cmd
    ereturn clear
    capture estimates drop _all
    capture `cmd'
    local rc = _rc
    tempname o
    file open `o' using "__probe.txt", write text append
    if `rc' != 0 {
        file write `o' "`tag' rc=`rc'" _n
        file close `o'
        exit
    }
    mat __mb = e(b)
    mat __mv = e(V)
    local sc : e(scalars)
    local has_es : list posof "estat" in sc
    local has_cs : list posof "cstat" in sc
    local has_xx : list posof "condxx" in sc
    local has_zz : list posof "condzz" in sc
    local has_es = (`has_es' > 0)
    local has_cs = (`has_cs' > 0)
    local has_xx = (`has_xx' > 0)
    local has_zz = (`has_zz' > 0)
    local cd_s = e(cd)
    if abs(`cd_s') < 1e-12 local cd_s = 0
    local cdf_s = e(cdf)
    if abs(`cdf_s') < 1e-12 local cdf_s = 0
    local wid_s = e(widstat)
    if abs(`wid_s') < 1e-12 local wid_s = 0
    local id_s = e(idstat)
    if abs(`id_s') < 1e-12 local id_s = 0
    local cdev_info "no_cdev"
    capture confirm matrix e(cdev)
    if _rc == 0 {
        mat __mcd = e(cdev)
        local cdr = rowsof(__mcd)
        local cdc = colsof(__mcd)
        local cdrn : rownames __mcd
        local cdcn : colnames __mcd
        local cdv ""
        forvalues ci = 1/`cdc' {
            local v = __mcd[1, `ci']
            if abs(`v') < 1e-12 local v = 0
            local cdv `"`cdv' `=string(`v', "%12.7g")'"'
        }
        local cdv : list retokenize cdv
        local cdev_info `"cdev(`cdr'x`cdc' rn=[`cdrn'] cn=[`cdcn'] v=[`cdv'])"'
    }
    local ccev_info "no_ccev"
    capture confirm matrix e(ccev)
    if _rc == 0 {
        mat __mcc = e(ccev)
        local ccr = rowsof(__mcc)
        local ccc = colsof(__mcc)
        local ccrn : rownames __mcc
        local cccn : colnames __mcc
        local ccv ""
        forvalues ci = 1/`ccc' {
            local v = __mcc[1, `ci']
            if abs(`v') < 1e-12 local v = 0
            local ccv `"`ccv' `=string(`v', "%12.7g")'"'
        }
        local ccv : list retokenize ccv
        local ccev_info `"ccev(`ccr'x`ccc' rn=[`ccrn'] cn=[`cccn'] v=[`ccv'])"'
    }
    local dof_info "no_dof"
    capture confirm matrix e(dof_table)
    if _rc == 0 {
        mat __mdt = e(dof_table)
        local dr = rowsof(__mdt)
        local dc = colsof(__mdt)
        local drn : rownames __mdt
        local dcn : colnames __mdt
        local dv ""
        forvalues ri = 1/`dr' {
            forvalues ci = 1/`dc' {
                local dv `"`dv' `=string(__mdt[`ri', `ci'], "%12.7g")'"'
            }
        }
        local dv : list retokenize dv
        local dof_info `"dof(`dr'x`dc' rn=[`drn'] cn=[`dcn'] v=[`dv'])"'
    }
    local cxx_s = e(condxx)
    if !missing(`cxx_s') & `cxx_s' > 1e16 local cxx_s = .
    local czz_s = e(condzz)
    if !missing(`czz_s') & `czz_s' > 1e16 local czz_s = .
    local cmdl `"`e(cmdline)'"'
    local part `"`e(partial)'"'
    local part : list retokenize part
    file write `o' "`tag' rc=0 N=" (e(N)) " b1=" %12.7g (__mb[1,1]) " v11=" %12.7g (__mv[1,1]) ///
        " dfr=" (e(df_r)) " dfm=" (e(df_m)) " F=" %12.7g (e(F)) " Fp=" %12.7g (e(Fp)) ///
        " pct=" (e(partial_ct)) " pcons=" (e(partialcons)) " sdof=" (e(sdofminus)) ///
        " cd=" %12.7g (`cd_s') " cdf=" %12.7g (`cdf_s') " wid=" %12.7g (`wid_s') " id=" %12.7g (`id_s') " idp=" %12.7g (e(idp)) ///
        " j=" %12.7g (e(j)) " jp=" %12.7g (e(jp)) " r2a=" %12.7g (e(r2_a)) ///
        " has_xx=`has_xx' xx=" %12.7g (`cxx_s') " has_zz=`has_zz' zz=" %12.7g (`czz_s') ///
        " has_es=`has_es' es=" %12.7g (e(estat)) " esp=" %12.7g (e(estatp)) " esdf=" (e(estatdf)) ///
        " has_cs=`has_cs' cs=" %12.7g (e(cstat)) " csp=" %12.7g (e(cstatp)) " csdf=" (e(cstatdf)) ///
        " part=[`part'] cmdline=[`cmdl'] `cdev_info' `ccev_info' `dof_info'" _n
    file close `o'
end

capture program drop r19_sf
program r19_sf
    args tag slot cmd
    ereturn clear
    capture estimates drop _all
    capture `cmd'
    local rc = _rc
    tempname o
    file open `o' using "__probe.txt", write text append
    if `rc' != 0 {
        capture estimates restore `slot'
        local rrc = _rc
        file write `o' "`tag' rc=`rc' restore_rc=`rrc'" _n
        file close `o'
        exit
    }
    local fF = .
    capture confirm matrix e(first)
    if _rc == 0 {
        mat __mf = e(first)
        local fF = __mf[4, 1]
    }
    local feq `"`e(firsteqs)'"'
    capture estimates restore `slot'
    local rrc = _rc
    if `rrc' != 0 {
        file write `o' "`tag' rc=0 feq=[`feq'] restore_rc=`rrc'" _n
        file close `o'
        exit
    }
    mat __fb = e(b)
    mat __fv = e(V)
    local fk = colsof(__fb)
    local fcn : colnames __fb
    local fcn : list retokenize fcn
    local vflat ""
    forvalues ri = 1/`fk' {
        forvalues ci = 1/`fk' {
            local vflat `"`vflat' `=string(__fv[`ri', `ci'], "%12.7g")'"'
        }
    }
    local vflat : list retokenize vflat
    file write `o' "`tag' rc=0 restore_rc=0 feq=[`feq'] fF=" %12.7g (`fF') ///
        " fdfr=" (e(df_r)) " frmse=" %12.7g (e(rmse)) " fb1=" %12.7g (__fb[1,1]) ///
        " fcn=[`fcn'] fV=[`vflat']" _n
    file close `o'
end

* --- P1 #1 & #2: e(cd), e(cdev), e(ccev), e(cmdline), e(dof_table), e(condzz)/e(condxx) ---
r19_iv p1_repro_nc       `"ivreg2 y 2.g#i.h (d 2.g#k=r q z1), noconstant"'
r19_iv p1_repro_c        `"ivreg2 y i.g#i.h (d 2.g#k=r q z1)"'
r19_iv p1_repro_nc_rob   `"ivreg2 y 2.g#i.h (d 2.g#k=r q z1), noconstant robust"'
r19_iv p1_repro_c_sm     `"ivreg2 y i.g#i.h (d 2.g#k=r q z1), small"'
r19_iv p1_hdfe_abs_end   `"ivreghdfe y (d h=r q z1), absorb(h)"'
r19_iv p1_hdfe_abs_rob   `"ivreghdfe y (d h=r q z1), absorb(h) robust"'
r19_iv p2_iv_1end        `"ivreg2 y (d=r q)"'
r19_iv p2_iv_2end        `"ivreg2 y (d d2=r q z1)"'
r19_iv p2_iv_3end        `"ivreg2 y (d d2 d3=r q z1 z2)"'
r19_iv p2_iv_2end_cl     `"ivreg2 y (d d2=r q z1), cluster(fe)"'
r19_iv p2_iv_part        `"ivreg2 y h (d=r q), partial(h)"'
r19_iv p2_iv_noend       `"ivreg2 y h"'
r19_iv p2_iv_spacing     `"ivreg2 y   (d = r q)  ,  small  robust"'
r19_iv p2_hdfe_14_repro  `"ivreghdfe y h (d=r q) in 1/14, absorb(h g fe2)"'
r19_iv p2_hdfe_1way      `"ivreghdfe y (d=r q), absorb(fe)"'
r19_iv p2_hdfe_nested    `"ivreghdfe y g (d=r q), absorb(fe h) cluster(fe)"'
r19_iv p2_hdfe_slope     `"ivreghdfe y (d=r q), absorb(fe##c.h)"'
r19_iv p2_hdfe_noabs     `"ivreghdfe y (d=r q), noabsorb"'
r19_iv p2_hdfe_inst_h14  `"ivreghdfe y (d=r h) in 1/14, absorb(h g fe2)"'
r19_iv p2_hdfe_noend     `"ivreghdfe y h, absorb(fe)"'

* --- P1 #3: small-N partial() ---
r19_iv p3_repro          `"ivreg2 y h (d=r q) in 1/4, small partial(h)"'
r19_iv p3_n4_ns_ph       `"ivreg2 y h (d=r q) in 1/4, partial(h)"'
r19_iv p3_n4_rob_ph      `"ivreg2 y h (d=r q) in 1/4, robust partial(h)"'
r19_iv p3_n4_sm_pc       `"ivreg2 y h (d=r q) in 1/4, small partial(_cons)"'
r19_iv p3_n3_sm_ph       `"ivreg2 y h (d=r q) in 1/3, small partial(h)"'
r19_iv p3_n4_nc_sm_ph    `"ivreg2 y h (d=r q) in 1/4, noconstant small partial(h)"'
r19_iv p3_n4_2p_sm_504   `"ivreg2 y h g (d=r q) in 1/4, small partial(h g)"'
r19_iv p3_n2_ex1_sm_504  `"ivreg2 y h (d=r) in 1/2, small partial(h)"'
r19_iv p3_n4_fw_sm       `"ivreg2 y h (d=r q) in 1/4 [fw=fw1], small partial(h)"'
r19_iv p3_part_all_102   `"ivreg2 y h, partial(h)"'

* --- P1 #4: partial() factor-atom order ---
r19_iv p4_repro_bad      `"ivreg2 y i.g#i.h (d=r q), partial(i.h#i.g)"'
r19_iv p4_repro_good     `"ivreg2 y i.g#i.h (d=r q), partial(i.g#i.h)"'
r19_iv p4_cc_bad         `"ivreg2 y c.h#c.k (d=r q), partial(c.k#c.h)"'
r19_iv p4_cc_good        `"ivreg2 y c.h#c.k (d=r q), partial(c.h#c.k)"'
r19_iv p4_sl_bad         `"ivreg2 y 2.g#1.h (d=r q), partial(1.h#2.g)"'
r19_iv p4_sl_good        `"ivreg2 y 2.g#1.h (d=r q), partial(2.g#1.h)"'
r19_iv p4_crg_gcr        `"ivreg2 y c.r#i.g (d=q z1), partial(i.g#c.r)"'
r19_iv p4_ib2_good       `"ivreg2 y ib2.g#i.h (d=r q), partial(i.g#i.h)"'
r19_iv p4_hdfe_bad       `"ivreghdfe y i.g#i.h (d=r q), absorb(fe) partial(i.h#i.g)"'
r19_iv p4_hdfe_good      `"ivreghdfe y i.g#i.h (d=r q), absorb(fe) partial(i.g#i.h)"'

* --- P1 #5: ivreghdfe absorbed collinear + savefirst ---
r19_sf p5_repro          _ivreg2_d `"ivreghdfe y h (d=r q), absorb(h) savefirst"'
r19_sf p5_first          _ivreg2_d `"ivreghdfe y h (d=r q), absorb(h) first"'
r19_sf p5_rob_sf         _ivreg2_d `"ivreghdfe y h (d=r q), absorb(h) robust savefirst"'
r19_sf p5_clfe_sf        _ivreg2_d `"ivreghdfe y h (d=r q), absorb(h) cluster(fe) savefirst"'
r19_sf p5_inst_h_sf      _ivreg2_d `"ivreghdfe y (d=r h), absorb(h) savefirst"'
r19_sf p5_ph_sf_ok       _ivreg2_d `"ivreghdfe y h (d=r q), absorb(h) partial(h) savefirst"'
r19_sf p5_g_sf_ok        _ivreg2_d `"ivreghdfe y g (d=r q), absorb(h) savefirst"'

* --- P1 #6: ivreghdfe absorb + partial ---
r19_iv p6_repro          `"ivreghdfe y h (d=r q), absorb(h) partial(h)"'
r19_iv p6_hg_ph          `"ivreghdfe y h (d=r q), absorb(h g) partial(h)"'
r19_iv p6_hg2_ph         `"ivreghdfe y h g (d=r q), absorb(h) partial(h)"'
r19_iv p6_hg2_pg         `"ivreghdfe y h g (d=r q), absorb(h) partial(g)"'
r19_iv p6_hg2_pg_rob     `"ivreghdfe y h g (d=r q), absorb(h) partial(g) robust"'
r19_iv p6_fe_ph          `"ivreghdfe y h (d=r q), absorb(fe) partial(h)"'
r19_iv p6_ih_pih         `"ivreghdfe y i.h (d=r q), absorb(h) partial(i.h)"'
r19_iv p6_ph_rob         `"ivreghdfe y h (d=r q), absorb(h) partial(h) robust"'
r19_iv p6_ph_clfe        `"ivreghdfe y h (d=r q), absorb(h) partial(h) cluster(fe)"'
r19_iv p6_ph_cl2_pa      `"ivreghdfe y h (d=r q), absorb(h) partial(h) cluster(fe fe2) psda"'
r19_iv p6_pcons_err      `"ivreghdfe y h (d=r q), absorb(h) partial(_cons)"'

* --- P1 #7: savefirst restored e(V) finite-sample multiplier ---
r19_sf p7_repro          _ivreg2_d `"ivreg2 y (d=r q), cluster(fe h) savefirst psda"'
r19_sf p7_repro_sm       _ivreg2_d `"ivreg2 y (d=r q), cluster(fe h) savefirst psda small"'
r19_sf p7_psd0_ns        _ivreg2_d `"ivreg2 y (d=r q), cluster(fe h) savefirst psd0"'
r19_sf p7_nopsd_ns       _ivreg2_d `"ivreg2 y (d=r q), cluster(fe h) savefirst"'
r19_sf p7_cl1_ns         _ivreg2_d `"ivreg2 y (d=r q), cluster(fe) savefirst"'
r19_sf p7_rob_ns         _ivreg2_d `"ivreg2 y (d=r q), robust savefirst"'
r19_sf p7_iid_ns         _ivreg2_d `"ivreg2 y (d=r q), savefirst"'
r19_sf p7_nc_psda        _ivreg2_d `"ivreg2 y (d=r q), noconstant cluster(fe h) savefirst psda"'
r19_sf p7_hdfe_psda      _ivreg2_d `"ivreghdfe y (d=r q), absorb(fe) cluster(fe fe2) savefirst psda"'

* --- P1 #8: savefirst + partial() + multi-way cluster Cauchy-Schwarz zeroing ---
r19_sf p8_repro_ph       _ivreg2_d `"ivreg2 y h (d=r q), cluster(fe h) partial(h) savefirst"'
r19_sf p8_repro_pc       _ivreg2_d `"ivreg2 y h (d=r q), cluster(fe h) partial(_cons) savefirst"'
r19_sf p8_ph_psda        _ivreg2_d `"ivreg2 y h (d=r q), cluster(fe h) partial(h) psda savefirst"'
r19_sf p8_ph_psd0        _ivreg2_d `"ivreg2 y h (d=r q), cluster(fe h) partial(h) psd0 savefirst"'
r19_sf p8_ph_cl1         _ivreg2_d `"ivreg2 y h (d=r q), cluster(fe) partial(h) savefirst"'
r19_sf p8_ph_clfe2       _ivreg2_d `"ivreg2 y h (d=r q), cluster(fe fe2) partial(h) savefirst"'
r19_sf p8_hdfe_clfe2_ph  _ivreg2_d `"ivreghdfe y h (d=r q), absorb(fe) cluster(fe fe2) partial(h) savefirst"'
r19_sf p8_hdfe_clfe2_pa  _ivreg2_d `"ivreghdfe y h (d=r q), absorb(fe) cluster(fe fe2) partial(h) psda savefirst"'

* --- P1 #9: endog()/orthog() scale invariance ---
r19_iv p9_repro          `"ivreghdfe y hs (d=r q), absorb(fe) endog(d)"'
r19_iv p9_ctrl_h         `"ivreghdfe y h (d=r q), absorb(fe) endog(d)"'
r19_iv p9_hb8            `"ivreghdfe y hb8 (d=r q), absorb(fe) endog(d)"'
r19_iv p9_hs_rob         `"ivreghdfe y hs (d=r q), absorb(fe) robust endog(d)"'
r19_iv p9_hs_cl          `"ivreghdfe y hs (d=r q), absorb(fe) cluster(fe) endog(d)"'
r19_iv p9_hs_orth        `"ivreghdfe y hs (d=r q), absorb(fe) orthog(q)"'
r19_iv p9_iv_hs_end      `"ivreg2 y hs (d=r q), endog(d)"'
r19_iv p9_iv_qs_orth     `"ivreg2 y h (d=r qs), orthog(qs)"'
r19_iv p9_hd_rs_qs_end   `"ivreghdfe y hs (d=rs qs), absorb(fe) endog(d)"'
r19_iv p9_part_hs_end    `"ivreg2 y hs (d=r q), partial(hs) endog(d)"'

* --- P1 #10: endog()/orthog() under singular small-cluster G=2 ---
r19_iv p10_repro_orth    `"ivreghdfe y (d=r q z1), absorb(fe) orthog(q) cluster(k)"'
r19_iv p10_repro_end     `"ivreghdfe y (d=r q z1), absorb(fe) endog(d) cluster(k)"'
r19_iv p10_iv_k_orth     `"ivreg2 y (d=r q z1), orthog(q) cluster(k)"'
r19_iv p10_iv_k_end      `"ivreg2 y (d=r q z1), endog(d) cluster(k)"'
r19_iv p10_hd_k_2z_end   `"ivreghdfe y (d=r q), absorb(fe) endog(d) cluster(k)"'
r19_iv p10_hd_k_2z_orth  `"ivreghdfe y (d=r q), absorb(fe) orthog(q) cluster(k)"'
r19_iv p10_iv_p_k_orth   `"ivreg2 y h (d=r q), partial(h) orthog(q) cluster(k)"'
r19_iv p10_hd_g_orth     `"ivreghdfe y (d=r q z1), absorb(fe) orthog(q) cluster(g)"'
r19_iv p10_hd_fe2_orth   `"ivreghdfe y (d=r q z1), absorb(fe) orthog(q) cluster(fe2)"'

* --- P1 #11: i(0/k).g & o(0/k).g maxvar=5000 boundary (nv=12 fixture) ---
clear
set obs 36
gen g = mod(_n,3)
gen h = mod(floor((_n-1)/3),3)
gen k = mod(floor((_n-1)/9),2)
gen fe = ceil(_n/4)
gen r = mod(5*_n,11)
gen q = mod(7*_n,13)
gen d = r+g+cos(_n)
gen y = d+g+2*h+sin(_n)
gen z1 = r+0.3*sin(_n)
gen double hs = 1e-8*h
gen fe2 = mod(_n,6)
gen int extra12 = 1
foreach spec in "i_4977 i(0/4977).g" "i_4978 i(0/4978).g" "i_4998 i(0/4998).g" "i_4999 i(0/4999).g" "i_9999 i(0/9999).g" "i_11000 i(0/11000).g" "o_4978 o(0/4978).g" "o_4999 o(0/4999).g" {
    tokenize `spec'
    local tag `1'
    local term `2'
    capture ivreg2 y (d=r `term')
    tempname op11
    file open `op11' using "__probe.txt", write text append
    file write `op11' "p11_`tag' rc=`=_rc'" _n
    file close `op11'
}
"###;
    run(
        probe_case(r###"gauntlet_w2_ivreg2_review19_p1_fixes"###, probe, &[])
            .with_reference_ssc_packages(["ivreghdfe", "reghdfe", "ftools", "ivreg2", "ranktest"]),
    );
}
