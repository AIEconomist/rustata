//! Weights of `twoway` plots and `graph matrix`, and the rows that the panels of `by()` read,
//! against Stata 19.5.

use super::placement_and_overlays::{layers, lines, rc, recorded_by, session};
use rustata_kernel::{PlotLayer, StataSession};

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
gen o = w * (_n != 6)
replace o = . in 8
gen n = cond(_n == 5, -2, w)
gen f = w / 2
gen v = 1000 ^ (_n / 7)
gen str3 s = \"a\" + string(_n)
gen p = cond(b == 1, t / 2, 7 + (t + 1) / 2)
label define bl 1 \"P1\" 2 \"P2\"
label values b m bl
tsset t";

/// One plot for each kind of markers, and each rule of their sizes.
const SIZES: &str = r#"
scatter y x [aw=w]
scatter y x [aw=o]
scatter y x [aw=n]
scatter y x [aw=v]
scatter y x [fw=f] if x > 3
scatter y x [pw=5]
scatter y z x [aw=w^2] in 2/11
scatter y x [aw=sum(1)] if x > 3
scatter y x [aw=L.w]
twoway connected y x [aw=w], sort
twoway dropline y x [aw=n]
twoway dropline y x [aw=w], horizontal
twoway rscatter y z x [aw=w] if !missing(y)
twoway rconnected y z x [aw=o] if !missing(y)
twoway line y x [aw=w], recast(scatter)
twoway mband y x [aw=n], recast(scatter)
twoway (scatter y x [aw=w]) (scatter z x [aw=v]) (scatter t x)
twoway (scatter y x [aw=w]) (lfit y x [aw=f]) (line z x [aw=n])
histogram x, addplot(scatter t y [aw=w])
scatter y x [aw=w], msize(large)
scatter y x [aw=w], msize(tiny) msize(*.5)
scatter y x [aw=w], msize(2)
scatter y x [aw=w], msize(3pt)
scatter y x [aw=w], msize(nosuch)
scatter y z x [aw=w], msize(large tiny)
scatter y z x [aw=w], msize(large)
scatter y z x [aw=w], msize(huge ..)
scatter y z x [aw=w], msize(. vsmall)
scatter y x [aw=w], mlabel(s)
scatter y x [aw=0], mlabel(s)
scatter y z x [aw=w], mlabel(s)
scatter y z x [aw=w], mlabel("" s)
scatter y x [aw=w], mlabel()
scatter y x [aw=w], msi(large) msize()
scatter y x [aw=w], mlabel(s) mlabel("")
"#;

/// Matrices, whose normal markers are larger, and graphs with panels, where all are smaller.
const RELATIVE: &str = r#"
graph matrix y x z [aw=w]
graph matrix y x z [aw=o], half
graph matrix y x [aw=v]
graph matrix y x [fw=w] if t > 4
scatter y x [aw=w], by(b)
scatter y x [aw=_n], by(b)
scatter y x [aw=sum(1)], by(b)
scatter y x [aw=w[_n-1]] if x > 2, by(b)
scatter y x [aw=w] in 3/11, by(b)
scatter y x [aw=w] if _n > 5, by(b)
scatter y x [aw=w] if t > 2, by(m)
scatter y x [aw=w] in 2/12, by(m, missing)
scatter y x [aw=_n], by(b, total)
scatter y x [aw=w] in 3/11, by(b, total)
scatter y x [aw=w] in 1/3, by(m, total)
scatter y x [aw=w] in 12/14, by(m, total)
twoway (scatter y x [aw=w]) (line y x) in 4/12, by(b, total)
"#;

