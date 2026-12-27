//! Clean-room synthetic differential parity tests:
//! `meta forestplot` and `meta funnelplot`.
//!
//! - Return codes of the option grammar and of every rejected option combination.
//! - The text Stata 19.5 prints on each graph (table cells, headings, statistics lines, notes,
//!   legend keys, axis titles). A Mata reader of the exported SVG runs in both engines, so the
//!   comparison does not depend on either renderer; axis tick labels are left out.
//! - The numbers Stata plots (the graph's sersets) against the kernel's plotted values.
//! - `r()` of `meta funnelplot` (`meta forestplot` clears `r()` and posts nothing).
//! - `name()`, `saving()`, `nodraw`, `graph export`, `graph combine`.
//! - The method names shared by the `meta` commands (`ivariance`, `pmandel`, abbreviations).

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::sync::{Mutex, MutexGuard};

use rustata_kernel::session::StataSession;
use rustata_stata_test::{
    CapturedObservation, DiffCase, DifferentialEngine, ExecutionMode, GoldenStore,
    LocalStataEngine, NumericCell, live_engine_lock, load_run_golden, run_case_from_env,
    scalar_key, should_update_golden,
};
use serde_json::Value;

static ENGINE_LOCK: Mutex<()> = Mutex::new(());

fn engine_lock() -> Option<MutexGuard<'static, ()>> {
    live_engine_lock(&ENGINE_LOCK)
}

fn run(case: &DiffCase) {
    run_case_from_env(case, &GoldenStore::workspace_default())
        .unwrap_or_else(|e| panic!("wave2c_m20 parity failed for {}: {e:?}", case.case_id));
}

// =============================================================================================
// Data
// =============================================================================================

/// Twelve studies with grouping variables: `grp` (labelled), `two`, `st` (string), `mis` (missing
/// values), `part` (labelled for one of its levels), and `tie` (ties).
const STUDIES: &str = r#"
clear
input double(es se) year tie
-0.89 0.57 1969 1
-1.59 0.44 1954 2
-1.35 0.64 1975 1
-1.44 0.14 1960 3
-0.22 0.23 1981 2
-0.79 0.08 1966 3
-1.62 0.47 1951 1
 0.01 0.06 1972 2
-0.47 0.24 1957 3
-1.37 0.27 1978 1
-0.34 0.11 1963 2
-0.45 0.21 1948 3
end
gen byte grp = 1 + mod(_n, 3)
label define grpl 1 "alpha" 2 "beta" 3 "gamma", replace
label values grp grpl
gen byte two = mod(_n, 2)
label var two "Two groups"
gen str6 st = cond(mod(_n, 4) < 2, "even", "odd")
gen byte mis = cond(_n < 3, ., mod(_n, 2) + 1)
gen byte part = 1 + mod(_n, 2)
label define partl 1 "one", replace
label values part partl
gen double tenth = mod(_n, 2) / 10
gen str8 lab = "Study " + string(_n)
gen n = 30 + 3 * _n
label var year "Publication year"
meta set es se, studylabel(lab) studysize(n)
"#;

const BINARY: &str = r#"
clear
input a b c d g
12 40 8 45 1
5 60 9 52 1
22 33 10 41 2
3 70 6 66 2
15 25 11 30 2
end
label var a "Events"
meta esize a b c d, esize(lnoratio)
"#;

const CONTINUOUS: &str = r#"
clear
input n1 m1 s1 n2 m2 s2
20 1.2 .5 22 1.0 .6
30 1.5 .4 28 1.1 .5
25 0.9 .7 26 1.0 .8
40 1.8 .6 41 1.2 .5
end
meta esize n1 m1 s1 n2 m2 s2
"#;

const CORRELATION: &str = r#"
clear
input r n
.3 40
.5 60
.1 50
.4 80
end
meta esize r n, fisherz
"#;

/// `grab tag [bag]`: the text of the current graph as the string scalar `t_<tag>`, one `|`
/// separated entry per line of text (or per text, sorted, with `bag`). Blanks are removed, entries
/// made of numbers only (axis ticks) are dropped, and `-0.00` reads `0.00`.
const GRAB: &str = r#"
clear all
set more off
set graphics off
mata:
real scalar svg_attr(string scalar tag, string scalar name)
{
    real scalar p
    string scalar rest
    p = strpos(" " + tag, " " + name + "=" + char(34))
    if (p == 0) return(0)
    rest = substr(" " + tag, p + strlen(name) + 3, .)
    return(strtoreal(substr(rest, 1, strpos(rest, char(34)) - 1)))
}
string scalar svg_plain(string scalar raw)
{
    real scalar p
    string scalar t
    t = raw
    while ((p = strpos(t, "<")) > 0) {
        t = substr(t, 1, p - 1) + substr(t, p + strpos(substr(t, p, .), ">"), .)
    }
    t = subinstr(t, "&lt;", "<")
    t = subinstr(t, "&gt;", ">")
    t = subinstr(t, "&quot;", char(34))
    t = subinstr(t, "&#39;", "'")
    t = subinstr(t, "&apos;", "'")
    t = subinstr(t, "&amp;", "&")
    t = subinstr(t, uchar(160), "")
    return(subinstr(subinstr(t, " ", ""), char(9), ""))
}
real scalar svg_number(string scalar t)
{
    real scalar i
    for (i = 1; i <= strlen(t); i++) {
        if (strpos("0123456789./-", substr(t, i, 1)) == 0) return(0)
    }
    return(1)
}
string scalar svg_text(string scalar file, real scalar bag)
{
    string colvector L, T, R
    string scalar s, t, out
    real matrix P
    real colvector o
    real scalar i, p, q, tol, row
    L = cat(file)
    s = ""
    for (i = 1; i <= rows(L); i++) s = s + L[i] + " "
    P = J(0, 2, .)
    T = J(0, 1, "")
    while ((p = strpos(s, "<text ")) > 0) {
        s = substr(s, p + 6, .)
        q = strpos(s, ">")
        p = strpos(s, "</text>")
        t = svg_plain(substr(s, q + 1, p - q - 1))
        if (t != "") {
            P = P \ (svg_attr(substr(s, 1, q - 1), "y"), svg_attr(substr(s, 1, q - 1), "x"))
            T = T \ t
        }
        s = substr(s, p + 7, .)
    }
    if (bag) R = sort(T, 1)
    else {
        // The texts of one line share their baseline; Stata's canvas has the finer unit.
        tol = (max(P[., 1]) > 1500 ? 30 : 2)
        o = order(P, (1, 2))
        P = P[o, .]
        T = T[o]
        row = 1
        q = P[1, 1]
        for (i = 1; i <= rows(P); i++) {
            if (P[i, 1] - q > tol) row = row + 1
            q = P[i, 1]
            P[i, 1] = row
        }
        o = order(P, (1, 2))
        R = J(row, 1, "")
        for (i = 1; i <= rows(o); i++) R[P[o[i], 1]] = R[P[o[i], 1]] + T[o[i]]
    }
    out = ""
    for (i = 1; i <= rows(R); i++) {
        if (!svg_number(R[i])) out = out + (out == "" ? "" : "|") + R[i]
    }
    return(subinstr(out, "=-0.00", "=0.00"))
}
end
program define grab
    args tag bag
    graph export _grab.svg, replace
    mata: st_strscalar("t_`tag'", svg_text("_grab.svg", "`bag'" != ""))
end
"#;

// =============================================================================================
// Return codes
// =============================================================================================

/// `(command tail, return code)`; the codes are what StataNow/SE 19.5 returned.
const FOREST_RC: &[(&str, i32)] = &[
    ("", 0),
    ("_id _esci _plot _weight if two == 1", 0),
    ("[aw=se]", 101),
    // Columns.
    ("_id _foo _plot", 198),
    ("_es _pvalue", 198),
    ("_id _esci _ci _plot", 198),
    ("_id _esci _esci _plot", 4023),
    ("_id _es _es _lb _ub _se _plot", 0),
    ("_id _plot year two, subgroup(grp)", 0),
    ("_id _plot year, subgroup(grp two)", 198),
    ("_id _plot _data", 198),
    // Models and methods.
    (", random(reml)", 0),
    (", random(pm)", 0),
    (", random(he)", 0),
    (", common(iv)", 0),
    (", common(invva)", 198),
    (", common(invvar)", 0),
    (", common(mhaenszel)", 198),
    (", random(iv)", 198),
    (", random(reml dl)", 184),
    (", random common", 184),
    (", fixed common", 184),
    // Analyses.
    (", tau2(.1)", 0),
    (", i2(40)", 0),
    (", tau2(.1) i2(40)", 184),
    (", tau2(-1)", 198),
    (", tau2(foo)", 7),
    (", i2(100)", 198),
    (", tau2(.1) common", 184),
    (", tau2(.1) subgroup(two)", 184),
    (", se(khartung)", 0),
    (", se(kh, truncated)", 0),
    (", se(robust)", 198),
    (", se(kh) tdistribution", 184),
    (", se(kh) fixed", 184),
    (", tdistribution", 0),
    (", tdistribution leaveoneout", 184),
    (", predinterval", 0),
    (", predinterval(90, lcolor(red))", 0),
    (", predinterval common", 198),
    (", predinterval cumulative(year)", 184),
    (", level(90)", 0),
    (", level(9)", 198),
    // Groups and order.
    (", subgroup(grp st)", 0),
    (", subgroup(nosuch)", 111),
    (", subgroup(two) cumulative(year)", 184),
    (", subgroup(two) leaveoneout", 184),
    (", cumulative(year, desc)", 0),
    (", cumulative(year, by(grp))", 0),
    (", cumulative(year two)", 103),
    (", cumulative(st)", 109),
    (", cumulative(year) sort(year)", 198),
    (", cumulative(year) customoverall(-1 -2 0)", 198),
    (", leaveoneout", 0),
    (", leaveoneout sort(year)", 0),
    ("in 1/1, leaveoneout", 2001),
    ("in 1/2, subgroup(mis)", 3300),
    ("if two == 5", 2000),
    (", sort(year, descending)", 0),
    (", sort(-year)", 198),
    // Scales.
    (", eform", 0),
    (", eform(\"Ratio\")", 0),
    (", or", 198),
    (", rr", 198),
    (", transform(tanh)", 0),
    (", transform(\"My label\": exp)", 0),
    (", transform(log)", 198),
    (", transform(exp) eform", 184),
    // Appearance.
    (", nullrefline", 0),
    (", nullrefline(favorsleft(\"L\") favorsright(\"R\"))", 0),
    (", nullrefline(bogus)", 198),
    (", esrefline(lcolor(red))", 0),
    (", crop(-2 .)", 0),
    (", crop(-2)", 122),
    (", crop(-2 0 1)", 123),
    (", crop(a b)", 121),
    (", customoverall(-.5 -.9 -.1, label(\"Mine\"))", 0),
    (", customoverall(-.5 -.1 -.9)", 198),
    (", columnopts(_es, format(%9.3f))", 0),
    (", columnopts(_se, format(%9.3f))", 198),
    (", columnopts(_es, format(foo))", 7),
    (", columnopts(_weight, mask(\"w = %5.1f%%\"))", 0),
    (", columnopts(_weight, mask(\"none\"))", 198),
    (", noohetstats noohomtest noosigtest nooverall", 0),
    (", nogmarkers noomarker nomarkers", 0),
    (", nowmarkers noomarker", 0),
    (", nomarkers nowmarkers", 198),
    (", noohet", 0),
    (", nooh", 198),
    (", nooverall nooverall", 198),
    (", title(a) title(b)", 0),
    (", xlabel(-2(1)1) xscale(range(-3 1)) xtitle(\"ES\")", 0),
    (", ytitle(\"y\")", 198),
    (", legend(off)", 0),
    (", bogus", 198),
    // Column names may be abbreviated or be patterns of variables; `_meta_*` are not among them.
    ("_i _pl _wei _esc", 0),
    ("_id _e _plot", 198),
    ("_id t* _plot", 0),
    ("_id _all _plot", 198),
    (", columnopts(_wei, title(\"W\"))", 0),
    (", columnopts(_lb, title(\"W\"))", 0),
    (", columnopts(_se, title(\"W\"))", 198),
    ("_id _esse _plot", 0),
    ("_id _esse _plot, sebind(brackets)", 0),
    ("_id _esse _plot, sebind(foo)", 198),
    (", correlation", 198),
    (", proportion", 198),
    (", eform eform", 198),
    (", or eform", 184),
    (", eform(\"\") transform(exp)", 0),
    (", from(.)", 0),
    (", iterate(1) random(dl)", 498),
    (", addplot(scatter se es)", 198),
    ("in 1/2, leaveoneout se(kh)", 0),
    ("_meta_id _plot", 198),
];

