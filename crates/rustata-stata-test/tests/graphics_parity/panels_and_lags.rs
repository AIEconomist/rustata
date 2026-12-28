//! `by()` panels of `graph bar`, `box` and `dot`, box plots sorted by a variable, and charts of
//! lagged variables or with bars below 0, against Stata 19.5.

use super::placement_and_overlays::{
    assert_close, heights, layers, legend, lines, rc, recorded, session,
};
use rustata_kernel::{PlotLayer, StataSession};

const DATA: &str = "\
set obs 72
gen b = 1 + mod(_n, 3)
gen g = 21 + mod(floor((_n - 1) / 3), 4)
gen h = 31 + mod(floor((_n - 1) / 12), 2)
gen x = mod(_n * 37, 101) + 40 * (g == 20 + b) - 60 * (g == 24 & b == 2)
gen y = mod(_n * 53, 89) - 20 * h * (b == 3) + 500
gen m = x if g != 23 | b == 1
gen e = y if g != 22 & !(g == 24 & b == 3)
gen c = cond(g == 21, 5, cond(g == 22, 2, cond(g == 23, 9, .)))
gen d = -c
gen f = g if g < 24 | b != 2
gen t = _n
label define gl 21 \"ga\" 22 \"gb\" 23 \"gc\" 24 \"gd\"
label values g f gl
label define bl 1 \"P1\" 2 \"P2\" 3 \"P3\"
label values b bl
gen id = ceil(_n / 12)
xtset id t";

const PANELS: &str = r#"
graph bar x, over(g) by(b)
graph bar x, over(g, sort(1)) by(b)
graph hbar x, over(g, sort(1)) by(b)
graph hbar x y, over(g, sort(1) descending) by(b)
graph dot x y, over(g, sort(2)) by(b)
graph bar x, over(g, sort(1)) over(h, sort(1) descending) by(b)
graph hbar m, over(g, sort(1)) over(h) by(b)
graph hbar x, over(g, sort((mean) e)) by(b)
graph hbar x, over(g, sort((mean) e) descending) by(b)
graph bar x, over(g, sort((mean) e)) by(b)
graph bar x, over(g, sort((sum) e)) by(b) cw
graph bar x, over(f, sort(1)) by(b) nofill
graph bar x y, over(g, sort(1)) by(b) ascategory
graph hbar x y, over(g, sort(1)) by(b) stack
graph bar x, over(g, sort(1)) over(h) by(b) asyvars
graph hbar t, over(g, sort((mean) e) descending) over(h) by(b) asyvars
graph bar x y, over(g, sort(1)) by(b) percentages
graph box x, over(g, sort(1) descending) by(b) nooutsides
graph hbox x, over(g, sort(1)) by(b) nooutsides
graph hbox x y, over(g, sort(2)) over(h) by(b) nooutsides
graph box x, over(g, sort(c)) by(b) nooutsides
graph box m, over(g, sort(1) total) by(b) nooutsides nofill
"#;

/// Each panel sorts its categories by its own bars.
#[test]
fn each_panel_has_its_own_order() {
    let commands: Vec<String> = lines(PANELS).map(String::from).collect();
    for k in 0..3 {
        let case = format!("graphs_by_panel_{}", k + 1);
        let stata = recorded(&case, DATA, &commands, (k, "1", "_box_sort == 1"));
        let (_dir, mut s) = session(DATA);
        for (command, (stata_rc, mut expected)) in commands.iter().zip(stata) {
            assert_eq!(rc(&mut s, command), stata_rc, "{command}");
            if command.ends_with("percentages") {
                for pair in expected.chunks_mut(2) {
                    let sum = pair[0].abs() + pair[1].abs();
                    pair.iter_mut().for_each(|v| *v *= 100.0 / sum);
                }
            }
            let mut kernel = heights(&s, Some(&format!("by-{}", k + 1)));
            if command.ends_with("stack") {
                // A bar of a stack reaches from 0 to its end, the last series is the longest of
                // those on the same side.
                for pair in kernel.chunks_mut(2).filter(|p| p[0] * p[1] > 0.0) {
                    pair[1] -= pair[0];
                }
            }
            assert_close(&format!("{command}, panel {k}"), &kernel, &expected);
        }
    }
}

