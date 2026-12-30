//! The options of graphs and of their panels, marker labels, hidden markers, lines, and the
//! panels that fits take away, against Stata 19.5.

use super::placement_and_overlays::{
    assert_close, heights, layers, lines, rc, recorded, recorded_by, session,
};
use serde_json::{Value, json};

const DATA: &str = "\
set obs 14
gen t = _n
gen x = mod(_n * 5, 17)
gen y = mod(_n * 11, 19)
gen z = y + 2
replace y = . in 4
replace x = . in 9
gen b = 1 + mod(_n, 2)
gen m = b if _n > 3 & _n != 12
gen w = mod(_n * 3, 14) + 1
gen str3 s = \"a\" + string(_n)
gen e = y if b == 1 | _n == 3
gen e0 = y if b == 1
gen x0 = x if b == 1
gen h = mod(_n, 15)
gen v = cond(t < 7, 1 + t / 6, cond(t == 7, 5, 7 + t / 6))
label define bl 1 \"P1\" 2 \"P2\"
label values b m bl
gen r = cond(t == 2, .a, cond(t == 3, .c, w))
label define rl .c \"Cee\"
label values r rl
tsset t";

/// Which labels, markers and panels a graph has.
const SHOWN: &str = r#"
scatter y x, mlabel(s)
scatter y z x, mlabel(. s)
scatter y z x, mlabel(s x)
scatter y z x, mlabel(s t) msymbol(i)
scatter y z x, msymbol(. i)
scatter y z x, mcolor(none =)
scatter y x, mlabel(s) mlabel()
scatter y x, mlabel(x0*)
scatter y x [aw=w] in 2/11, mlabel(s)
scatter y x, connect(l) msymbol(none)
scatter y x, connect(J) mlabel(s)
twoway connected y x, mlabel(s) connect(stepstair)
twoway line y x, mlabel(s)
twoway bar y x, mlabel(s)
twoway rcapsym y z x, mlabel(s)
twoway rcapsym y z x [aw=w],
twoway rscatter y z x, mlabel(s)
twoway rconnected y z x, msymbol(i) mlabel(s)
twoway pcscatter y x z t, mlabel(s)
twoway pccapsym y x z t, mlabel(s)
twoway pcspike y x z t,
twoway scatteri 3 4 "a1" 5 6 (12) "a2" 7 8, mlabposition(6)
twoway scatteri 3 4 "a1" 5 6 "a2", msymbol(i)
twoway (scatter y x, mlabel(s)) (lfit y x), legend(on)
graph matrix y x z, mlabel(s)
graph matrix y x, msymbol(i) mlabel(s)
tsline y, recast(connected) mlabel(s)
lowess y x, mlabel(s)
lpoly y x, mlabel(s)
scatter y x in 1/3, by(s)
scatter y x, mlabel(s) by(b)
scatter y x, mlabel(s) by(b, total)
scatter y x, mlabel(s) by(m, missing)
twoway (scatter y x if b == 1, mlabel(s)) (line y x), by(b)
twoway (scatter y x, mlabel(s)) (lfit e x), by(b)
twoway (scatter y x) (lfit y x [aw=w * (b == 1 | t == 3)]), by(b)
twoway (lfitci e x) (scatter y x), by(b, total)
twoway (scatter y x) (kdensity e), by(b)
twoway (scatter y x) (lpoly e0 x), by(b)
twoway (scatter y x) (qfit e x), by(b)
twoway (scatter y x) (fpfit e x), by(b)
twoway (lfit e x) (fpfit y x0), by(b)
twoway (mband y x if b == 1) (lfit e x), by(b)
histogram e0, by(b)
histogram e, by(b)
histogram e, by(b) kdensity
scatter y x, by(b, nototal)
lowess y x, m mlabel(s)
xtline y, i(b) t(t) recast(connected) mlabel(s)
xtline y, i(b) t(t) byopts(total) recast(connected)
xtline y, i(m) t(t) byopts(missing) recast(connected)
xtline y, i(b) t(t) overlay plot2opts(recast(connected) mlabel(s))
xtline y, i(b) t(t) overlay addplot(scatter z t, mlabel(s))
twoway (line y x), title(T) || scatter z x, mlabel(s)
twoway (line y x) if b == 1 || (scatter z x), subtitle(S) || scatter y x, mlabel(s)
twoway (line y x) scatter z x, mlabel(s)
twoway (scatter y x), by(b) || scatter z x, by(m)
xtline y, i(b) t(t) overlay plot(scatter z t, mlabel(s))
twoway (scatter y x, mlabel(s)), title(T), if b == 1, subtitle(S)
kdensity y, addplot(scatter z x) plot(scatter y x, mlabel(s))
scatter y x, by(, total,, note(N)) by(b, nomissing)
"#;

/// `command` without a legend, whose keys have markers and texts too.
fn without_legend(command: &str) -> String {
    match command.strip_suffix(')').and_then(|c| c.rsplit_once("by(")) {
        Some((head, by)) => {
            let comma = if by.contains(',') { "" } else { "," };
            format!("{head}by({by}{comma} legend(off))")
        }
        None => format!("{command} legend(off)"),
    }
}

/// The labels `a#`, 100 and more for the panels, 1000 and more for the number of markers in the
/// kernel's own file.
fn shown(svg: &str) -> Vec<f64> {
    let texts = svg.split("<text").skip(1).filter_map(|text| {
        let text = text.split_once('>')?.1.split_once("</text>")?.0.trim();
        let number =
            |first: char, base: f64| Some(base + text.strip_prefix(first)?.parse::<f64>().ok()?);
        let total = (text == "Total").then_some(200.0);
        number('a', 0.0).or_else(|| number('P', 100.0)).or(total)
    });
    let mut all: Vec<f64> = texts.collect();
    all.push(1000.0 + svg.matches("<circle").count() as f64);
    all.sort_by(f64::total_cmp);
    all
}