/// Repeated, empty and mode-dependent options.
const FOREST_OPTION_RC: &[(&str, i32)] = &[
    // An option with and one without an argument are two options, except for models and `eform`.
    ("in 1/3, predinterval(80) predinterval", 0),
    ("in 1/3, predinterval predinterval", 198),
    ("in 1/3, predinterval(80) predinterval(90)", 198),
    (
        "in 1/3, nullrefline(favorsleft(a)) nullrefline nometashow metashow",
        0,
    ),
    ("in 1/3, insidemarker insidemarker(mcolor(red))", 0),
    ("in 1/3, random random(dl)", 184),
    ("in 1/3, common common(iv)", 184),
    ("in 1/3, eform eform(a)", 184),
    ("in 1/3, eform or", 184),
    // An empty argument says nothing.
    ("in 1/3, random() common", 0),
    ("in 1/3, random() random", 0),
    ("in 1/3, random() random()", 198),
    ("in 1/3, eform() eform", 0),
    ("in 1/3, eform() or", 198),
    ("in 1/3, tau2() i2() se() level() from()", 0),
    ("in 1/3, sort() customoverall() name() saving()", 0),
    ("in 1/3, title() xsize() xlabel() scheme()", 0),
    ("in 1/3, tau2() tau2(.1)", 198),
    ("in 1/3, title() title()", 198),
    ("in 1/3, xlabel(0) xlabel()", 0),
    ("in 1/3, xlabel() xlabel(0)", 198),
    // Graph options that may be repeated, and those that may not.
    ("in 1/3, note(a) note(b) xline(0) xline(1)", 0),
    ("in 1/3, xlabel(0) xlabel(1) xtitle(a) xtitle(b)", 0),
    (
        "in 1/3, columnopts(_es, title(a)) columnopts(_es, title(b))",
        0,
    ),
    ("in 1/3, name(a, replace) name(b, replace)", 198),
    ("in 1/3, nodraw nodraw", 198),
    ("in 1/3, legend(off) legend(off)", 198),
    ("in 1/3, xsize(3) xsize(4)", 198),
    ("in 1/3, scheme(s2color) scheme(s1color)", 198),
    ("in 1/3, nohrule nohrule", 198),
    ("in 1/3, cibind(brackets) cibind(none)", 198),
    ("in 1/3, itemopts() itemopts()", 198),
    ("in 1/3, nonotes note(own)", 0),
    ("in 1/3, overallopts(size(small))", 0),
    ("in 1/3, overallopts(junk)", 198),
    ("in 1/3, nono", 198),
    // Numbered text options need their line of the table.
    (", ohetstatstext(a) ohomtesttext(a) osigtesttext(a)", 0),
    (", ghetstats1text(a)", 198),
    (", subgroup(grp) ghetstats1text(a) ghetstats3text(b)", 0),
    (", subgroup(grp) ghetstats1text(a) ghetstats1text(b)", 198),
    (", subgroup(grp) gwhomtest1text(a) gwhomtest1text(b)", 0),
    (", subgroup(grp) ghetstats4text(a)", 198),
    (", subgroup(grp) ghetstats0text(a)", 198),
    (", subgroup(grp) ghetstatstext(a)", 198),
    (", subgroup(grp) gbhomtest1text(a) osigtesttext(b)", 0),
    (", subgroup(grp) gbhomtest2text(a)", 198),
    (", subgroup(grp) gsigtest4text(a)", 198),
    (", subgroup(grp two) gbhomtest1text(a) gbhomtest2text(b)", 0),
    (", subgroup(grp two) gbhomtest3text(a)", 198),
    (", subgroup(grp two) ghetstats1text(a)", 198),
    (", subgroup(grp two) osigtesttext(a)", 198),
    (", cumulative(year) ohetstatstext(a)", 198),
    (", cumulative(year, by(grp)) ghetstats1text(a)", 198),
    (", leaveoneout osigtesttext(a)", 198),
    // Groups by several variables need more groups than one per variable, with room for the
    // custom lines; so do the studies.
    (", subgroup(one)", 0),
    (", subgroup(one two)", 0),
    (", subgroup(one two) nogbhomtests", 0),
    (", subgroup(two one) customoverall(.1 0 .2)", 198),
    (
        ", subgroup(grp two) customoverall(.1 0 .2) customoverall(.1 0 .3)",
        0,
    ),
    (
        ", subgroup(one) customoverall(.1 0 .2) customoverall(.1 0 .3)",
        0,
    ),
    ("in 1/4, subgroup(one two) sort(year)", 198),
    ("in 1/2, customoverall(.1 0 .2)", 0),
    ("in 1/2, customoverall(.1 0 .2) customoverall(.1 0 .3)", 198),
    ("in 1/2, nooverall customoverall(.2 .1 .4)", 0),
    ("in 1/1, nogmarkers nooverall customoverall(.2 .1 .4)", 198),
    // Prediction intervals need a group of two studies.
    ("in 1/2, subgroup(two) predinterval", 198),
    ("in 1/2, subgroup(one) predinterval", 0),
    ("in 1/3, subgroup(two) predinterval", 0),
    ("in 1/1, predinterval", 0),
    // So do adjusted standard errors, if the groups are cumulated.
    ("in 1/2, cumulative(year, by(two)) se(kh)", 3200),
    ("in 1/3, cumulative(year, by(two)) se(kh)", 0),
    ("in 1/1, cumulative(year, by(two)) se(kh)", 3301),
    ("in 1/2, subgroup(two) se(kh)", 0),
    ("in 1/1, subgroup(two) se(kh)", 3200),
];

/// Correlations of one have no sampling variance.
const EXACT_CORRELATIONS: &str = r#"
clear
input r n g h m
.3 40 1 1 .
1 60 1 1 .
-1 50 2 1 .
1 30 2 1 .
1 20 3 1 .
.4 20 4 1 .
.4 20 4 1 .
end
gen i = _n
quietly meta esize r n, correlation
"#;

/// Markers need a study with a weight, and an exact study among others has no estimate.
const FOREST_EXACT_RC: &[(&str, i32)] = &[
    ("in 2/2", 198),
    ("in 2/2, nodraw", 0),
    ("in 2/2, nowmarkers", 0),
    ("in 2/2, tau2(.1)", 198),
    ("in 2/2, nooverall", 198),
    ("in 2/2, subgroup(g h)", 198),
    ("in 2/2, cumulative(n)", 0),
    ("_id _es in 2/2", 0),
    ("_id _es in 2/2, common", 0),
    ("_plot in 2/2", 198),
    ("in 2/3", 0),
    ("in 2/3, common", 198),
    ("in 2/3, random(dl)", 198),
    ("_id in 2/3, common", 0),
    ("in 2/3, i2(40) predinterval", 0),
    ("in 2/3, tau2(0)", 0),
    ("in 2/3, subgroup(g)", 430),
    ("in 2/3, subgroup(g) iterate(1)", 430),
    ("in 2/3, subgroup(g) random(he)", 0),
    ("in 2/3, subgroup(h)", 0),
    ("in 2/3, subgroup(g h) common", 0),
    ("in 2/3, subgroup(g h) customoverall(.1 0 .2)", 198),
    ("in 4/5", 430),
    ("in 4/5, nodraw", 430),
    ("in 4/5, iterate(100)", 430),
    ("in 4/5, iterate(1)", 198),
    ("in 4/5, tau2(.1)", 198),
    ("_id in 4/5, tau2(.1)", 0),
    ("in 4/5, subgroup(h)", 430),
    ("in 4/5, subgroup(h) common", 198),
    ("in 4/5, subgroup(g h) common", 0),
    ("in 4/5, subgroup(g h)", 430),
    ("in 4/6, subgroup(g) common", 0),
    ("in 4/6, subgroup(h)", 0),
    (", subgroup(g)", 430),
    (", subgroup(g) random(sj)", 0),
    (", cumulative(i)", 0),
    (", leaveoneout", 0),
];

const FUNNEL_RC: &[(&str, i32)] = &[
    ("", 0),
    ("es if two == 1", 0),
    ("[aw=se]", 101),
    ("if two == 5", 0),
    ("if two == 5, by(two)", 198),
    (", random", 0),
    (", random(dlaird)", 0),
    (", common(mhaenszel)", 198),
    (", random common", 184),
    (", metric(se)", 0),
    (", metric(invse)", 0),
    (", metric(var)", 0),
    (", metric(invvar)", 0),
    (", metric(n)", 0),
    (", metric(invn)", 0),
    (", metric(foo)", 198),
    (", metric(n) level(90)", 198),
    (", contours(1 5 10)", 0),
    (", contours(5 10, lower)", 0),
    (", contours(5 10, lines)", 0),
    (", contours(5 10, lower upper)", 198),
    (", contours(0 5)", 198),
    (", contours(2.5)", 198),
    (", contours(50)", 198),
    (", contours(1 2 3 4 5 6 7 8 9)", 198),
    (", contours(5) level(90)", 198),
    (", level(90)", 0),
    (", level(100)", 198),
    (", n(50)", 0),
    (", n(0)", 198),
    (", by(two)", 0),
    (", by(two, total cols(1))", 0),
    (", by(two mis, missing)", 0),
    (", by(nosuch)", 111),
    (", esopts(lcolor(red)) ciopts(lpattern(dash))", 0),
    (", esopts(bogus)", 198),
    (", msymbol(Dh) mcolor(green)", 0),
    (", addplot(scatteri 0.5 0)", 0),
    (", addplot(scatter se es)", 0),
    (", addplot(scatter nosuch es)", 111),
    (", legend(order(1 2) cols(2))", 0),
    (", title(\"T\") xlabel(-2(1)1) ylabel(0(.2).8)", 0),
    (", yline(.2) xline(0)", 0),
    (", subgroup(two)", 198),
    (", bogus", 198),
    ("es se", 0),
    ("es se n", 103),
    ("st", 109),
    ("nosuch", 111),
    (", by(none)", 198),
    (", by(none, missing)", 0),
    (", by(, total)", 198),
    (", by()", 0),
    (", by(two, foo)", 198),
    (", metric(n) contours(5)", 198),
    (", metric(invn) contours(5)", 198),
    (", addplot((scatter se es) (line se es, sort))", 0),
    (", addplot((scatter se es), title(\"x\"))", 0),
    (", addplot(scatter se es, name(zz) nodraw)", 0),
    (", addplot((scatter se es, bogus))", 198),
    (", addplot((scatter nosuch es) (line se es))", 111),
    (", addplot((scatter se es), bogus)", 198),
    (", addplot()", 0),
    (", addplot(histogram se)", 0),
];

