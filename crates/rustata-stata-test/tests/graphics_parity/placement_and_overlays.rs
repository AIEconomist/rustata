//! Where `graph bar`, `box` and `dot` put their bars, the plots of `addplot()`, the curves of
//! `histogram`, and the cuts that `zlabel()` gives a contour plot, against Stata 19.5.

use rustata_kernel::{Orientation, PlotLayer, StataSession};
use rustata_stata_test::{
    DiffCase, DifferentialEngine, ExecutionMode, GoldenStore, LocalStataEngine, ScalarValue,
    load_run_golden, scalar_key, should_update_golden,
};
use tempfile::{TempDir, tempdir};

/// The commands of a list, one per line.
pub(super) fn lines(list: &str) -> impl Iterator<Item = &str> {
    list.lines().map(str::trim).filter(|line| !line.is_empty())
}

/// What Stata plots for each of `commands` on `data`: the return code, and `columns` of serset
/// `k`, row by row, without the rows that miss the first column. `keep` selects rows.
pub(super) fn recorded(
    case_id: &str,
    data: &str,
    commands: &[String],
    (k, columns, keep): (usize, &str, &str),
) -> Vec<(i32, Vec<f64>)> {
    recorded_by(case_id, data, commands, |i| {
        format!(
            "capture serset set {k}
if _rc == 0 & c{i} == \"0\" {{
  preserve
  serset use, clear
  unab all : _all
  tokenize `all'
  quietly drop if missing(`1')
  capture quietly keep if {keep}
  forvalues r = 1/`=_N' {{
    foreach c in {columns} {{
      scalar c{i} = c{i} + \" \" + string(``c''[`r'], \"%14.0g\")
    }}
  }}
  restore
}}
"
        )
    })
}

/// The return code of each of `commands`, and the numbers that the lines `observe(i)` add to the
/// scalar `c{i}`.
pub(super) fn recorded_by(
    case_id: &str,
    data: &str,
    commands: &[String],
    observe: impl Fn(usize) -> String,
) -> Vec<(i32, Vec<f64>)> {
    let mut script = format!("clear\n{data}\n");
    for (i, command) in commands.iter().enumerate() {
        script.push_str(&format!(
            "capture graph drop _all
capture serset clear
capture serset reset_id
capture {command}
scalar c{i} = string(_rc)
{}",
            observe(i)
        ));
    }
    script.push_str("* @OBSERVE\n");
    let keys: Vec<String> = (0..commands.len())
        .map(|i| scalar_key::scalar(&format!("c{i}")))
        .collect();
    let case = DiffCase::workflow(case_id, script).optional_scalars(keys.clone());
    let store = GoldenStore::workspace_default();
    let run = match ExecutionMode::from_env().unwrap() {
        ExecutionMode::Live => {
            let stata = LocalStataEngine::from_env().unwrap();
            let run = stata.execute_run(&case).unwrap();
            if should_update_golden() {
                store.save_run(&case, stata.name(), &run).unwrap();
            }
            run
        }
        ExecutionMode::GoldenOnly => load_run_golden(&store, case_id).unwrap(),
    };
    assert!(run.eof_completed && run.eof_rc == 0, "Stata failed");
    let list = |key: &String| {
        let Some(ScalarValue::String(list)) = run.checkpoints[0].scalars.get(key) else {
            panic!("{key} is not recorded");
        };
        let mut words = list.split_whitespace();
        let rc = words.next().unwrap().parse().unwrap();
        (rc, words.map(|w| w.parse().unwrap_or(f64::NAN)).collect())
    };
    keys.iter().map(list).collect()
}

pub(super) fn session(data: &str) -> (TempDir, StataSession) {
    let dir = tempdir().unwrap();
    let mut session = StataSession::new(dir.path());
    session.run_script(data).unwrap();
    (dir, session)
}

/// The layers of the latest graph, also those the kernel keeps in the metadata.
pub(super) fn layers(session: &StataSession) -> Vec<PlotLayer> {
    let plot = session.latest_plot().unwrap();
    let kept = plot.metadata.get("kernel_layers");
    let kept = kept.map(|kept| serde_json::from_value(kept.clone()).unwrap());
    kept.unwrap_or_else(|| plot.layers.clone())
}

/// The keys of the legend that is shown: the number of the layer and the text.
pub(super) fn legend(session: &StataSession) -> Vec<(usize, String)> {
    let plot = session.latest_plot().unwrap();
    let order = plot.metadata["legend_order"].as_array().unwrap().iter();
    let order = order.filter(|_| plot.legend.show);
    let order = order.map(|k| k.as_u64().unwrap() as usize);
    order.map(|k| (k, plot.legend.labels[k].clone())).collect()
}