/// The texts of the categories, from the left or from the top, as Stata's SVG files show them:
/// one word per panel, for a chart without panels a single one.
const TEXTS: &str = r#"
graph bar x, over(g, sort(1)) by(b) => gc|gb|gd|ga gd|ga|gc|gb gd|gb|ga|gc
graph hbar x, over(g, sort(1)) by(b) => gc|gb|gd|ga gd|ga|gc|gb gd|gb|ga|gc
graph hbar x, over(g, sort(1) reverse) by(b, total) => ga|gd|gb|gc gb|gc|ga|gd gc|ga|gb|gd gc|ga|gb|gd
graph bar x, over(f, sort(1)) by(b) nofill => gc|gb|gd|ga ga|gc|gb gd|gb|ga|gc
graph bar x, over(f, relabel(1 "A" 4 "D")) by(b) => A|gb|gc|D A|gb|gc|D A|gb|gc|D
graph bar x, over(g, sort((mean) e)) by(b) => ga|gd|gc|gb ga|gd|gc|gb gc|ga|gb|gd
graph hbar x, over(g, sort((mean) e)) by(b) => gb|ga|gd|gc gb|ga|gd|gc gb|gd|gc|ga
graph hbar x, over(g, sort((mean) e) descending) by(b) => gb|gc|gd|ga gb|gc|gd|ga gd|gb|ga|gc
graph bar e, over(g) by(b) cw => ga|gb|gc|gd ga|gb|gc|gd ga|gb|gc|gd
graph box x, over(g, total sort(1)) by(b) => gc|gb|gd|5|ga gd|ga|5|gc|gb gd|gb|ga|5|gc
graph box x, over(g, total relabel(5 "All")) by(b) => ga|gb|gc|gd|All ga|gb|gc|gd|All ga|gb|gc|gd|All
graph box x, over(g, sort(c)) by(b) => gb|ga|gc|gd gb|ga|gc|gd gb|ga|gc|gd
graph hbox x, over(g, sort(c) descending) by(b) => gd|gc|ga|gb gd|gc|ga|gb gd|gc|ga|gb
graph hbar x, over(g, sort((mean) e)) => gb|ga|gc|gd
graph hbar x, over(g, sort((mean) e) descending) => gb|gd|gc|ga
graph bar x, over(g, sort((mean) e) descending) => gd|gc|ga|gb
graph bar x, over(g, sort((sum) e)) cw => ga|gc|gd
graph box x, over(g, sort(c)) => gb|ga|gc|gd
graph box x, over(g, sort(c) descending) => gc|ga|gb|gd
graph hbox x, over(g, sort(c)) => gd|gb|ga|gc
graph hbox x, over(g, sort(d) reverse) => gb|ga|gc|gd
"#;

#[test]
fn each_panel_names_its_own_categories() {
    let (_dir, mut s) = session(DATA);
    for line in lines(TEXTS) {
        let (command, stata) = line.split_once(" => ").unwrap();
        assert_eq!(rc(&mut s, command), 0, "{command}");
        let plot = s.latest_plot().unwrap();
        let words = |ticks: &serde_json::Value| {
            let ticks = ticks.as_array().unwrap().iter();
            let texts: Vec<&str> = ticks.map(|t| t["label"].as_str().unwrap()).collect();
            texts.join("|")
        };
        let own = plot.metadata.get("panel_ticks");
        let own = own.map(|own| {
            own[1]
                .as_array()
                .unwrap()
                .iter()
                .map(words)
                .collect::<Vec<_>>()
        });
        let kernel = own.unwrap_or_else(|| {
            let on_side = command.starts_with("graph h");
            let axis = if on_side { &plot.y_axis } else { &plot.x_axis };
            vec![words(&serde_json::json!(axis.as_ref().unwrap().ticks))]
        });
        assert_eq!(kernel.join(" "), stata, "{command}");
    }
}

/// 36 panels whose categories have long names.
const MANY: &str = "\
set obs 144
gen b = ceil(_n / 4)
gen g = 1 + mod(_n - 1, 4)
gen t = 10 + mod(_n * 7, 30)
label define gl 1 \"Manufacturing\" 2 \"Agriculture and fish\" 3 \"Health care\" 4 \"Technology\"
label values g gl";