/// Repeated and empty options, and the suboptions of `by()`.
const FUNNEL_OPTION_RC: &[(&str, i32)] = &[
    (", random random(dl)", 184),
    (", random random", 198),
    (", random() common", 0),
    (", metric() contours() level() n() by() legend()", 0),
    (", ciopts() esopts() addplot() msize() ylabel() scheme()", 0),
    (", level() level(90)", 198),
    (", metric() metric(var)", 198),
    (", contours(1 5) contours(1 5)", 198),
    (", ciopts(lcolor(red)) ciopts(lcolor(blue))", 198),
    (", addplot(scatter es se) addplot(scatter es se)", 198),
    (", metashow metashow", 198),
    (", nometashow metashow", 198),
    (", nolog nolog", 198),
    (", title(a) title(b) legend(off) legend(on)", 0),
    (", ylabel(0) ylabel(1) yscale(reverse) yscale(reverse)", 0),
    (", msize(1) msize(2) jitter(1) jitter(1)", 0),
    (", name(a, replace) name(b, replace)", 198),
    (", aspectratio(1) aspectratio(2)", 198),
    (", text(0 0 a) text(0 0 b)", 198),
    (", xaxis(1) xaxis(1)", 198),
    (", fxsize(30) fxsize(40)", 198),
    // `by()`: suboptions and their shortest names.
    (", by(grp, tot miss comp c(1) hol(1) im(0) leg(off))", 0),
    (", by(grp, ixax iyax ixt iyt ixl iyl edge)", 0),
    (", by(grp, ixtic iytic)", 0),
    (", by(grp, noixa noiya noixt noiyt noixl noiyl noedge)", 0),
    (", by(grp, resc)", 0),
    (", by(grp, noresc noxresc noyresc norescale)", 0),
    (", by(grp, isc(1))", 198),
    (", by(grp, sc(1))", 198),
    (", by(grp, sty(compact))", 198),
    (", by(grp, iscale(1) scale(1) style(compact) colfirst)", 0),
    (", by(grp, at(1))", 198),
    (", by(grp, scheme(s2color))", 198),
    (", by(grp, name(a, replace))", 198),
    (", by(grp, nodraw)", 198),
    (", by(grp, xtitle(a))", 198),
    (", by(grp, ylabel(0))", 198),
    (", by(grp, compact compact)", 198),
    (", by(grp, compact nocompact)", 198),
    (", by(grp, colfirst nocolfirst)", 198),
    (", by(grp, xrescale noxrescale)", 0),
    (", by(grp, edgelabel noedgelabel)", 0),
    (", by(grp, title(a) title(b) note(a) note(b))", 0),
    (", by(grp, title())", 198),
    (", by(grp, note() note(a))", 198),
    (", by(grp, cols() legend())", 0),
    (", by(, compact)", 198),
    // A second `by()` adds to the first.
    (", by(two) by(grp)", 0),
    (", by() by(grp)", 0),
    (", by(grp) by(, total)", 0),
    (", by(, total) by(grp)", 198),
    (", by(grp, title(a)) by(grp, title(b))", 0),
    (", by(grp, compact) by(two, compact)", 198),
    (", by(grp, xrescale yrescale) by(grp, yrescale)", 198),
];

/// Metrics that divide by the standard error need one that is not zero in each panel.
const FUNNEL_EXACT_RC: &[(&str, i32)] = &[
    ("in 2/2", 0),
    ("in 2/2, metric(invse)", 0),
    ("in 2/2, by(h) metric(invse)", 7),
    ("in 2/2, by(g)", 0),
    ("in 2/2, by(m, missing) metric(invse)", 7),
    ("in 4/5, by(g, total) metric(invvar)", 7),
    ("in 4/5, by(h) metric(n)", 0),
    ("in 4/6, by(g) metric(invse)", 0),
    ("in 1/2, by(h) metric(invvar)", 0),
    (", by(g, total) metric(invse)", 0),
];

/// Variables only the return-code tables use, made from whatever the data has.
const RC_EXTRAS: &str = "\
capture gen byte none = .
capture gen half = n1 + .5
capture gen half = a + .5
capture gen half = n + .5
capture gen neg = -a
capture gen one = 1
capture gen big = 2 * r + .7
capture replace b = 0 in 1
";

const OTHER_RC: &[RcTable] = &[
    ("summarize", STUDIES, SUMMARIZE_RC),
    ("summarize", EXACT_CORRELATIONS, SUMMARIZE_EXACT_RC),
    ("trimfill", STUDIES, TRIMFILL_RC),
    ("update", STUDIES, UPDATE_RC),
    ("query", STUDIES, QUERY_RC),
    ("set", STUDIES, SET_RC),
    ("esize", BINARY, ESIZE_BINARY_RC),
    ("esize", CORRELATION, ESIZE_CORRELATION_RC),
    ("esize", CONTINUOUS, ESIZE_CONTINUOUS_RC),
];

const SUMMARIZE_RC: &[(&str, i32)] = &[
    (", eform(\"Ratio\")", 0),
    (", or", 198),
    (", transform(foo)", 198),
    (", transform(exp) eform", 184),
    (", eform eform", 198),
    (", correlation", 198),
    (", cumulative(st)", 109),
    (", cumulative(two) subgroup(grp)", 184),
    (", leaveoneout subgroup(grp)", 184),
    (", se(kh, truncated)", 0),
    (", se(kh, trunc)", 0),
    (", se(robust)", 198),
    (", level(5)", 198),
    (", bogus", 198),
    ("if two == 5", 2000),
    ("es", 101),
    (", common se(kh)", 184),
    (", se()", 0),
    ("in 1/1, leaveoneout", 2001),
    ("in 1/1, se(kh) subgroup(grp)", 3200),
    ("in 1/1, se(kh) cumulative(two)", 3301),
    // Option names are case sensitive, with their own shortest abbreviations.
    (", rand(dl)", 198),
    (", nostud", 0),
    (", nostu", 198),
    (", leaveone", 0),
    (", leaveon", 198),
    (", LEVEL(90)", 198),
    // Empty and repeated options.
    (", random() common", 0),
    (", eform() eform", 0),
    (", tau2() level() se() iterate() from() subgroup()", 0),
    (", cumulative() transform() predinterval()", 0),
    (", eform eform(a)", 184),
    (", random random(dl)", 184),
    (", nometashow nometashow", 0),
    (", nometashow metashow", 198),
    // Adjusted standard errors need two studies, in one of the groups if those are cumulated.
    ("in 1/2, cumulative(year, by(two)) se(kh)", 3200),
    ("in 1/3, cumulative(year, by(two)) se(kh)", 0),
    ("in 1/2, subgroup(two) se(kh)", 0),
    // Without a value: of the order, or of the group.
    ("in 1/2, cumulative(mis)", 2000),
    ("in 1/2, subgroup(mis)", 3300),
    ("in 1/2, cumulative(year, by(mis))", 3300),
];

const SUMMARIZE_EXACT_RC: &[(&str, i32)] = &[
    ("in 2/2", 0),
    ("in 2/2, subgroup(h)", 0),
    ("in 2/3", 0),
    ("in 2/3, subgroup(g)", 430),
    ("in 2/3, subgroup(g) iterate(1)", 430),
    ("in 2/3, subgroup(g) random(dl)", 0),
    ("in 4/5", 430),
    ("in 4/5, iterate(1)", 0),
    ("in 4/5, iterate(100)", 430),
    ("in 4/5, subgroup(h) iterate(1)", 0),
    ("in 4/6", 0),
];

const TRIMFILL_RC: &[(&str, i32)] = &[
    (", left", 0),
    (", left right", 198),
    (", side(left)", 198),
    (", estimator(run)", 0),
    (", estimator(linear)", 0),
    (", estimator(quad)", 430),
    (", estimator(foo)", 198),
    (", itermethod(dl) poolmethod(ml)", 0),
    (", random(dl) itermethod(ml)", 184),
    (", random common", 184),
    (", poolmethod(mhaenszel)", 198),
    (", iterate(0)", 0),
    (", iterate(1)", 0),
    (", iterate(-1)", 198),
    (", iterate(2.5)", 198),
    (", level(5)", 198),
    (", eform(\"Q\")", 0),
    (", or", 198),
    (", eform or", 184),
    (", transform(exp)", 198),
    (", funnel", 0),
    (", funnel()", 0),
    (", funnel(contours(1 5 10))", 0),
    (", funnel(metric(n))", 198),
    (", funnel(metric(invse))", 0),
    (", funnel(by(two))", 198),
    (", funnel(random)", 198),
    (", funnel(level(90))", 0),
    (", funnel(name(tfz, replace))", 0),
    (", funnel(bogus)", 198),
    (", funnel funnel", 198),
    (", funnel() funnel", 0),
    (", funnel funnel(metric(var))", 184),
    (", funnel(by())", 0),
    (", funnel(metashow)", 198),
    (", funnel(scheme(s2color) scheme(s2color))", 198),
    (", random() eform() level() estimator()", 0),
    (", random random(dl)", 184),
    (", common()", 198),
    (", eform eform(a)", 184),
    (", nometashow metashow", 198),
    (", title(\"T\")", 198),
    (", bogus", 198),
    ("year", 101),
    ("if two == 5", 0),
    ("in 1/2", 0),
];

const UPDATE_RC: &[(&str, i32)] = &[
    (", level(90)", 0),
    (", level(5)", 198),
    (", eslabel(\"A b\")", 0),
    (", studylabel(st)", 0),
    (", studylabel(nosuch)", 111),
    (", studylabel()", 0),
    (", studysize(year)", 0),
    (", random(dl)", 0),
    (", random common", 184),
    (", common(mh)", 198),
    (", esize(lnoratio)", 198),
    (", zerocells(none)", 198),
    (", foo", 198),
    ("", 0),
    ("es", 101),
    ("if es > 0", 101),
];

const QUERY_RC: &[(&str, i32)] = &[
    ("", 0),
    (", short", 0),
    (", foo", 198),
    ("es", 101),
    ("if es > 0", 101),
];

const SET_RC: &[(&str, i32)] = &[
    ("es", 102),
    ("es se n", 459),
    ("es se, studysize(n)", 0),
    ("es se, studysize(tenth)", 9),
    ("es se, studysize(st)", 109),
    ("es se, studysize(nosuch)", 111),
    ("es se, studylabel(nosuch)", 111),
    ("es se, level(5)", 198),
    ("es se, random common", 184),
    ("es se, eslabel()", 0),
    ("es se, nometashow", 0),
    ("es se, foo", 198),
    ("es se if two == 5", 0),
    ("es year se", 459),
    ("es se, fixed(iv)", 198),
    ("es se, nometashow metashow", 198),
    ("es se, studysize(n two)", 103),
    ("es se, studyla(st)", 198),
    ("es se, studysiz(n)", 198),
    ("es se, civarle(90)", 198),
    ("es se, civartolerance()", 198),
];

const ESIZE_BINARY_RC: &[(&str, i32)] = &[
    ("a b c d", 0),
    ("a b c", 459),
    ("half b c d", 0),
    ("neg b c d", 459),
    ("a b c d, zerocells(none)", 0),
    ("a b c d, zerocells(.3, all)", 0),
    ("a b c d, zerocells(.3, allif0)", 0),
    ("a b c d, zerocells(-1)", 9),
    ("a b c d, zerocells(.3, foo)", 198),
    ("a b c d, zerocells(tacc)", 0),
    ("a b c d, zerocells(tacc) esize(lnrratio)", 198),
    ("a b c d, zerocells(.3) esize(rdiff)", 0),
    ("a b c d, esize(foo)", 184),
    ("a b c d, common(mh) esize(lnorpeto)", 184),
    ("a b c d, foo", 198),
    ("", 100),
    ("a", 102),
    ("a b c d g", 459),
    ("a b c nosuch, foo", 111),
    ("a b c d, esize(rd)", 0),
    ("a b c d, esize(lnorp)", 184),
    ("a b c d, esize(foo, bar)", 198),
    ("a b c d, esize(mdiff, unequal)", 184),
    ("a b c d, fisherz", 184),
    ("a b c d, studylabel(nosuch) esize(foo)", 111),
    ("a b c d, es(rd)", 0),
    ("a b c d, zerocel(none)", 198),
    ("a b c d, studysize(a)", 198),
];

const ESIZE_CORRELATION_RC: &[(&str, i32)] = &[
    ("r n, fisherz", 0),
    ("r n, correlation", 0),
    ("r half, fisherz", 459),
    ("r one, correlation", 459),
    ("big n, fisherz", 459),
    ("r n, fisherz correlation", 198),
    ("r n, zerocells(none) fisherz", 184),
    ("r n, esize(corr)", 0),
    ("r n, esize(fisher)", 184),
    ("r n, correlation zerocells()", 0),
];