#[test]
fn labels_markers_and_panels() {
    let commands: Vec<String> = lines(SHOWN).map(without_legend).collect();
    // Stata draws each marker twice: with and without the outline.
    let stata = recorded_by("graph_options_shown", DATA, &commands, |i| {
        format!(
            "scalar n{i} = 0
if c{i} == \"0\" {{
  quietly graph export g.svg, replace
  file open svg using g.svg, read text
  file read svg line
  while r(eof) == 0 {{
    if regexm(`\"`macval(line)'\"', `\"<circle \"') {{
      scalar n{i} = n{i} + .5
    }}
    if regexm(`\"`macval(line)'\"', `\">a([0-9]+)</text>\"') {{
      scalar c{i} = c{i} + \" \" + regexs(1)
    }}
    if regexm(`\"`macval(line)'\"', `\">P([0-9])</text>\"') {{
      scalar c{i} = c{i} + \" 10\" + regexs(1)
    }}
    if regexm(`\"`macval(line)'\"', `\">Total</text>\"') {{
      scalar c{i} = c{i} + \" 200\"
    }}
    file read svg line
  }}
  file close svg
}}
scalar c{i} = c{i} + \" \" + string(1000 + n{i})
"
        )
    });
    let (dir, mut s) = session(DATA);
    for (command, (stata_rc, mut expected)) in commands.iter().zip(stata) {
        assert_eq!((stata_rc, rc(&mut s, command)), (0, 0), "{command}");
        s.run_script("graph export g.svg, replace").unwrap();
        let svg = std::fs::read_to_string(dir.path().join("g.svg")).unwrap();
        expected.sort_by(f64::total_cmp);
        assert_eq!(shown(&svg), expected, "{command}");
    }
}

/// More data for [`NUMBERS`].
const AXES: &str = "
gen k = 5 * mod(_n, 5)
gen yr = 1979 + _n
gen tq = yq(1990, 1) + _n - 1
format tq %tq
gen tm = ym(1990, 1) + _n - 1
format tm %tm
gen u = _n / 7
gen f2 = _n
format f2 %9.2f
gen td = _n
format td %td
gen kf = k
format kf %4.1f
gen c = 1 + mod(_n, 3)
label define cl 1 \"C11\" 2 \"C12\"
label values c cl
program define mp
  mq i.c c `0'
end
program define mq
  gettoken model 0 : 0
  gettoken margins 0 : 0
  quietly regress y `model'
  quietly margins `margins'
  marginsplot, title(\"\") `0'
end";