/// The picture has every bar on its side, in its own panel and as long as its value.
#[test]
fn bars_on_their_side_are_drawn_in_their_panel() {
    for (data, n_panels) in [(DATA, 3), (MANY, 36)] {
        let (dir, mut s) = session(data);
        let command = "graph hbar t, over(g, sort(1) descending) by(b)";
        assert_eq!(rc(&mut s, command), 0);
        assert_eq!(rc(&mut s, "graph export panels.svg"), 0);
        let svg = std::fs::read_to_string(dir.path().join("panels.svg")).unwrap();
        // `[x, y, width, height]`
        let bars = svg.split("<rect x=").skip(1);
        let bars = bars.map(|tag| {
            let numbers = tag.split('"').skip(1).step_by(2).take(4);
            let numbers: Vec<f64> = numbers.map(|n| n.parse().unwrap()).collect();
            numbers
        });
        let bars: Vec<Vec<f64>> = bars.collect();
        assert_eq!(bars.len(), 4 * n_panels, "{svg}");
        let panels: Vec<&[Vec<f64>]> = bars.chunks(4).collect();
        for (k, panel) in panels.iter().enumerate() {
            let mut values = heights(&s, Some(&format!("by-{}", k + 1)));
            values.reverse();
            let scale = panel[0][2] / values[0];
            // The longest bar of all is at least 30 pixels long.
            assert!(scale * 39.0 > 30.0, "{panel:?}");
            for (row, value) in values.iter().enumerate() {
                assert_eq!(panel[row][0], panel[0][0]);
                assert!(
                    (panel[row][2] - value * scale).abs() < 2.0,
                    "{panel:?} {values:?}"
                );
                assert!(row == 0 || panel[row][1] > panel[row - 1][1] + panel[row][3]);
            }
            if let Some(next) = panels.get(k + 1) {
                let is_right = next[0][0] > panel[0][0] + panel[0][2];
                assert!(is_right || next[0][1] > panel[3][1] + panel[3][3]);
            }
        }
    }
}

/// Rows without a level of `by()` or of an `over()` have levels of `g` of their own, 1 and 5.
const ROWS: &str = "\
set obs 60
gen id = ceil(_n / 15)
gen t = _n
xtset id t
gen b = cond(mod(_n, 5) == 0, ., 1 + mod(_n, 2))
gen h = cond(mod(_n, 7) == 0, ., 11 + mod(floor(_n / 2), 2))
gen g = cond(b == ., 1, cond(h == ., 5, 2 + mod(_n, 3)))
gen x = mod(_n * 17, 23) + 5 * g
gen x2 = -100
gen c = cond(g == 3, ., 9 - g)
gen pop_x = x + mod(_n, 3)";

const SAMPLES: &str = r#"
graph box x, over(g, sort(c)) cw nooutsides
graph box x, over(g, sort(c) descending) by(b) cw nooutsides
graph bar x, over(g, sort((mean) c)) cw
graph box x, over(g, total) by(b) nooutsides
graph hbar x, over(g, sort(1)) by(b)
graph bar x, over(g) over(h)
graph bar x if (b == 1 | b == 2) & L.x-1 > 20, over(g)
graph bar x if (b == 1 | b == 2) & L.x*2 > 50, over(g)
graph box x if ((b == 1) | (b == 2)) & x-L.x > 0, over(g) nooutsides
graph box x, over(g) asyvars yvaroptions(sort((mean) c))
graph bar L.x if mod(t, 4) != 1, over(g)
graph hbar L.x D2.x, over(h)
graph box L.x if mod(t, 4) != 1, over(g) nooutsides
graph hbox S2.x L.x, over(h) nooutsides
graph box L.x c if x > 12, over(g) cw nooutsides
graph hbox L.x x2, over(h) cw nooutsides
"#;

/// Which rows count: `cw`, missing groups, conditions with parentheses and lags, and the rows a lag
/// can see.
#[test]
fn rows_of_the_sample() {
    let commands: Vec<String> = lines(SAMPLES).map(String::from).collect();
    let pick = (0, "1", "_box_sort == 1");
    let stata = recorded("graphs_sample_rows", ROWS, &commands, pick);
    let (_dir, mut s) = session(ROWS);
    for (command, (stata_rc, expected)) in commands.iter().zip(stata) {
        assert_eq!(rc(&mut s, command), stata_rc, "{command}");
        if stata_rc == 0 {
            let panel = command.contains(" by(").then_some("by-1");
            assert_close(command, &heights(&s, panel), &expected);
        }
    }
    // Stata's file has these texts: no category for a level that only other rows have.
    for (command, texts) in [
        ("graph bar x, over(g) by(b)", "2|3|4|5"),
        ("graph box x, over(g, relabel(1 \"A\")) by(b)", "A|3|4|5"),
    ] {
        assert_eq!(rc(&mut s, command), 0);
        let own = &s.latest_plot().unwrap().metadata["panel_ticks"][1][0];
        let own = own.as_array().unwrap().iter();
        let own: Vec<&str> = own.map(|t| t["label"].as_str().unwrap()).collect();
        assert_eq!(own.join("|"), texts, "{command}");
    }
}