const ESIZE_CONTINUOUS_RC: &[(&str, i32)] = &[
    ("n1 m1 s1 n2 m2 s2", 0),
    ("half m1 s1 n2 m2 s2", 459),
    ("n1 m1 m1 n2 m2 half", 0),
    ("n1 m1 s1 n2 m2 s2, esize(mdiff, unequal)", 0),
    ("n1 m1 s1 n2 m2 s2, esize(glassdelta2)", 0),
    ("n1 m1 s1 n2 m2 s2, esize(lnoratio)", 184),
    ("n1 m1 s1 n2 m2 s2, esize(hed, ex holkinse)", 0),
    ("n1 m1 s1 n2 m2 s2, esize(hed, holk)", 198),
    ("n1 m1 s1 n2 m2 s2, esize(md, une)", 0),
    ("n1 m1 s1 n2 m2 s2, esize(cohend, exact)", 198),
    ("n1 m1 s1 n2 m2 s2, esize(gla)", 0),
    ("n1 m1 s1 n2 m2 s2, zerocells(foo)", 184),
    ("n1 m1 s1 n2 m2 s2 s1", 103),
];

/// `(subcommand, data, table)`.
type RcTable = (&'static str, &'static str, &'static [(&'static str, i32)]);

/// One matrix of return codes per table, checked against Stata and against the table itself.
/// `more` runs last and leaves its codes in the scalars `names`.
fn return_codes(id: &str, tables: &[RcTable], more: &str, names: &[&str]) {
    let _guard = engine_lock();
    let mut script = String::from(GRAB);
    let mut matrices = Vec::new();
    let mut scalars = Vec::new();
    for (t, (sub, data, table)) in tables.iter().enumerate() {
        writeln!(
            script,
            "{data}{RC_EXTRAS}\nmatrix RC{t} = J({}, 2, .)",
            table.len()
        )
        .unwrap();
        for (i, (tail, rc)) in table.iter().enumerate() {
            let k = i + 1;
            writeln!(
                script,
                "capture noisily meta {sub} {tail}\nmatrix RC{t}[{k}, 1] = _rc\n\
                 matrix RC{t}[{k}, 2] = {rc}"
            )
            .unwrap();
        }
        writeln!(
            script,
            "mata: st_numscalar(\"bad{t}\", sum(st_matrix(\"RC{t}\")[., 1] :!= \
             st_matrix(\"RC{t}\")[., 2]))"
        )
        .unwrap();
        matrices.push(format!("RC{t}"));
        scalars.push(scalar_key::scalar(&format!("bad{t}")));
    }
    script.push_str(more);
    scalars.extend(names.iter().copied().map(scalar_key::scalar));
    let case = DiffCase::new(id, script)
        .require_scalars(scalars)
        .require_matrices(matrices);
    run(&case);
}

#[test]
fn wave2c_m20_meta_forestplot_return_codes_parity() {
    // `corr` without a label needs a correlation or a generic effect size.
    let more = format!(
        "clear\nset obs 3\ngen x = _n\ncapture meta forestplot\nscalar unset_f = _rc\n{BINARY}\
         capture meta forestplot, transform(corr)\nscalar corr_or = _rc\n\
         capture meta forestplot, transform(\"r\": corr)\nscalar corr_named = _rc\n"
    );
    return_codes(
        "wave2c_m20_meta_forestplot_return_codes",
        &[("forestplot", STUDIES, FOREST_RC)],
        &more,
        &["unset_f", "corr_or", "corr_named"],
    );
}

// Good test, 2026-12-22: an option-parser refactor made funnelplot reject a title() inside
// addplot() with r(198), where Stata accepts it.
#[test]
fn wave2c_m20_meta_funnelplot_return_codes_parity() {
    return_codes(
        "wave2c_m20_meta_funnelplot_return_codes",
        &[("funnelplot", STUDIES, FUNNEL_RC)],
        "clear\nset obs 3\ngen x = _n\ncapture meta funnelplot\nscalar unset_u = _rc\n",
        &["unset_u"],
    );
}

#[test]
fn wave2c_m20_meta_forestplot_option_rules_parity() {
    return_codes(
        "wave2c_m20_meta_forestplot_option_rules",
        &[("forestplot", STUDIES, FOREST_OPTION_RC)],
        "",
        &[],
    );
}

#[test]
fn wave2c_m20_meta_funnelplot_option_rules_parity() {
    return_codes(
        "wave2c_m20_meta_funnelplot_option_rules",
        &[("funnelplot", STUDIES, FUNNEL_OPTION_RC)],
        "",
        &[],
    );
}

#[test]
fn wave2c_m20_meta_plot_exact_studies_parity() {
    return_codes(
        "wave2c_m20_meta_plot_exact_studies",
        &[
            ("forestplot", EXACT_CORRELATIONS, FOREST_EXACT_RC),
            ("funnelplot", EXACT_CORRELATIONS, FUNNEL_EXACT_RC),
        ],
        "",
        &[],
    );
}

#[test]
fn wave2c_m20_meta_return_codes_parity() {
    return_codes("wave2c_m20_meta_return_codes", OTHER_RC, "", &[]);
}

// =============================================================================================
// Text of the graphs
// =============================================================================================

type TextCase = (&'static str, &'static str, &'static str);

const FOREST_TEXT: &[TextCase] = &[
    ("std", STUDIES, "meta forestplot"),
    // The weights are those of the converged estimate.
    ("iter", "", "meta forestplot, iterate(1) from(5)"),
    (
        "opts",
        "",
        "meta forestplot _id year _es _ci _se _plot _weight, sort(year, desc) se(kh) \
         predinterval(90) level(90) nullrefline \
         title(\"Main\") note(\"My note\") customoverall(-.5 -.9 -.1, label(\"Mine\"))",
    ),
    (
        // Stata writes these labels beside the last statistics line, the kernel below it.
        "favors",
        "",
        "meta forestplot, nullrefline(favorsleft(\"Less\") favorsright(\"More\")) noohetstats \
         noohomtest noosigtest",
    ),
    (
        "digits",
        "",
        "meta forestplot _id _esci _se _plot, common columnopts(_es _lb _ub _se, format(%14.10f))",
    ),
    (
        "coltext",
        "",
        "meta forestplot, columnopts(_weight, supertitle(\"top\") title(\"share\") \
         mask(\"%5.1f%%\")) columnopts(_id, title(\"Trial\")) cibind(parentheses) \
         ohetstatstext(\"my het\") noohomtest",
    ),
    ("bygrp", "", "meta forestplot, subgroup(grp) predinterval"),
    (
        "bypart",
        "",
        "meta forestplot, subgroup(part) random(dl) gsigtest1text(\"first\") nogwhomtests",
    ),
    ("bymis", "", "meta forestplot, subgroup(mis) fixed"),
    (
        "bylev",
        "",
        "meta forestplot, subgroup(grp st tenth) nullrefline",
    ),
    ("cum", "", "meta forestplot, cumulative(year) random(sj)"),
    (
        "cumby",
        "",
        "meta forestplot, cumulative(tie, desc by(grp)) eform",
    ),
    ("loo", "", "meta forestplot, leaveoneout random(hs)"),
    ("tau2", "", "meta forestplot, tau2(.2) tdistribution"),
    ("i2", "", "meta forestplot, i2(60) se(kh, trunc)"),
    (
        "tanh",
        "",
        "meta forestplot _id _esci _se _plot, transform(tanh)",
    ),
    (
        "logit",
        "",
        "meta forestplot _id _esci _se _plot, transform(invlogit) subgroup(two)",
    ),
    (
        "eff",
        "",
        "meta forestplot _id _esci _se _plot, transform(efficacy)",
    ),
    ("lab", "", "meta forestplot, transform(\"My ratio\": exp)"),
    ("one", "", "meta forestplot in 1/1, tdistribution"),
    ("bin", BINARY, "meta forestplot"),
    ("binmh", "", "meta forestplot, common or subgroup(g)"),
    (
        "binfix",
        "",
        "meta forestplot _id _data2 a _es _plot, fixed(iv)",
    ),
    ("cont", CONTINUOUS, "meta forestplot"),
    (
        "contd",
        "",
        "meta forestplot _id _data1 _mean2 _plot _esci, random(eb)",
    ),
    ("corr", CORRELATION, "meta forestplot, transform(corr)"),
    // Headings of a declared `eslabel()`, and of log ratios under `transform(exp)`.
    (
        "ownlab",
        "meta esize r n, correlation eslabel(\"Rho\")",
        "meta forestplot",
    ),
    (
        "ownexp",
        "gen es1 = _meta_es\ngen se1 = _meta_se\nmeta set es1 se1, eslabel(\"Log HR\")",
        "meta forestplot, eform",
    ),
    ("noexp", "", "meta forestplot, eform(\"\")"),
    ("binexp", BINARY, "meta forestplot, transform(exp)"),
    (
        "binown",
        "meta update, eslabel(\"Mine\")",
        "meta forestplot, or",
    ),
    ("comma", "", "meta forestplot, eform(\"OR\", adjusted)"),
    // Rows follow `_meta_id` whatever the order of the data.
    (
        "order",
        "clear\ninput double(es se) x str3 s\n.1 .2 3 a\n.4 .3 1 b\n.9 .2 2 c\n.5 .1 2 a\nend\n\
         meta set es se, studylabel(s)\nsort x",
        "meta forestplot",
    ),
    ("ties", "", "meta forestplot, cumulative(x)"),
    ("sorted", "", "meta forestplot, sort(x)"),
    ("bygr", "", "meta forestplot, subgroup(x)"),
    ("lootwo", "", "meta forestplot in 1/2, leaveoneout se(kh)"),
    (
        "abbrev",
        "",
        "meta forestplot _i x _pl _ess _wei, sebind(brackets)",
    ),
    (
        "group",
        "",
        "meta forestplot _id _plot _esse, subgroup(x) sebind(none)",
    ),
    ("rho", CORRELATION, "meta forestplot, correlation"),
    // Studies without a sampling variance.
    ("zero", ZERO_SE, "meta forestplot, random(dl)"),
    ("zcom", "", "meta forestplot, common(iv)"),
    ("zmh", "", "meta forestplot, common"),
    ("zgrp", "", "meta forestplot, subgroup(g) random(sj)"),
    ("zcum", "", "meta forestplot, cumulative(a) random(sj)"),
    // Exact studies that differ have an estimate, unless `tau2` is zero or `i2()` asks for it.
    ("exact", EXACT, "meta forestplot in 1/3, random(reml)"),
    ("etau", "", "meta forestplot in 1/3, tau2(.1)"),
    ("ezero", "", "meta forestplot in 1/3, tau2(0)"),
    ("ei2", "", "meta forestplot in 1/3, i2(50)"),
    ("egrp", "", "meta forestplot, subgroup(g) random(sj)"),
    // The intervals of single correlations stay within one, those of pooled ones do not.
    (
        "clip",
        "clear\ninput r n\n.9 6\n-.95 4\n.2 10\n.99 3\nend\nquietly meta esize r n, correlation",
        "meta forestplot",
    ),
    ("clipin", "", "meta forestplot in 4/4"),
    (
        "own",
        STUDIES,
        "meta forestplot, subgroup(grp) ghetstats2text(aa) gwhomtest1text(bb) \
         gwhomtest1text(ee) gbhomtest1text(cc) gsigtest3text(dd)",
    ),
    (
        "multi",
        "",
        "meta forestplot, subgroup(grp two) customoverall(.1 0 .2) \
         customoverall(.1 0 .3, label(\"Mine\")) gbhomtest2text(bb)",
    ),
    (
        "const",
        "generate byte one = 1",
        "meta forestplot in 1/5, subgroup(one two)",
    ),
    ("ctwo", EXACT_CORRELATIONS, "meta forestplot in 2/3"),
    ("ci2", "", "meta forestplot in 2/3, i2(40) predinterval"),
    ("cgrp", "", "meta forestplot in 2/3, subgroup(g h) common"),
    ("csub", "", "meta forestplot, subgroup(g) random(sj)"),
];

/// Text and `r()` of a list of plots: `t_<tag>` and `ret_<tag>`.
fn text_script(cases: &[TextCase], bag: &str) -> (String, Vec<String>) {
    let mut script = String::from(GRAB);
    let mut names = Vec::new();
    for (tag, data, command) in cases {
        writeln!(
            script,
            "{data}\n{command}\nlocal rs : r(scalars)\nlocal rm : r(macros)\n\
             scalar ret_{tag} = \"`rs'/`rm'\"\ngrab {tag} {bag}"
        )
        .unwrap();
        names.push(scalar_key::scalar(&format!("t_{tag}")));
        names.push(scalar_key::scalar(&format!("ret_{tag}")));
    }
    (script, names)
}

#[test]
fn wave2c_m20_meta_forestplot_text_parity() {
    let _guard = engine_lock();
    let (script, names) = text_script(FOREST_TEXT, "");
    run(&DiffCase::new("wave2c_m20_meta_forestplot_text", script).require_scalars(names));
}

const FUNNEL_TEXT: &[TextCase] = &[
    ("std", STUDIES, "meta funnelplot"),
    (
        "rand",
        "",
        "meta funnelplot if two == 1, random(sj) level(90)",
    ),
    ("con", "", "meta funnelplot, contours(10 1 5)"),
    (
        "line",
        "",
        "meta funnelplot, contours(5 10, lines upper) metric(invse)",
    ),
    ("size", "", "meta funnelplot, metric(n)"),
    ("invn", "", "meta funnelplot, metric(invn) random(he)"),
    ("var", "", "meta funnelplot, metric(var) fixed"),
    (
        "invv",
        "",
        "meta funnelplot, metric(invvar) title(\"T\") xtitle(\"X\")",
    ),
    ("by", "", "meta funnelplot, by(two, total) contours(5)"),
    (
        "bymis",
        "",
        "meta funnelplot, by(two mis st, missing) legend(off) title(\"each\")",
    ),
    (
        "bylab",
        "",
        "meta funnelplot, by(grp, note(\"own note\") title(\"all\")) subtitle(\"sub\")",
    ),
    (
        "leg",
        "",
        "meta funnelplot, legend(order(2 1) label(1 \"band\")) addplot(scatter se es)",
    ),
    ("none", "", "meta funnelplot if two == 5"),
    ("bin", BINARY, "meta funnelplot, common"),
    ("biniv", "", "meta funnelplot, common(iv)"),
    ("cont", CONTINUOUS, "meta funnelplot, random(dl)"),
    ("corr", CORRELATION, "meta funnelplot, by(n)"),
    ("zero", ZERO_SE, "meta funnelplot, random(dl)"),
    // No convergence leaves the plot without an estimate.
    ("znone", "", "meta funnelplot if a == 0, random(reml)"),
    ("zinv", "", "meta funnelplot, metric(invse) by(g, total)"),
    ("bytot", STUDIES, "meta funnelplot, by(mis, total)"),
    (
        "bynon",
        "gen byte none = .",
        "meta funnelplot, by(none, missing)",
    ),
    (
        "added",
        "",
        "meta funnelplot, addplot((scatter se es, name(zz)) (line se es, sort title(\"L\")))",
    ),
    (
        "bars",
        "",
        "meta funnelplot, addplot(scatter se es || line se es, legend(off))",
    ),
    // Studies without an effect size keep their standard errors.
    (
        "part",
        "replace es = . in 1/4\nquietly meta set es se",
        "meta funnelplot, by(grp) by(two, total note(\"own\"))",
    ),
    ("partr", "", "meta funnelplot, random(dl)"),
    (
        "one",
        "clear\ninput r n\n.3 40\n-1 55\n1 60\n.99 5\nend\nquietly meta esize r n, fisherz",
        "meta funnelplot, metric(invse)",
    ),
    ("exact", EXACT_CORRELATIONS, "meta funnelplot, by(g, total)"),
    ("exinv", "", "meta funnelplot in 4/6, metric(invvar)"),
];

const FUNNEL_SCALARS: [&str; 5] = ["theta", "xmin", "xmax", "ymin", "ymax"];

// Good test, 2026-12-22: an option-parser refactor dropped title options inside addplot(), so the
// funnel plot showed the default title instead of the user's.
#[test]
fn wave2c_m20_meta_funnelplot_text_and_returns_parity() {
    let _guard = engine_lock();
    let mut script = String::from(GRAB);
    let mut names = Vec::new();
    let mut push = |name: String| names.push(scalar_key::scalar(&name));
    for (tag, data, command) in FUNNEL_TEXT {
        writeln!(script, "{data}\n{command}").unwrap();
        for stat in FUNNEL_SCALARS {
            // The empty sample has no estimate and no largest metric.
            if *tag == "none" && ["theta", "ymax"].contains(&stat) {
                writeln!(script, "scalar {stat}_{tag} = missing(r({stat}))").unwrap();
            } else {
                writeln!(script, "scalar {stat}_{tag} = r({stat})").unwrap();
            }
            push(format!("{stat}_{tag}"));
        }
        writeln!(
            script,
            "scalar mac_{tag} = \"`r(model)' `r(method)' `r(metric)' [`r(contours)']\"\n\
             grab {tag} bag"
        )
        .unwrap();
        push(format!("mac_{tag}"));
        push(format!("t_{tag}"));
    }
    run(&DiffCase::new("wave2c_m20_meta_funnelplot_text", script).require_scalars(names));
}

// =============================================================================================
// Plotted values
// =============================================================================================

/// `dumpss tag`: the numeric variables of each serset of the graph as `<tag>_s0`, `<tag>_s1`, ...
/// Missing values read `-999`.
const DUMPSS: &str = r#"
capture program drop dumpss
program define dumpss
    args tag
    forvalues k = 0/12 {
        capture serset set `k'
        if _rc continue
        preserve
        serset use, clear
        capture keep _meta_es_plot _meta_larrow _meta_lspike _meta_uarrow _meta_uspike _meta_se _meta_weight
        foreach v of varlist _all {
            replace `v' = -999 if missing(`v')
        }
        mkmat _all, matrix(`tag'_s`k')
        local names
        forvalues j = 1/`=colsof(`tag'_s`k')' {
            local names `names' c`j'
        }
        matrix colnames `tag'_s`k' = `names'
        restore
    }