/// The radii of all circles of the graph, which Stata draws twice: with and without the outline.
fn radii(i: usize) -> String {
    format!(
        "if c{i} == \"0\" {{
  quietly graph export g.svg, replace
  file open svg using g.svg, read text
  file read svg line
  while r(eof) == 0 {{
    if regexm(`\"`macval(line)'\"', `\"<circle.* r=\"([0-9.]+)\"\"') {{
      scalar c{i} = c{i} + \" \" + regexs(1)
    }}
    file read svg line
  }}
  file close svg
}}
"
    )
}

/// The size of each marker of the kernel, `1` for a normal one.
fn sizes(session: &StataSession) -> Vec<f64> {
    let plot = session.latest_plot().unwrap();
    let sized = plot.metadata.get("marker_sizes");
    let mut out = Vec::new();
    for (i, layer) in layers(session).iter().enumerate() {
        let count = match layer {
            PlotLayer::Scatter { points, .. } | PlotLayer::Connected { points, .. } => points.len(),
            PlotLayer::Rcap { intervals, .. } => intervals.len(),
            _ => 0,
        };
        match sized.and_then(|sized| sized.get(i.to_string())) {
            Some(sizes) => {
                let sizes = sizes.as_array().unwrap();
                assert_eq!(sizes.len(), count);
                out.extend(sizes.iter().filter_map(|size| size.as_f64()));
            }
            None => out.extend(vec![1.0; count]),
        }
    }
    out
}

/// Compare the markers of `commands`, with sizes relative to the largest one if `is_relative`.
fn compare(case: &str, commands: &str, is_relative: bool) {
    let commands: Vec<String> = lines(commands).map(String::from).collect();
    let stata = recorded_by(case, DATA, &commands, radii);
    let (_dir, mut s) = session(DATA);
    for (command, (stata_rc, circles)) in commands.iter().zip(stata) {
        assert_eq!((stata_rc, rc(&mut s, command)), (0, 0), "{command}");
        let kernel = sizes(&s);
        // The keys of the legend come after the markers.
        let stata = circles.chunks(2).map(|pair| pair[0].min(pair[1]) / 16.875);
        let stata: Vec<f64> = stata.take(kernel.len()).collect();
        assert_eq!(stata.len(), kernel.len(), "{command}");
        let largest = |sizes: &[f64]| match is_relative {
            true => sizes.iter().copied().fold(0.0, f64::max),
            false => 1.0,
        };
        let units = (largest(&stata), largest(&kernel));
        for (a, b) in stata.iter().zip(&kernel) {
            let (a, b) = (a / units.0, b / units.1);
            let is_near = (a - b).abs() < 0.021 + 0.005 * b;
            assert!(is_near, "{command}\nStata  {stata:?}\nkernel {kernel:?}");
        }
    }
}

#[test]
fn markers_grow_with_their_weights() {
    compare("graphs_marker_sizes", SIZES, false);
}

#[test]
fn panels_read_weights_in_their_own_order() {
    compare("graphs_marker_sizes_by_panel", RELATIVE, true);
}

/// The files that `graph export` writes have the sizes too.
#[test]
fn exported_markers_have_their_sizes() {
    let (dir, mut s) = session(DATA);
    let mut radii = |command: &str| {
        s.run_script(&format!("{command}\ngraph export g.svg, replace"))
            .unwrap();
        let svg = std::fs::read_to_string(dir.path().join("g.svg")).unwrap();
        let radius = |mark: &str| {
            let text = mark.split(" r=\"").nth(1).unwrap();
            text.split('"').next().unwrap().parse::<f64>().unwrap()
        };
        svg.split("<circle").skip(1).map(radius).collect::<Vec<_>>()
    };
    let normal = [3.0; 4];
    // `3 * (.25 + .75 * 1.5 * sqrt(t))`: the outline of a marker does not grow.
    let sized = [4.125, 5.523, 6.596, 7.5];
    let twice = [7.5, 10.296, 12.441, 14.25];
    for (command, expected) in [
        ("scatter t t in 1/4", normal),
        ("scatter t t [aw=t] in 1/4", sized),
        ("twoway connected t t [aw=t] in 1/4", sized),
        ("twoway dropline t t [aw=t] in 1/4", sized),
        ("twoway scatter t t [aw=t] in 1/4, mlabel(s)", normal),
        ("graph matrix t x [aw=t] in 1/4, half msize()", sized),
        ("graph matrix t x [aw=t] in 1/4, half msize(*2)", twice),
        ("graph matrix t x [aw=t] in 1/4, half mla(s) mla()", normal),
    ] {
        let drawn = radii(command);
        // `graph matrix` has a key.
        let keys = usize::from(command.contains("matrix"));
        assert_eq!(drawn.len(), 4 + keys, "{command}");
        for (a, b) in drawn.iter().zip(expected) {
            assert!((a - b).abs() < 0.011, "{command}: {a} {b}");
        }
    }
    // Both ends of an interval, and nothing for a negative weight.
    let pairs = radii("twoway rcapsym t z t [aw=t - 1.5] in 1/4");
    assert_eq!(pairs.len(), 6);
    assert!(pairs[0] == pairs[1] && pairs[4] == pairs[5] && pairs[1] < pairs[4]);
}

/// Pairs of graphs with the same picture in Stata's SVG files: conditions and weights read the
/// rows in the order of `by()`, and fits read their weights in their own rows of each panel.
const SAME: &str = r#"
twoway line y x in 3/11, by(b) => twoway line y x if inrange(p, 3, 11), by(b)
twoway line y x if _n > 9, by(b) => twoway line y x if p > 9, by(b)
twoway lfit y x in 3/11, by(b) => twoway lfit y x if inrange(p, 3, 11), by(b)
twoway histogram y in 3/11, by(b) => twoway histogram y if inrange(p, 3, 11), by(b)
twoway lfit y x [aw=_n], by(b) => twoway lfit y x [aw=p], by(b)
twoway kdensity y [aw=_n], by(b) => twoway kdensity y [aw=p], by(b)
twoway histogram y [fw=_n], by(b) => twoway histogram y [fw=p], by(b)
twoway lfit y x [aw=sum(1)], by(b) => twoway lfit y x [aw=p - 7 * (b == 2)], by(b)
twoway histogram y [fw=sum(1)], by(b) => twoway histogram y [fw=p - 7 * (b == 2)], by(b)
twoway lfit y x [aw=sum(1)] if t > 4 => twoway lfit y x [aw=t - 4] if t > 4
twoway lpoly y x [aw=sum(1)] if t > 4 => twoway lpoly y x [aw=t - 4] if t > 4
twoway (histogram y [fw=sum(1)]) (line y x) if t > 4 => twoway (histogram y [fw=t - 4]) (line y x) if t > 4
twoway lfit y x [aw=sum(1)] if b == 1, by(m, total) => twoway lfit y x [aw=t / 2 - 1 - (t > 12)] if b == 1, by(m, total)
twoway mband y x [aw=w] => twoway mband y x
twoway area y x [aw=n] => twoway area y x
xtline y in 3/11, i(b) t(t) => xtline y if inrange(t, 3, 11), i(b) t(t)
"#;

#[test]
fn conditions_and_weights_of_fits_follow_the_panels() {
    let (_dir, mut s) = session(DATA);
    let names = |s: &StataSession| s.dataset().variables().len();
    let before = names(&s);
    for line in lines(SAME) {
        let (one, other) = line.split_once(" => ").unwrap();
        assert_eq!(rc(&mut s, one), 0, "{one}");
        let drawn = layers(&s);
        assert_eq!(rc(&mut s, other), 0, "{other}");
        assert!(!drawn.is_empty() && drawn == layers(&s), "{one}");
    }
    assert_eq!(names(&s), before);
}

/// The panels that are shown: the conditions of an only plot choose them.
const PANELS: &str = r#"
twoway scatter y x if b == 1, by(b) => P1
twoway scatter y x if b == 1, by(b, total) => P1|Total
twoway (scatter y x if b == 1) (line y x), by(b) => P1|P2
twoway (scatter y x if b == 1) (line y x) if b == 1, by(b) => P1
twoway (scatter y x if 0) (line y x if 0), by(b, total) => P1|P2|Total
twoway (scatter y x if b == 1) if x > 2, by(b) => P1|P2
twoway (scatter y x if 0) in 1/12, by(b) => P1|P2
twoway (lpoly y x if b == 1) if x > 2, by(b) => P1
twoway lfit y x if b == 2, by(b) => P2
twoway histogram y if b == 1, by(b) => P1
twoway scatter y x in 1/3, by(m, total) => P1
twoway scatter y x in 14, by(m, total) => Total
twoway contourline z y x in 12/14, by(m, total) => Total
"#;

#[test]
fn an_only_plot_chooses_the_panels() {
    let (_dir, mut s) = session(DATA);
    for line in lines(PANELS) {
        let (command, stata) = line.split_once(" => ").unwrap();
        assert_eq!(rc(&mut s, command), 0, "{command}");
        let panels = s.latest_plot().unwrap().panels.iter();
        let panels: Vec<&str> = panels.map(|panel| panel.label.as_str()).collect();
        assert_eq!(panels.join("|"), stata, "{command}");
    }
}

/// The plots that are added to a graph of `meta` stay in it.
#[test]
fn weighted_plots_can_be_added_to_meta_graphs() {
    let data = "input es se w\n.2 .1 1\n.5 .2 4\n-.1 .15 9\n.4 .3 2\nend\nmeta set es se";
    let (_dir, mut s) = session(data);
    let mut drawn = |plot: &str| {
        let command = format!("meta funnelplot, addplot({plot})");
        assert_eq!(rc(&mut s, &command), 0, "{command}");
        layers(&s)
    };
    let plain = drawn("scatter se es");
    assert_eq!(plain.len(), 1);
    assert_eq!(drawn("scatter se es [aw=w]"), plain);
    assert_eq!(drawn("line se es, yaxis(2)").len(), 1);
}

/// The return codes of Stata, and of what is not drawn yet.
#[test]
fn weights_without_a_size_are_errors() {
    let (_dir, mut s) = session(DATA);
    for (command, expected) in [
        ("scatter y x [aw=0]", 198),
        ("scatter y x [aw=.]", 198),
        ("scatter y x [aw=-1]", 198),
        ("scatter y x [aw=w] if 0", 198),
        ("scatter y x [aw=w * (b == 1)], by(b)", 198),
        ("twoway (scatter y x [aw=w] if b == 1) if t, by(b)", 198),
        ("twoway pccapsym y x z t [aw=0]", 198),
        ("histogram y, addplot(scatter x y [aw=0])", 198),
        ("graph matrix y x [aw=0]", 198),
        ("graph matrix y x [aw=0], mlabel(s)", 0),
        ("graph matrix y x [aw=n]", 402),
        ("graph matrix y x [aw=n] if t > 5", 0),
        ("graph matrix y x [fw=f]", 401),
        ("graph matrix y x [iw=w]", 101),
        ("tsline y [aw=n]", 402),
        ("tsline y [aw=n] if t > 5", 0),
        ("tsline y [fw=f]", 401),
        ("twoway line y x [aw=n]", 0),
        ("twoway line y x [aw=w] if 0", 0),
        ("twoway line y x [iw=w]", 101),
        ("twoway mspline y x [iw=w]", 101),
        ("twoway bar y x [aw=s]", 109),
        ("scatter y x [aw=nosuch]", 111),
        ("scatter y x [aw=w], mlabel(nosuch)", 111),
        // Nothing to draw.
        ("twoway scatter y x if 0", 0),
        ("twoway scatter y x if 0, by(b)", 198),
        ("twoway function y = x if 0, by(b)", 198),
        ("twoway mband y x if 0", 198),
        ("twoway (mspline y x if b == 1) (line y x), by(b)", 198),
        ("twoway mspline y x if t == 4", 0),
        ("xtline y if 0, i(b) t(t)", 2000),
        // The order of `by()` is not that of the lags.
        ("scatter y x [aw=L.w], by(b)", 5),
        ("scatter y x if L.w > 3, by(b)", 5),
        ("twoway line L.y t, by(b)", 5),
        ("twoway line L.y t, by(t)", 0),
        // Not drawn yet: Stata draws both.
        ("twoway kdensity y [aw=sum(1)]", 199),
        ("twoway lfitci y x [aw=sum(1)]", 199),
        ("histogram x, addplot(lfit y x [aw=sum(1)] if t > 4)", 199),
        ("gen __twoway_weight0 = 1", 0),
        ("twoway lfit y x [aw=w + 1], by(b)", 0),
        ("gsort -t", 0),
        ("scatter y x if L.w > 3, by(t)", 5),
    ] {
        assert_eq!(rc(&mut s, command), expected, "{command}");
    }
}