/// The bars of a category that are drawn must fit one order of all; here no category has them all.
#[test]
fn stacks_ask_for_one_order_of_the_bars_that_are_drawn() {
    let data = "set obs 24\ngen g = 1 + mod(_n - 1, 3)\ngen h = ceil(_n / 6)
gen x = 40 - 10 * g + h if h != 2 & !inlist(10 * h + g, 12, 31, 43)";
    let (_dir, mut s) = session(data);
    // The longest stacks are drawn first: `(category, height)`.
    for (option, expected) in [
        (
            ", sort(1)",
            [
                [(1.0, 42.0), (4.0, 58.0)],
                [(3.0, 36.0), (4.0, 24.0)],
                [(1.0, 11.0), (3.0, 13.0)],
            ],
        ),
        (
            "",
            [
                [(1.0, 42.0), (3.0, 36.0)],
                [(3.0, 23.0), (4.0, 58.0)],
                [(1.0, 31.0), (4.0, 34.0)],
            ],
        ),
    ] {
        let command = format!("graph bar x, over(g{option}) over(h) asyvars stack");
        assert_eq!(rc(&mut s, &command), 0);
        let drawn = layers(&s).into_iter().map(|layer| match layer {
            PlotLayer::Bar { bars, .. } => bars,
            other => panic!("{other:?}"),
        });
        assert_eq!(drawn.collect::<Vec<_>>(), expected, "{command}");
    }
}

const LAGS: &str = r#"
graph bar L.x, over(g)
graph bar (mean) L.x x, over(g, sort(1))
graph hbar (median) L2.y, over(g) over(h)
graph dot F.x D.y, over(g)
graph bar L.x if L.x > 30, over(g)
graph bar (count) LD.x, over(g)
graph box L.x, over(g) nooutsides
graph box l.x x, over(g, sort(1)) nooutsides
graph hbox D.y, over(g) nooutsides
graph box S.x y, over(g) over(h) nooutsides
"#;

/// Lags, leads and differences are computed for the chart and leave the data as they are.
#[test]
fn charts_of_lagged_variables() {
    let commands: Vec<String> = lines(LAGS).map(String::from).collect();
    let stata = recorded(
        "graphs_of_lags",
        DATA,
        &commands,
        (0, "1", "_box_sort == 1"),
    );
    let (_dir, mut s) = session(DATA);
    let variables = s.dataset().variables().len();
    for (command, (stata_rc, expected)) in commands.iter().zip(stata) {
        assert_eq!((stata_rc, rc(&mut s, command)), (0, 0), "{command}");
        assert_close(command, &heights(&s, None), &expected);
        assert_eq!(s.dataset().variables().len(), variables, "{command}");
    }
    for (lag, own) in [
        ("xtline L.x", "xtline lx"),
        ("xtline D.y if t < 40", "xtline dy if t < 40"),
        ("xtline L.x, overlay", "xtline lx, overlay"),
        ("graph pie L.t t", "graph pie lt t"),
        ("graph matrix L.x x", "graph matrix lx x"),
        ("line L(0/1).(x t) t", "line x lx t lt t"),
        // The variables end where the command finds `if` or a weight, with or without a blank.
        (
            "graph bar y if!missing(x) & L.x-x > 0, over(g)",
            "graph bar y if!missing(x) & lx-x > 0, over(g)",
        ),
        (
            "graph box y[aw = 1 + (L.x-x > 0)] if-L.x-x < 0, over(g)",
            "graph box y[aw = 1 + (lx-x > 0)] if-lx-x < 0, over(g)",
        ),
        (
            "graph pie L.(t x)if L.x*2 > 40",
            "graph pie lt lx if lx*2 > 40",
        ),
        (
            "graph pie t id if!missing(L.x)",
            "graph pie t id if!missing(lx)",
        ),
        ("xtline y if!missing(x) & L.x-x > 0", "xtline y if lx-x > 0"),
        (
            "graph pie t id in 5/60 if L.x*2 > 40",
            "graph pie t id in 5/60 if lx*2 > 40",
        ),
        (
            r#"graph bar y if (strpos(")", `"""') == 0 | t < 9) & L.x-x > 0, over(g)"#,
            r#"graph bar y if (strpos(")", `"""') == 0 | t < 9) & lx-x > 0, over(g)"#,
        ),
    ] {
        assert_eq!(rc(&mut s, lag), 0, "{lag}");
        let drawn = layers(&s);
        s.run_script(&format!(
            "gen lx = L.x\ngen dy = D.y\ngen lt = L.t\n{own}\ndrop lx dy lt"
        ))
        .unwrap();
        let (drawn, own) = (points(&drawn), points(&layers(&s)));
        assert!(
            drawn == own && !drawn.is_empty(),
            "{lag}: {drawn:?}\n{own:?}"
        );
    }
}