end
"#;

/// `(tag, data, command, sersets)`; no data continues with the last.
const SERSET_CASES: &[(&str, &str, &str, usize)] = &[
    ("f1", "", "meta forestplot", 1),
    (
        "f2",
        "",
        "meta forestplot, sort(year) predinterval se(kh)",
        2,
    ),
    (
        "f3",
        "",
        "meta forestplot, subgroup(grp) predinterval(90)",
        5,
    ),
    ("f4", "", "meta forestplot, crop(-1.5 -.2)", 1),
    ("f5", "", "meta forestplot, transform(tanh) crop(-.9 .)", 1),
    ("f6", "", "meta forestplot, transform(efficacy)", 1),
    ("f7", "", "meta forestplot, cumulative(year)", 1),
    ("f8", "", "meta forestplot, leaveoneout common", 1),
    ("u1", "", "meta funnelplot", 3),
    ("u2", "", "meta funnelplot, contours(1 5 10) random", 5),
    (
        "u3",
        "",
        "meta funnelplot, contours(1 5, upper lines) metric(invse) n(20)",
        4,
    ),
    (
        "u4",
        "",
        "meta funnelplot, contours(5, lower) metric(invvar) n(15)",
        3,
    ),
    (
        "u5",
        "",
        "meta funnelplot, by(two) metric(var) n(25) level(90)",
        6,
    ),
    ("u6", "", "meta funnelplot, metric(invn)", 2),
    // The total panel has the studies of the others.
    ("u7", "", "meta funnelplot, by(mis, total) n(15)", 9),
    // Studies imputed by `meta trimfill` come last.
    ("t1", ASYMMETRIC, "meta trimfill, funnel(n(20))", 4),
    (
        "t2",
        "",
        "meta trimfill, funnel(contours(5) n(20)) random(dl)",
        4,
    ),
    // Studies without a sampling variance.
    ("z1", ZERO_SE, "meta funnelplot, random(dl) n(10)", 3),
    ("z2", "", "meta forestplot, random(dl)", 1),
    ("z3", "", "meta funnelplot, metric(invse) n(10)", 3),
];

/// Stata's observation: live (recorded under `RUSTATA_UPDATE_GOLDEN=1`) or the checked-in golden.
/// The kernel has no `serset`, so its plotted values come from the graph's metadata instead.
fn stata_reference(case: &DiffCase) -> CapturedObservation {
    let store = GoldenStore::workspace_default();
    let run = match ExecutionMode::from_env().expect("RUSTATA_STATA_MODE") {
        ExecutionMode::Live => {
            let stata = LocalStataEngine::from_env().expect("a local Stata");
            let run = stata
                .execute_run(case)
                .unwrap_or_else(|e| panic!("{}: {e:?}", case.case_id));
            if should_update_golden() {
                store.save_run(case, stata.name(), &run).unwrap();
            }
            run
        }
        ExecutionMode::GoldenOnly => load_run_golden(&store, &case.case_id)
            .unwrap_or_else(|e| panic!("{}: {e:?}", case.case_id)),
    };
    assert!(run.eof_completed && run.eof_rc == 0, "rc {}", run.eof_rc);
    run.checkpoints.into_iter().next().expect("a checkpoint")
}

fn num(v: &Value) -> f64 {
    v.as_f64().unwrap_or(-999.0)
}

fn array<'a>(v: &'a Value, key: &str) -> &'a [Value] {
    let list = v[key].as_array();
    list.unwrap_or_else(|| panic!("{key} is not an array: {v}"))
}

/// The sersets Stata builds for a forest plot: the studies, then each prediction interval.
/// Stata's variable order is `_meta_se _meta_weight`, estimate, arrows, and spikes. Cumulative
/// and leave-one-out plots have no weights to show; Stata keeps the ones of the full sample there.
fn forest_sersets(meta: &Value) -> Vec<Vec<Vec<f64>>> {
    let rows = array(meta, "rows");
    let studies = rows
        .iter()
        .filter(|r| ["study", "pooled"].iter().any(|m| r["mark"] == *m))
        .map(|r| {
            let mut out = vec![num(&r["se"]), num(&r["weight"])];
            out.extend(array(r, "plotted").iter().map(num));
            out
        })
        .collect();
    let mut out = vec![studies];
    for r in rows.iter().filter(|r| r["pi"].is_array()) {
        out.push(vec![array(r, "pi").iter().map(num).collect()]);
    }
    out
}

/// The sersets of a funnel plot, panel by panel: curves, studies, and the estimate's line.
fn funnel_sersets(meta: &Value, one_sided: Option<usize>) -> Vec<Vec<Vec<f64>>> {
    let mut out = Vec::new();
    for p in array(meta, "panels") {
        for b in array(p, "bands") {
            let point = |v: &Value| {
                let [y, lower, upper] = [0, 1, 2].map(|k| num(&v[k]));
                match one_sided {
                    None => vec![upper, lower, y],
                    Some(1) => vec![lower, y],
                    Some(_) => vec![upper, y],
                }
            };
            out.push(array(b, "points").iter().map(point).collect());
        }
        let studies = array(p, "studies").iter();
        out.push(studies.map(|s| vec![num(&s[1]), num(&s[0])]).collect());
        out.push(vec![vec![num(&p["theta"])]]);
    }
    let imputed = array(meta, "imputed").iter();
    let imputed: Vec<_> = imputed.map(|s| vec![num(&s[1]), num(&s[0])]).collect();
    out.extend((!imputed.is_empty()).then_some(imputed));
    out
}

