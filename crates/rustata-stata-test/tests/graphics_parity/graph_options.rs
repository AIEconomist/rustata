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
