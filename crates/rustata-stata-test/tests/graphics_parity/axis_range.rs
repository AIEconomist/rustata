//! Where the axes of graphs end: `yscale(range())`, `xscale(range())`, `tscale(range())`, and bars
//! and areas far from 0, against Stata 19.5.

use super::placement_and_overlays::{assert_close, lines, rc, recorded_by, session};
use rustata_kernel::PlotLayer;

/// `y` goes from 40.5 to 52.
const DATA: &str = "\
set obs 24
gen t = _n
gen y = 40 + _n / 2
gen n = -y
gen m = _n - 12
gen low = 5 + _n
gen small = 3 + 2 * _n
gen b = 1 + mod(_n, 2)
gen g = 1 + mod(_n, 3)
gen late = 100 + _n
gen tq = yq(1990, 1) + _n - 1
format tq %tq
gen left = tq
format left %-tq
gen td = mdy(1, 1, 1990) + _n
format td %td
gen tg = 100 + _n
format tg %tg
gen double tc = 100 + _n
format tc %tc
tsset t";

/// Graphs with one y axis, whose labels are far enough apart to measure it. The first one tells
/// where Stata's file puts the numbers from 40.5 to 52.
const ENDS: &str = r#"
scatter y t, ylabel(41 50)
scatter y t, ylabel(41 50) yscale(range(0))
scatter y t, ylabel(41 50) yscale(range(0 100))
scatter y t, ylabel(41 50) ysc(r(100 0))
scatter y t, ylabel(41 50) yscale(range(0) range(60)) yscale(range(70))
scatter y t, ylabel(41 50) yscale(range(45 47))
scatter y t, ylabel(41 50) yscale(range(. 100 .a))
scatter y t, ylabel(41 50) yscale(range("0" "100"))
scatter y t, ylabel(41 50) yscale(range(0,100) axis(1))
scatter y t, ylabel(41 50) yscale(range(0(10)90))
scatter y t, ylabel(41 50) yscale(range())
scatter y t, ylabel(41 50) yscale(range(0)noline)
scatter y t, ylabel(41 50) yscale(range(0) axis(2 1))
scatter y t, ylabel(41 50) yscale(range(0/99))
scatter y t, yscale(range(0 100)) ylabel(41 120)
line y tq, ylabel(41 50) yscale(range(30))
kdensity y, ylabel(.02 .06) yscale(range(0 1))
lowess y t, ylabel(41 50) yscale(range(0))
xtline y, i(b) t(t) overlay ylabel(41 50) yscale(range(0))
twoway (scatter y t) (line low t), ylabel(41 50) yscale(range(-10))
twoway (scatter y t) (line low t, yscale(range(60))), ylabel(41 50)
twoway bar y t, ylabel(41 50)
twoway bar y t, ylabel(41 50) yscale(range(0))
twoway bar y t, ylabel(41 50) base(0)
twoway bar y t, ylabel(41 50) base(30)
twoway bar y t, ylabel(41 50) base(45)
twoway bar n t, ylabel(-50 -41)
twoway area y t, ylabel(41 50)
twoway area y t, ylabel(41 50) base(30)
twoway spike y t, ylabel(41 50)
twoway spike n t, ylabel(-50 -41)
twoway dropline y t, ylabel(41 50)
twoway dropline y t, ylabel(41 50) base(60)
twoway scatter y t, ylabel(41 50) recast(bar)
twoway line y t, ylabel(41 50) recast(area)
twoway lfit y t, ylabel(41 50) recast(area)
twoway function y = x + 40, range(1 4) recast(area) ylabel(41 44)
twoway scatteri 40 1 45 2 50 3, recast(bar) ylabel(41 50)
twoway (bar y t) (line low t), ylabel(41 50)
twoway (bar y t) (bar low t, base(0)), ylabel(41 50)
lowess y t, ylabel(41 50) addplot(spike y t)
twoway bar y t
twoway bar low t
twoway area y t
twoway spike y t
twoway dropline low t
twoway bar y t, ylabel(, format(%4.1f))
twoway bar y t, ylabel(#10)
twoway bar low t, ylabel(#10)
twoway bar y t in 1/9
twoway bar y t, yscale(range(5)) ylabel(#5)
twoway area y t, yscale(range(5)) ylabel(#5)
twoway spike y t, yscale(range(20)) ylabel(#5)
twoway dropline y t, yscale(range(30)) ylabel(#5)
twoway bar n t, yscale(range(-5)) ylabel(#5)
twoway bar y t, yscale(range(5))
twoway bar low t, ylabel(#2)
twoway bar y t, ylabel(#2)
scatter y t, ylabel(41 50) yscale(range(`"0 100"'))
scatter y t, ylabel(41 50) yscale(range(`"0"' `"100"'))
"#;

/// The number at a place of an axis, from the places of two of its labels.
fn number_at(place: f64, [(p0, v0), (p1, v1)]: [(f64, f64); 2]) -> f64 {
    v0 + (place - p0) * (v1 - v0) / (p1 - p0)
}

#[test]
fn ends_of_axes() {
    let options = "xlabel(none) xtitle(\"\") ytitle(\"\") title(\"\") note(\"\") legend(off)";
    let commands: Vec<String> = lines(ENDS)
        .map(|line| {
            let comma = if line.contains(',') { "" } else { "," };
            format!("{}{comma} {options}", line)
        })
        .collect();
    let stata = recorded_by("graph_axis_ends", DATA, &commands, |i| {
        format!(
            "if c{i} == \"0\" {{
  quietly graph export g.svg, replace
  file open svg using g.svg, read text
  file read svg line
  while r(eof) == 0 {{
    if regexm(`\"`macval(line)'\"', `\" y=\"([0-9.]+)\".*>([-0-9.]+)</text>\"') {{
      scalar c{i} = c{i} + \" \" + regexs(1) + \" \" + regexs(2)
    }}
    file read svg line
  }}
  file close svg
}}
"
        )
    });
    let ends_of = |numbers: &[f64]| {
        let label = |k: usize| (numbers[k], numbers[k + 1]);
        [label(0), label(numbers.len() - 2)]
    };
    let [(p0, v0), (p1, v1)] = ends_of(&stata[0].1);
    let place = |value: f64| p0 + (value - v0) * (p1 - p0) / (v1 - v0);
    let (bottom, top) = (place(40.5), place(52.0));
    let (_dir, mut s) = session(DATA);
    let mut unlike = Vec::new();
    for (command, (stata_rc, labels)) in commands.iter().zip(&stata) {
        assert_eq!((*stata_rc, rc(&mut s, command)), (0, 0), "{command}");
        let expected = [bottom, top].map(|place| number_at(place, ends_of(labels)));
        let axis = s.latest_plot().unwrap().y_axis.clone().unwrap();
        // The places in the file have two decimals.
        let ends = axis.domain.iter().zip(expected);
        if ends
            .map(|(end, stata)| (end - stata).abs())
            .any(|off| off > 0.02)
        {
            unlike.push((command, axis.domain, expected));
        }
    }
    assert!(unlike.is_empty(), "kernel, Stata: {unlike:#?}");
}

/// The ends of axes that the test above cannot measure, as read off Stata's files, and the labels
/// that stay those of the data.
#[test]
fn axes_that_reach_further() {
    let (dir, mut s) = session(DATA);
    for (command, is_x, ends) in [
        ("scatter y t, xscale(range(0 40))", true, [0.0, 40.0]),
        ("scatter y t, tscale(range(-5))", true, [-5.0, 24.0]),
        ("tsline y, yscale(range(0))", false, [0.0, 52.0]),
        // Panels with scales of their own ignore the range, but not in `graph bar`.
        (
            "scatter y t, by(b, yrescale) yscale(range(0))",
            false,
            [40.5, 52.0],
        ),
        (
            "scatter y t, by(b) by(, res) yscale(range(0))",
            false,
            [40.5, 52.0],
        ),
        (
            "scatter y t, by(b, xrescale) yscale(range(0))",
            false,
            [0.0, 52.0],
        ),
        (
            "scatter y t, by(b, noyrescale) yscale(range(0))",
            false,
            [0.0, 52.0],
        ),
        (
            "scatter y t, by(b, xr) xscale(range(0 40))",
            true,
            [1.0, 24.0],
        ),
        (
            "line y t, by(b, xrescale) tscale(range(0 40))",
            true,
            [1.0, 24.0],
        ),
        (
            "xtline y, i(b) t(t) byopts(yrescale) yscale(range(0))",
            false,
            [40.5, 52.0],
        ),
        (
            "graph bar y, over(b) by(b, yrescale) yscale(range(0 100))",
            false,
            [0.0, 100.0],
        ),
        (
            "graph hbox y, by(b, rescale) yscale(range(0 100))",
            true,
            [0.0, 100.0],
        ),
        ("line y tq, tscale(range(1980q1 .))", true, [80.0, 143.0]),
        (
            "line y tq, tscale(range(1980.1)) xscale(range(160))",
            true,
            [80.0, 160.0],
        ),
        (
            "line y tq, tscale(range(1980q1(4)2010q1))",
            true,
            [4.0, 200.0],
        ),
        ("line y tq, tscale(range(100))", true, [100.0, 143.0]),
        (
            "line y tq, xscale(range(100) axis(1))",
            true,
            [100.0, 143.0],
        ),
        (
            "scatter y t, by(b) yscale(range(0 100))",
            false,
            [0.0, 100.0],
        ),
        (
            "twoway bar y t, horizontal xscale(range(0))",
            true,
            [0.0, 55.0],
        ),
        (
            "graph bar y, over(b) yscale(range(0 100))",
            false,
            [0.0, 100.0],
        ),
        (
            "graph box y, over(b) yscale(range(0 100))",
            false,
            [0.0, 100.0],
        ),
        (
            "graph hbox y, over(b) yscale(range(0 100))",
            true,
            [0.0, 100.0],
        ),
        (
            "graph hbar y, over(b) yscale(range(0 100))",
            true,
            [0.0, 100.0],
        ),
        ("histogram y, bin(4) yscale(range(0 1))", false, [0.0, 1.0]),
        // Next to dates the step is a number of the range too, and missing values are left out.
        (
            "line y tq, tscale(range(1980q1(100)2010q1))",
            true,
            [80.0, 200.0],
        ),
        (
            "line y tq, tscale(range(1980q1(0)2010q1))",
            true,
            [0.0, 200.0],
        ),
        ("line y tq, tscale(range(80(10)160))", true, [10.0, 160.0]),
        ("line y tq, tscale(range(1980q1 .a))", true, [80.0, 143.0]),
        ("line y tq, tscale(range(.a 2005q1))", true, [120.0, 180.0]),
        (
            "line y tq, tscale(range(80) range(200))",
            true,
            [80.0, 200.0],
        ),
        ("line y late, tscale(range(60(2)130))", true, [60.0, 130.0]),
        // Only the first range holds dates.
        (
            "line y tq, tscale(range(1980q1) range(200))",
            true,
            [80.0, 200.0],
        ),
        (
            "line y tq, tscale(range(1980.1) range(2005.1))",
            true,
            [80.0, 2005.1],
        ),
        // With these formats the range is a list of numbers.
        (
            "line y left, tscale(range(100(5)150))",
            true,
            [100.0, 150.0],
        ),
        ("line y tg, tscale(range(80(5)150))", true, [80.0, 150.0]),
        ("line y tc, tscale(range(80(5)150))", true, [80.0, 150.0]),
        // The labels of the whole range may reach the 0. The other end stays at the data, while
        // Stata's goes on to the next label.
        ("twoway bar small t, ylabel(#2)", false, [0.0, 51.0]),
        (
            "twoway bar y t, yscale(range(5)) ylabel(#2)",
            false,
            [0.0, 52.0],
        ),
        ("twoway bar y t, by(b) yscale(range(5))", false, [0.0, 52.0]),
        (
            "twoway area n t, by(b) yscale(range(-5))",
            false,
            [-52.0, 0.0],
        ),
        (
            "twoway bar y t, by(b) yscale(range(20))",
            false,
            [20.0, 52.0],
        ),
        (
            "twoway spike y t, horizontal xscale(range(5)) xlabel(#5)",
            true,
            [0.0, 52.0],
        ),
        (
            "twoway (line low t) (bar y t, yaxis(2)), yscale(range(5) axis(2)) ylabel(#5, axis(2))",
            false,
            [6.0, 29.0],
        ),
        // Automatic labels reach the 0 of these, but not that of others.
        ("twoway bar small t", false, [0.0, 51.0]),
        ("twoway area low t, by(b)", false, [0.0, 29.0]),
        ("twoway bar m t", false, [-11.0, 12.0]),
        ("twoway bar y t, by(b)", false, [40.0, 55.0]),
        ("twoway spike y t, horizontal", true, [40.0, 55.0]),
        ("twoway bar y t, horizontal", true, [40.0, 55.0]),
        ("twoway histogram g, bin(5)", true, [1.0, 3.0]),
        // Histograms hold the 0.
        (
            "twoway histogram t, bin(4) frequency recast(spike)",
            false,
            [0.0, 6.0],
        ),
        (
            "twoway histogram t, bin(4) frequency recast(area)",
            false,
            [0.0, 6.0],
        ),
    ] {
        assert_eq!(rc(&mut s, command), 0, "{command}");
        let plot = s.latest_plot().unwrap();
        let axis = if is_x { &plot.x_axis } else { &plot.y_axis };
        assert_close(command, &axis.as_ref().unwrap().domain, &ends);
    }
    // Several y axes.
    let command = "twoway (bar y t) (line low t, yaxis(2)), yscale(range(0 100) axis(2))";
    assert_eq!(rc(&mut s, command), 0);
    let svg = |s: &mut rustata_kernel::StataSession| {
        s.run_script("graph export g.svg, replace").unwrap();
        std::fs::read_to_string(dir.path().join("g.svg")).unwrap()
    };
    assert_eq!(
        s.latest_plot().unwrap().y_axis.as_ref().unwrap().domain,
        [40.0, 55.0]
    );
    // A line at 0 shows once the axis reaches it.
    for (option, n) in [
        ("", 0),
        ("yscale(range(0))", 1),
        ("yscale(range(0) axis(1))", 1),
    ] {
        let command = format!("scatter y t, yline(0) {option}");
        assert_eq!(rc(&mut s, &command), 0);
        assert_eq!(svg(&mut s).matches("rs-refline").count(), n, "{command}");
    }
    // The labels are those of the data, except with `by()` or a number of labels.
    for (option, first, last) in [
        ("", 45.0, 50.0),
        ("ylabel(, format(%3.0f))", 45.0, 50.0),
        ("ylabel(#5)", 0.0, 100.0),
        ("by(b)", 0.0, 100.0),
        ("ylabel(20 41)", 20.0, 41.0),
    ] {
        let command = format!("scatter y t, yscale(range(0 100)) {option}");
        assert_eq!(rc(&mut s, &command), 0);
        let ticks = &s.latest_plot().unwrap().y_axis.as_ref().unwrap().ticks;
        let ends = [ticks[0].value, ticks[ticks.len() - 1].value];
        assert_eq!(ends, [first, last], "{command}");
    }
}

/// Bars, areas and lines that start at 0 are drawn from the end of an axis that does not reach it,
/// and their data stay as they are.
#[test]
fn starts_outside_of_the_axis() {
    let (dir, mut s) = session(DATA);
    for plot in ["bar", "area", "spike", "dropline"] {
        for (var, option) in [("y", ""), ("y", "horizontal"), ("n", ""), ("y", "by(b)")] {
            let command = format!("twoway {plot} {var} t, {option}");
            assert_eq!(rc(&mut s, &command), 0, "{command}");
            s.run_script("graph export g.svg, replace").unwrap();
            let svg = std::fs::read_to_string(dir.path().join("g.svg")).unwrap();
            let marks = svg.split("class=\"rs-marks\"").nth(1).unwrap();
            let marks = marks.split("class=\"rs-axes\"").next().unwrap();
            // Without the colors.
            let marks: String = marks
                .split("=\"#")
                .map(|part| part.trim_start_matches(|c: char| c.is_ascii_hexdigit()))
                .collect();
            let mut numbers = marks
                .split(|c: char| !c.is_ascii_digit() && c != '.' && c != '-')
                .filter_map(|number| number.parse::<f64>().ok());
            // The page is 720 wide, and nothing is left of or above it.
            let is_inside = numbers.all(|n| (0.0..=720.0).contains(&n));
            assert!(is_inside, "{command}: {marks}");
        }
    }
    s.run_script("quietly regress y i.g\nquietly margins g")
        .unwrap();
    for (option, holds_0) in [
        ("", false),
        ("plotopts(base(0))", true),
        ("plotopts(base (0))", true),
        ("plot1(base(0))", true),
        ("plot1o(lcolor(red) base(0))", true),
        ("plot1(lcolor(red))", false),
        ("yscale(range(5))", false),
        ("yscale(range(5)) ylabel(#5)", true),
    ] {
        let command = format!("marginsplot, recast(bar) {option}");
        assert_eq!(rc(&mut s, &command), 0, "{command}");
        let axis = s.latest_plot().unwrap().y_axis.clone().unwrap();
        assert_eq!(axis.domain[0] <= 0.0, holds_0, "{command}: {axis:?}");
    }
    // Only panels can have scales of their own, which leave out the range.
    s.run_script("quietly regress y i.g##i.b\nquietly margins g#b")
        .unwrap();
    for (option, reaches_100) in [
        ("by(b)", true),
        ("by(b) byopts(r(1))", true),
        ("by(b) byopts(r(1) yr)", false),
        ("by(b) byopts(yrescale)", false),
        ("bydimension(b) byopts(res cols(1))", false),
        ("by(b) byopts(xrescale)", true),
        ("byopts(yrescale)", true),
    ] {
        let command = format!("marginsplot, {option} yscale(range(100))");
        assert_eq!(rc(&mut s, &command), 0, "{command}");
        let axis = s.latest_plot().unwrap().y_axis.clone().unwrap();
        assert_eq!(axis.domain[1] == 100.0, reaches_100, "{command}: {axis:?}");
    }
    for option in [
        "by(b) byopts(YRESCALE)",
        "plotopts(base)",
        "plot1opts(BASE(0))",
        "plot1(base)",
    ] {
        let command = format!("marginsplot, recast(bar) {option}");
        assert_eq!(rc(&mut s, &command), 198, "{command}");
    }
    // The data hold the 0, and every bar is as wide as the others.
    assert_eq!(rc(&mut s, "twoway bar y t"), 0);
    let plot = s.latest_plot().unwrap().clone();
    let layers = &plot.metadata["kernel_layers"];
    let layers: Vec<PlotLayer> = serde_json::from_value(layers.clone()).unwrap();
    let PlotLayer::Bar { bars, .. } = &layers[0] else {
        panic!("no bars");
    };
    assert_eq!((bars[0], bars.len()), ((1.0, 40.5), 24));
    let svg = plot.svg.unwrap();
    let bars = svg.split("rs-bar\"").nth(1).unwrap();
    let bars = bars.split("</g>").next().unwrap();
    let widths = bars.split("width=\"").skip(1);
    let widths: Vec<&str> = widths.filter_map(|text| text.split('"').next()).collect();
    let of_bars: Vec<&&str> = widths.iter().filter(|w| **w != "1").collect();
    assert_eq!(of_bars.len(), 24);
    assert!(of_bars.iter().all(|width| *width == of_bars[0]));
}

/// Commands of which only the return code counts.
const CODES: &str = r#"
scatter y t, yscale(range(foo))
scatter y t, yscale(range(0/100))
scatter y t, yscale(range(0(0)5))
scatter y t, yscale(range(a b))
scatter y t, yscale(range(0:100))
scatter y t, yscale()
scatter y t, yscale(log)
scatter y t, yscale(off range(0) alt)
scatter y t, yscale(range(0) axis(0))
scatter y t, yscale(range(0) axis(1) axis(2))
scatter y t, yscale(range(0) axis(1) axis(1))
scatter y t, yscale(range(0) axis(-1))
scatter y t, yscale(range(0) axis(a))
scatter y t, xscale(range(1980q1))
line y tq, xscale(range(1980q1))
line y tq, tscale(range(foo))
line y tq, tscale(range("1980q1"))
line y tq, tscale(range(1980q1, 2010q1))
line y tq, tscale(range(60/160))
line y tq, tscale(range(60 to 160))
line y tq, tscale(range(60(1)160))
line y tq, tscale(range())
line y tq, tscale(range(1980q1) axis(0))
graph bar y, over(b) yscale(range(foo))
scatter y t, ylabel(1 5, axis(0))
scatter y t, ylabel(12 20, axis(1) axis(2))
scatter y t, ylabel(12 20, axis(1 2))
scatter y t, ylabel(12 20, axis(1.5))
scatter y t, ylabel(12 20, axis())
scatter y t, ylabel(12 20, axis(10))
scatter y t, ylabel(12 20, ax(1))
scatter y t, xlabel(1 5, axis(0))
scatter y t, xlabel(1 5, axis(1) axis(1))
scatter y t, xtitle(A, axis(0))
scatter y t, ytitle(A, axis(0))
scatter y t, ytitle(A, axis(1) axis(2))
scatter y t, xline(4, axis(0))
scatter y t, yline(41, axis(0))
scatter y t, yline(41, axis(1))
line y tq, tlabel(120, axis(0))
line y tq, tline(121, axis(0))
scatter y t, xlabel("minmax"7)
scatter y t, xlabel(minmax7)
line y tq, xlabel("minmax"7 "A")
line y tq, tlabel(1990q1 ( 4 ) 1995q1)
line y tq, tlabel(1/1/1990 ( 4 ) 1995q1)
line y tq, tscale(range(1980q1(0)2010q1))
line y tq, tscale(range(1980q1 .a))
line y tq, tscale(range((80)))
line y tq, tscale(range(1980/1))
line y tq, tscale(range(1980q1()2010q1))
line y tq, tscale(range(1980q1(.a)2010q1))
line y tq, tscale(range((1980q1)))
line y td, tscale(range("01jan1985" "01jan2000"))
line y left, tscale(range(1980q1 2010q1))
line y left, tscale(range(100(5)150))
line y late, tscale(range(""))
line y late, tscale(range(1`"3"'0))
line y tq, tscale(range(1980q1,))
line y tq, tscale(range(80 to 90))
line y tq, tscale(range(1980q1) range(2005q1))
line y tq, tscale(range(80) range(60(0)90))
line y tq, tscale(range(1980q1(4 5)2010q1))
line y tg, tscale(range(80(0)150))
line y tg, tscale(range(1980q1))
line y tc, tscale(range(01jan1960))
line y late, tscale(range(60 70 "to" 130))
line y late, tscale(range(" 60(10)130 "))
line y tq, tscale(range(80) range(200))
line y tq, tscale(range(1980q1)) tscale(range(2005q1))
line y late, tscale(range(60(2)130))
line y late, tscale(range(60(0)130))
line y late, tscale(range("60 130"))
line y late, tscale(range(60/130))
line y late, tscale(range(60[2]130))
line y late, tscale(range(60 70 : 130))
line y late, tscale(range(60, 130))
line y late, tscale(range(60(1)160))
line y late, tscale(range(1980q1))
scatter y t, yscale(RANGE(0 100))
scatter y t, yscale(range(0 100), off)
scatter y t, yscale(, range(0))
scatter y t, yscale(range(0),)
scatter y t, yscale(range (0))
scatter y t, yscale(range(0 100) axis)
scatter y t, yscale(range)
scatter y t, xscale(r)
scatter y t, tscale(range)
scatter y t, yscale(range(0) AXIS(1))
scatter y t, yscale(range(0/99 .))
scatter y t, yscale(range(0/98 .a))
scatter y t, yscale(range(`"0 100"'))
scatter y t, yscale(range(`"`"0 100"'"'))
scatter y t, yscale(range(1`"0"'0))
scatter y t, yscale(range(0"100"))
scatter y t, yscale(range("0"100))
scatter y t, yscale(range("0(10)100" 120))
scatter y t, yscale(range("" 0))
scatter y t, ylabel(41 50, axis)
scatter y t, ytitle(A, axis)
scatter y t, yline(45, axis)
graph bar y, over(b) tscale(range(0 200))
graph hbar y, over(b) tscale(range(0 200))
graph box y, over(b) tscale(off)
graph hbox y, over(b) tscale(range(0 200))
graph pie y, over(b) xscale(range(0 200))
graph pie y, over(b) yscale(range(0 200))
graph pie y, over(b) tscale(off)
"#;

#[test]
fn return_codes_of_scales() {
    let commands: Vec<String> = lines(CODES).map(String::from).collect();
    let stata = recorded_by("graph_axis_codes", DATA, &commands, |_| String::new());
    let (_dir, mut s) = session(DATA);
    // Stata takes these; here they are not supported.
    for command in [
        "line y tq, tscale(range(\"80\" \"200\"))",
        "line y late, tscale(range(\"60\" \"130\"))",
        "line y late, tscale(range(\"60\" .a))",
        "line y tq, tscale(range(80) range(\"200\"))",
    ] {
        assert_eq!(rc(&mut s, command), 121, "{command}");
    }
    let codes = commands.iter().zip(stata);
    let unlike: Vec<_> = codes
        .map(|(command, (expected, _))| (command, rc(&mut s, command), expected))
        .filter(|(_, code, expected)| code != expected)
        .collect();
    assert!(unlike.is_empty(), "{unlike:#?}");
}