#[test]
fn wave2c_m20_meta_plot_values_match_stata_sersets() {
    let _guard = engine_lock();
    let mut script = format!("clear all\nset graphics off\n{DUMPSS}{STUDIES}");
    let mut names = Vec::new();
    for (tag, data, command, n) in SERSET_CASES {
        writeln!(
            script,
            "{data}\ncapture serset clear\n{command}\ndumpss {tag}"
        )
        .unwrap();
        names.extend((0..*n).map(|k| format!("{tag}_s{k}")));
    }
    script.push_str("* @OBSERVE\n");
    let case = DiffCase::workflow("wave2c_m20_meta_plot_sersets", script).optional_matrices(names);
    let stata = stata_reference(&case);

    let mut session = StataSession::new(std::env::temp_dir());
    session.run_script(STUDIES).expect("the studies");
    let mut compared = BTreeMap::new();
    for (tag, data, command, n) in SERSET_CASES {
        session.run_script(data).expect("the data");
        session.run_script(command).expect(command);
        let meta = &session.latest_plot().expect("a plot").metadata;
        let forest = meta.get("meta_forestplot").map(forest_sersets);
        let sersets = forest.unwrap_or_else(|| {
            let side = [("lower", 1), ("upper", 2)];
            let side = side.iter().find(|(word, _)| command.contains(word));
            funnel_sersets(&meta["meta_funnelplot"], side.map(|s| s.1))
        });
        assert_eq!(sersets.len(), *n, "{tag}: number of sersets");
        for (k, ours) in sersets.iter().enumerate() {
            let what = format!("{tag}_s{k}");
            let m = stata.matrices.get(&what);
            let m = m.unwrap_or_else(|| panic!("Stata has no {what}"));
            let theirs: Vec<Vec<f64>> = m
                .values
                .chunks(m.cols)
                .map(|row| row.iter().map(cell).collect())
                .collect();
            compared.insert(what.clone(), compare_serset(&what, ours, &theirs));
        }
    }
    // Every serset was compared on real numbers.
    assert_eq!(
        compared.len(),
        SERSET_CASES.iter().map(|c| c.3).sum::<usize>()
    );
    assert!(compared.values().all(|n| *n > 0), "{compared:?}");
}

fn cell(c: &NumericCell) -> f64 {
    match c {
        NumericCell::Finite(v) => *v,
        NumericCell::Missing(_) => panic!("missing values are recorded as -999"),
    }
}

/// Compare one serset (Stata keeps floats) and count the compared numbers.
fn compare_serset(what: &str, ours: &[Vec<f64>], theirs: &[Vec<f64>]) -> usize {
    let line = ours.len() == 1 && ours[0].len() == 1;
    if line {
        // The estimate's line: `(theta, metric)` at both ends.
        assert_eq!(theirs.len(), 2, "{what}");
        assert!((ours[0][0] - theirs[0][0]).abs() < 1e-6, "{what}");
        return 1;
    }
    assert_eq!(ours.len(), theirs.len(), "{what}: rows");
    let mut n = 0;
    for (i, (a, b)) in ours.iter().zip(theirs).enumerate() {
        // Prediction intervals carry only the last five columns, funnel studies the first and last.
        let b: Vec<f64> = match (a.len(), b.len()) {
            (5, 7) => b[2..].to_vec(),
            (2, 3) => vec![b[0], b[2]],
            _ => b.clone(),
        };
        assert_eq!(a.len(), b.len(), "{what}: columns");
        for (j, (x, y)) in a.iter().zip(&b).enumerate() {
            if a.len() == 7 && j == 1 && *x == -999.0 {
                continue;
            }
            let tol = 1e-6 * (1.0 + x.abs().max(y.abs()));
            assert!((x - y).abs() <= tol, "{what}[{i},{j}]: {x} vs Stata {y}");
            n += usize::from(*y != -999.0);
        }
    }
    n
}

// =============================================================================================
// Session graphs
// =============================================================================================

#[test]
fn wave2c_m20_meta_plot_graph_registration_parity() {
    let _guard = engine_lock();
    let commands = [
        "meta forestplot, name(fa)",
        "meta forestplot, name(fa)",
        "meta forestplot, name(fa, replace)",
        "meta funnelplot, name(fu) saving(m20fu)",
        "meta funnelplot, name(fu, replace) saving(m20fu)",
        "meta funnelplot, name(fu, replace) saving(m20fu, replace)",
        "confirm file m20fu.gph",
        "graph export m20a.svg, name(fa)",
        "graph export m20a.svg, name(fa)",
        "graph export m20b.png, name(fu)",
        "graph export m20b.pdf, name(fu)",
        "confirm file m20b.pdf",
        "graph combine fu fu, name(both)",
        "graph drop fa",
        "graph export m20c.svg, name(fa)",
        "graph use m20fu, name(again)",
        "graph display again",
        "meta forestplot, nodraw name(quiet)",
        "graph display quiet",
        "meta forestplot, name(1bad)",
        "meta forestplot, name()",
        "graph display fa",
    ];
    let mut script = format!("{GRAB}{STUDIES}matrix G = J({}, 1, .)\n", commands.len());
    for (i, command) in commands.iter().enumerate() {
        let k = i + 1;
        writeln!(script, "capture noisily {command}\nmatrix G[{k}, 1] = _rc").unwrap();
    }
    run(&DiffCase::new("wave2c_m20_meta_plot_graphs", script).require_matrices(["G"]));

    // The payload is a complete standalone drawing that every front end and exporter uses.
    let dir = tempfile::tempdir().unwrap();
    let mut s = StataSession::new(dir.path());
    s.run_script(STUDIES).unwrap();
    s.run_script("meta forestplot, subgroup(grp) name(f1) title(\"A & B\")")
        .unwrap();
    s.run_script("meta funnelplot, contours(1 5 10) name(u1) saving(u1)")
        .unwrap();
    let names: Vec<_> = s.plots().iter().filter_map(|p| p.name.clone()).collect();
    assert_eq!(names, ["f1", "u1"]);
    for (plot, key) in s.plots().iter().zip(["meta_forestplot", "meta_funnelplot"]) {
        let svg = plot.svg.as_deref().expect("an SVG payload");
        assert!(svg.starts_with("<?xml") && svg.trim_end().ends_with("</svg>"));
        assert!(plot.metadata[key].is_object());
        assert!(!svg.contains("NaN") && !svg.contains("inf"));
    }
    assert!(s.plots()[0].svg.as_deref().unwrap().contains("A &amp; B"));
    s.run_script("graph export u1.png, name(u1)\ngraph display f1\ngraph export f1.svg")
        .unwrap();
    let exported = std::fs::read_to_string(dir.path().join("f1.svg")).unwrap();
    assert!(exported.contains("Test of group differences"));
    let png = std::fs::read(dir.path().join("u1.png")).unwrap();
    assert!(png.starts_with(b"\x89PNG") && png.len() > 5_000);
    assert!(dir.path().join("u1.gph").exists());

    // The axis of a bounded transformation is labelled inside its bounds, on the linear scale.
    for (scale, lo) in [("tanh", -1.0), ("invlogit", 0.0)] {
        s.run_script(&format!("meta forestplot, transform({scale})"))
            .unwrap();
        let plot = s.latest_plot().expect("a plot");
        let ticks = plot.metadata["meta_forestplot"]["x_ticks"]
            .as_array()
            .unwrap();
        let at: Vec<f64> = ticks.iter().map(|t| t[0].as_f64().unwrap()).collect();
        assert!(at.len() >= 3 && at.is_sorted(), "{scale}: {ticks:?}");
        for t in ticks {
            let shown: f64 = t[1].as_str().unwrap().replace('−', "-").parse().unwrap();
            assert!(lo < shown && shown < 1.0, "{scale}: {ticks:?}");
        }
    }
}

// =============================================================================================
// Methods and levels shared with the other meta commands
// =============================================================================================

/// `(tag, data)`: an interior maximum, estimates at the boundary, a start at zero that can move,
/// two scales, and studies without sampling variance (whose zero start fails with r(430)). The
/// last two are 2x2 tables.
const TAU2_DATA: &[(&str, &str)] = &[
    ("in", "es se\n.4 .1\n.9 .2\n-.2 .15\n.35 .3\n1.4 .25"),
    ("zero", "es se\n.1 .5\n.2 .4\n.3 .6\n.45 .5\n.4 .5"),
    ("flat", "es se\n.4 .1\n.4 .1\n.4 .1"),
    ("move", "es se\n.1 .05\n.5 .05\n-.3 .05\n2 3"),
    (
        "fine",
        "es se\n1 .001\n1.0005 .001\n.9995 .0012\n1.0002 .0009",
    ),
    ("large", "es se\n100 10\n150 12\n30 9\n70 14\n220 25"),
    (
        "point",
        "a b c d\n0 20 0 25\n3 17 5 20\n4 30 0 30\n2 18 9 14",
    ),
    (
        "stuck",
        "a b c d\n0 20 0 25\n3 17 4 20\n4 30 5 30\n2 18 2 14",
    ),
];

/// Iteration controls of `meta summarize`.
const ITERATIONS: &[&str] = &[
    "random(reml) iterate(0)",
    "random(reml) iterate(1)",
    "random(reml) iterate(4)",
    "random(mle) iterate(0)",
    "random(mle) iterate(3)",
    "random(mle)",
    "random(ebayes) iterate(2)",
    "random(pmandel) iterate(2)",
    "random(reml) tolerance(1e-2)",
    "random(reml) tolerance(1e-12)",
    "random(reml) nrtolerance(1e-14)",
    "random(reml) tolerance(1e-1) nonrtolerance",
    "random(reml) tolerance(.9) nonrtolerance",
    "random(reml) from(0) iterate(1)",
    "random(reml) from(3) iterate(2)",
    "random(reml) from(3)",
    "random(reml) from(-1)",
    "random(reml) from(1 2)",
    "random(reml) iterate(1.5)",
    "random(reml) iterate()",
    "random(reml) tolerance(0)",
    "random(reml) tolerance(.)",
    "random(reml) ite(1)",
    "random(reml) nrtolerance(1) nonrtolerance",
    "random(reml) showtrace",
    "random(reml) nolog",
    "random(dlaird)",
    "random(dlaird) iterate(1)",
    "common tolerance(1)",
    "random(reml) subgroup(x) iterate(1)",
    "random(ebayes) cumulative(x)",
    "random(ebayes) leaveoneout",
    "common",
];

/// The iterative estimators of the between-study variance stop where Stata stops, so the weights
/// and tests on the plots agree beyond the printed digits.
#[test]
fn wave2c_m20_meta_iterative_tau2_parity() {
    let _guard = engine_lock();
    let mut script = String::from("clear all\n");
    let mut names = Vec::new();
    for (tag, data) in TAU2_DATA {
        let declare = match data.starts_with("es") {
            true => "set es se",
            false => "esize a b c d, esize(rdiff)",
        };
        writeln!(
            script,
            "clear\ninput double({}\nend\ngen double x = mod(_n, 3) + _n / 10\nmeta {declare}",
            data.replacen('\n', ")\n", 1)
        )
        .unwrap();
        for method in ["reml", "mle", "ebayes", "pmandel"] {
            let id = format!("{tag}_{method}");
            writeln!(
                script,
                "capture meta summarize, random({method})\nscalar rc_{id} = _rc\n\
                 matrix M_{id} = J(1, 5, -999)\n\
                 if rc_{id} == 0 matrix M_{id} = (r(tau2), r(theta), r(se), r(I2), r(H2))\n\
                 scalar cv_{id} = \"`r(converged)'\"\n\
                 capture meta regress x, random({method})\nscalar rg_{id} = _rc\n\
                 matrix G_{id} = J(1, 4, -999)\n\
                 if rg_{id} == 0 matrix G_{id} = (e(tau2), _b[x], _se[x], e(H2))"
            )
            .unwrap();
            names.push(id);
        }
    }
    // Stata's path itself, iteration by iteration, and the options that steer it.
    let mut paths = Vec::new();
    script.push_str("clear\ninput double(es se)\n.4 .1\n.9 .2\n-.2 .15\n.35 .3\n1.4 .25\nend\n");
    script.push_str("gen double x = mod(_n, 3) + _n / 10\nmeta set es se\n");
    for (i, options) in ITERATIONS.iter().enumerate() {
        let k = i + 1;
        writeln!(
            script,
            "capture meta summarize, {options}\nscalar it{k} = _rc\nmatrix I{k} = J(1, 2, -999)\n\
             if it{k} == 0 matrix I{k} = (r(tau2), r(theta))\n\
             local rs : r(scalars)\nlocal rs : list sort rs\n\
             local rs : subinstr local rs \"eform \" \"\"\n\
             local rs : subinstr local rs \"transform\" \"\"\n\
             scalar is{k} = subinstr(\"`rs' `r(converged)'\", \" \", \"\", .)"
        )
        .unwrap();
        paths.push(k);
    }
    for (command, tag) in [
        ("meta regress x, random(mle) iterate(2)", "rg"),
        ("meta regress x, random(dlaird) iterate(2)", "rd"),
        ("meta regress x, nolog", "rl"),
        ("meta bias, egger iterate(1)", "bi"),
        ("meta bias, egger common tolerance(1)", "bc"),
        ("meta bias, egger nolog", "bl"),
        ("meta forestplot, iterate(1)", "fo"),
        ("meta forestplot, random(sj) from(1)", "fs"),
        ("meta forestplot, tau2(.1) showtrace", "ft"),
        ("meta forestplot, iterate(x)", "fx"),
        ("meta funnelplot, iterate(1)", "fu"),
    ] {
        writeln!(script, "capture {command}\nscalar z_{tag} = _rc").unwrap();
    }
    let scalars = names
        .iter()
        .flat_map(|id| ["rc", "cv", "rg"].map(|s| scalar_key::scalar(&format!("{s}_{id}"))));
    let steps = paths
        .iter()
        .flat_map(|k| ["it", "is"].map(|s| scalar_key::scalar(&format!("{s}{k}"))));
    let tags = [
        "rg", "rd", "rl", "bi", "bc", "bl", "fo", "fs", "ft", "fx", "fu",
    ];
    let codes = tags.map(|t| scalar_key::scalar(&format!("z_{t}")));
    let scalars: Vec<_> = scalars.chain(steps).chain(codes).collect();
    let matrices = names
        .iter()
        .flat_map(|id| [format!("M_{id}"), format!("G_{id}")]);
    let matrices: Vec<_> = matrices
        .chain(paths.iter().map(|k| format!("I{k}")))
        .collect();
    let case = DiffCase::new("wave2c_m20_meta_iterative_tau2", script)
        .require_scalars(scalars)
        .require_matrices(matrices);
    run(&case);
}

