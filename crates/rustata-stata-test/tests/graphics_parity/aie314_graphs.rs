//! Graphs whose drawing differed from what Stata plots: `twoway histogram`,
//! `coefplot` with matrix options, `graph hbox` and exported `meta` plots.
//!
//! `coefplot` is not in the default reference install. To record its golden, set
//! `RUSTATA_REFERENCE_PLUS_DIR` to a `PLUS` folder with coefplot.

use rustata_kernel::{PlotLayer, StataSession};
use rustata_stata_test::{
    CapturedObservation, DiffCase, DifferentialEngine, ExecutionMode, GoldenStore,
    LocalStataEngine, NumericCell, ScalarValue, load_run_golden, run_case_from_env, scalar_key,
    should_update_golden,
};
use std::collections::HashSet;
use tempfile::tempdir;

/// What Stata plots for each `(tag, command)` on `data`: its return code `<tag>_rc` and the
/// first two sersets of the graph as matrices `<tag>_s0` and `<tag>_s1`.
fn stata_sersets(case_id: &str, data: &str, cases: &[(&str, &str)]) -> CapturedObservation {
    let mut script = format!("clear\n{data}\n");
    for (tag, command) in cases {
        script.push_str(&format!(
            "capture graph drop _all
capture serset clear
capture serset reset_id
capture {command}
scalar {tag}_rc = _rc
forvalues k = 0/1 {{
  capture serset set `k'
  if _rc == 0 {{
    preserve
    serset use, clear
    mkmat _all, matrix({tag}_s`k')
    restore
  }}
}}
"
        ));
    }
    script.push_str("* @OBSERVE\n");
    let case = DiffCase::workflow(case_id, script)
        .optional_scalars(
            cases
                .iter()
                .map(|(tag, _)| scalar_key::scalar(&format!("{tag}_rc"))),
        )
        .optional_matrices(
            cases
                .iter()
                .flat_map(|(tag, _)| [format!("{tag}_s0"), format!("{tag}_s1")]),
        );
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
    run.checkpoints.into_iter().next().unwrap()
}

fn stata_rc(stata: &CapturedObservation, tag: &str) -> i32 {
    match stata.scalars.get(&scalar_key::scalar(&format!("{tag}_rc"))) {
        Some(ScalarValue::Float(rc)) => *rc as i32,
        other => panic!("{tag}: {other:?}"),
    }
}

/// The rows of a serset with a value in the first column.
fn serset_rows(stata: &CapturedObservation, tag: &str, k: usize) -> Vec<Vec<f64>> {
    let Some(m) = stata.matrices.get(&format!("{tag}_s{k}")) else {
        return Vec::new();
    };
    m.values
        .chunks(m.cols)
        .map(|row| {
            row.iter()
                .map(|cell| match cell {
                    NumericCell::Finite(v) => *v,
                    NumericCell::Missing(_) => f64::NAN,
                })
                .collect::<Vec<f64>>()
        })
        .filter(|row| !row[0].is_nan())
        .collect()
}

/// Sersets hold floats.
fn assert_rows(what: &str, mut kernel: Vec<Vec<f64>>, mut stata: Vec<Vec<f64>>) {
    for rows in [&mut kernel, &mut stata] {
        rows.sort_by(|a, b| a.partial_cmp(b).unwrap());
    }
    let same = kernel.len() == stata.len()
        && kernel.iter().zip(&stata).all(|(k, s)| {
            k.len() == s.len()
                && k.iter()
                    .zip(s)
                    .all(|(a, b)| (a - b).abs() <= 1e-6 * (1.0 + b.abs()))
        });
    assert!(same, "{what}\nkernel {kernel:?}\nStata  {stata:?}");
}

fn session(data: &str) -> (tempfile::TempDir, StataSession) {
    let dir = tempdir().unwrap();
    let mut session = StataSession::new(dir.path());
    session.run_script(data).unwrap();
    (dir, session)
}