/// Commands beside `Labor` and `Day`, and the same with the lags as variables of their own. No
/// variable begins with `S`.
const NAMES: &str = r#"
correlate S.x S => .
correlate S.x S* => .
summarize S.x if S > 3 => .
regress y S.x, vce(cluster S) => .
regress y S.x [aw=S] => .
scatter S.x t if S > 3 => .
scatter S.x t, sort(S) => .
scatter S.x t, mlabel(S) => .
graph bar S.x, over(S) => .
graph bar S.x - x, over(g) => .
graph matrix S.x S => .
graph pie S.x S* => .
xtline S.x S => .
twoway line S.x - y t => .
correlate L.x L => correlate lx Labor
correlate L.x L* => correlate lx Labor
correlate D.x D y if D > 9 => correlate dx Day y if Day > 9
regress y L.x *x => regress y lx x
regress y L.x L* => regress y lx Labor
regress y L.x D if L > 9 [aw=D] => regress y lx Day if Labor > 9 [aw=Day]
regress y D.x, vce(cluster L) => regress y dx, vce(cluster Labor)
summarize L.x if L > 9 => summarize lx if Labor > 9
scatter L.x t if L > 9, sort(D) => scatter lx t if Labor > 9, sort(Day)
scatter D.x L => scatter dx Labor
graph bar D.x L, over(g) => graph bar dx Labor, over(g)
graph bar x, over(L) => graph bar x, over(Labor)
graph box L.x [aw=L], over(g) nooutsides => graph box lx [aw=Labor], over(g) nooutsides
graph matrix L.x L => graph matrix lx Labor
graph matrix D.x *y => graph matrix dx y Day
graph pie L.x L* if L.x > 0 => graph pie lx Labor if lx > 0
xtline L.x L => xtline lx Labor
"#;

/// `*`, `L*` and `L` beside `L.x` mean the variables of the data, not the lag.
#[test]
fn a_lag_is_no_variable_for_other_words() {
    let data = format!("{DATA}\ngen Labor = 3 + mod(_n * 7, 19)\ngen Day = 2 + mod(_n * 5, 17)");
    let pairs: Vec<_> = lines(NAMES)
        .map(|l| l.split_once(" => ").unwrap())
        .collect();
    let commands: Vec<String> = pairs.iter().map(|p| p.0.to_string()).collect();
    let stata = recorded("graphs_beside_lags", &data, &commands, (0, "1", "1"));
    let (_dir, mut s) = session(&data);
    let results = |s: &StataSession, command: &str| {
        if command.contains("graph") || command.contains("line") || command.contains("scatter") {
            return points(&layers(s));
        }
        let (r, e) = (s.r_returns(), s.e_returns());
        let found = ["N", "rho", "mean", "sd"].map(|n| r.get_scalar(n));
        let found = found
            .into_iter()
            .chain(["rss", "r2", "rank", "df_r"].map(|n| e.get_scalar(n)));
        found.flatten().map(|v| format!("{v:?}")).collect()
    };
    for ((command, own), (stata_rc, _)) in pairs.iter().zip(stata) {
        assert_eq!(rc(&mut s, command), stata_rc, "{command}");
        assert_eq!(stata_rc == 0, *own != ".", "{command}");
        if stata_rc == 0 {
            let with_lag = results(&s, command);
            s.run_script("gen lx = L.x\ngen dx = D.x").unwrap();
            assert_eq!(rc(&mut s, own), 0, "{own}");
            assert_eq!(with_lag, results(&s, own), "{command}");
            assert!(!with_lag.is_empty(), "{command}");
            s.run_script("drop lx dx").unwrap();
        }
    }
}