#[test]
fn wave2c_m20_meta_methods_and_declared_level_parity() {
    let _guard = engine_lock();
    let mut script = format!("{GRAB}{STUDIES}");
    let mut names = Vec::new();
    let mut check = |script: &mut String, command: &str, method: &str| {
        let k = names.len() + 1;
        writeln!(
            script,
            "capture noisily {command}\nlocal rc = _rc\nlocal m\nif `rc' == 0 local m {method}\n\
             scalar s{k} = \"`rc' `m'\""
        )
        .unwrap();
        names.push(scalar_key::scalar(&format!("s{k}")));
    };
    let methods = [
        "random(reml)",
        "random(ml)",
        "random(ebay)",
        "random(pm)",
        "random(pmandel)",
        "random(dlai)",
        "random(sj)",
        "random(he)",
        "random(hsch)",
        "random(iv)",
        "random(reml dl)",
        "common(iv)",
        "common(ivar)",
        "common(invva)",
        "common(invvar)",
        "fixed(invvariance)",
        "common(mhaens)",
        "fixed",
    ];
    let declared = "`: char _dta[_meta_method]' `: char _dta[_meta_model]'";
    for m in methods {
        check(
            &mut script,
            &format!("meta summarize, {m}"),
            "`r(method)' `r(model)' `r(methdesc)'",
        );
        check(&mut script, &format!("meta set es se, {m}"), declared);
        check(
            &mut script,
            &format!("meta regress year, {m}"),
            "`e(method)' `e(model)'",
        );
        check(&mut script, &format!("meta bias, egger {m}"), "ok");
        check(&mut script, &format!("meta trimfill, {m}"), "ok");
        script.push_str("quietly meta set es se, studylabel(lab)\n");
    }
    script.push_str(BINARY);
    for m in methods {
        check(
            &mut script,
            &format!("meta esize a b c d, esize(lnoratio) {m}"),
            declared,
        );
        check(&mut script, &format!("meta update, {m}"), declared);
        check(&mut script, &format!("meta regress g, {m}"), "`e(method)'");
        script.push_str("quietly meta esize a b c d, esize(lnoratio)\n");
    }
    // `meta set` stores `c(level)`; a later `set level` does not change the declaration.
    script.push_str(STUDIES);
    script.push_str(
        "set level 90\nmeta forestplot\ngrab lev1\nmeta set es se, studylabel(lab)\n\
         meta forestplot, predinterval\ngrab lev2\nmeta summarize\nscalar lev = r(level)\n\
         set level 95\nmeta forestplot\ngrab lev3\n",
    );
    names.extend(["t_lev1", "t_lev2", "lev", "t_lev3"].map(scalar_key::scalar));
    run(&DiffCase::new("wave2c_m20_meta_methods", script).require_scalars(names));
}

// =============================================================================================
// Stored results and study variables of the declaring and summarizing commands
// =============================================================================================

/// `keepr tag`: the return code, names, macros, and matrix shapes of `r()` as the string scalar
/// `r_<tag>`, and its numbers (missing as `-999`) as the row vector `x_<tag>`.
/// `keepv tag`: the variables and characteristics of a meta declaration as `v_<tag>`.
const KEEP: &str = r#"
clear all
set more off
set graphics off
mata:
void keep_numbers(string scalar scalars, string scalar matrices, string scalar name)
{
    real matrix M
    real rowvector x
    real scalar i, j
    string rowvector s
    x = 0
    s = tokens(scalars)
    for (i = 1; i <= cols(s); i++) x = x, st_numscalar("r(" + s[i] + ")")
    s = tokens(matrices)
    for (i = 1; i <= cols(s); i++) {
        M = st_matrix("r(" + s[i] + ")")
        for (j = 1; j <= rows(M); j++) x = x, M[j, .]
    }
    st_matrix(name, editmissing(x, -999))
}
end
program define keepr
    args tag
    local text "`=_rc'"
    local drop note
    foreach kind in scalars macros matrices {
        local `kind' : r(`kind')
        local `kind' : list sort `kind'
        local `kind' : list `kind' - drop
        local text "`text' [``kind'']"
    }
    foreach s of local macros {
        local text `"`text' `s'=`r(`s')';"'
    }
    foreach m of local matrices {
        tempname T
        matrix `T' = r(`m')
        local rows : rowfullnames `T'
        local cols : colfullnames `T'
        local text `"`text' `m'(`rows' x `cols')"'
    }
    mata: keep_numbers("`scalars'", "`matrices'", "x_`tag'")
    scalar r_`tag' = `"`text'"'
end
program define keepv
    args tag
    local text "`=_rc'"
    foreach v in id studylabel es se cil ciu studysize {
        capture confirm variable _meta_`v'
        if _rc {
            local text `"`text'; `v' none"'
            continue
        }
        local type : type _meta_`v'
        local format : format _meta_`v'
        local label : variable label _meta_`v'
        local text `"`text'; `v' `type' `format' `label':"'
        forvalues i = 1/`=_N' {
            capture confirm string variable _meta_`v'
            if _rc local value : display %9.6f _meta_`v'[`i']
            else local value = _meta_`v'[`i']
            local value = trim("`value'")
            local text `"`text' <`value'>"'
        }
    }
    foreach c in setcmdline show K methodlabel eslabel studylabel zcadj zcvalue zcopt {
        local text `"`text'; `c'=`: char _dta[_meta_`c']'"'
    }
    scalar v_`tag' = `"`text'"'
end
"#;

/// Small studies with larger effects: `meta trimfill` imputes some.
const ASYMMETRIC: &str = r#"
clear
input double(es se)
.05 .08
.12 .10
.20 .12
.15 .09
.45 .22
.60 .28
.75 .33
.38 .18
.90 .40
.30 .15
end
quietly meta set es se
"#;

/// Two studies without events in either arm have a risk difference without sampling variance.
const ZERO_SE: &str = r#"
clear
input a b c d g
0 20 0 25 1
3 17 5 20 2
4 30 0 30 2
0 18 0 14 3
end
quietly meta esize a b c d, esize(rdiff)
"#;

/// The first three studies are exact and differ.
const EXACT: &str = r#"
clear
input a b c d g
0 20 0 25 1
7 0 0 12 1
0 10 9 0 2
3 17 5 20 2
4 30 1 30 3
end
quietly meta esize a b c d, esize(rdiff)
"#;

const RESULTS: &[TextCase] = &[
    ("ml", STUDIES, "meta summarize, random(mle)"),
    ("eform", "", "meta summarize, eform(\"Ratio\") level(90)"),
    ("tanh", "", "meta summarize, transform(tanh)"),
    ("own", "", "meta summarize, transform(\"Own\": exp) se(kh)"),
    ("trunc", "", "meta summarize, se(kh, truncated) random(dl)"),
    ("grp", "", "meta summarize, subgroup(grp) eform"),
    ("str", "", "meta summarize, subgroup(st) random(hs)"),
    ("mis", "", "meta summarize, subgroup(mis) common"),
    // Studies are taken in the order of `_meta_id`, ties of `cumulative()` too.
    ("loo", "sort year", "meta summarize, leaveoneout se(kh)"),
    ("cum", "", "meta summarize, cumulative(tie)"),
    ("desc", "", "meta summarize, cumulative(tie, desc) eform"),
    ("cumby", "", "meta summarize, cumulative(year, by(grp))"),
    ("or", BINARY, "meta summarize, or"),
    ("mh", "", "meta summarize, common subgroup(g) or"),
    ("corr", CORRELATION, "meta summarize, correlation"),
    ("tcorr", "", "meta summarize, transform(corr) subgroup(n)"),
    // Only studies with a value are cumulated.
    (
        "cumgap",
        "quietly meta esize r n, fisherz\ngenerate gap = cond(_n == 2, ., _n)",
        "meta summarize, cumulative(gap)",
    ),
    ("cumex", EXACT_CORRELATIONS, "meta summarize, cumulative(i)"),
    (
        "cumexby",
        "",
        "meta summarize, cumulative(i, by(g)) random(dl)",
    ),
    ("exiter", "", "meta summarize in 4/5, iterate(1)"),
    ("exgrp", "", "meta summarize, subgroup(g) random(he)"),
    // Studies without a sampling variance have no pooled estimate among themselves.
    ("zone", ZERO_SE, "meta summarize in 1/1, random(mle)"),
    ("ztwo", "", "meta summarize if a == 0, random(mle)"),
    ("zreml", "", "meta summarize if a == 0, random(reml)"),
    ("zdl", "", "meta summarize, random(dl)"),
    ("zsub", "", "meta summarize, subgroup(g) random(sj)"),
    ("zsubr", "", "meta summarize, subgroup(g) random(reml)"),
    ("exreml", EXACT, "meta summarize in 1/3, random(reml)"),
    ("exml", "", "meta summarize in 1/3, random(mle) se(kh)"),
    ("exdl", "", "meta summarize in 1/3, random(dl)"),
    ("exloo", "", "meta summarize in 1/3, leaveoneout random(sj)"),
    ("exsub", "", "meta summarize, subgroup(g) random(sj)"),
    (
        "exsubcom",
        "",
        "meta summarize if g < 3, subgroup(g) common(iv)",
    ),
    ("exsubmh", "", "meta summarize if g < 3, subgroup(g) common"),
    // One study has no adjusted statistics; `eform` ignores the adjustment in `r(res_transf)`.
    ("khone", STUDIES, "meta summarize in 1/1, se(kh)"),
    (
        "ktone",
        "",
        "meta summarize in 1/1, se(kh, trunc) random(dl)",
    ),
    ("khef", "", "meta summarize, se(kh) eform"),
    (
        "khloo",
        "",
        "meta summarize in 1/2, leaveoneout se(kh) transform(exp)",
    ),
    (
        "khcum",
        "",
        "meta summarize, cumulative(year) se(kh, trunc) transform(tanh)",
    ),
    (
        "khsub",
        "",
        "meta summarize, subgroup(grp) se(kh, trunc) transform(exp)",
    ),
    ("tf", ASYMMETRIC, "meta trimfill"),
    ("tfrun", "", "meta trimfill, estimator(run) random(dl)"),
    (
        "tfquad",
        "",
        "meta trimfill, estimator(quadratic) random(sj)",
    ),
    ("tfright", "", "meta trimfill, right common"),
    (
        "tfmeth",
        "",
        "meta trimfill, itermethod(dl) poolmethod(fixed)",
    ),
    (
        "tfpool",
        "",
        "meta trimfill, poolmethod(eb) level(80) eform",
    ),
    ("tfit", "", "meta trimfill, iterate(1) random(dl)"),
    ("tftwo", "", "meta trimfill in 1/2"),
    ("tfnone", "", "meta trimfill if es > 5"),
];