pub(super) fn rc(session: &mut StataSession, command: &str) -> i32 {
    session.eval(command).map_or_else(|e| e.rc(), |_| 0)
}

pub(super) fn assert_close(what: &str, kernel: &[f64], stata: &[f64]) {
    let same = |(a, b): (&f64, &f64)| (a - b).abs() <= 1e-6 * (1.0 + b.abs());
    let all = kernel.len() == stata.len() && kernel.iter().zip(stata).all(same);
    assert!(all, "{what}\nkernel {kernel:?}\nStata  {stata:?}");
}

const CUTS: &str = r#"
zlabel(10 25 40); zlabel(0 ( 10 ) 50); zlabel(50 ( -10 ) 0); zlabel(0(-10)50); zlabel(0(20)50);
zlabel(0(10)5); zlabel(0(10)50 33(1)35); zlabel(25 0(10)50); zlabel(25, format(%9.1f)add);
zlabel(25, ad); zlabel(25, noadd); zlabel(none); zlabel(none 25); zlabel(none 25, add);
zlabel(0(10)50) zlabel(none, add); zlabel(10 40) zlabel(none, add); zlabel(25 #5); zlabel(#5 #4);
zlabel(#5 20 20); zlabel(10 20 20 30); zlabel(#1); zlabel(#3); zlabel(#4); zlabel(#6);
zlabel(#11); zlabel(#12); zlabel(#x); zlabel(##5); zlabel(##5, add); zlabel(. 25); zlabel(minmax);
zlabel(minmax 25); zlabel(10 40) zlabel(minmax, add); zlabel(10 40) zlabel(#5, add);
zlabel(#3) zlabel(5, add); zlabel(10 40) zlabel(, format(%9.1f)); zlabel(10 abc);
ccuts(10 20 20 30)
"#;

/// The ends of `z` in each group of the contour data.
const RANGES: &str = "0,60 \\ 3.03,14.05 \\ -.603,5.175 \\ 60,428 \\ -145.9,-30.7 \\ 36.7,322.2 \\ .3,2.18 \\ \
    -6.79,-.56 \\ 0,4.6 \\ .0042,.0234 \\ 448.5,1640.6 \\ -1.667,-.446";

/// Every line of `contourline` over a plane that rises with `x` stands at its cut.
#[test]
fn labels_of_the_z_axis_are_the_cuts() {
    let data = format!(
        "set obs 48\ngen g = ceil(_n / 4)\ngen x = 60 * mod(_n, 2)\ngen y = mod(_n - 1, 4) > 1
matrix R = ({RANGES})\ngen double z = R[g, 1 + (x > 0)]"
    );
    let cuts = lines(CUTS).flat_map(|line| line.split_terminator(';'));
    let cuts = cuts.map(|cut| (1, cut.trim().to_string()));
    let rounded = |n| (1..=12).map(move |g| (g, format!("zlabel(#{n})")));
    let commands: Vec<String> = cuts
        .chain([5, 3, 8].into_iter().flat_map(rounded))
        .map(|(g, cut)| format!("twoway contourline z y x if g == {g}, {cut}"))
        .collect();
    // Serset 1 holds z, y, x and the level.
    let pick = (1, "4 3", "`4' != `4'[_n-1]");
    let stata = recorded("graphs_contour_labels", &data, &commands, pick);
    let (_dir, mut s) = session(&data);
    for (command, (stata_rc, expected)) in commands.iter().zip(&stata) {
        assert_eq!(rc(&mut s, command), *stata_rc, "{command}");
        if *stata_rc != 0 {
            continue;
        }
        let mut kernel = Vec::new();
        for (level, layer) in layers(&s).iter().rev().enumerate() {
            let PlotLayer::Line { points, .. } = layer else {
                panic!("{command}: {layer:?}");
            };
            if let Some((x, _)) = points.first() {
                kernel.extend([level as f64 + 1.0, *x]);
            }
        }
        assert_close(command, &kernel, expected);
    }
}

const CHART_DATA: &str = "\
set obs 24
gen g = mod(_n, 3) + 1
gen h = mod(_n, 2)
gen x = _n + 10 * (g == 1)
gen y = 2 * _n - 9 * h
gen k = 1 + mod(_n * _n, 4) + h if _n < 23
gen t = 1
gen m = y if g > 1
gen n = y if g < 3
gen w = 30 * (g != 2) - 2 * _n
label define gl 1 \"one\" 2 \"two\" 3 \"three\"
label values g gl";

const CHARTS: &str = r#"
graph bar x y, over(g)
graph bar x y, over(g) horizontal
graph bar x y, over(g) vertical horiz
graph bar x y, over(g) ver
graph bar x y, over(g) ho
graph hbar x y, over(g) vert
graph hbar x y, over(g)
graph dot x y, over(g) vertical
graph bar x y, ascategory
graph bar x y, over(g) asc
graph hbar x y, over(g) over(h) ascategory
graph bar x y, over(g) ascategory yvaroptions(descending)
graph bar x y, over(g, sort(1)) ascategory stack
graph bar x y, over(g) ascategory asyvars
graph bar x y, over(g) asyvars
graph bar x, over(g) asy ascategory
graph bar x, over(g) over(h) asyvars
graph bar (count) x (sum) y if g < 3, over(g, descending) ascategory
graph bar, over(g) horizontal ascategory
graph box x y, over(g) horizontal
graph hbox x y, over(g) vertical
graph box x y, ascategory
graph hbox x y, over(g) ascategory
graph box x y, over(g) ascategory yvar(descending)
graph bar x, over(g, relabel(1 "A" 2))
graph bar x, over(g, relabel(a "A"))
graph bar x, over(g, relabel(1 "A") relabel(2 "B"))
graph bar x, over(g, missing)
graph bar x, over(g, desc bogus)
graph bar x, over(g, tot lab(angle(45)) ax(off) gap(5) des)
graph bar x, over(g) missing
graph bar x, over(k) over(h) missing
graph box x, over(k) missing
graph bar x, over(g, sort(1)) over(h)
graph bar x, over(g, sort(1) descending) over(h)
graph bar x, over(g, sort(x)) over(h, sort(1) descending)
graph bar x y, over(g) over(h, sort(2))
graph bar (sum) x, over(g, sort((median) y) descending) over(h, sort((sum) y)) nofill
graph bar x, over(h, sort(t) descending) over(g, sort(t) descending)
graph bar y if g != 2 | h == 0, over(g) over(h, sort((sum) x))
graph bar y if _n > 19, over(h) over(g, sort((sum) k))
graph bar y, over(g) over(k, sort(3)) asyvars
graph hbar x if g != h, over(g, sort(1)) over(h)
graph box y, over(g, sort(1)) over(h)
graph box x, over(k) over(h, sort(1) descending)
graph bar x, over(g, nolabel) asyvars yvaroptions(descending)
graph box x if g != h, over(g, total sort(1)) over(h)
graph box x y, over(g, sort(2)) over(h, total sort(1) descending)
graph box m, over(g, total descending) over(h) asyvars nofill
graph hbox x [fw = g], over(k, total) missing
graph bar w y, over(g, sort(1)) percentages
graph bar y w, over(g, sort(2) descending) percentages
graph bar w y, over(h) over(g, sort(1)) percentages
graph bar x y, over(g, sort(1)) over(h, sort(1)) percentages
graph bar x, over(g, sort(0) descending)
graph bar m x, over(g, sort(1)) cw
graph bar x, over(g, relabel(1.5 "A"))
graph bar x, over(g, relabel(1 a-b))
graph bar x, over(g, relabel(1 -2))
graph bar x y, yvaroptions(relabel(1 "A")) yvaroptions(descending)
graph bar x y, over(g) yvaroptions(nolabel)
graph bar x, over(g, descending) ascategory yvaroptions(relabel(1 "A"))
graph bar x, over(g, descending) ascategory yvaroptions(sort(1))
graph bar x, over(g, sort(1)) ascategory
graph box x, over(g, sort(1)) over(h) ascategory
graph bar x, over(g, relabel(1 "A")) ascategory
graph bar x y, over(g) over(h) ascategory yvaroptions(descending)
graph bar x y, over(g) over(h) over(k)
"#;

/// The heights of the bars and the medians of the boxes of a panel in the order of the axis, from
/// the left or from the bottom.
pub(super) fn heights(session: &StataSession, panel: Option<&str>) -> Vec<f64> {
    let is_row_of_boxes = |layer: &PlotLayer| matches!(layer, PlotLayer::Rcap { style, .. } if style.marker.is_some());
    let on_side = session.latest_plot().unwrap().orientation == Orientation::Horizontal
        || layers(session).iter().any(is_row_of_boxes);
    // `(place, series, height)`
    let mut kernel: Vec<(f64, isize, f64)> = Vec::new();
    for (series, layer) in layers(session).into_iter().enumerate() {
        if layer.panel() != panel {
            continue;
        }
        let series = if on_side { -1 } else { 1 } * series as isize;
        match layer {
            PlotLayer::Bar {
                bars, bar_width, ..
            } => {
                // A chart on its side without panels counts its rows from the top.
                let place = |x: f64| if bar_width.is_none() { -x } else { x };
                kernel.extend(bars.iter().map(|&(x, v)| (place(x), series, v)));
            }
            PlotLayer::Rcap { .. } => {}
            PlotLayer::Scatter { points, .. } => {
                let place = |&(x, v): &(f64, f64)| if on_side { (v, 0, x) } else { (x, 0, v) };
                kernel.extend(points.iter().map(place));
            }
            other => panic!("{other:?}"),
        }
    }
    kernel.sort_by(|a, b| a.partial_cmp(b).unwrap());
    kernel.into_iter().map(|bar| bar.2).collect()
}

#[test]
fn bars_and_boxes_stand_where_stata_puts_them() {
    let commands: Vec<String> = lines(CHARTS).map(String::from).collect();
    let pick = (0, "1", "_box_sort == 1");
    let stata = recorded("graphs_bar_placement", CHART_DATA, &commands, pick);
    let (_dir, mut s) = session(CHART_DATA);
    for (command, (stata_rc, mut expected)) in commands.iter().zip(stata) {
        assert_eq!(rc(&mut s, command), stata_rc, "{command}");
        if stata_rc != 0 {
            continue;
        }
        if command.ends_with("percentages") {
            // Stata makes the shares of the two bars when it draws them.
            for pair in expected.chunks_mut(2) {
                let sum = pair[0].abs() + pair[1].abs();
                pair.iter_mut().for_each(|v| *v *= 100.0 / sum);
            }
        }
        let kernel = heights(&s, None);
        assert_close(command, &kernel, &expected);
    }
}

const RELABELLED: &str = r#"
bar x, over(g, relabel(1 "A" 2 "B")) => A|B|three => mean of x
bar x, over(g, relabel(1 "A" 2 "B") descending) => three|B|A => mean of x
bar x, over(g, relabel(1 "A" 2 "B") sort(1)) => B|three|A => mean of x
bar x, over(g, rel(1 A 7 B 0 C)) => A|two|three => mean of x
bar x, over(g, relabel(1 `" "A" "line 2" "' 2 "")) => A line 2|2|three => mean of x
bar x, over(g, reverse) over(h) => three 1|two 1|one 1|three 0|two 0|one 0 => mean of x
bar x y, over(g, reverse) ascategory => mean of y three|mean of x three|mean of y two|mean of x two|mean of y one|mean of x one =>
box x, over(g) over(h, rev) => three 1|two 1|one 1|three 0|two 0|one 0 => x
bar x, over(g, relabel(1 "A" 2 "B")) asyvars => => A|B|three
bar x, over(g) asyvars yvar(relabel(1 "A" 2 "B")) => => A|B|three
bar x, over(g) ascategory yvar(relabel(1 "A" 2 "B")) => A|B|three => mean of x
bar x, over(g) yvar(relabel(1 "A" 2 "B")) => one|two|three => mean of x
bar (p50) x (count) y, over(h) => 0|1 => p 50 of x|count of y
box x y, over(h) yvar(relabel(1 "A" 2 "B")) => 0|1 => A|B
box x y, yvar(relabel(1 "A" 2 "B")) => => A|B
box x y, ascategory yvar(relabel(1 "A" 2 "B")) => A|B =>
box x y, over(h) ascategory yvar(relabel(1 "A" 2 "B")) => A 0|B 0|A 1|B 1 =>
box x y, over(h, relabel(1 "D")) asyvars => 0|1 => D|y
bar x, over(g, relabel(1"A"2"B")) => A|B|three => mean of x
bar x, over(g, relabel(1/3 "A")) => /|two|A => mean of x
bar m, over(h, sort(1) descending) over(g) asyvars => one|two|three => 0|1
box x if g == 1, over(m) over(h) asyvars => 0|1 =>
bar x, over(g, nolabel) ascategory => 1|2|3 => mean of x
bar x, over(g, relabel(1 "A")) over(h) asyvars ascategory => 0|1 => A|two|three
bar m, over(g, relabel(1 "A" 2 "B")) => A|B|three => mean of m
bar m, over(g, relabel(1 "A" 2 "B")) nofill => B|three => mean of m
bar x m, over(g, relabel(1 "A" 2 "B")) cw => B|three => mean of x|mean of m
box m, over(g, relabel(1 "A" 2 "B")) cw => B|three => m
box x, over(g, total) ascategory => one|two|three|(total) => x
box x n, over(g, total relabel(3 "C" 4 "D")) cw => one|two|C => x|n
bar x y, over(h, relabel(1 "")) yvar(relabel(2 "")) => 1|1 => mean of x|2
bar x, over(g) over(h) over(t) => 0 1|1 1 => one|two|three
bar (count) m if g == 1, over(h) asyvars => => 0|1
box m, over(g, total relabel(3 "C")) cw => two|C|(total) => m
box m, over(g, total relabel(3 "C")) asyvars cw => => two|three|C
box m, over(g, relabel(1 "A" 2 "B")) asyvars cw => => A|B
bar (sum) m, over(g) nofill => one|two|three => sum of m
bar x, over(g, relabel(1 "A")) asyvars yvar(relabel(2 "B")) => => A|two|three
bar x y, over(g) over(h) ascategory yvar(relabel(1 "A")) => A 0|two 0|three 0|A 1|two 1|three 1 => mean of x|mean of y
"#;

/// Black-box Stata 19.5, read off its SVG export: the texts of the categories and of the legend.
#[test]
fn relabel_renames_categories_and_y_variables() {
    let (_dir, mut s) = session(CHART_DATA);
    for line in lines(RELABELLED) {
        let mut parts = line.split("=>").map(str::trim);
        let command = parts.next().unwrap();
        assert_eq!(rc(&mut s, &format!("graph {command}")), 0, "{command}");
        let plot = s.latest_plot().unwrap();
        let kind = ["boxes", "bars"][usize::from(command.starts_with("bar"))];
        for key in ["categories", "series"] {
            let texts = plot.metadata[kind][key].as_array().unwrap().iter();
            let texts: Vec<&str> = texts.map(|text| text.as_str().unwrap()).collect();
            assert_eq!(texts.join("|"), parts.next().unwrap(), "{command}: {key}");
            // The first layers are those of the legend, in the colours of the series.
            if key == "series" {
                for slot in 0..texts.len() {
                    let layer = &plot.layers[slot];
                    assert_eq!(layer.palette_slot(), Some(slot as u8), "{command}");
                }
            }
        }
    }
}

const TURNED: &str = "
bar x y, over(h) yvar(descending) => true
bar x y, over(h, reverse) => true
bar x y, over(h, reverse) yvar(descending) => false
box x y, over(h) yvar(descending) => true
bar w if g == 2, over(h, sort(1)) asyvars percentages => false
box x y, over(h, relabel(1 A)) asyvars yvar(descending) => false
";

const REFUSED: &str = "
box x, over(g) ascategory yvar(total)
box x, over(g, total) asyvars ascategory
box x, over(g, total sort(y))
box x, over(g, sort(y))
box x y, over(g, total) asyvars
box x, over(g) over(h, total) asyvars
bar x y, over(g) yvar(sort(1))
bar x y, over(g) over(h, descending) asyvars
bar x y, over(g, relabel(1 A)) asyvars ascategory
bar x, over(g) asyvars ascategory yvar(descending)
bar x, over(g, sort(1)) over(h) asyvars stack
bar x, over(g) over(h) over(t) ascategory
bar x, over(e) missing
bar x, over(z) missing
";

/// Black-box Stata 19.5, read off its SVG export: whether `y` stands left of `x`.
#[test]
fn y_variables_can_be_turned_around() {
    let (_dir, mut s) = session(CHART_DATA);
    for line in lines(TURNED) {
        let (chart, turned) = line.split_once(" => ").unwrap();
        s.eval(&format!("graph {chart}")).unwrap();
        let place = |layer: &PlotLayer| match layer {
            PlotLayer::Bar { bars, .. } => (layer.palette_slot(), bars[0].0),
            PlotLayer::Rcap { intervals, .. } => (layer.palette_slot(), intervals[0].0),
            other => panic!("{chart}: {other:?}"),
        };
        let mut places: Vec<_> = layers(&s)[..2].iter().map(place).collect();
        places.sort_by_key(|place| place.0);
        let is_turned = places[1].1 < places[0].1;
        assert_eq!(is_turned.to_string(), turned, "{chart}");
    }
    let odd = "gen str1 e = cond(g == 1, \"\", \"b\")\ngen z = cond(h, .a, 1)";
    s.run_script(odd).unwrap();
    assert_eq!(rc(&mut s, "graph box x m, over(e) cw missing"), 0);
    for refused in lines(REFUSED) {
        assert_eq!(rc(&mut s, &format!("graph {refused}")), 199, "{refused}");
    }
}

const KEYS: &str = r#"
bar x, over(g, descending) over(h) asyvars => K=25|two=13|three=11
hbar x if h == 0, over(g, sort(1)) over(h) asyvars => K=25|two=13|three=11
dot x, over(g, reverse) over(h) asyvars => K=22|two=10|three=14
box x if h == 0, over(g, sort(1)) over(h) asyvars => K=25|two=13|three=11
bar x, over(g) over(h) asyvars stack => K=25|two=38|three=49
bar x, over(g, descending) over(h) asyvars stack => K=49|two=24|three=11
bar k t x if g == 1, over(h) stack => K=1|mean of t=2|mean of x=27
bar k t x if g == 1, over(h) stack legend(order(3 1)) => mean of x=27|K=1
"#;

/// Black-box Stata 19.5, read off its SVG export: key and colour `k` of the legend are those of
/// the `k`-th y variable, or level of the first `over()`, wherever its bars are drawn.
#[test]
fn legend_keys_name_the_series_by_number() {
    let (_dir, mut s) = session(CHART_DATA);
    for line in lines(KEYS) {
        let (command, wanted) = line.split_once(" => ").unwrap();
        let command = format!(r#"graph {command} legend(label(1 "K"))"#);
        s.eval(&command).unwrap();
        let drawn = layers(&s);
        let key = |(k, text): (usize, String)| {
            let layer = &drawn[k];
            let height = match layer {
                PlotLayer::Bar { bars, .. } => bars[0].1,
                PlotLayer::Rcap { intervals, .. } => (intervals[0].1 + intervals[0].2) / 2.0,
                other => panic!("{command}: {other:?}"),
            };
            assert_eq!(text == "K", layer.palette_slot() == Some(0), "{command}");
            format!("{text}={height:.0}")
        };
        let keys: Vec<String> = legend(&s).into_iter().map(key).collect();
        assert_eq!(keys.join("|"), wanted, "{command}");
    }
}

const CURVES: &str = "
histogram k, discrete normopts(n(5))
histogram k, discrete width(2) kdenopts(n(5)) percent
histogram x, normopts(bwidth(2))
histogram x, normopts(nosuch)
histogram x, normal(3)
histogram x, freq normal by(g)
histogram x, addplot(line y x) addplot(line y x)
kdensity x, nograph addplot(line y x)
lowess y x, nograph addplot(line y nosuch)
serrbar x y g, symbol(o)
histogram x, normopts(n(4))
histogram x, normal normopts(n(3) range(1 5)) freq
histogram x if g == 2, normopts(n(4)) percent width(2)
histogram x, kdenopts(n(4))
histogram x, kdensity kdenopts(n(4) gaussian) fraction
histogram x, kden kdenopts(n(4) bwidth(2) area(3)) freq
histogram x, normopts(n(4) area(3)) percent
histogram g, discrete kdenopts(n(4)) freq
histogram x [fw = g], normopts(n(4)) freq
histogram x [fw = g], kdenopts(n(4))
kdensity x, addplot(line y x, below)
kdensity x, addplot((line y x) (scatter y x), below)
kdensity x, addplot(bogus y x)
kdensity x, addplot(line y nosuch)
kdensity x, addplo(line y x)
kdensity x, addplot()
kdensity x, addplot
twoway line y x, below
kdensity x, symbol(o) connect(l)
kdensity x, symb(o) symbolic(o)
graph matrix x y, sy(o) half
graph matrix x y, symbols(o)
twoway lfitci y x, cip(rline) fitp(line) est(noconstant) pred(xb)
twoway lfitci y x, ci(rline)
twoway lfitci y x, fit(line)
twoway qfitci y x, ciplo(rarea) fitplo(connected)
twoway lpolyci y x, cip(rline) fitp(line)
";

#[test]
fn curves_and_added_plots_match_stata() {
    let data = "set obs 12\ngen g = mod(_n, 3) + 1\ngen x = _n / 2 + g\ngen y = x / 90\n\
                gen k = cond(g < 3, g, 10)";
    let commands: Vec<String> = lines(CURVES).map(String::from).collect();
    let pick = (1, "1 2", "_n <= 9");
    let stata = recorded("graphs_added_curves", data, &commands, pick);
    let (_dir, mut s) = session(data);
    for (command, (stata_rc, expected)) in commands.iter().zip(&stata) {
        assert_eq!(rc(&mut s, command), *stata_rc, "{command}");
        if !command.starts_with("histogram") || *stata_rc != 0 {
            continue;
        }
        let drawn = layers(&s);
        let [PlotLayer::Histogram { .. }, PlotLayer::Line { points, .. }] = &drawn[..] else {
            panic!("{command}: {drawn:?}");
        };
        let kernel: Vec<f64> = points.iter().flat_map(|&(x, d)| [d, x]).collect();
        assert_close(command, &kernel, expected);
    }
}

const BY_OR_BELOW: &str = "
histogram x, addplot(line z x, by(g))
ac x, addplot(line z x)
kdensity x, addplot((line z x, below) (scatter z x, below))
";

const MERGED: &str = r#"
pos(6) => label(2 "B") => Kernel density estimate|B
label(1 "A") => label(1 "C") => C|z
order(1 "A" 2 "B") => label(2 "C") => A|B
order(1 "A" 2 "B") => order(2 1) => z|Kernel density estimate
off => on => Kernel density estimate|z
"#;

/// An added plot is the one `twoway` draws; the legend lists the plots of the command first.
#[test]
fn added_plots_are_drawn_over_or_below_the_graph() {
    let data = "set obs 40\nset seed 1\ngen x = _n / 4\ngen y = x + rnormal()\n\
                gen g = mod(_n, 4)\ngen z = .1";
    let (_dir, mut s) = session(data);
    // Without the colour: an added plot takes the next one.
    let points = |layers: &[PlotLayer]| -> Vec<String> {
        let texts = layers.iter().map(|layer| format!("{layer:.9?}"));
        let cut = |text: String| text.split("palette_slot").next().unwrap().to_string();
        texts.map(cut).collect()
    };
    let added = "(line z x) (histogram x, yaxis(2))";
    s.eval(&format!("twoway {added}")).unwrap();
    let extra = points(&layers(&s));
    s.run_script("quietly regress y i.g x\nquietly margins g")
        .unwrap();
    for (command, keys) in [
        ("marginsplot", 1),
        ("kdensity x", 1),
        ("kdensity x, normal", 2),
        ("lowess y x", 2),
        ("lpoly y x, ci", 3),
        ("histogram x, normal", 2),
    ] {
        s.eval(command).unwrap();
        let own = points(&layers(&s));
        let comma = if command.contains(',') { "" } else { "," };
        for below in [false, true] {
            let tail = if below { ", below" } else { "" };
            s.eval(&format!("{command}{comma} addplot({added}{tail})"))
                .unwrap();
            let all = points(&layers(&s));
            let mut expected = [own.clone(), extra.clone()];
            expected.rotate_left(usize::from(below));
            assert_eq!(all, expected.concat(), "{command}{tail}");
            let shown = legend(&s);
            assert_eq!(shown.len(), keys + 2, "{command}");
            let (last, text) = shown.last().unwrap().clone();
            assert_eq!(text, "Density", "{command}{tail}");
            let axes = &s.latest_plot().unwrap().metadata["layer_yaxis"];
            assert_eq!(axes.as_array().unwrap().len(), all.len(), "{command}");
            assert_eq!(axes[last][0], 2, "{command}{tail}");
        }
    }
    s.eval(r#"kdensity x, addplot(line z x, xtitle("T")) legend(order(2 "b" 1 "a"))"#)
        .unwrap();
    let plot = s.latest_plot().unwrap();
    assert_eq!(plot.x_title.as_deref(), Some("T"));
    assert_eq!(plot.y_title.as_deref(), Some("Density"));
    assert_eq!(plot.legend.labels, ["a", "b"]);
    // Black-box Stata 19.5: the options in `addplot()` go on top of those of the command.
    for line in lines(MERGED) {
        let (own, rest) = line.split_once(" => ").unwrap();
        let (added, wanted) = rest.split_once(" => ").unwrap();
        let command = format!("kdensity x, legend({own}) addplot(line z x, legend({added}))");
        s.eval(&command).unwrap();
        let texts: Vec<String> = legend(&s).into_iter().map(|key| key.1).collect();
        assert_eq!(texts.join("|"), wanted, "{command}");
    }
    // A wrong plot leaves the data and `r()` as they were.
    for command in lines("kdensity x, gen(a b)\nlowess y x, gen(a)\nlpoly y x, gen(a b)") {
        s.eval("quietly summarize z").unwrap();
        assert_eq!(rc(&mut s, &format!("{command} addplot(line z a)")), 111);
        assert!(s.dataset().variable("a").is_none(), "{command}");
        assert!(s.r_returns().get_scalar("mean").is_some(), "{command}");
        assert_eq!(rc(&mut s, &format!("{command} addplot(line z x)")), 0);
        s.run_script("drop a\ncapture drop b").unwrap();
    }
    s.run_script("gen t = _n\nquietly tsset t").unwrap();
    for refused in lines(BY_OR_BELOW) {
        assert_eq!(rc(&mut s, refused), 199, "{refused}");
    }
}

const EFFECTS: &str = "
regress y i.h x => , dydx(h) => of 1.h => Effects on linear prediction =>
regress y i.g x => , dydx(g) => => Effects on linear prediction => 3.g|5.g
regress y i.h x => , dydx(h x) => => Effects on linear prediction => 1.h|x
regress y i.g x => , dydx(g) at(x=(0 5)) => => Effects on linear prediction => 3.g|5.g
logit d i.h x => , dydx(x) => of x => Effects on Pr(d) =>
regress y i.h x => => => Linear prediction => Overall
regress y i.h x => r.h => of h => Contrasts of linear prediction =>
regress y i.h##i.g x => h, over(g) at(x=(0 5)) => of h => Linear prediction => \
h=0, g=1|h=0, g=3|h=0, g=5|h=1, g=1|h=1, g=3|h=1, g=5
regress y i.at##c.x d => at, dydx(x) at(d=(0 1) x=(1 5)) => of x => Effects on linear prediction => \
x=1, at=0|x=1, at=1|x=5, at=0|x=5, at=1
regress y i.h x => , at(x=(0 5) h=(1 0)) => => Linear prediction => h=0|h=1
regress y i.h x => , at(h=(1 0) x=(0 5)) => => Linear prediction => x=0|x=5
regress y i.h x => , at(h=0 x=(0 5)) at(h=1 x=(0 5)) => => Linear prediction => h=0|h=1
";

/// Black-box Stata 19.5, read off its SVG export: the base level of a factor variable has no
/// effect to draw. `model => margins => title => y title => texts of the x axis or the legend`
/// (of two `at()`, Stata's legend has the whole texts).
#[test]
fn marginsplot_draws_no_effect_of_a_base_level() {
    let data = "set obs 60\nset seed 1\ngen x = _n / 6\ngen h = mod(_n, 2)\n\
                gen g = 2 * mod(_n, 3) + 1\ngen y = x + g + rnormal()\ngen d = y > 7\ngen at = h";
    let (_dir, mut s) = session(data);
    for line in lines(EFFECTS) {
        let parts: Vec<&str> = line.split("=>").map(str::trim).collect();
        let [model, margins, of, y_title, texts] = parts[..] else {
            panic!("{line}");
        };
        let script = format!("quietly {model}\nquietly margins {margins}\nmarginsplot, noci");
        s.run_script(&script).unwrap();
        let plot = s.latest_plot().unwrap();
        let title = plot.title.as_deref().unwrap();
        let tail = if of.is_empty() { "s" } else { of };
        assert!(title.ends_with(tail), "{line}: {title}");
        assert_eq!(plot.y_title.as_deref(), Some(y_title), "{line}");
        let labels: Vec<&str> = if margins.contains("at(") {
            plot.legend.labels.iter().map(String::as_str).collect()
        } else {
            plot.x_ticks.iter().map(|t| t.label.as_str()).collect()
        };
        assert_eq!(labels.join("|"), texts, "{line}");
    }
}

const TICKS: &str = r#"
yaxis1.add_ticks .05 `"low"' 30, tickset(major) => 0.05=low 30=30
.yaxis1.add_ticks 40 "forty", custom tickset(major) => 40=forty
yaxis1.add_ticks 50 "half" 55, tickset(minor) => 50=half 55=
yaxis1.add_ticks 40 45, tickset(minor) => 40=40 45=
"#;

/// Black-box Stata 19.5: `add_ticks` with and without the first dot and texts.
#[test]
fn graph_editor_adds_ticks() {
    let (_dir, mut s) = session("set obs 20\ngen x = _n\ngen y = 5 * _n");
    for line in lines(TICKS) {
        let (edit, wanted) = line.split_once(" => ").unwrap();
        s.run_script(&format!("scatter y x\ngr_edit {edit}"))
            .unwrap();
        let ticks = &s.latest_plot().unwrap().y_ticks;
        let texts = ticks.iter().map(|t| format!("{}={}", t.value, t.label));
        let texts: Vec<String> = texts.collect();
        for tick in wanted.split(' ') {
            assert!(texts.iter().any(|text| text == tick), "{edit}: {texts:?}");
        }
        assert_eq!(ticks.iter().filter(|t| t.value == 40.0).count(), 1);
    }
    let unknown = "gr_edit nosuch .yaxis1.add_ticks 5, tickset(major)";
    assert_eq!(rc(&mut s, unknown), 111);
}