const WEIGHTS: &str = r#"
graph bar x [aw=L.x], over(h)
graph hbar x [aw=1+L.x] if x > 20, over(h) over(c)
graph dot x [pw=x[_n-1]], over(h)
graph bar (count) x [fw=L.x], over(h)
graph bar (count) [aw=_n], over(h)
graph bar L.x [aw=L.x], over(h) cw
graph bar x [aw=_n], over(h) by(b)
graph bar x [aw=x[_n-1] + x[_N]], over(h) by(b)
graph bar x [aw=sum(x)], over(h) by(b)
graph bar x [aw=ln(pop_x)], over(h) by(b, total)
graph box x [aw=L.x], over(h) nooutsides
graph hbox x [aw=x[_n-1]], over(h) by(b) nooutsides
graph bar x [fw=x/2] if mod(x, 2) == 0, over(h)
graph bar x [fw=x/2], over(h)
graph bar x [aw=x-30], over(h)
graph bar x [aw=x-30] if x > 29, over(h)
graph bar x [aw=L.x], over(h) by(b)
graph bar L.x, over(h) by(b)
graph bar x [aw=L.x], over(id)
graph box L.x, over(id)
graph bar (sum) c x, over(g)
graph bar (count) c, over(g)
graph hbar (percent) c, over(g, sort(1))
graph bar (mean) c, over(g)
graph bar (percent) c if g == 3, over(h)
graph bar x [aw=cond(b == ., -5, x)], over(h) by(b)
graph bar (count) x [fw=cond(b == ., 1.5, x)], over(h) by(b)
graph bar x [aw=cond(b == ., -5, x)], over(h)
graph bar x [aw=cond(h == ., -5, x)], over(h) by(b)
graph bar x [aw=L.x-20] if L.x > 20, over(h)
graph hbox x [aw=x[_n-1]-20] if x[_n-1] > 20, over(h) nooutsides
graph bar x [aw=_n-30] in 31/60, over(h)
graph bar (count) x [fw=L.x/2] if mod(L.x, 2) == 0, over(h)
graph bar (count) x [fw=sum(x)] if x > 20, over(h)
graph bar (count) x [fw=sum(x)] if x > 20, over(h) by(b)
graph bar (count) x [fw=_n] if x > 20, over(h) by(b)
graph dot x [pw=x[_n-1]] if x > 20, over(h) by(b)
graph hbar x [aw=x[_n-1]-20] if t != 2, over(h) by(b)
graph bar x [aw=cond(_n > 5, x, 0)], over(h) by(b)
graph bar x [aw=L0.x], over(h) by(b)
graph bar x [aw=L.F.x], over(id)
graph box x [aw=sum(x)], over(h) by(b) nooutsides
graph hbox x [pw=sum(x)] if mod(t, 3) == 1, over(h) by(b) nooutsides
graph box x [aw=sum(x)] if t > 9, over(h) nooutsides
graph box x [aw=sum(cond(b == 2, -1, 3))], over(h) by(b) nooutsides
graph bar x [aw=sum(cond(b == 2, -1, 3))], over(h) by(b)
sort x
graph bar x [aw=L.x], over(h) by(id t)
"#;

/// Weights are read among the rows that have levels, in the order of `by()` and for each panel; and
/// the sum and the count of missing values are 0.
#[test]
fn weights_among_the_rows_that_are_left() {
    for (k, case_id) in [(0, "graphs_weighted_rows"), (1, "graphs_weighted_panels")] {
        let (_dir, mut s) = session(ROWS);
        let commands = lines(WEIGHTS).filter(|l| k == 0 || l.contains(" by(") || *l == "sort x");
        let commands: Vec<String> = commands.map(String::from).collect();
        let stata = recorded(case_id, ROWS, &commands, (k, "1", "_box_sort == 1"));
        for (command, (stata_rc, expected)) in commands.iter().zip(stata) {
            assert_eq!(rc(&mut s, command), stata_rc, "{command}");
            if stata_rc == 0 && command.starts_with("graph") {
                let panel = command.contains(" by(").then(|| format!("by-{}", k + 1));
                assert_close(command, &heights(&s, panel.as_deref()), &expected);
            }
            assert_eq!(s.dataset().n_obs(), 60, "{command}");
        }
    }
}