/// Declarations and updates; each is followed by the variables and characteristics it leaves.
const DECLARATIONS: &[TextCase] = &[
    // Excluded and incomplete studies keep missing identifiers and empty labels.
    ("bin", COUNTS, "meta esize a b c d"),
    (
        "binin",
        "",
        "meta esize a b c d in 1/3, studylabel(nm) eslabel(\"My es\")",
    ),
    (
        "binnum",
        "",
        "meta esize a b c d in 1/3, studylabel(num) level(90)",
    ),
    (
        "rr",
        "",
        "meta esize a b c d, esize(lnrratio) zerocells(.3, all)",
    ),
    (
        "allif",
        "",
        "meta esize a b c d, zerocells(.3, allif0) fixed(iv)",
    ),
    ("tacc", "", "meta esize a b c d, zerocells(tacc)"),
    ("none", "", "meta esize a b c d, zerocells(none)"),
    ("peto", "", "meta esize a b c d, esize(lnorpeto) nometashow"),
    (
        "cont",
        CONTINUOUS,
        "meta esize n1 m1 s1 n2 m2 s2, esize(cohend, holkinse)",
    ),
    (
        "one",
        "replace n2 = 1 in 1",
        "meta esize n1 m1 s1 n2 m2 s2, esize(glassdelta2)",
    ),
    ("corr", CORRELATION, "meta esize r n if n < 80, correlation"),
    // A study with a correlation of one has an effect size only; one of size three no SE.
    (
        "edge",
        "replace r = 1 in 1\nreplace n = 3 in 2",
        "meta esize r n, correlation",
    ),
    ("edgez", "", "meta esize r n, fisherz"),
    (
        "gen",
        GENERIC,
        "meta set es se in 2/4, studylabel(nm) eslabel(\"W\") level(80)",
    ),
    ("size", "", "meta set es lo hi if ns < 13, studysize(ns)"),
    (
        "big",
        "replace ns = 32741 in 2",
        "meta set es se, studysize(ns) random(hs)",
    ),
    // The declaration is kept in a fixed order, without the options at their defaults.
    (
        "order",
        GENERIC,
        "meta set es lo hi, civartolerance(.5) civarlevel(90) eslabel(W) studysize(ns) \
         studylabel(nm) random(sj) level(80.0) nometashow",
    ),
    ("common", "", "meta set es se, level(95) metashow common"),
    ("setif", "", "meta set e? s? if es < .5, random"),
    ("setin", "", "meta set es se if es<.5 in f/2, rand(dl)"),
    ("setin2", "", "meta set es se if es<.5 in f/2, random(dl)"),
    // `meta update` runs the declaring command again with the changed options.
    (
        "up1",
        GENERIC,
        "meta set es lo hi, studysize(ns)\nmeta update, level(80)",
    ),
    ("up2", "", "meta update, studylabel(nm) random(sj)"),
    ("up3", "", "meta update, studysize() eslabel(\"A b\")"),
    ("up4", "", "meta update, common nometashow"),
    ("up5", "", "meta update, bogus"),
    (
        "upgen",
        GENERIC,
        "meta set es se, fixed\nmeta update, random",
    ),
    ("upgen2", "", "meta update, level(90)"),
    (
        "up6",
        COUNTS,
        "meta esize a b c d in 1/3\nmeta update, esize(rdiff) level(90)",
    ),
    ("up7", "", "meta update, zerocells(none) studylabel(nm)"),
    ("up8", "", "meta update, esize(lnoratio) random(dl)"),
    ("clear", "", "meta clear"),
];

/// `keepw tag`: the variables that analyses leave in the data as `w_<tag>`: the return code, the
/// number of variables, and the storage type, format, and label of each; `y_<tag>` has the values.
const KEEP_WEIGHTS: &str = r#"
clear all
set more off
set graphics off
mata:
void keep_values(string scalar names, string scalar name)
{
    real matrix M
    M = J(1, 1, 0)
    if (names != "") M = st_data(., tokens(names))
    st_matrix(name, editmissing(vec(M)', -999))
}
end
program define keepw
    args tag
    local text "`=_rc' `r(side)' k=`=c(k)'"
    local kept
    foreach v of varlist _all {
        if !inlist("`v'", "_meta_weight", "_meta_regweight", "_meta_es_transf", ///
            "_meta_cil_transf", "_meta_ciu_transf") continue
        local kept `kept' `v'
        local text `"`text'; `v' `: type `v'' `: format `v'' [`: variable label `v'']"'
    }
    mata: keep_values("`kept'", "y_`tag'")
    scalar w_`tag' = `"`text'"'
end
"#;

/// Correlations near one, and one whose standard error has no effect size.
const NEAR_ONE: &str = r#"
clear
input r n
.9 6
-.95 5
.3 40
.1 50
1 30
. 20
end
quietly meta esize r n, correlation
"#;

/// Whole weights.
const WHOLE: &str = r#"
clear
input es se
1 1
2 .5
4 .25
end
quietly meta set es se
"#;

/// Each case continues with the variables of the one before unless it has its own data.
const LEFT_IN_DATA: &[TextCase] = &[
    // Every study has a random-effects weight; `iterate()` and `from()` do not change it.
    ("reml", STUDIES, "meta summarize in 1/8"),
    (
        "iter",
        "",
        "meta summarize, iterate(1) from(5) transform(exp)",
    ),
    ("iv", "", "meta summarize if two == 1, fixed"),
    (
        "own",
        "order _meta_weight",
        "meta summarize, transform(My OWN  1: exp) level(90) random(dl)",
    ),
    ("grp", "", "meta summarize, subgroup(grp) random(sj) eform"),
    (
        "cum",
        "",
        "meta summarize, cumulative(mis) random(pm) transform(efficacy)",
    ),
    ("cumiv", "", "meta summarize, cumulative(mis) common"),
    // Failures: before the analysis the old variables stay, later the new ones do.
    ("bogus", "", "meta summarize, random(mle) bogus"),
    ("none", "", "meta summarize if two == 7, random(mle)"),
    (
        "few",
        "",
        "meta summarize in 1/1, leaveoneout transform(tanh)",
    ),
    ("few2", "", "meta summarize in 1/1, subgroup(two) se(kh)"),
    ("forest", "", "meta forestplot"),
    ("begg", "", "meta bias, begg"),
    ("egger", "", "meta bias, egger random(eb)"),
    ("mods", "", "meta bias year, egger"),
    ("trad", "", "meta bias in 3/9, egger traditional"),
    ("regress", "", "meta regress year if two == 1"),
    // Declarations drop some of them.
    ("set", "", "meta set es se, eslabel(Two  WORDS)"),
    ("words", "", "meta summarize, transform(invlogit)"),
    ("update", "", "meta update, eslabel(Cohen's d)"),
    ("proper", "", "meta summarize, transform(exp)"),
    (
        "long",
        "quietly meta set es se, eslabel(\"A label with more than the eighty characters that \
         Stata keeps of any variable label\")",
        "meta summarize, transform(exp)",
    ),
    ("clear", "", "meta clear"),
    ("mhor", BINARY, "meta summarize, common transform(exp)"),
    ("ivor", "", "meta summarize in 1/3, common(iv)"),
    ("esize", "", "meta update, esize(lnrratio)"),
    ("mhrr", "", "meta summarize, fixed"),
    (
        "mhrd",
        "quietly meta esize a b c d, esize(rdiff)",
        "meta summarize in 1/3, fixed transform(exp)",
    ),
    (
        "peto",
        "quietly meta esize a b c d, esize(lnorpeto)",
        "meta summarize, transform(exp)",
    ),
    (
        "mdiff",
        "clear\ninput n1 m1 s1 n2 m2 s2\n20 1.2 .5 22 1.0 .6\n30 1.5 .4 28 1.1 .5\nend\n\
         quietly meta esize n1 m1 s1 n2 m2 s2, esize(mdiff)",
        "meta summarize, transform(exp)",
    ),
    // Intervals stay within the bounds at the declared level only.
    ("near", NEAR_ONE, "meta summarize in 1/4, transform(corr)"),
    ("near80", "", "meta summarize, transform(corr) level(80)"),
    ("nearz", "", "meta esize r n, fisherz"),
    ("nearz2", "", "meta summarize, correlation"),
    ("nearz3", "", "meta summarize, common"),
    ("exact", EXACT_CORRELATIONS, "meta summarize in 4/5"),
    ("whole", WHOLE, "meta summarize, common"),
    ("wbegg", "", "meta bias, begg"),
    ("wregr", "generate x = _n", "meta regress x, fixed"),
    // The side to impute follows every study, whatever `in` says.
    ("side", ASYMMETRIC, "meta trimfill in 8/10, common"),
    (
        "sideall",
        "replace es = 2 - es in 6/10\nquietly meta set es se",
        "meta trimfill in 6/10",
    ),
    (
        "sideneg",
        "replace es = -es\nquietly meta set es se",
        "meta trimfill in 6/10",
    ),
    ("sideno", "", "meta trimfill, left"),
    (
        "side2",
        "keep in 1/2\nquietly meta set es se",
        "meta trimfill",
    ),
    (
        "side1",
        "keep in 1\nquietly meta set es se",
        "meta trimfill",
    ),
    (
        "same",
        "clear\nset obs 4\ngenerate es = _n\ngenerate se = .5\nmeta set es se",
        "meta trimfill",
    ),
];

const COUNTS: &str = r#"
clear
input a b c d str5 nm num
1 20 5 25 "aa" 3
0 17 2 . "bb" 1.5
0 0 9 30 "" .
22 18 9 14 "dd" 7
end
label define nl 3 "three", replace
label values num nl
label variable num "Num var"
"#;

const GENERIC: &str = r#"
clear
input double(es se lo hi)
.1 .2 -.3 .5
.4 .3 -.2 1
.5 . . .
. .1 . .
end
generate ns = 10 + _n
generate str4 nm = "s" + string(_n)
"#;

#[test]
fn wave2c_m20_meta_results_parity() {
    let _guard = engine_lock();
    let mut script = String::from(KEEP);
    let (mut texts, mut numbers) = (Vec::new(), Vec::new());
    for (tag, data, command) in RESULTS {
        writeln!(script, "{data}\ncapture noisily {command}\nkeepr {tag}").unwrap();
        texts.push(scalar_key::scalar(&format!("r_{tag}")));
        numbers.push(format!("x_{tag}"));
    }
    let case = DiffCase::new("wave2c_m20_meta_results", script)
        .require_scalars(texts)
        .require_matrices(numbers);
    run(&case);
}

#[test]
fn wave2c_m20_meta_variables_left_in_data_parity() {
    let _guard = engine_lock();
    let mut script = String::from(KEEP_WEIGHTS);
    let (mut texts, mut numbers) = (Vec::new(), Vec::new());
    for (tag, data, command) in LEFT_IN_DATA {
        writeln!(script, "{data}\ncapture noisily {command}\nkeepw {tag}").unwrap();
        texts.push(scalar_key::scalar(&format!("w_{tag}")));
        numbers.push(format!("y_{tag}"));
    }
    let case = DiffCase::new("wave2c_m20_meta_variables_left_in_data", script)
        .require_scalars(texts)
        .require_matrices(numbers);
    run(&case);
}

#[test]
fn wave2c_m20_meta_declarations_parity() {
    let _guard = engine_lock();
    let mut script = String::from(KEEP);
    let mut names = Vec::new();
    for (tag, data, commands) in DECLARATIONS {
        writeln!(script, "{data}").unwrap();
        for command in commands.lines() {
            writeln!(script, "capture noisily {command}").unwrap();
        }
        writeln!(script, "keepv {tag}").unwrap();
        names.push(scalar_key::scalar(&format!("v_{tag}")));
    }
    run(&DiffCase::new("wave2c_m20_meta_declarations", script).require_scalars(names));
}