/// The layers of the latest graph, also those the kernel keeps in the metadata.
fn layers(session: &StataSession) -> Vec<PlotLayer> {
    let plot = session.latest_plot().unwrap();
    match plot.metadata.get("kernel_layers") {
        Some(kept) => serde_json::from_value(kept.clone()).unwrap(),
        None => plot.layers.clone(),
    }
}

const HISTOGRAM_DATA: &str = "\
set obs 100
gen d = mod(_n, 4)
replace d = 6 if _n > 95
gen x = _n / 10
replace x = . in 50
gen byte g = _n > 60
gen w = cond(_n <= 20, 10, 1)
replace w = 0 in 30
replace w = . in 31
gen whalf = cond(g == 1, 1.5, 1)
gen wneg = cond(_n == 50, -1, 1)
gen gappy = cond(_n == 1, 100, _n / 50)
gen double big = 1e6 + 1000 * mod(_n, 3)";

const HISTOGRAMS: &[(&str, &str)] = &[
    ("d1", "twoway histogram d, discrete"),
    (
        "d2",
        "twoway histogram d [fw=w] if g == 0, discrete percent",
    ),
    ("d3", "twoway histogram d, discrete width(2) freq gap(10)"),
    ("d4", "twoway histogram big, discrete"),
    ("w1", "twoway histogram x [fw=w], freq bin(5)"),
    ("w2", "twoway histogram x [fw=2*w], freq bin(3)"),
    ("w3", "twoway histogram x in 1/40 [fw=w], start(0) bin(3)"),
    ("w4", "twoway histogram x [fw=whalf] if g == 0, bin(3)"),
    ("w5", "histogram x [fw=2*w], freq bin(3)"),
    ("p1", "twoway histogram x"),
    ("p2", "twoway histogram x, width(3) start(-1) fraction"),
    ("p3", "twoway histogram gappy, bin(5) freq"),
    ("b1", "twoway histogram d, by(g) discrete"),
    ("b2", "twoway histogram x [fw=w], by(g)"),
    (
        "o1",
        "twoway (histogram d, discrete freq) (histogram x if g == 1, freq bin(2))",
    ),
    (
        "o2",
        "twoway (histogram x if g == 0) (histogram x if x > 1000)",
    ),
    ("e1", "twoway histogram x [aw=w]"),
    ("e2", "twoway histogram x [pw=w]"),
    ("e3", "twoway histogram x [fw=whalf]"),
    ("e4", "twoway histogram x [fw=wneg]"),
    ("e5", "twoway histogram d, discrete bin(3)"),
    ("e6", "twoway histogram x, bin(4) width(2)"),
    ("e7", "twoway histogram x, start(3)"),
    ("e8", "twoway histogram x, freq percent"),
    ("e9", "twoway histogram x, bin(0)"),
    ("f1", "twoway histogram x, bin(2.5)"),
    ("f2", "twoway histogram x, width(0)"),
    ("f3", "twoway histogram x, gap(100)"),
    ("f4", "histogram x [aw=w]"),
];

/// `discrete`, `gap()` and frequency weights were accepted and ignored, and the default number
/// of bins was not Stata's.
#[test]
fn twoway_histogram_bins_match_stata() {
    check_histograms("aie314_twoway_histogram", HISTOGRAM_DATA, HISTOGRAMS);
}