/// Whose axis labels, titles and legends hold which numbers. Both axes have no labels unless the
/// command asks for some.
const NUMBERS: &str = r#"
scatter y t, xlabel(0(5)15)
scatter y t, xlabel(0 5 "A77" 10) xtitle("")
scatter y yr, xlabel(1980(5)1993)
scatter y yr, xlabel(1980(5)1992)
scatter y t, xlabel(0(10)5.19)
scatter y t, xlabel(0(10)5.2)
scatter y t, xlabel(0(10)15 20)
scatter y t, xlabel(1/4)
scatter y t, xlabel(1 5 to 14)
scatter y t, xlabel(12(-5)0)
scatter y t, xlabel(15(-5)0 "A70")
scatter y t, xlabel(0 5(5)13)
scatter y t, xlabel(0 5(5)15 "A71")
scatter y t, xlabel(0(10)8 3(4)13 "A71")
scatter y t, xlabel(none 0(5)14)
scatter y t, xlabel(1) xlabel(0(5)14, add)
scatter y t, xlabel(5(5)5 "A71")
scatter y t, xlabel(0(0)14)
scatter y t, xlabel(0(-5)14)
scatter y t, xlabel(1"A71"7"A72")
scatter y t, xlabel(1 `" "A71" "low" "' 7 `"A72"')
scatter y t, xlabel(1 "" 7 "A72")
scatter y t, xlabel(1 "A7, 1")
scatter y t, xlabel(1e1)
scatter y t, xlabel(. 5)
scatter y t, xlabel(none)
scatter y t, xlabel("")
scatter y t, xlabel("" 5 "A71")
scatter y t, xlabel(none "" 5)
scatter y t, xlabel("1 5 9")
scatter y t, xlabel("0(5)14" "A71")
scatter y t, xlabel("5" "A71" 9 "A72" "13" "A73")
scatter y t, xlabel(0(5)10 "7" "A71")
scatter y t, xlabel(0(5)10 "" 12)
scatter y t, xlabel(5) xlabel("", add)
scatter y t, xlabel(5) ylabel("")
scatter y k, xlabel(, angle(45))
scatter y k, xlabel(, format(%4.1f))
scatter y k, xlabel(, nolabels)
scatter y k, xlabel(7 "A77", add)
scatter y k, xlabel(#5 7)
scatter y t, xlabel(1 2) xlabel(5(5)15)
scatter y t, xlabel(1 9) xlabel(, angle(45)) xlabel()
scatter y t, xlabel(1 9) xlabel(5, add) xlabel(13 "A77", add)
scatter y t, xlabel(1 9, format(%4.1f))
scatter y t, xlabel(1 9, for(%4.1f)) xlabel(5 9)
scatter y t, xlabel(1 9 "A77", nolab)
scatter y f2, xlabel(1 9)
scatter y c, xlabel(1/3)
scatter y c, xlabel(1/3, valuelabel)
scatter y c, xlabel(1 "A71" 2 3, val)
scatter y t, xlabel(0 1000)
scatter y t, xlabel(100000 200000)
scatter y t, xlabel(1 9, format("%4.1f"))
scatter y t, by(b) xlabel(1 14)
scatter k t, by(b) ylabel("")
graph box y, over(b) ylabel("")
graph bar y, by(b) ylabel(0 5, nolabels)
scatter y t, by(b) xlabel(1 14, nolabels)
scatter y t, ylabel(0(5)18)
scatter c t, ylabel(1/3, valuelabel angle(0))
scatter y t, ylabel(0 "A70" 20)
twoway bar y c, horizontal ylabel(1/3, valuelabel)
twoway (scatter y t) (line z t, yaxis(2)), ylabel(0 20) ylabel(none, axis(2))
twoway (scatter y t) (line z t, yaxis(2)), ylabel(3 "A73" 20, axis(2)) ylabel(0(5)18)
twoway (scatter y t) (line f2 t, yaxis(2)), ylabel(none) ylabel(0(5)14, axis(2))
twoway (scatter y t) (line z t), xlabel(1 9) || scatter w t, xlabel(5)
tsline y, tlabel(1 9) xlabel(5)
line y tq, tlabel(1990q1 1992q3)
line y tm, tlabel(1990jan 1990-10)
line y tq, tlabel(1990q1(4)1993q1, format(%tqCCYY))
line y tq, xlabel(120 "A77" 130) tlabel(, format(%tqCCYY))
line y tq, xlabel(120(4)130)
histogram y, xlabel(0(5)18)
histogram y, by(b) xlabel(0 20)
kdensity y, xlabel(0 20) note("")
lowess y x, ylabel(0 20) note("")
lowess f2 tq, tlabel(1990q1 1991q1) ylabel(1 9) note("")
lpoly f2 tq, tlabel(1990q1 1991q1) ylabel(1 9) note("")
lpoly f2 tq, noscatter xlabel(120 130) ylabel(1 9) note("")
kdensity f2, xlabel(1 9) addplot(scatter y f2) note("") legend(off)
twoway histogram tq, xlabel(120) ylabel(0 .1)
twoway histogram f2, horizontal xlabel(0 .1) ylabel(1 9)
twoway (lfit f2 tq) (scatter f2 tq), xlabel(120 130) ylabel(1 9) ytitle("") legend(off)
twoway (scatter f2 tq) (lfit f2 tq), xlabel(120 130) ylabel(1 9) ytitle("") legend(off)
twoway (scatter y f2) (lfit f2 f2, yaxis(2)), xtitle("") xlabel(1 9) ylabel(none) ylabel(1 9, axis(2)) legend(off)
twoway (scatter y t) (line z f2, yaxis(2)), xtitle("") xlabel(1 9) ylabel(none) ylabel(1 9, axis(2)) legend(off)
histogram y, xlabel(1 9) ylabel(none) addplot(scatter y f2, yaxis(2) ylabel(3 5, axis(2))) legend(off)
twoway fpfit f2 tq, xlabel(120 130) ylabel(1 9) ytitle("")
twoway mband f2 tq, xlabel(120 130) ylabel(1 9)
twoway pcspike y f2 t tq, xlabel(1 9) ylabel(1 9)
twoway contourline y f2 t, xlabel(1 9) ylabel(1 9) legend(off)
graph bar y, over(b) ylabel(0(5)14)
graph hbar y, over(b) ylabel(0 "A70" 10)
graph box y, over(b) ylabel(0 20)
xtline y, i(b) t(t) overlay xlabel(0 15)
mp xlabel(, angle(45))
mp xlabel(1 3)
mp xlabel(1 "A71" 2 3)
mp xlabel(4 "A74", add)
mp xlabel(, nolabels)
mp horizontal ylabel(1 3)
mp xlabel(, novaluelabel)
mp xlabel(1 2, valuelabel) xlabel(, noval format(%4.1f))
mp horizontal ylabel(, novaluelabel)
mp legend(order(2 "L88"))
mp legend(on order(2 "L88"))
mq f2 ", at(f2 = (1 9))" xlabel(1 9)
mq f2 ", at(f2 = (1 9))" horizontal ylabel(1 9)
mq tq ", at(tq = (120 130))" tlabel(1990q1 1992q3) tline(1991q1)
mq tq ", at(tq = (120 122))" ytitle(T77)
mq tq ", at(tq = (120 122))" horizontal xtitle(T77)
mq tq ", at(tq = (120 122))" xlabel(, format(%9.0g))
mq tq ", at(tq = (120 125))" horizontal ylabel(, format(%tqCCYY))
mq "i.c x" ", dydx(c x)" xlabel(1/4)
mq "i.c x" ", dydx(c x)" xlabel(, novaluelabel)
mq i.c r.c xlabel(, novaluelabel)
mq i.c ar.c xlabel(0 1)
serrbar y w f2, xlabel(1 9) ylabel(3 5)
serrbar y w c, xlabel(1 2, valuelabel)
serrbar y w tq, tlabel(1990q1 1992q3) tline(1991q1)
line y L.tq, tlabel(1990q1 1992q1) xtitle("")
scatter y D.f2, xlabel(1) xtitle("")
tsline L.f2, ylabel(1 9) ytitle("")
tsline L2.c, ylabel(1 2, valuelabel) ytitle("")
line y tq, tlabel(1990.1(4)1992.1)
line y tq, xlabel(1990.1 1991.3, format(%tqCCYY))
line y tm, tlabel(1990.10)
line y tm, xlabel(1990.10)
line y tm, tlabel(1990.13)
line y t, xlabel(5.1)
line y tq, xlabel(122 126) tlabel(1993q1 "A77", add)
line y tq, tlabel(1993q1 "A77", add) xlabel(122 126)
line y tq, tlabel(1993q1 "A77") xlabel(122 126, add)
scatter y c, xlabel(1/2, valuelabel) xlabel(, novaluelabel)
scatter y c, xlabel(1/2, novaluelabel valuelabel)
scatter y t, xlabel(0(5)14) xlabel(3(5)14, add)
scatter y t, xlabel(0(5)14 7) xlabel(none, add)
scatter y t, xlabel(minmax) xlabel(0(5)14, add)
scatter y t, xlabel(0(5)14) xlabel(. 7, add)
scatter y t, xlabel(3(5)14, add)
scatter y kf, xlabel(none 3) xlabel(#5, add)
line y tq, xlabel(120(4)130) tlabel(1990q3(4)1993q1, add)
scatter y t, by(b) xlabel(1 6) xlabel("")
scatter y t, xlabel(1 6, labels nolabels)
twoway (scatter y t) (line f2 t, yaxis(2)), ylabel(none) ylabel(1 40, ax(2)) ytitle(T77, axi(2))
scatter y kf, xlabel(#5)
scatter y kf, xlabel(# 5)
scatter y kf, xlabel(7, add)
scatter kf y, ylabel(7, add)
scatter y t, xlabel(5.5, format(%9s))
scatter y t, xlabel(1 " " 2 "A long text 72")
tsline y, ttitle(T77) xtitle(X88)
scatter y x, xtitle(X88) ttitle(T77, size(small))
kdensity y, xtitle(X88) ttitle(T77) note("")
tsline y, xtitle(X88) ttitle("")
xtline y, i(b) t(t) ttitle(T77)
xtline y, i(b) t(t) overlay plot2opts(legend(label(2 "L88")))
xtline y, i(b) t(t) overlay plot2opts(legend(label(2 "L88"))) legend(label(1 "L77"))
xtline y, i(b) t(t) overlay plot2opts(legend(label(2 "L88"))) legend(label(2 "L77"))
xtline y, i(b) t(t) overlay plot2opts(legend(off))
xtline y, i(b) t(t) overlay plot1opts(legend(order(2 "L88"))) addplot(scatter z t, legend(off))
twoway (scatter y x) (scatter z x), legend(order(2 "L88"))
twoway (scatter y x) (scatter z x), legend(order(1 "L77"))
twoway (scatter y x), legend(order(1 "L77"))
twoway (scatter y x), legend(on order(1 "L77"))
histogram y, normal legend(order(2 "L88"))
histogram y, normal legend(on order(2 "L88"))
lowess y x, legend(order(1 "L77")) note("")
twoway (scatter y x), title(T77) || scatter z x, subtitle(S99)
twoway (scatter y x), title(T77), scatter z x, legend(label(2 "L88"))
"#;

/// The digits of `text`, with 7 for a point.
fn digits(text: &str) -> Option<f64> {
    let text: String = text.replace('.', "7").matches(char::is_numeric).collect();
    text.parse().ok()
}

#[test]
fn numbers_on_axes_and_in_legends() {
    let data = format!("{DATA}{AXES}");
    let mut commands: Vec<String> = lines(NUMBERS).map(String::from).collect();
    for command in &mut commands {
        for (labels, axis) in [(["xlabel(", "tlabel("], "x"), (["ylabel("; 2], "y")] {
            let has_axis = axis == "y" || !command.starts_with("graph ");
            if has_axis && !labels.iter().any(|label| command.contains(label)) {
                let has_comma = command.contains(',')
                    || command.starts_with("mp ")
                    || command.starts_with("mq ");
                *command += if has_comma { "" } else { "," };
                *command += &format!(" {axis}label(none)");
            }
        }
    }
    let stata = recorded_by("graph_options_numbers", &data, &commands, |i| {
        format!(
            "if c{i} == \"0\" {{
  quietly graph export g.svg, replace
  file open svg using g.svg, read text
  file read svg line
  while r(eof) == 0 {{
    if regexm(`\"`macval(line)'\"', `\">([^<>]+)</text>\"') {{
      scalar c{i} = c{i} + \" \" + ustrregexra(subinstr(regexs(1), \".\", \"7\", .), \"[^0-9]\", \"\")
    }}
    file read svg line
  }}
  file close svg
}}
"
        )
    });
    let (dir, mut s) = session(&data);
    let mut unlike = Vec::new();
    for (command, (stata_rc, mut expected)) in commands.iter().zip(stata) {
        if (stata_rc, rc(&mut s, command)) != (0, 0) {
            unlike.push(format!("{command}: r({stata_rc}) in Stata"));
            continue;
        }
        s.run_script("graph export g.svg, replace").unwrap();
        let svg = std::fs::read_to_string(dir.path().join("g.svg")).unwrap();
        let texts = svg
            .split("</text>")
            .filter_map(|text| text.rsplit_once('>'));
        let mut numbers: Vec<f64> = texts.filter_map(|(_, text)| digits(text)).collect();
        numbers.sort_by(f64::total_cmp);
        expected.sort_by(f64::total_cmp);
        if numbers != expected {
            unlike.push(format!("{command}: {numbers:?}, but {expected:?} in Stata"));
        }
    }
    assert!(unlike.is_empty(), "{unlike:#?}");
}

/// The vertical lines of `tline()`, whose dates have the display format of the x variable.
#[test]
fn lines_at_dates() {
    let (dir, mut s) = session(&format!("{DATA}{AXES}"));
    for (command, expected) in [
        ("line y tq, tline(1990Q2 1992q3)", vec![121.0, 130.0]),
        ("line y tq, tline(1990m2 1992-3)", vec![121.0, 130.0]),
        (
            "line y tq, tline(1990q1(4)1992q1)",
            vec![120.0, 124.0, 128.0],
        ),
        (
            "line y tq, xline(121) tline(130, lcolor(red))",
            vec![121.0, 130.0],
        ),
        ("scatter y t, tline(2(4)13)", vec![2.0, 6.0, 10.0]),
        ("xtline y, i(b) t(t) tline(3 4)", vec![3.0, 4.0]),
        ("line y tq, tlines(1992q3)", vec![130.0]),
        (
            "line y tq, tline(\"1990q2\" 122 `\"1992q3\"')",
            vec![121.0, 122.0, 130.0],
        ),
        ("scatter y t, tline(\"5\") xlines(6)", vec![5.0, 6.0]),
        (
            "line y tq, tline(\"1990 q2\" \" 1992/3 \" 1993:1 122(1)123)",
            vec![121.0, 122.0, 123.0, 130.0, 132.0],
        ),
        (
            "line y tq, tline(1990.1(4)1992/1 1992/3)",
            vec![120.0, 124.0, 128.0, 130.0],
        ),
        ("line y tq, tline(\" 1990.2 \")", vec![1990.2]),
        ("line y tq, tline(1990q1 \" 1990.2 \")", vec![120.0, 1990.2]),
        (
            "line y tq, tline(1990q1 1990.1(4)1993.1)",
            vec![120.0, 120.0, 124.0, 128.0, 132.0],
        ),
        ("line y td, tline(5.1.1960(2)9/1/1960)", vec![4.0, 6.0, 8.0]),
        (
            "line y td, tline(\"3 jan 1960\" 5.1.1960 7/1/1960)",
            vec![2.0, 4.0, 6.0],
        ),
    ] {
        assert_eq!(rc(&mut s, command), 0, "{command}");
        let mut lines = s.latest_plot().unwrap().x_lines.clone();
        lines.sort_by(f64::total_cmp);
        assert_eq!(lines, expected, "{command}");
    }
    let command = "line y tq, tlabel(1992-3 \"A\" 1990:1 (4) 1992/1)";
    assert_eq!(rc(&mut s, command), 0);
    assert_eq!(rc(&mut s, &command.replace('-', "/")), 198);
    let ticks = s.latest_plot().unwrap().x_ticks.iter();
    let ticks: Vec<f64> = ticks.map(|tick| tick.value).collect();
    assert_eq!(ticks, [120.0, 124.0, 128.0, 130.0]);
    let lists = "1990q1/1991q1, 1990q1 1990q3 to 1991q3, 1990q1[4]1992q1, 1990q1 120/122, 1990foo2";
    for list in lists.split(", ") {
        for option in ["tline", "tlabel"] {
            let command = format!("line y tq, {option}({list})");
            assert_eq!(rc(&mut s, &command), 198, "{command}");
        }
    }
    assert_eq!(rc(&mut s, "scatter y t, tline(1992q3)"), 198);
    assert_eq!(rc(&mut s, "line y tq, xline(1992q3)"), 198);
    // Labels of the terms of a vertical `coefplot` leave the axis of the estimates alone.
    s.run_script("quietly regress y x").unwrap();
    let drawn = ["", "xlabel(1 \"A\" 2 \"B\")"].map(|option| {
        let command = format!("coefplot, vertical {option}\ngraph export g.svg, replace");
        s.run_script(&command).unwrap();
        let svg = std::fs::read_to_string(dir.path().join("g.svg")).unwrap();
        svg.split_once("</desc>").unwrap().1.to_string()
    });
    assert_eq!(drawn[0], drawn[1]);
    // One text in quotes keeps them, and two are two lines.
    let command = "scatter y t, xlabel(1 `\"\"A\"\"' 9 `\"\"B\" \"C\"\"')";
    assert_eq!(rc(&mut s, command), 0);
    let ticks = &s.latest_plot().unwrap().x_ticks;
    assert_eq!([&ticks[0].label, &ticks[1].label], ["\"A\"", "B C"]);
}

/// `minmax`, `#1` and `#0` are not done yet, and leave the labels of any graph.
#[test]
fn lists_with_minmax_count_for_nothing() {
    let (dir, mut s) = session(&format!("{DATA}{AXES}"));
    let mut svg_of = |command: &str| {
        let script = format!("{command}\ngraph export g.svg, replace");
        s.run_script(&script).expect(command);
        let svg = std::fs::read_to_string(dir.path().join("g.svg")).unwrap();
        svg.split_once("</desc>").unwrap().1.to_string()
    };
    for graph in [
        "twoway contour y f2 t,",
        "twoway histogram f2, recast(area) horizontal",
        "scatter y tq, by(b)",
        "graph box y, over(b)",
    ] {
        let plain = svg_of(graph);
        for list in ["minmax", "minmax 7", "\"minmax\"", "#1", "# 0 7", "#-1"] {
            let command = format!("{graph} ylabel(5(5)10) ylabel({list})");
            assert!(svg_of(&command) == plain, "{command}");
        }
    }
}

/// Commands of which only the return code counts.
const CODES: &str = r#"
scatter y x, by
scatter y x, by()
scatter y x, by(, total)
scatter y x, by(nosuch)
graph bar y, by()
kdensity y, by(b)
lpoly y x, by(b)
xtline y, i(b) t(t) by(b)
scatter y x, by(b, to)
scatter y x, by(b, TOTAL)
scatter y x, by(b, yrescale noxrescale)
scatter y x, by(b, ixaxes noiylabels iytitles)
scatter y x, by(b, iytitle)
scatter y x, by(b, holes(2) iscale(*.5) imargin(zero))
scatter y x, by(b, title(T) note("") b1title(B))
scatter y x, by(b, nosuch)
graph bar y, by(b, nosuch)
scatter y x, nosuch
scatter y x, TITLE(T)
scatter y x, mlabel
scatter y x, legend
scatter y x, draw xoverhangs yoverhangs pcycle(3)
scatter y x, norescale
scatter y x, MLABEL(s)
twoway histogram y, nosuch
graph bar y, nosuch
histogram y, nosuch
lowess y x, nosuch
xtline y, i(b) t(t) nosuch
twoway histogram y, addlabels
twoway histogram y, kdensity
twoway histogram y, mlabel(y)
twoway kdensity y, mlabel(y)
histogram y, mlabel(y)
histogram y, mlabel
histogram y, addlabels addlabopts(mlabsize(small))
histogram y, recast(line) recast(nosuch)
scatter y x, mlabel(.)
scatter y x, mlabel(=)
scatter y x, mlabel(s ..)
scatter y x, mlabel(nosuch)
twoway mband y x, mlabel(s)
scatter y x, mlabvposition(h t)
twoway rcapsym y z x, mlabvposition(h)
twoway lfit y x, mlabvposition(h)
twoway pcscatter y x z t, mlabel(s) mlabvposition(h)
twoway lfit y x if t == 3
twoway lfitci y x [aw=w * (t == 3)]
twoway kdensity y if t == 3
twoway lpoly y x if 0
twoway lfit y x if b == 1 | t == 3, by(b)
twoway lfit y x if t == 3, by(b)
twoway fpfit y x if t == 3
twoway fpfit y x if t == 9
twoway fpfit y x0, by(b)
twoway (fpfit y x0) (lfit e x), by(b)
twoway (mband y x if b == 1) (line y x), by(b)
twoway function y = x [aw=w]
twoway function y = x [iw=w]
twoway function y = x [aw=nosuch]
xtline y [aw=w], i(b) t(t)
twoway histogram L.y
graph bar y if 0
graph bar y [aw=0]
graph bar y if 0, by(b)
graph box y if 0
graph matrix y x, connect(l)
graph bar y in 3/9, by(b)
graph bar y if t < 3, over(m)
graph box y if t < 3, over(m) by(b)
scatter y x, by(b, nototal nomissing noxtitle bgcolor(red) clegend(off))
scatter y x, noxoverhangs nosort mlabjust(center) mlabalign(top) mlabvposition( )
scatter y x, mlabel(s) mlabvposition(s)
twoway scatteri 3 4 (bottom) "a"
twoway histogram y, dis
histogram y, dis normopt(lcolor(red)) addlabopts(title(T))
lowess y x, m rlopts(lcolor(red))
lpoly y x, nogr nosc
xtline y, i(b)
xtline y, i(nosuch)
xtline y, i(b) t(t) nooverlay
xtline y, i(b) t(t) ov byopts()
twoway mband y x, n(0)
xtline y, i(b) t(t) lcolor(red) cmissing(n)
xtline y, i(b) t(t) plot1opts(lcolor(red))
xtline y, i(b) t(t) overlay lcolor(red)
xtline y, i(b) t(t) ov recast(connected) plot1opts(lcolor(red))
xtline y, i(b) t(t) ov plot3opts(lcolor(red))
xtline y, i(b) t(t) ov byopts(cols(1))
xtline y, i(b) t(t) ov addplot(scatter z t, title(T)) title(S)
twoway (line y x), sort || line z x
twoway (line y x), title(T), note(N)
twoway (line y x) if b == 1 || if t > 3, title(T)
histogram y, plot(line z x) plot(line z x)
lpoly y x, plot(line z x)
graph bar y, by(, total)
twoway (line y x), sort || line nosuch x
scatter y x, by(b, note(N), if b == 1) by(b)
serrbar y w t, by(b)
histogram y, by(, total) by(b)
ac t, lags(3) , if t > 5 , title(T)
twoway (line y x),,
twoway (line y x), ,
twoway (line y x),, (scatter z x), title(T)
twoway (line y x), title(T),, note(N)
scatter y t, yline(3 to 5)
xtline y, i(b) t(t) overlay nooverlay
xtline y, i(b) t(t) overlay overlay
xtline y, i(b) i(b) t(t)
xtline y, i(b) t(t) sort
xtline y, i(b) t(t) overlay byopts( )
xtline y, i(b) t(t) overlay byopts()
scatter y x, by(b if b == 1) by(m)
scatter y x, by(b [aw=w]) by(m)
scatter y x, by(b = 1) by(m)
scatter y x, by(if) by(m)
scatter y x, by(nosuch) by(b)
histogram y, by(b in 1/5) by(m)
graph bar y, by(nosuch) by(b)
graph matrix y x, by(b if b == 1) by(m)
kdensity y, addplot(, title(T))
twoway (scatter y x), title(T) , scatter z x
twoway (scatter y x), , title(T)
scatter y t, xlabel(1 "a" "b")
scatter y t, xlabel("a")
scatter y t, xlabel(" ")
scatter y t, xlabel(5 "a" "")
scatter y t, xlabel(0(10)15 "a")
scatter y t, xlabel(0(10)15 "a" 5)
scatter y t, xlabel(5 #5)
scatter y t, xlabel(5 none)
scatter y t, xlabel(0(0)15 "a")
scatter y t, xlabel(0,5,10)
scatter y t, xlabel(1990q1)
scatter y t, xlabel(1 2, format(%zz))
scatter y t, xlabel(, format(%zz))
scatter y t, xlabel(minmax, format(9.2f))
scatter y t, xlabel(5, format(%9s))
scatter y t, xlabel(#abc)
scatter y t, xlabel(#2.5)
scatter y t, xlabel(#)
scatter y t, xlabel(#-1)
scatter y t, tline("5")
scatter y t, tline("5 6")
scatter y t, tline("5" 1/3)
scatter y t, tlabel(1/3)
scatter y t, tline(" 5 ")
scatter y t, tline("5(5)10")
line y td, tline("3 jan 1960" "4 jan 1960 ")
line y td, tline("3 jan 1960 4 jan 1960")
scatter y t, xlabel(0(NaN)6)
scatter y t, xlabel(1 6, format(%zzs))
scatter y t, xlabel(1 6, format(%9.2s))
scatter y t, tline("")
scatter y t, xline("5")
twoway, xlabel(0 5)
twoway, by(b)
serrbar y w t, tlabel(1990q1)
scatter y t, tlabel(1990q1)
graph bar y, over(b) xlabel(1 2)
graph bar y, over(b) tlabel(1 2)
graph bar y, over(b) tlines(1)
graph hbox y, over(b) tlines(1)
graph box y, over(b) ttitle(T)
"#;

#[test]
fn return_codes_of_options() {
    let commands: Vec<String> = lines(CODES).map(String::from).collect();
    let stata = recorded_by("graph_options_codes", DATA, &commands, |_| String::new());
    let (_dir, mut s) = session(DATA);
    for (command, (expected, _)) in commands.iter().zip(stata) {
        assert_eq!(rc(&mut s, command), expected, "{command}");
    }
}

/// The weights of the bars of each panel are added up anew where `sum()` is their weight, and
/// conditions see the rows in the order of the panels.
const BARS: &str = r#"
graph bar y [aw=sum(w)], by(b)
graph bar y [aw=sum(w)], over(m) by(b)
graph hbar y [fw=sum(w)], over(m) by(b)
graph bar (sum) y [aw=sum(w + 6)], by(b)
graph bar (max) y [aw=20 - sum(1)], by(b)
graph bar y [pw=t + sum(w)], by(b)
graph bar y [aw=w], by(b)
graph bar y if _n > 3, by(b)
graph bar y if sum(w) > 9, by(b)
graph bar y if _n > 3, over(m) by(b)
"#;

#[test]
fn running_weights_of_bars() {
    let commands: Vec<String> = lines(BARS).map(String::from).collect();
    for (k, case) in [(0, "graph_options_bars_1"), (1, "graph_options_bars_2")] {
        let stata = recorded(case, DATA, &commands, (k, "1", "_box_sort == 1"));
        let (_dir, mut s) = session(DATA);
        for (command, (stata_rc, expected)) in commands.iter().zip(stata) {
            assert_eq!((rc(&mut s, command), stata_rc), (0, 0), "{command}");
            assert_close(
                command,
                &heights(&s, Some(&format!("by-{}", k + 1))),
                &expected,
            );
        }
    }
}

/// The numbers of points of the lines, as the files of Stata have them: missing values make gaps
/// only with `cmissing(n)`.
const LINES: &str = r#"
line y t => 13
line y t, cmissing(n) => 3 10
line y t, cmissing(n) cmissing(y) => 13
line y z t, cmissing(. n) => 13 14
line y t if t != 6 => 12
twoway connected y t => 13
twoway scatter y t, connect(l) => 13
twoway scatter y t, connect(l) cmissing(n) => 3 10
twoway function y = cond(x > 2 & x < 3, ., x), range(1 4) n(7) => 6
twoway function y = cond(x > 2 & x < 3, ., x), range(1 4) n(7) cmissing(n) => 3 3
line y t in 5/8, connect(J) => 7
line y t in 5/8, connect(stepstair) => 7
line y t in 5/8, connect(ste) => 4
line y x in 5/8, connect(L) => 2 2
line y z t in 5/8, connect(. J) => 4 7
lpoly y v, ci bwidth(1.4) pwidth(1.4) n(9) degree(1) kernel(rectangle) noscatter => 4 4 3 3
histogram e0, by(b, legend(off)) kdensity => 300
"#;

#[test]
fn pieces_of_lines() {
    let (dir, mut s) = session(DATA);
    for line in lines(LINES) {
        let (command, stata) = line.split_once(" => ").unwrap();
        assert_eq!(rc(&mut s, command), 0, "{command}");
        s.run_script("graph export g.svg, replace").unwrap();
        let svg = std::fs::read_to_string(dir.path().join("g.svg")).unwrap();
        let marks: String = svg.split("class=\"rs-marks\"").skip(1).collect();
        let paths = marks.split(" d=\"").skip(1);
        let paths = paths.map(|path| path.split('"').next().unwrap());
        let pieces = paths.flat_map(|path| path.split('M').skip(1));
        let points = pieces.map(|piece| (1 + piece.matches('L').count()).to_string());
        assert_eq!(points.collect::<Vec<_>>().join(" "), stata, "{command}");
    }
    // The corners of the two kinds of steps.
    for (word, corners) in [
        ("J", [(6.0, 17.0), (7.0, 9.0)]),
        ("stepstair", [(5.0, 9.0), (6.0, 1.0)]),
    ] {
        assert_eq!(rc(&mut s, &format!("line y t in 5/7, connect({word})")), 0);
        let rustata_kernel::PlotLayer::Line { points, .. } = &layers(&s)[0] else {
            panic!("no line");
        };
        assert_eq!([points[1], points[3]], corners, "{word}");
    }
    // `sort()` also orders the points that `scatter` connects.
    let [scatter, connected] = ["scatter", "twoway connected"].map(|plot| {
        assert_eq!(rc(&mut s, &format!("{plot} z t, connect(l) sort(z)")), 0);
        layers(&s)
    });
    assert_eq!(scatter, connected);
}

/// Which plots take numbers of the stream that orders ties, as a later `sort` shows.
const SORTS: &str = r#"
scatter y x, sort
scatter y x, connect(l)
scatter z t, connect(l) sort(z)
line y x, sort(w)
twoway rcap y z x, sort(w)
twoway bar y x, sort
twoway pcspike y x z t, sort
twoway pcspike y t z x, sort
"#;

#[test]
fn ties_after_sorted_plots() {
    let commands: Vec<String> = lines(SORTS).map(String::from).collect();
    let data = format!("{DATA}\nset sortseed 5");
    let stata = recorded_by("graph_options_sorts", &data, &commands, |i| {
        format!(
            "sort b
forvalues i = 1/8 {{
  scalar c{i} = c{i} + \" \" + string(t[`i'])
}}
sort t
"
        )
    });
    let (_dir, mut s) = session(&data);
    for (command, (stata_rc, expected)) in commands.iter().zip(stata) {
        assert_eq!((rc(&mut s, command), stata_rc), (0, 0), "{command}");
        s.run_script("sort b\nscatter t t in 1/8\nsort t").unwrap();
        let rustata_kernel::PlotLayer::Scatter { points, .. } = &layers(&s)[0] else {
            panic!("no markers");
        };
        let order: Vec<f64> = points.iter().map(|point| point.0).collect();
        assert_eq!(order, expected, "{command}");
    }
}

/// The hours of the labels: 3 for markers, 12 for bars and for what is not an hour.
#[test]
fn hours_of_labels() {
    let (_dir, mut s) = session(DATA);
    let mut hours = |command: &str| {
        assert_eq!(rc(&mut s, command), 0, "{command}");
        s.latest_plot().unwrap().metadata["marker_labels"].clone()
    };
    let same = |hour: f64| json!([["a2", hour], ["a3", hour]]);
    for (options, hour) in [
        ("", 3.0),
        ("mlabposition(9)", 9.0),
        ("mlabposition(0)", 0.0),
        ("mlabposition(13)", 12.0),
        ("mlabposition(1.5)", 12.0),
        ("mlabposition(n)", 12.0),
        ("mlabposition(bottom)", 6.0),
        ("mlabposition(\"x left\")", 9.0),
        ("mlabposition(9) mlabposition()", 9.0),
    ] {
        let command = format!("scatter y x in 2/3, mlabel(s) {options}");
        assert_eq!(hours(&command), json!({"0": same(hour)}), "{command}");
    }
    let bars = hours("twoway bar y x in 2/3, mlabel(s)");
    assert_eq!(bars, json!({"0": same(12.0)}));
    let by_plot = hours("scatter y z x in 2/3, mlabel(s s) mlabposition(6 9)");
    assert_eq!(by_plot, json!({"0": same(6.0), "1": same(9.0)}));
    let by_row = hours("scatter y x in 2/3, mlabel(s) mlabposition(6) mlabvposition(h)");
    assert_eq!(by_row, json!({"0": [["a2", 2.0], ["a3", 3.0]]}));
    let given = hours("twoway scatteri 3 4 \"a2\" 5 6 (12) \"a3\", mlabposition(6)");
    assert_eq!(given, json!({"0": [["a2", 6.0], ["a3", 12.0]]}));
    let bar = hours("histogram y, bin(1) frequency addlabels addlabopts(mlabposition(6))");
    assert_eq!(bar, json!({"0": [["13", 6.0]]}));
    // Values and their labels.
    let values = hours("scatter y x in 2/3, mlabel(b)");
    assert_eq!(values, json!({"0": [["P1", 3.0], ["P2", 3.0]]}));
    let values = hours("scatter y x in 2/3, mlabel(w) mlabformat(%4.1f)");
    assert_eq!(values, json!({"0": [["7.0", 3.0], ["10.0", 3.0]]}));
    let values = hours("scatter y x in 1/3, mlabel(r) mlabformat(%4.1f)");
    let texts = json!([["4", 3.0], [".a", 3.0], ["Cee", 3.0]]);
    assert_eq!(values, json!({"0": texts}));
}

/// The heights that `histogram, addlabels` writes on the bars.
#[test]
fn heights_of_histograms() {
    let (_dir, mut s) = session(DATA);
    for (options, expected) in [
        ("frequency", ["4", "5", "4"]),
        ("percent", ["30.77", "38.46", "30.77"]),
        ("density", [".0543", ".0679", ".0543"]),
        (
            "fraction addlabopts(mlabformat(\"%4.2f\"))",
            ["0.31", "0.38", "0.31"],
        ),
    ] {
        let command = format!("histogram y, bin(3) addlabels {options}");
        assert_eq!(rc(&mut s, &command), 0, "{command}");
        let labels = &s.latest_plot().unwrap().metadata["marker_labels"]["0"];
        let texts: Vec<&Value> = labels.as_array().unwrap().iter().map(|l| &l[0]).collect();
        assert_eq!(texts, expected, "{command}");
    }
}

/// The key of a plot shows its marker only if the plot has markers.
#[test]
fn keys_of_hidden_markers() {
    let (dir, mut s) = session(DATA);
    for (first, second, circles) in [
        ("in 1/3", "scatter z x in 1/3", 8),
        ("in 1/3", "scatter z x in 1/3, msymbol(i)", 4),
        ("in 1/3", "connected z x in 1/3, msymbol(i)", 4),
        ("if 0", "scatter z x in 1/3, msymbol(i)", 1),
    ] {
        let command = &format!("twoway (scatter y x {first}) ({second})");
        assert_eq!(rc(&mut s, command), 0, "{command}");
        s.run_script("graph export g.svg, replace").unwrap();
        let svg = std::fs::read_to_string(dir.path().join("g.svg")).unwrap();
        assert_eq!(svg.matches("<circle").count(), circles, "{command}");
    }
}

/// The titles of axes that plots of several variables share.
#[test]
fn titles_of_axes() {
    let (_dir, mut s) = session(DATA);
    s.run_script(
        "label variable y \"Why\"\nlabel variable x \"Ex\"\ngen y2 = y\nlabel variable y2 \"Why\"",
    )
    .unwrap();
    for (command, x, y) in [
        ("twoway pcspike y x z t", "Ex/t", "Why/z"),
        ("twoway pcspike y x y2 x", "Ex", "Why"),
        ("twoway rcap y y2 x", "Ex", "Why"),
        ("twoway rcap y z x", "Ex", "Why/z"),
        ("twoway (scatter y x) (scatter y t)", "", "Why"),
        ("twoway (scatter y x) (line z x)", "Ex", ""),
        ("twoway (scatter y x) (scatter y t, xaxis(2))", "Ex", "Why"),
        ("twoway (scatter y x) (function y = x)", "Ex", "Why"),
        ("xtline y, i(b) t(t) addplot(scatter z t)", "t", "Why"),
    ] {
        assert_eq!(rc(&mut s, command), 0, "{command}");
        let plot = s.latest_plot().unwrap();
        let titles = [&plot.x_title, &plot.y_title].map(|t| t.clone().unwrap_or_default());
        assert_eq!(titles, [x, y], "{command}");
    }
}