/// The far ends of the bars in Stata's SVG files, one series after the other: bars below 0 hang
/// from 0, whatever stands above it.
const STACKS: &str = r#"
graph bar u v w, over(g) stack => 5 -4 2 -2 -3 6 5 -5 7 -5 9 -9
graph hbar u v w, over(g) stack => 5 -4 2 -2 -3 6 5 -5 7 -5 9 -9
graph bar u v w, over(g) stack percentages => 50 -36.3636 22.2222 -22.2222 -30 54.5455 55.5556 -55.5556 70 -45.4545 100 -100
graph bar u v w, over(g) percentages => 50 -36.3636 22.2222 -22.2222 -30 54.5455 33.3333 -33.3333 20 -9.0909 44.4444 -44.4444
graph bar u v w, over(g) stack yvaroptions(reverse) => -2 2 -4 5 -5 5 6 -3 -9 9 -5 7
graph bar u v w, over(g) stack yvaroptions(descending) => 7 -5 9 -9 -3 6 7 -7 2 -1 4 -4
graph hbar u v w, over(g) stack percentages => 50 -36.3636 22.2222 -22.2222 -30 54.5455 55.5556 -55.5556 70 -45.4545 100 -100
"#;

#[test]
fn stacks_grow_from_zero_to_both_sides() {
    let data = "input g u v w\n1 5 -3 2\n2 -4 6 -1\n3 2 3 4\n4 -2 -3 -4\nend";
    let (_dir, mut s) = session(data);
    for line in lines(STACKS) {
        let (command, stata) = line.split_once(" => ").unwrap();
        assert_eq!(rc(&mut s, command), 0, "{command}");
        let drawn = layers(&s).into_iter().map(|layer| match layer {
            PlotLayer::Bar { label, bars, .. } => (label, bars),
            other => panic!("{other:?}"),
        });
        // The last series of a stack is drawn first.
        let mut drawn: Vec<_> = drawn.collect();
        drawn.sort_by(|a, b| a.0.cmp(&b.0));
        let ends: Vec<f64> = drawn.iter().flat_map(|d| &d.1).map(|bar| bar.1).collect();
        let stata: Vec<f64> = stata.split(' ').map(|w| w.parse().unwrap()).collect();
        assert_close(command, &ends, &stata);
    }
}

/// The titles of the value axis, or of a scatterplot, in Stata's SVG files.
const TITLES: &str = r#"
graph bar x, over(g) => mean of x
graph bar x, over(h) over(g) asyvars stack => mean of x
graph bar x, over(g) percentages => percent of mean of x
graph bar x, over(h) over(g) asyvars percentages => percent of mean of x
graph bar (count), over(h) over(g) asyvars => frequency
graph bar x y, over(g) percentages => percent
graph bar x y, over(g) => 
graph bar x, over(g) ytitle(, size(small)) => mean of x
graph bar x y, over(g) percentages ytitle("Own") => Own
graph box x, over(h) over(g) asyvars => x
scatter y x, ytitle(, size(small)) => y
scatter y x, ytitle("Own") ytitle(, size(small)) => Own
scatter y x, ytitle(, size(small)) ytitle("Own") => Own
scatter y x, ytitle("", size(small)) => 
"#;

#[test]
fn a_title_with_suboptions_alone_stays() {
    let (_dir, mut s) = session(DATA);
    for line in lines(TITLES) {
        let (command, stata) = line.split_once(" =>").unwrap();
        assert_eq!(rc(&mut s, command), 0, "{command}");
        let title = s.latest_plot().unwrap().y_title.clone();
        assert_eq!(title.unwrap_or_default(), stata.trim(), "{command}");
    }
}