/// Rows without a by() group are left out before their weights are checked.
#[test]
fn histogram_weights_without_a_group() {
    let data = "\
set obs 40
gen double x = sin(_n * 1.3)
gen g = ceil(_n / 10)
replace g = . in 1/10
gen none = .
gen str2 s = cond(_n <= 10, \"\", \"a\" + string(mod(_n, 2)))
gen w = 1 + mod(_n, 3)
gen wneg = cond(_n == 3, -1, w)
gen whalf = cond(_n == 4, .5, w)
gen wlast = cond(_n == 33, -1, w)
";
    check_histograms(
        "aie314_histogram_by_weights",
        data,
        &[
            ("a1", "twoway histogram x [fw=wneg], by(g) bin(4) freq"),
            ("a2", "twoway histogram x [fw=whalf], by(s) bin(3)"),
            ("a3", "twoway histogram x [fw=wneg], by(g, missing)"),
            ("a4", "twoway histogram x [fw=whalf], by(g, missing)"),
            ("a5", "twoway histogram x [fw=wlast], by(g)"),
            ("a6", "twoway histogram x [fw=wneg]"),
            ("a7", "twoway histogram x [fw=wneg], by(none)"),
            ("a8", "histogram x [fw=wneg], by(g)"),
        ],
    );
}

fn check_histograms(case_id: &str, data: &str, cases: &[(&str, &str)]) {
    let stata = stata_sersets(case_id, data, cases);
    let (_dir, mut s) = session(data);
    for (tag, command) in cases {
        let rc = s.eval(command).map_or_else(|e| e.rc(), |_| 0);
        assert_eq!(rc, stata_rc(&stata, tag), "{command}");
        if rc != 0 {
            continue;
        }
        let layers = layers(&s);
        for k in 0..2 {
            // Stata leaves empty bins out.
            let kernel = match layers.get(k) {
                Some(PlotLayer::Bar { bars, .. }) => bars
                    .iter()
                    .filter(|b| b.1 > 0.0)
                    .map(|&(x, height)| vec![height, x])
                    .collect(),
                Some(PlotLayer::Histogram { bins, .. }) => bins
                    .iter()
                    .filter(|b| b.count > 0)
                    .map(|b| vec![b.count as f64, 0.5 * (b.start + b.end)])
                    .collect(),
                _ => Vec::new(),
            };
            let expected = serset_rows(&stata, tag, k)
                .into_iter()
                .map(|r| vec![r[0], r[2]])
                .collect();
            assert_rows(&format!("{command} [{k}]"), kernel, expected);
        }
    }
}

const BOX_DATA: &str = "\
set obs 60
gen g = mod(_n, 3)
gen h = _n > 30
gen y = _n + 10 * g + cond(_n == 60, 200, 0)
gen z = 100 - y
replace y = . in 7
gen w = 1 + mod(_n, 2)
label define gl 0 \"Low\" 1 \"Mid\" 2 \"High\"
label values g gl";

const BOXES: &[(&str, &str)] = &[
    ("a", "graph hbox y, over(g) ytitle(\"Value\") yline(50)"),
    ("b", "graph hbox y z [fw=w], over(g) by(h)"),
    ("c", "graph hbox y"),
    ("d", "graph hbox y in 1/30, over(g) nooutsides"),
];

/// The boxes of `graph hbox` lay thousands of pixels outside the picture, without labels.
#[test]
fn graph_hbox_draws_its_boxes_inside_the_frame() {
    let stata = stata_sersets("aie314_graph_hbox", BOX_DATA, BOXES);
    let (_dir, mut s) = session(BOX_DATA);
    for (tag, command) in BOXES {
        s.run_script(command).unwrap();
        assert_eq!(stata_rc(&stata, tag), 0);
        let plot = s.latest_plot().unwrap();
        let svg = plot.svg.clone().unwrap();
        let panels = plot.panels.len().max(1);
        let layers = layers(&s);

        // Every median, quartile, adjacent value and outside value, per panel.
        let (mut kernel, mut expected) = (vec![Vec::new(); panels], vec![Vec::new(); panels]);
        for layer in &layers {
            let k = layer
                .panel()
                .and_then(|id| plot.panels.iter().position(|p| p.id == id))
                .unwrap_or(0);
            match layer {
                PlotLayer::Rcap { intervals, .. } => {
                    kernel[k].extend(intervals.iter().flat_map(|i| [vec![i.1], vec![i.2]]));
                }
                PlotLayer::Scatter { points, .. } => {
                    kernel[k].extend(points.iter().map(|p| vec![p.0]));
                }
                other => panic!("{other:?}"),
            }
        }
        for (k, rows) in expected.iter_mut().enumerate() {
            let values = serset_rows(&stata, tag, k);
            rows.extend(values.into_iter().map(|r| vec![r[0]]));
        }
        for (kernel, expected) in kernel.into_iter().zip(expected) {
            assert_rows(command, kernel, expected);
        }

        let height = attribute(&svg, "height");
        let marks = &svg[svg.find("rs-marks").unwrap()..svg.find("rs-axes").unwrap()];
        for (name, limit) in [
            ("x1", 720.0),
            ("x2", 720.0),
            ("cx", 720.0),
            ("y1", height),
            ("y2", height),
            ("cy", height),
        ] {
            for part in marks.split(&format!(" {name}=\"")).skip(1) {
                let v: f64 = part[..part.find('"').unwrap()].parse().unwrap();
                assert!((0.0..=limit).contains(&v), "{command}: {name}={v}");
            }
        }
        if command.contains("over(") {
            let y_of = |label: &str| {
                let end = svg.find(&format!(">{label}</text>")).unwrap();
                attribute(&svg[svg[..end].rfind("<text").unwrap()..end], "y")
            };
            assert!(y_of("Low") < y_of("Mid") && y_of("Mid") < y_of("High"));
        }
    }
}

/// The first value of an attribute in `svg`.
fn attribute(svg: &str, name: &str) -> f64 {
    let (_, rest) = svg.split_once(&format!(" {name}=\"")).unwrap();
    rest[..rest.find('"').unwrap()].parse().unwrap()
}

/// `b()`, `se()`, `v()` and `ci()` were ignored for estimation results.
#[test]
fn coefplot_plots_the_named_matrices_of_e() {
    let mut script = String::from(
        "clear
set obs 40
gen double x = _n / 10
gen double z = mod(_n, 5) - 2
gen double y = 0.5 + 0.25*x - 0.1*z + 0.05*sin(_n)
capture program drop addmi
program define addmi, eclass
  matrix b_mi = (9, 8, 7)
  matrix V_mi = (1, 0, 0 \\ 0, 4, 0 \\ 0, 0, 9)
  matrix se_mi = (.5, .25, .125)
  matrix ci_mi = (8, 7, 6 \\ 10, 11, 12)
  matrix D = (1, 2, 3 \\ 4, 5, 6 \\ 7, 8, 9)
  matrix q = (6, 5)
  matrix colnames b_mi = x z _cons
  matrix colnames D = x z _cons
  matrix colnames q = z x
  foreach m in b_mi V_mi se_mi ci_mi D q {
    matrix copy_ = `m'
    ereturn matrix `m' = copy_
  }
end
matrix D = (1, 2, 3 \\ 4, 5, 6 \\ 7, 8, 9)
matrix colnames D = x z _cons
quietly regress y x z
addmi
estimates store m1
quietly regress y z x
addmi
estimates store m2
estimates restore m1
",
    );
    let plots: &[(&str, &str, &[usize])] = &[
        ("a", "., b(b_mi) v(V_mi) keep(x z) ci(90 50)", &[1, 2]),
        (
            "b",
            "(m1, b(D[2,])) (m2, se(se_mi) ci((se_mi b_mi) ci_mi)), v(V_mi) level(80)",
            &[1, 2],
        ),
        ("c", "., b(q)", &[1]),
        ("d", "., se(nosuch)", &[1]),
        ("e", "., ci((q se_mi) 80) eform rescale(10)", &[1, 2]),
        ("f", "matrix(D[1,]), se(2) ci(90 (2 3) D)", &[1, 2, 3]),
        ("g", "m*, b(D[,2]) v(V_mi) df(5)", &[1]),
        (
            "h",
            "., b(b_mi) v(V_mi) || m2, se(\"se_mi\") ||, levels(90)",
            &[1],
        ),
        ("i", "., v(D) b(\"b_mi\") ci()", &[1]),
        ("j", "., ci(ci_mi) cismooth v(V_mi)", &[1, 50, 51]),
    ];
    let mut matrices = Vec::new();
    for (tag, options, cis) in plots {
        let limits: String = cis
            .iter()
            .map(|i| format!(" {tag}_ll{i} {tag}_ul{i}"))
            .collect();
        script.push_str(&format!(
            "coefplot {options} generate({tag}_) nodraw
mkmat {tag}_by {tag}_plot {tag}_at {tag}_b {tag}_se {tag}_df {tag}_pval{limits} if {tag}_at < ., matrix({tag})
"
        ));
        matrices.push((*tag).to_string());
    }
    let codes = [
        "., b(b_mi) se(se_mi) v(V_mi)",
        "., b(e(b_mi))",
        "., b(D[9,])",
        "(.) (., b(nosuch)),",
        "(., b(nosuch)) (m2),",
        "., b(nosuch)",
        "., b(nosuch) generate(u1_)",
        "(.) (., b(nosuch)), generate(u2_)",
        "(., b(nosuch)) (m2), generate(u3_)",
        "(.) (., keep(nosuch)), generate(u4_)",
        "(., keep(nosuch)) (m2),",
        "., v(V_mi[2,])",
        "., ci(se_mi b_mi)",
        "., ci((se_mi))",
        "., ci((se_mi b_mi se_mi))",
        "., ci(150)",
    ];
    let mut scalars = Vec::new();
    for (i, options) in codes.iter().enumerate() {
        script.push_str(&format!(
            "capture coefplot {options} nodraw\nscalar rc{i} = _rc\n"
        ));
        scalars.push(scalar_key::scalar(&format!("rc{i}")));
    }
    script.push_str("* @OBSERVE\n");
    // `generate()` stores floats.
    let mut case = DiffCase::new("aie314_coefplot_matrices", script)
        .with_reference_ssc_packages(["coefplot"])
        .require_matrices(matrices)
        .require_scalars(scalars)
        .tolerances(1e-6, 1e-6);
    if let Some(dir) = std::env::var_os("RUSTATA_REFERENCE_PLUS_DIR") {
        case = case.with_reference_plus_dir(dir);
    }
    run_case_from_env(&case, &GoldenStore::workspace_default())
        .unwrap_or_else(|e| panic!("parity failed: {e:?}"));
}

/// Study squares, diamonds and confidence bands were left out of every format but SVG.
#[test]
fn meta_plots_keep_their_shapes_in_vector_exports() {
    let (dir, mut s) = session(
        "input es se\n.2 .1\n.5 .2\n-.1 .15\n.4 .3\nend\ngen byte g = _n > 2\nmeta set es se",
    );
    for command in [
        "meta forestplot",
        "meta forestplot, subgroup(g)",
        "meta funnelplot",
        "meta funnelplot, contours(1 5 10)",
    ] {
        s.run_script(&format!(
            "{command}\ngraph export f.svg, replace\ngraph export f.eps, replace\n\
             graph export f.pdf, replace\ngraph export f.png, replace"
        ))
        .unwrap();
        let read = |name: &str| {
            String::from_utf8_lossy(&std::fs::read(dir.path().join(name)).unwrap()).into_owned()
        };
        let (svg, eps, pdf) = (read("f.svg"), read("f.eps"), read("f.pdf"));
        let shapes: Vec<&str> = svg.split(" points=\"").skip(1).collect();
        assert!(!shapes.is_empty(), "{command}");
        for shape in shapes {
            let points = &shape[..shape.find('"').unwrap()];
            let short = |v: &str| format!("{}", v.parse::<f64>().unwrap());
            for (i, point) in points.split(' ').enumerate() {
                let (x, y) = point.split_once(',').unwrap();
                let at = format!("{} {}", short(x), short(y));
                let (ps_op, pdf_op) = if i == 0 {
                    ("moveto", "m")
                } else {
                    ("lineto", "l")
                };
                assert!(eps.contains(&format!("{at} {ps_op}")), "{command}: {at}");
                assert!(pdf.contains(&format!("{at} {pdf_op}")), "{command}: {at}");
            }
        }
    }
}

const WEIGHTED_DATA: &str = "\
set obs 12
gen double x = _n^2
gen double y = x + 1000
gen double z = x + 2000
gen double w1 = .1
gen double w2 = real(word(\".1 .2 .3 .2 .2 .2\", _n))
gen double w3 = 1/3 if _n <= 6
gen double w4 = 1 + 3e-8*(_n == 2) if _n <= 4
gen double w5 = 1000 + .03*(_n == 2) if _n <= 4
gen double w6 = 1e-7*_n";

/// Percentiles with weights: `graph bar` follows `collapse`, box plots follow `summarize`.
#[test]
fn weighted_bars_and_boxes_take_statas_percentiles() {
    let commands: Vec<(String, String)> = (1..=6)
        .flat_map(|i| {
            [
                (
                    format!("bar{i}"),
                    format!("graph bar (p25) x (median) y (p75) z [aw=w{i}]"),
                ),
                (format!("box{i}"), format!("graph box x [aw=w{i}]")),
            ]
        })
        .collect();
    let cases: Vec<(&str, &str)> = commands
        .iter()
        .map(|(tag, command)| (tag.as_str(), command.as_str()))
        .collect();
    let stata = stata_sersets("aie314_graph_weighted_percentiles", WEIGHTED_DATA, &cases);
    let (_dir, mut s) = session(WEIGHTED_DATA);
    for (tag, command) in cases {
        s.run_script(command).unwrap();
        assert_eq!(stata_rc(&stata, tag), 0, "{command}");
        let mut kernel = Vec::new();
        for layer in layers(&s) {
            match layer {
                PlotLayer::Bar { bars, .. } => kernel.extend(bars.iter().map(|b| vec![b.1])),
                PlotLayer::Rcap { intervals, .. } => {
                    kernel.extend(intervals.iter().flat_map(|i| [vec![i.1], vec![i.2]]));
                }
                PlotLayer::Scatter { points, .. } => {
                    kernel.extend(points.iter().map(|p| vec![p.1]));
                }
                other => panic!("{other:?}"),
            }
        }
        let expected = serset_rows(&stata, tag, 0);
        assert_rows(
            command,
            kernel,
            expected.into_iter().map(|r| vec![r[0]]).collect(),
        );
    }
}

const TWOWAY_DATA: &str = "\
set obs 9
gen double x = _n / 4
gen double x0 = _n - 4
gen double y = 2 + ln(x) + sin(_n) / 3
gen double y2 = y + x if !inlist(_n, 5, 7)
replace y = . in 5
gen w = 1 + mod(_n, 3)
gen half = w / 2
gen g = mod(_n, 4)
gen gx = 1 + mod(_n - 1, 3)
gen gy = 10 * ceil(_n / 3)
gen double z = 10 * gx + gy * sin(_n)
replace z = . in 5
gen str1 s = \"a\"
gen late = _n > 3
gen double far = 2e5 + _n
gen double big = cond(y < ., x, 1e12)";

const TWOWAY_PLOTS: &str = "\
contour z gy gx if _n != 3, zlabel(10) zlabel(25 `\"\"low\" \"20\"\"');contourline z gy gx in 4/9, zlabel(25, add)
contour w gy gx if _n < 7 & _n != 4, ccuts(2 3) heatmap interp(no);contourline z gy gx in 1/6, ccuts(25 10)
contourline w gy gx in 1/6, zlabel(0 (1) 4) clwidths(thick) colorlines
contour z gy gx [aw=w];contour z gy;contour z gy gx w;contour s gy gx;contour z gy gx, foo
contour z gy gx, levels(3) ccuts(20);contourline z gy gx if late, levels(2) by(late)
fpfit y x;fpfit y x0 if g < 3, estopts(degree(1));fpfitci y x [fw=w]
fpfit y x [aw=w], estopts(powers(0 3) degree(3))
fpfitci y x0, estopts(vce(cluster g)) level(90) ciplot(rspike) fitplot(connected)
lfit y x [aw=w];lfitci y big, estopts(robust) n(3);lfitci y x [fw=w], stdf n(3)
lfitci y x [w=w], estopts(noconstant) ciplot(rcapsym) n(3);qfitci y far [aw=w], n(3)
qfitci y x, estopts(vce(cluster g)) n(3);kdensity y [aw=w], n(4)
kdensity y [fw=w], n(4) gaussian width(.4);rscatter y y2 x;rcap y y2 x, recast(rconnected)
fpfit y x [iw=w];fpfit y;fpfit y x, n(5);fpfitci y x, stdf;fpfit y x if x > 90
lfit y x [fw=half];lfitci y x [aw=w], stdf;lfitci y x [pw=w], stdr;kdensity y [pw=w]
kdensity y [aw=-w];rscatter y x;rconnected y y2 x, bogus(1);scatter y x, yaxis(9)";

/// Contour plots, fractional polynomials, weights and robust bands of fits, weighted densities,
/// `rscatter` and `rconnected` were r(199).
#[test]
fn twoway_plot_types_match_stata() {
    let commands = TWOWAY_PLOTS.split([';', '\n']).enumerate();
    let cases: Vec<(String, String)> = commands
        .map(|(i, plot)| (format!("c{i}"), format!("twoway {plot}")))
        .collect();
    let named: Vec<(&str, &str)> = cases.iter().map(|(t, c)| (&**t, &**c)).collect();
    let stata = stata_sersets("aie271_m29_twoway", TWOWAY_DATA, &named);
    let (_dir, mut s) = session(TWOWAY_DATA);
    for (tag, command) in named {
        let rc = s.eval(command).map_or_else(|e| e.rc(), |_| 0);
        assert_eq!(rc, stata_rc(&stata, tag), "{command}");
        if rc != 0 {
            continue;
        }
        let contour = command.contains("contour");
        let layers = layers(&s);
        let mut kernel = Vec::new();
        for (i, layer) in layers.iter().enumerate() {
            // The highest region is drawn first.
            let level = if contour { layers.len() - i } else { 0 } as f64;
            match layer {
                PlotLayer::Area { points, .. }
                | PlotLayer::Line { points, .. }
                | PlotLayer::Connected { points, .. }
                | PlotLayer::Scatter { points, .. } => {
                    kernel.extend(points.iter().map(|&(x, y)| vec![level, x, y]));
                }
                PlotLayer::Rarea { intervals, .. } | PlotLayer::Rcap { intervals, .. } => {
                    let ends = |&(x, lo, hi): &_| [vec![level, x, lo], vec![level, x, hi]];
                    kernel.extend(intervals.iter().flat_map(ends));
                }
                other => panic!("{command}: {other:?}"),
            }
        }
        let mut expected = Vec::new();
        for mut row in serset_rows(&stata, tag, usize::from(contour)) {
            if contour {
                // `z y x levels`: the corners of the polygons, or the points of the lines.
                expected.push(vec![row[3], row[2], row[1]]);
                continue;
            }
            // `kdensity` has the density, its points and the data, the others `y ... x`.
            row.truncate(if command.contains("kdensity") { 2 } else { 4 });
            let x = row.pop().unwrap();
            let present = row.iter().filter(|y| !y.is_nan());
            expected.extend(present.map(|&y| vec![0.0, x, y]));
        }
        if contour {
            // Cells share their corners.
            let key = |row: Vec<f64>| [0, 1, 2].map(|i| (row[i] * 1e4).round() as i64);
            let keys = |rows: Vec<Vec<f64>>| rows.into_iter().map(key).collect();
            let [mut kernel, expected]: [HashSet<_>; 2] = [kernel, expected].map(keys);
            if command.contains("heatmap") {
                // Stata joins the quarters around a point.
                kernel.retain(|corner| expected.contains(corner));
            }
            assert_eq!(kernel, expected, "{command}");
            continue;
        }
        assert_rows(command, kernel, expected);
    }
}