/// Lags in the conditions, weights and texts of plots; the points of the first plot are compared.
const LAGGED_PLOTS: &str = r#"
scatter y t if (g == 22 | x > 60) & L.x-x > 0
twoway scatter y t if!missing(m) & L.x-x > 0
twoway (scatter y t if (g == 22 | x > 60) & L.x-x > 0) (line L.x t)
graph twoway scatter L.y t if (g == 22 | x > 60) & L.x*2 > 90 || line y t
twoway (scatter y t if x > 60 & L.x-x < 0, title("a) || b, c") sort) (line L.x t)
twoway (scatter y t if strpos(`"a "b) c" d"', "(") == 0 & L.x-x > 30) (line L.x t)
twoway scatter y t if `"""' != "a" & L.x-x > 30 || line L.x t
twoway scatter y t[aw = 1 + (L.x-x > 0)]if!missing(L.x) & x-L.x > 30 || line L.y t
twoway (scatter L.x t if x > 90 || line y t)
twoway ((scatter y D.x if x > 90, msize(1)) () (line y t))
twoway scatter y t || line y t || if (g == 22 | x > 60) & L.x-x > 0 in 5/60
line D.y t if-x < 0 & -L.x+x < -40 in 5/60
tsline F.x if (g == 22 | x > 60) & L2.x-x > 0
"#;

#[test]
fn plots_with_lagged_conditions() {
    let commands: Vec<String> = lines(LAGGED_PLOTS).map(String::from).collect();
    let drawn = (0, "1 2", "!missing(`2')");
    let stata = recorded("graphs_of_lagged_plots", DATA, &commands, drawn);
    let (_dir, mut s) = session(DATA);
    for (command, (stata_rc, expected)) in commands.iter().zip(stata) {
        assert_eq!((stata_rc, rc(&mut s, command)), (0, 0), "{command}");
        let layers = layers(&s);
        let (PlotLayer::Scatter { points, .. } | PlotLayer::Line { points, .. }) = &layers[0]
        else {
            panic!("{command}: {layers:?}");
        };
        let drawn: Vec<f64> = points.iter().flat_map(|(x, y)| [*y, *x]).collect();
        assert_close(command, &drawn, &expected);
    }
}

/// The keys of `xtline, overlay`, as Stata's SVG files show them.
const KEYS: &str = r#"
xtline L.x, overlay => id = 1|id = 2|id = 3|id = 4|id = 5|id = 6
xtline x if id < 4, overlay legend(label(1 "One")) => One|id = 2|id = 3
xtline x if id < 4, overlay legend(order(2 1)) => id = 2|id = 1
xtline x if id > 1 & id < 5, overlay i(s) t(t) => s = a2|s = a3|s = a4
xtline x in 5/30, overlay i(n) t(t) => ga|gb|3
xtline x if id < 3, overlay i(k) t(t) => k = 1000000.5|k = 2000000.5
xtline x if id < 4, overlay i(q) t(t) => q = .25|q = .5|q = .75
"#;

#[test]
fn overlaid_panels_are_named() {
    let (_dir, mut s) = session(DATA);
    let more = "gen str2 s = \"a\" + string(id)\ngen n = id\nlabel define nl 1 \"ga\" 2 \"gb\"
label values n nl\ngen double k = id * 1000000 + .5\nformat k %12.0fc\ngen q = id / 4";
    s.run_script(more).unwrap();
    for line in lines(KEYS) {
        let (command, stata) = line.split_once(" => ").unwrap();
        assert_eq!(rc(&mut s, command), 0, "{command}");
        let keys: Vec<String> = legend(&s).into_iter().map(|key| key.1).collect();
        assert_eq!(keys.join("|"), stata, "{command}");
        for (_, layer) in legend(&s).iter().zip(layers(&s)) {
            let PlotLayer::Line { points, .. } = layer else {
                panic!("{command}: {layer:?}");
            };
            // The rows of one panel are neighbours in time.
            assert!(points.len() > 1 && points[points.len() - 1].0 - points[0].0 < 12.0);
        }
    }
    assert_eq!(rc(&mut s, "xtline x if id == 9, overlay"), 2000);
}

/// Every number of the layers of a chart.
fn points(layers: &[PlotLayer]) -> Vec<String> {
    let text = serde_json::to_string(layers).unwrap();
    let words = text.split(|c: char| !(c.is_ascii_digit() || ".-".contains(c)));
    let words = words.filter(|w| w.parse::<f64>().is_ok());
    words.map(String::from).collect()
}

/// Forms where the order would hang on Stata's unstable sort, or on a level number used twice; and
/// `||` in the parentheses of one plot, as in Stata.
#[test]
fn unclear_orders_are_refused() {
    let (_dir, mut s) = session(DATA);
    for (command, expected) in [
        ("graph box x, over(g, sort(x))", 199),
        ("graph box x, over(g, sort(c) total)", 199),
        ("graph box x, over(f, total) by(b)", 199),
        ("graph box x, over(g, sort((mean) c))", 198),
        ("graph box L.nosuch, over(g)", 111),
        ("graph bar x if (g == 21 || g == 22), over(g)", 198),
        ("twoway (scatter x t || line L.x t) (line y t)", 198),
        ("twoway (scatter x t || line L.x t), title(a)", 198),
        ("twoway (scatter x t, sort || line L.x t)", 198),
        ("twoway ((scatter x t || line L.x t))", 198),
        ("twoway scatter L.nosuch t", 111),
    ] {
        assert_eq!(rc(&mut s, command), expected, "{command}");
    }
}
