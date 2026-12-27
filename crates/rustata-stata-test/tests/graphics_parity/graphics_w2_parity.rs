//! Acceptance tests for publication figures: `.gph` files (`graph save`,
//! `graph use`, `saving()`, `name()`), `graph combine`, `grc1leg`, PDF / EPS / PS / PNG export,
//! `marginsplot`, `graph bar` / `graph hbar`, the `lowess`, `lpoly` and `kdensity` (without
//! `at()`) commands, the twoway plot types `lowess`, `lpoly`, `lpolyci`, `qfit`, `qfitci`,
//! `kdensity` and `rcapsym`, dual y axes (`yaxis(1 2)`) and `xline()` / `yline()`.
//!
//! Three differential cases run against Stata 19.5 (`RUSTATA_STATA_MODE=live`; re-recorded as
//! run goldens with `RUSTATA_UPDATE_GOLDEN=1`, replayed offline otherwise):
//!
//! - `graphics_w2_sersets`: what Stata plots (the contents of each graph's sersets) is compared
//!   with the kernel's PlotSpec, plot by plot;
//! - `graphics_w2_smoothers`: the `r()` results and `generate()` variables of `lowess`,
//!   `lpoly` and `kdensity`, re-run in-process on the same script;
//! - `graphics_w2_return_codes`: return codes (including file round trips) as a CLI workflow.
//!
//! `grc1leg` is not installed in the reference Stata, and the exported files are Rustata's own
//! renderings, so those tests are in-process: the files are verified structurally (PDF
//! cross-reference offsets, EPS bounding box, PNG chunk CRCs and an independent inflate of the
//! image data) and for workspace-root confinement.

use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

use rustata_kernel::{
    ColumnData, Orientation, PlotLayer, PlotSpec, StataNum, StataScalar, StataSession,
    WORKSPACE_DENIED_RC, WorkspaceRootPolicy,
};
use rustata_stata_test::{
    CapturedObservation, DiffCase, DifferentialEngine, ExecutionMode, GoldenStore,
    LocalStataEngine, NumericCell, ScalarValue, StripedMatrix, load_run_golden,
    run_workflow_from_env, scalar_key, should_update_golden,
};
use serde_json::Value;
use tempfile::{TempDir, tempdir};

// =============================================================================================
// Fixtures and helpers
// =============================================================================================

/// 25 distinct `x` values, a wavy `y` with one missing value.
const SMOOTH: &str = "\
set obs 25
generate double x = mod(_n * 7, 25) + 0.25 * mod(_n, 3)
generate double y = sin(x / 3) * 5 + mod(_n * 13, 7) - 0.1 * x
replace y = . in 4
";

/// 24 observations, two outcomes and two category variables (one labelled).
const BARS: &str = "\
set obs 24
generate double y = mod(_n * 7, 10) + _n / 4
generate double z = 30 - _n + mod(_n, 3)
generate byte g = mod(_n, 3) + 1
generate byte h = mod(_n, 2)
replace y = . in 5
label define gl 1 \"Low\" 2 \"Mid\" 3 \"High\"
label values g gl
";

/// 20 observations with an interval `lo`/`hi` and a second-axis outcome `z`.
const RANGE: &str = "\
set obs 20
generate double x = _n + mod(_n, 3) / 4
generate double y = mod(_n * 7, 9) + x / 3
generate double lo = y - 1
generate double hi = y + 1.5
generate double z = 100 - x * 3
";

fn session_with(script: &str) -> (TempDir, StataSession) {
    let dir = tempdir().unwrap();
    let mut session = StataSession::new(dir.path());
    session
        .run_script(script)
        .unwrap_or_else(|err| panic!("setup failed: {err}"));
    (dir, session)
}

fn run(session: &mut StataSession, code: &str) -> String {
    session
        .run_script(code)
        .unwrap_or_else(|err| panic!("{code}: {err}"))
        .output
}

fn rc(session: &mut StataSession, code: &str) -> i32 {
    session.eval(code).map(|_| 0).unwrap_or_else(|err| err.rc())
}

fn plot(session: &StataSession) -> &PlotSpec {
    session.latest_plot().expect("a recorded plot")
}

fn svg(spec: &PlotSpec) -> &str {
    spec.svg.as_deref().expect("a rendered SVG")
}

fn close(a: f64, b: f64, tol: f64) -> bool {
    (a - b).abs() <= tol * (1.0 + a.abs().max(b.abs()))
}

/// The layers of `spec`, including those of a kernel-drawn graph (kept in its metadata).
fn layers(spec: &PlotSpec) -> Vec<PlotLayer> {
    if spec.layers.is_empty()
        && let Some(v) = spec.metadata.get("kernel_layers")
    {
        return serde_json::from_value(v.clone()).expect("kernel_layers");
    }
    spec.layers.clone()
}

/// `(x, y)` points of a path-like layer.
fn points(layer: &PlotLayer) -> Vec<(f64, f64)> {
    match layer {
        PlotLayer::Scatter { points, .. }
        | PlotLayer::Line { points, .. }
        | PlotLayer::Connected { points, .. }
        | PlotLayer::Area { points, .. }
        | PlotLayer::Lfit { points, .. } => points.clone(),
        other => panic!("not a path layer: {other:?}"),
    }
}

/// `(x, lo, hi)` intervals of a range layer.
fn intervals(layer: &PlotLayer) -> Vec<(f64, f64, f64)> {
    match layer {
        PlotLayer::Rcap { intervals, .. }
        | PlotLayer::Rarea { intervals, .. }
        | PlotLayer::Rline { intervals, .. } => intervals.clone(),
        other => panic!("not a range layer: {other:?}"),
    }
}

fn count(text: &str, needle: &str) -> usize {
    text.matches(needle).count()
}

/// Rows of the columns `cols` of `m` in which every one of them is non-missing.
fn finite_rows(m: &StripedMatrix, cols: &[usize]) -> Vec<Vec<f64>> {
    (0..m.rows)
        .filter_map(|r| {
            cols.iter()
                .map(|&c| match m.values[r * m.cols + c] {
                    NumericCell::Finite(v) => Some(v),
                    NumericCell::Missing(_) => None,
                })
                .collect()
        })
        .collect()
}

fn sorted_by_first(mut rows: Vec<Vec<f64>>) -> Vec<Vec<f64>> {
    rows.sort_by(|a, b| a[0].total_cmp(&b[0]));
    rows
}

/// Stata's observation of `case`: live (re-recording the run golden under
/// `RUSTATA_UPDATE_GOLDEN=1`) or the checked-in run golden offline.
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
    assert!(
        run.eof_completed && run.eof_rc == 0,
        "Stata: rc {}",
        run.eof_rc
    );
    assert_eq!(run.checkpoints.len(), 1);
    run.checkpoints.into_iter().next().unwrap()
}

// =============================================================================================
// Serset parity
// =============================================================================================

/// Saves sersets 0 and 1 of the latest graph as matrices `<tag>_s0` / `<tag>_s1`.
const SERSET_PRELUDE: &str = r"capture program drop dumpss
program define dumpss
  args tag
  forvalues k = 0/1 {
    capture serset set `k'
    if _rc == 0 {
      preserve
      serset use, clear
      mkmat _all, matrix(`tag'_s`k')
      restore
    }
  }
end
capture program drop fresh
program define fresh
  capture graph drop _all
  capture serset clear
  capture serset reset_id
end
";

/// How a serset maps onto the kernel's layers.
#[derive(Debug, Clone, Copy)]
enum Check {
    /// Serset `set` columns `(y, x)` are the points of layer `layer`.
    Path {
        set: usize,
        layer: usize,
        y: usize,
        x: usize,
    },
    /// Serset `set` columns `(lo, hi, x)` are the intervals of layer `layer`.
    Band {
        set: usize,
        layer: usize,
        lo: usize,
        hi: usize,
        x: usize,
    },
    /// `graph bar` / `graph hbar`: `(_values, _variables, over codes...)` or, with `asyvars`,
    /// `(yvar, series code)` against `metadata.bars`.
    Bars,
    /// `marginsplot`: one serset per plotted series, `(_ci_lb, _ci_ub, x, _margin)`, against
    /// `metadata.marginsplot.points`.
    Margins { series: usize },
}

const fn path(set: usize, layer: usize, y: usize, x: usize) -> Check {
    Check::Path { set, layer, y, x }
}

const fn band(set: usize, layer: usize, lo: usize, hi: usize, x: usize) -> Check {
    Check::Band {
        set,
        layer,
        lo,
        hi,
        x,
    }
}

/// `margins` runs before the margins cases (on [`BARS`]).
const MARGINS_SETUP: &str = "quietly regress y c.z##i.h";

/// `(tag, data, setup, command, checks)`.
type SersetCase = (
    &'static str,
    &'static str,
    &'static str,
    &'static str,
    &'static [Check],
);

const SERSET_CASES: &[SersetCase] = &[
    // twoway smoothers: `(fit, x)` (lpolyci / qfitci add the band).
    ("tlw", SMOOTH, "", "twoway lowess y x", &[path(0, 0, 0, 1)]),
    (
        "tlwb",
        SMOOTH,
        "",
        "twoway lowess y x, bwidth(0.4) mean",
        &[path(0, 0, 0, 1)],
    ),
    (
        "tlwn",
        SMOOTH,
        "",
        "twoway lowess y x, noweight",
        &[path(0, 0, 0, 1)],
    ),
    ("tlp", SMOOTH, "", "twoway lpoly y x", &[path(0, 0, 0, 1)]),
    (
        "tlpg",
        SMOOTH,
        "",
        "twoway lpoly y x, degree(2) kernel(gaussian)",
        &[path(0, 0, 0, 1)],
    ),
    (
        "tlpb",
        RANGE,
        "",
        "twoway lpoly y x, bwidth(3) kernel(biweight) degree(1)",
        &[path(0, 0, 0, 1)],
    ),
    // Pilot windows that over-identify every fit (Stata's standard error where a pilot fit is
    // exactly identified is rounding noise); the default pilot width is 1.5 times the
    // rule-of-thumb bandwidth even under bwidth().
    (
        "tlpci",
        SMOOTH,
        "",
        "twoway lpolyci y x, bwidth(2) pwidth(3)",
        &[band(0, 0, 2, 3, 1), path(0, 1, 0, 1)],
    ),
    (
        "tlpcg",
        SMOOTH,
        "",
        "twoway lpolyci y x, degree(1) bwidth(1.5) kernel(gaussian)",
        &[band(0, 0, 2, 3, 1), path(0, 1, 0, 1)],
    ),
    (
        "tlpcr",
        RANGE,
        "",
        "twoway lpolyci y x, level(90) pwidth(4)",
        &[band(0, 0, 2, 3, 1), path(0, 1, 0, 1)],
    ),
    ("tqf", SMOOTH, "", "twoway qfit y x", &[path(0, 0, 0, 1)]),
    (
        "tqfci",
        SMOOTH,
        "",
        "twoway qfitci y x",
        &[band(0, 0, 1, 2, 3), path(0, 1, 0, 3)],
    ),
    (
        "tqfs",
        RANGE,
        "",
        "twoway qfitci y x, stdf level(90)",
        &[band(0, 0, 1, 2, 3), path(0, 1, 0, 3)],
    ),
    ("tkd", SMOOTH, "", "twoway kdensity x", &[path(0, 0, 0, 1)]),
    (
        "tkdo",
        SMOOTH,
        "",
        "twoway kdensity y, n(40) kernel(biweight) bwidth(2)",
        &[path(0, 0, 0, 1)],
    ),
    (
        "tkdr",
        RANGE,
        "",
        "twoway kdensity x, range(-2 25) n(60) kernel(triangle)",
        &[path(0, 0, 0, 1)],
    ),
    (
        "trs",
        RANGE,
        "",
        "twoway rcapsym lo hi x",
        &[band(0, 0, 0, 1, 2)],
    ),
    // Dual y axes: plots of one sample share a serset `(y, x, z)`.
    (
        "tya",
        RANGE,
        "",
        "twoway (scatter y x) (line z x, yaxis(2))",
        &[path(0, 0, 0, 1), path(0, 1, 2, 1)],
    ),
    // Standalone commands: lowess `(y, x, smooth)`, kdensity `(density, x)`.
    (
        "clw",
        SMOOTH,
        "",
        "lowess y x",
        &[path(0, 0, 0, 1), path(0, 1, 2, 1)],
    ),
    (
        "clwb",
        RANGE,
        "",
        "lowess y x, bwidth(0.5) noweight",
        &[path(0, 0, 0, 1), path(0, 1, 2, 1)],
    ),
    ("ckd", SMOOTH, "", "kdensity x", &[path(0, 0, 0, 1)]),
    (
        "ckdg",
        SMOOTH,
        "",
        "kdensity y, kernel(gaussian) n(30)",
        &[path(0, 0, 0, 1)],
    ),
    // graph bar / hbar.
    (
        "b1",
        BARS,
        "",
        "graph bar (mean) y, over(g)",
        &[Check::Bars],
    ),
    (
        "b2",
        BARS,
        "",
        "graph bar (mean) y z, over(g)",
        &[Check::Bars],
    ),
    (
        "b3",
        BARS,
        "",
        "graph hbar (sum) y, over(g) over(h)",
        &[Check::Bars],
    ),
    (
        "b4",
        BARS,
        "",
        "graph bar (count) y, over(g)",
        &[Check::Bars],
    ),
    (
        "b5",
        BARS,
        "",
        "graph bar (median) y (p25) z, over(g)",
        &[Check::Bars],
    ),
    (
        "b6",
        BARS,
        "",
        "graph bar (percent) y, over(g)",
        &[Check::Bars],
    ),
    (
        "b7",
        BARS,
        "",
        "graph bar y, over(g) asyvars",
        &[Check::Bars],
    ),
    ("b8", BARS, "", "graph bar (mean) y", &[Check::Bars]),
    (
        "b9",
        BARS,
        "",
        "graph bar (max) y (min) z, over(h) stack",
        &[Check::Bars],
    ),
    // marginsplot after margins.
    (
        "m1",
        BARS,
        MARGINS_SETUP,
        "quietly margins, at(z = (5(5)25))\nmarginsplot",
        &[Check::Margins { series: 1 }],
    ),
    (
        "m2",
        BARS,
        MARGINS_SETUP,
        "quietly margins h, at(z = (10 20))\nmarginsplot",
        &[Check::Margins { series: 2 }],
    ),
    (
        "m3",
        BARS,
        MARGINS_SETUP,
        "quietly margins h\nmarginsplot",
        &[Check::Margins { series: 1 }],
    ),
    (
        "m4",
        BARS,
        MARGINS_SETUP,
        "quietly margins, dydx(z) at(h = (0 1))\nmarginsplot",
        &[Check::Margins { series: 1 }],
    ),
    (
        "m5",
        BARS,
        MARGINS_SETUP,
        "quietly margins h, at(z = (10 20))\nmarginsplot, level(90) recast(line) recastci(rarea)",
        &[Check::Margins { series: 2 }],
    ),
];

fn serset_case() -> DiffCase {
    let mut script = String::from(SERSET_PRELUDE);
    for (tag, data, setup, command, _) in SERSET_CASES {
        let (pre, last) = command.rsplit_once('\n').unwrap_or(("", command));
        script.push_str(&format!(
            "clear\n{data}\n{setup}\n{pre}\nfresh\ncapture {last}\nscalar {tag}_rc = _rc\n\
             dumpss {tag}\n"
        ));
    }
    script.push_str("* @OBSERVE\n");
    DiffCase::workflow("graphics_w2_sersets", script)
        .optional_scalars(
            SERSET_CASES
                .iter()
                .map(|c| scalar_key::scalar(&format!("{}_rc", c.0))),
        )
        .optional_matrices(
            SERSET_CASES
                .iter()
                .flat_map(|c| [format!("{}_s0", c.0), format!("{}_s1", c.0)]),
        )
}

/// Sersets store floats: compare at 1e-6.
fn near(tag: &str, what: &str, kernel: f64, stata: f64) {
    assert!(
        close(kernel, stata, 1e-6),
        "{tag} {what}: kernel {kernel} vs Stata {stata}"
    );
}

fn check_path(tag: &str, serset: &StripedMatrix, layer: &PlotLayer, y: usize, x: usize) {
    let rows = sorted_by_first(finite_rows(serset, &[x, y]));
    let mut pts = points(layer);
    pts.sort_by(|a, b| a.0.total_cmp(&b.0));
    assert_eq!(pts.len(), rows.len(), "{tag}: point count");
    for (i, (p, row)) in pts.iter().zip(&rows).enumerate() {
        near(tag, &format!("x[{i}]"), p.0, row[0]);
        near(tag, &format!("y[{i}]"), p.1, row[1]);
    }
}

fn check_band(
    tag: &str,
    serset: &StripedMatrix,
    layer: &PlotLayer,
    lo: usize,
    hi: usize,
    x: usize,
) {
    let rows = sorted_by_first(finite_rows(serset, &[x, lo, hi]));
    let mut ivs = intervals(layer);
    ivs.sort_by(|a, b| a.0.total_cmp(&b.0));
    assert_eq!(ivs.len(), rows.len(), "{tag}: interval count");
    for (i, (v, row)) in ivs.iter().zip(&rows).enumerate() {
        near(tag, &format!("x[{i}]"), v.0, row[0]);
        near(tag, &format!("lo[{i}]"), v.1, row[1]);
        near(tag, &format!("hi[{i}]"), v.2, row[2]);
    }
}

fn check_bars(tag: &str, serset: &StripedMatrix, spec: &PlotSpec) {
    let bars = &spec.metadata["bars"];
    let values: Vec<Vec<Option<f64>>> =
        serde_json::from_value(bars["values"][0]["values"].clone()).expect("bar values");
    let names: Vec<&str> = serset.col_stripes.iter().map(|c| c.1.as_str()).collect();
    let all: Vec<usize> = (0..serset.cols).collect();
    let rows = finite_rows(serset, &all);
    assert!(!rows.is_empty(), "{tag}: empty serset");
    let n_cat = values.first().map_or(0, Vec::len);
    let mut seen = 0;
    if names[0] == "_values" {
        // (value, series code, over codes...): the first over() varies fastest.
        let n_over = serset.cols - 2;
        let levels: Vec<usize> = (0..n_over)
            .map(|o| rows.iter().map(|r| r[2 + o] as usize).max().unwrap_or(1))
            .collect();
        assert_eq!(
            levels.iter().product::<usize>().max(1),
            n_cat,
            "{tag}: categories"
        );
        for row in &rows {
            let series = row[1] as usize - 1;
            let mut cat = 0;
            let mut stride = 1;
            for (o, &n) in levels.iter().enumerate() {
                cat += (row[2 + o] as usize - 1) * stride;
                stride *= n;
            }
            let kernel =
                values[series][cat].unwrap_or_else(|| panic!("{tag}: no bar {series},{cat}"));
            near(tag, &format!("bar[{series}][{cat}]"), kernel, row[0]);
            seen += 1;
        }
    } else {
        // asyvars: (value, series code).
        assert_eq!(n_cat, 1, "{tag}: categories");
        for row in &rows {
            let series = row[1] as usize - 1;
            let kernel = values[series][0].unwrap_or_else(|| panic!("{tag}: no bar {series}"));
            near(tag, &format!("bar[{series}]"), kernel, row[0]);
            seen += 1;
        }
    }
    let kernel_bars = values.iter().flatten().filter(|v| v.is_some()).count();
    assert_eq!(kernel_bars, seen, "{tag}: bar count");
}

fn check_margins(tag: &str, stata: &CapturedObservation, spec: &PlotSpec, series: usize) {
    let pts = spec.metadata["marginsplot"]["points"]
        .as_array()
        .expect("marginsplot points");
    for s in 0..series {
        let serset = stata
            .matrices
            .get(&format!("{tag}_s{s}"))
            .unwrap_or_else(|| panic!("{tag}: no serset {s}"));
        let rows = sorted_by_first(finite_rows(serset, &[2, 3, 0, 1]));
        let mut kernel: Vec<[f64; 4]> = pts
            .iter()
            .filter(|p| p["series"].as_u64() == Some(s as u64))
            .map(|p| {
                let f = |k: &str| p[k].as_f64().unwrap_or(f64::NAN);
                [f("x"), f("margin"), f("ci_lb"), f("ci_ub")]
            })
            .collect();
        kernel.sort_by(|a, b| a[0].total_cmp(&b[0]));
        assert_eq!(kernel.len(), rows.len(), "{tag} series {s}: points");
        for (i, (k, row)) in kernel.iter().zip(&rows).enumerate() {
            for (j, what) in ["x", "margin", "ci_lb", "ci_ub"].iter().enumerate() {
                near(tag, &format!("series {s} {what}[{i}]"), k[j], row[j]);
            }
        }
    }
    let kernel_series = pts
        .iter()
        .filter_map(|p| p["series"].as_u64())
        .max()
        .map_or(0, |m| m as usize + 1);
    assert_eq!(kernel_series, series, "{tag}: series");
}

fn serset_of<'a>(stata: &'a CapturedObservation, tag: &str, set: usize) -> &'a StripedMatrix {
    stata
        .matrices
        .get(&format!("{tag}_s{set}"))
        .unwrap_or_else(|| panic!("{tag}: Stata has no serset {set}"))
}

/// Every new plot type draws exactly what Stata 19.5 plots.
#[test]
fn graphics_w2_sersets_match_stata() {
    let stata = stata_reference(&serset_case());
    for &(tag, data, setup, command, checks) in SERSET_CASES {
        let key = scalar_key::scalar(&format!("{tag}_rc"));
        assert!(
            matches!(stata.scalars.get(&key), Some(ScalarValue::Float(v)) if *v == 0.0),
            "{tag}: Stata {:?}",
            stata.scalars.get(&key)
        );
        let (_dir, mut s) = session_with(data);
        if !setup.is_empty() {
            run(&mut s, setup);
        }
        run(&mut s, command);
        let spec = plot(&s).clone();
        let layers = layers(&spec);
        for check in checks {
            match *check {
                Check::Path { set, layer, y, x } => {
                    let serset = serset_of(&stata, tag, set);
                    check_path(tag, serset, &layers[layer], y, x);
                }
                Check::Band {
                    set,
                    layer,
                    lo,
                    hi,
                    x,
                } => {
                    let serset = serset_of(&stata, tag, set);
                    check_band(tag, serset, &layers[layer], lo, hi, x);
                }
                Check::Bars => check_bars(tag, serset_of(&stata, tag, 0), &spec),
                Check::Margins { series } => check_margins(tag, &stata, &spec, series),
            }
        }
    }
}

// =============================================================================================
// lowess / lpoly / kdensity results
// =============================================================================================

const SMOOTHER_SCRIPT: &str = "\
lowess y x, nograph generate(lw1)
lowess y x, nograph generate(lw2) bwidth(0.3)
lowess y x, nograph generate(lw3) mean
lowess y x, nograph generate(lw4) noweight
mkmat lw1 lw2 lw3 lw4 if y < ., matrix(lw)
lpoly y x, nograph generate(lpx lpy)
scalar lp_bw = r(bwidth)
scalar lp_deg = r(degree)
scalar lp_ng = r(ngrid)
scalar lp_N = r(N)
mkmat lpx lpy if lpx < ., matrix(lp1)
lpoly y x, nograph generate(lsx lsy) se(lse) bwidth(2) degree(1) kernel(gaussian)
scalar lp_pw = r(pwidth)
mkmat lsx lsy lse if lsx < ., matrix(lp5)
lpoly y x, nograph generate(ltx lty) se(lte) bwidth(2) pwidth(4)
lpoly y x, nograph generate(lux luy) se(lue) bwidth(2) degree(1)
scalar lp7_pw = r(pwidth)
scalar lp6_pw = r(pwidth)
mkmat ltx lty lte if ltx < ., matrix(lp6)
lpoly y x, nograph generate(lqx lqy) degree(1)
scalar lp2_bw = r(bwidth)
mkmat lqx lqy if lqx < ., matrix(lp2)
lpoly y x, nograph generate(lrx lry) kernel(gaussian) degree(2) n(7)
scalar lp3_bw = r(bwidth)
scalar lp3_ng = r(ngrid)
mkmat lrx lry if lrx < ., matrix(lp3)
lpoly y x, nograph at(x) generate(lay) bwidth(2.5) kernel(cosine)
mkmat lay if y < ., matrix(lp4)
kdensity x, nograph generate(kx kd)
scalar kd_bw = r(bwidth)
scalar kd_n = r(n)
scalar kd_s = r(scale)
mkmat kx kd if kx < ., matrix(kd1)
kdensity y, nograph generate(kx2 kd2) n(10) kernel(triangle)
scalar kd2_bw = r(bwidth)
scalar kd2_n = r(n)
mkmat kx2 kd2 if kx2 < ., matrix(kd2)
kdensity y, nograph generate(kx4 kd4) n(40)
scalar kd4_n = r(n)
mkmat kx4 kd4 if kx4 < ., matrix(kd4)
lpoly y x, nograph generate(lvx lvy) n(40) degree(1)
scalar lp8_ng = r(ngrid)
mkmat lvx lvy if lvx < ., matrix(lp8)
kdensity y, nograph generate(kx3 kd3) bwidth(1.5) kernel(parzen)
scalar kd3_s = r(scale)
mkmat kx3 kd3 if kx3 < ., matrix(kd3)
";

const SMOOTHER_SCALARS: &[&str] = &[
    "lp_bw", "lp_deg", "lp_ng", "lp_pw", "lp6_pw", "lp7_pw", "lp_N", "lp2_bw", "lp3_bw", "lp3_ng",
    "kd_bw", "kd_n", "kd_s", "kd2_bw", "kd2_n", "kd3_s", "kd4_n", "lp8_ng",
];
const SMOOTHER_MATRICES: &[&str] = &[
    "lw", "lp1", "lp2", "lp3", "lp4", "lp5", "lp6", "lp8", "kd1", "kd2", "kd3", "kd4",
];

/// `lowess`, `lpoly` and `kdensity` without `at()`: `generate()` variables and `r()`.
#[test]
fn graphics_w2_smoother_results_match_stata() {
    let script = format!("clear\n{SMOOTH}\n{SMOOTHER_SCRIPT}* @OBSERVE\n");
    let case = DiffCase::workflow("graphics_w2_smoothers", script)
        .optional_scalars(SMOOTHER_SCALARS.iter().map(|s| scalar_key::scalar(s)))
        .optional_matrices(SMOOTHER_MATRICES.iter().map(|m| (*m).to_string()));
    let stata = stata_reference(&case);
    // The kernel has no `mkmat`: run the rest and read the variables directly.
    let (_dir, mut s) = session_with(SMOOTH);
    let kernel_script: String = SMOOTHER_SCRIPT
        .lines()
        .filter(|l| !l.starts_with("mkmat "))
        .map(|l| format!("{l}\n"))
        .collect();
    run(&mut s, &kernel_script);
    let kernel_matrices: BTreeMap<String, Vec<Vec<Option<f64>>>> = SMOOTHER_SCRIPT
        .lines()
        .filter(|l| l.starts_with("mkmat "))
        .map(|l| kernel_mkmat(&s, l))
        .collect();
    for name in SMOOTHER_SCALARS {
        let Some(ScalarValue::Float(expected)) = stata.scalars.get(&scalar_key::scalar(name))
        else {
            panic!(
                "{name}: Stata {:?}",
                stata.scalars.get(&scalar_key::scalar(name))
            );
        };
        let Some(StataScalar::Float(actual)) = s.scalar(name) else {
            panic!("{name}: kernel {:?}", s.scalar(name));
        };
        assert!(
            close(*actual, *expected, 1e-9),
            "{name}: kernel {actual} vs Stata {expected}"
        );
    }
    for name in SMOOTHER_MATRICES {
        let expected = &stata.matrices[*name];
        let actual = &kernel_matrices[*name];
        assert_eq!(
            (actual.len(), actual.first().map_or(0, Vec::len)),
            (expected.rows, expected.cols),
            "{name}: shape"
        );
        for (i, (a, e)) in actual.iter().flatten().zip(&expected.values).enumerate() {
            match (a, e) {
                (Some(a), NumericCell::Finite(e)) => {
                    assert!(close(*a, *e, 1e-9), "{name}[{i}]: kernel {a} vs Stata {e}")
                }
                (None, NumericCell::Missing(_)) => {}
                other => panic!("{name}[{i}]: {other:?}"),
            }
        }
    }
}

/// The rows `mkmat <vars> if <var> < ., matrix(<name>)` builds, read from the kernel's dataset.
fn kernel_mkmat(s: &StataSession, line: &str) -> (String, Vec<Vec<Option<f64>>>) {
    let rest = line.strip_prefix("mkmat ").unwrap();
    let (vars, tail) = rest.split_once(" if ").unwrap();
    let (cond, name) = tail.split_once(" < ., matrix(").unwrap();
    let column = |v: &str| {
        s.dataset()
            .variable(v)
            .unwrap_or_else(|| panic!("{line}: no variable {v}"))
            .data()
            .clone()
    };
    let num = |c: &ColumnData, r: usize| match c.get_num(r) {
        Some(StataNum::Finite(v)) => Some(v),
        _ => None,
    };
    let cond = column(cond);
    let cols: Vec<ColumnData> = vars.split_whitespace().map(column).collect();
    let rows = (0..s.dataset().n_obs())
        .filter(|&r| num(&cond, r).is_some())
        .map(|r| cols.iter().map(|c| num(c, r)).collect())
        .collect();
    (name.trim_end_matches(')').to_string(), rows)
}

// =============================================================================================
// Return codes (CLI workflow parity)
// =============================================================================================

/// `(tag, command, Stata rc)` on [`RANGE`], in order (files persist between commands).
const RC_CASES: &[(&str, &str, i32)] = &[
    ("sc1", "scatter y x, name(g1)", 0),
    ("sc2", "line y x, name(g2)", 0),
    ("sc3", "scatter y x, name(g1)", 110),
    ("sc4", "scatter y x, name(g1, replace)", 0),
    // graph save / use.
    ("save1", "graph save g1 \"gs_one.gph\"", 0),
    ("save1f", "confirm file \"gs_one.gph\"", 0),
    ("save1again", "graph save g1 \"gs_one.gph\"", 602),
    ("save1rep", "graph save g1 \"gs_one.gph\", replace", 0),
    ("save2", "graph save \"gs_two\"", 0),
    ("save2f", "confirm file \"gs_two.gph\"", 0),
    ("savenosuch", "graph save nosuch \"gs_x.gph\"", 111),
    ("use1", "graph use \"gs_one.gph\"", 0),
    ("usenosuch", "graph use \"gs_nosuch.gph\"", 601),
    ("use2", "graph use gs_two, name(g9)", 0),
    ("use2again", "graph use gs_two, name(g9)", 110),
    ("use2rep", "graph use gs_two, name(g9, replace)", 0),
    // graph combine.
    ("comb1", "graph combine g1 g2", 0),
    ("comb2", "graph combine g1 nosuch", 198),
    ("comb3", "graph combine g1", 0),
    (
        "comb4",
        "graph combine \"gs_one.gph\" \"gs_two.gph\", rows(1) xcommon",
        0,
    ),
    ("comb5", "graph combine gs_one gs_two, cols(1) ycommon", 198),
    (
        "comb6",
        "graph combine g1 g2 g1, holes(2) rows(2) title(\"T\") note(\"N\")",
        0,
    ),
    ("comb7", "graph combine g1 g2, name(cc)", 0),
    ("comb7again", "graph combine g1 g2, name(cc)", 110),
    (
        "comb8",
        "graph combine g1 g2, name(cc, replace) saving(gs_comb, replace)",
        0,
    ),
    ("comb8f", "confirm file \"gs_comb.gph\"", 0),
    ("comb9", "graph combine", 198),
    (
        "comb10",
        "graph combine g1 \"gs_comb.gph\", colfirst iscale(0.8)",
        0,
    ),
    // saving() on plot commands.
    ("sav1", "twoway scatter y x, saving(gs_sav)", 0),
    ("sav1f", "confirm file \"gs_sav.gph\"", 0),
    ("sav1again", "twoway scatter y x, saving(gs_sav)", 602),
    ("sav1rep", "twoway scatter y x, saving(gs_sav, replace)", 0),
    ("sav2", "histogram y, saving(gs_hist) name(hh)", 0),
    ("sav2f", "confirm file \"gs_hist.gph\"", 0),
    ("sav3", "graph bar (mean) y, over(x) saving(gs_bar)", 0),
    ("sav3f", "confirm file \"gs_bar.gph\"", 0),
    ("sav4", "lowess y x, saving(gs_low)", 0),
    ("sav4f", "confirm file \"gs_low.gph\"", 0),
    // graph export formats.
    ("ex_png", "graph export \"gx_out.png\", replace", 0),
    ("exf_png", "confirm file \"gx_out.png\"", 0),
    ("ex_pdf", "graph export \"gx_out.pdf\", replace", 0),
    ("exf_pdf", "confirm file \"gx_out.pdf\"", 0),
    ("ex_eps", "graph export \"gx_out.eps\", replace", 0),
    ("exf_eps", "confirm file \"gx_out.eps\"", 0),
    ("ex_ps", "graph export \"gx_out.ps\", replace", 0),
    ("exf_ps", "confirm file \"gx_out.ps\"", 0),
    ("ex_svg", "graph export \"gx_out.svg\", replace", 0),
    ("exf_svg", "confirm file \"gx_out.svg\"", 0),
    ("ex_pdf_again", "graph export \"gx_out.pdf\"", 602),
    ("ex_tif", "graph export \"gx_out.tif\", replace", 111),
    ("exf_tif", "confirm file \"gx_out.tif\"", 601),
    ("ex_gif", "graph export \"gx_out.gif\", replace", 198),
    ("exf_gif", "confirm file \"gx_out.gif\"", 601),
    ("ex_emf", "graph export \"gx_out.emf\", replace", 198),
    (
        "ex_pngw",
        "graph export \"gx_w.png\", width(800) replace",
        0,
    ),
    ("ex_as", "graph export \"gx_as\", as(pdf) replace", 0),
    ("exf_as", "confirm file \"gx_as.pdf\"", 601),
    ("exf_as_bare", "confirm file \"gx_as\"", 0),
    ("ex_as2", "graph export \"gx_as2.pdf\", as(png) replace", 0),
    ("ex_bad", "graph export \"gx_bad.xyz\", replace", 198),
    // New plot types and options.
    ("rcs1", "twoway rcapsym lo hi x", 0),
    ("ya1", "twoway (scatter y x) (line z x, yaxis(2))", 0),
    (
        "ya2",
        "twoway (scatter y x, yaxis(1 2)) (line z x, yaxis(2)), ytitle(\"Z\", axis(2)) \
         ylabel(0(20)100, axis(2)) yscale(range(0 120) axis(2))",
        0,
    ),
    (
        "xl1",
        "twoway scatter y x, xline(5 10, lpattern(dash)) yline(3)",
        0,
    ),
    ("lpn", "twoway lpoly y x, n(6)", 0),
    ("lpat", "twoway lpoly y x, at(x)", 198),
    ("qf1", "twoway (scatter y x) (qfitci y x) (qfit y x)", 0),
    ("lpcn", "lpoly y x, nograph n(6) generate(px py)", 0),
    ("mp0", "marginsplot", 301),
    ("lw1", "lowess y x, name(lw, replace) title(\"L\")", 0),
    ("kd1", "kdensity y, name(kd) normal", 0),
    (
        "kd2",
        "kdensity y, title(\"K\") xline(5) bwidth(2) n(30) kernel(gaussian)",
        0,
    ),
    ("gb1", "graph bar (mean) y, over(x) name(gb)", 0),
    ("gb2", "graph hbar (sum) y z", 0),
    ("gb3", "graph bar (mean) y, by(x)", 0),
    ("gb4", "graph bar (iqr) y", 0),
    ("gb5", "graph bar (nosuch) y", 198),
    ("gb6", "graph bar", 198),
];

/// `.gph` round trips, `graph combine`, export formats and the new commands' return codes:
/// the CLI engine against Stata 19.5 (live) or its run golden.
#[test]
fn graphics_w2_return_codes_match_stata() {
    let mut script = format!("clear\n{RANGE}\ncapture graph drop _all\n");
    let mut keys = Vec::new();
    for (tag, command, _) in RC_CASES {
        script.push_str(&format!("capture {command}\nscalar rc_{tag} = _rc\n"));
        keys.push(scalar_key::scalar(&format!("rc_{tag}")));
    }
    script.push_str("capture count if px < .\nscalar lpcn_n = r(N)\n* @OBSERVE\n");
    keys.push(scalar_key::scalar("lpcn_n"));
    let case = DiffCase::workflow("graphics_w2_return_codes", script).optional_scalars(keys);
    let candidate = run_workflow_from_env(&case, &GoldenStore::workspace_default())
        .unwrap_or_else(|e| panic!("parity: {e:?}"));
    let observed = &candidate.checkpoints[0].scalars;
    for &(tag, _, code) in RC_CASES {
        let key = scalar_key::scalar(&format!("rc_{tag}"));
        assert!(
            matches!(observed.get(&key), Some(ScalarValue::Float(v)) if *v == f64::from(code)),
            "{tag}: {:?}",
            observed.get(&key)
        );
    }
    assert!(matches!(
        observed.get(&scalar_key::scalar("lpcn_n")),
        Some(ScalarValue::Float(v)) if *v == 6.0
    ));
}

// =============================================================================================
// .gph files
// =============================================================================================

#[test]
fn gph_files_round_trip_graphs_exactly() {
    let (dir, mut s) = session_with(RANGE);
    run(
        &mut s,
        "twoway (scatter y x) (lfit y x), title(\"Dose response\") name(g1)",
    );
    let original = plot(&s).clone();
    run(&mut s, "graph save g1 \"one.gph\"");
    let text = fs::read_to_string(dir.path().join("one.gph")).unwrap();
    let (magic, body) = text.split_once('\n').unwrap();
    assert_eq!(magic, "RUSTATA-GPH 1");
    let stored: PlotSpec = serde_json::from_str(body).expect("a PlotSpec");
    assert_eq!(stored.layers, original.layers);
    assert_eq!(stored.svg, original.svg);

    run(&mut s, "graph drop _all");
    assert!(s.plots().is_empty());
    run(&mut s, "graph use \"one.gph\"");
    let back = plot(&s);
    assert_eq!(back.layers, original.layers);
    assert_eq!(back.svg, original.svg);
    assert_eq!(back.title, original.title);
    // A used graph is the current graph `Graph` unless name() says otherwise.
    assert_eq!(back.name.as_deref(), Some("Graph"));
    run(&mut s, "graph use one, name(again)");
    assert_eq!(plot(&s).name.as_deref(), Some("again"));
    assert_eq!(rc(&mut s, "graph use one, name(again)"), 110);
    run(&mut s, "graph use one, name(again, replace)");

    // `graph save` of the current graph appends .gph; saving() on every plot command.
    run(&mut s, "graph save cur");
    assert!(dir.path().join("cur.gph").is_file());
    for (file, command) in [
        ("h.gph", "histogram y, bin(5) saving(h)"),
        ("b.gph", "graph bar (mean) y, saving(b)"),
        ("lw.gph", "lowess y x, saving(lw)"),
        ("kd.gph", "kdensity y, saving(kd)"),
        ("lp.gph", "lpoly y x, saving(lp)"),
        ("tw.gph", "twoway lpolyci y x, saving(tw)"),
    ] {
        run(&mut s, command);
        let saved = plot(&s).clone();
        assert!(dir.path().join(file).is_file(), "{command}");
        run(&mut s, &format!("graph use {file}"));
        assert_eq!(plot(&s).svg, saved.svg, "{command}");
        assert_eq!(layers(plot(&s)), layers(&saved), "{command}");
    }

    // A file that is not a Rustata graph is r(610); a missing one r(601).
    fs::write(dir.path().join("junk.gph"), "not a graph\n").unwrap();
    assert_eq!(rc(&mut s, "graph use junk.gph"), 610);
    assert_eq!(rc(&mut s, "graph use nothere.gph"), 601);
}

// =============================================================================================
// graph combine / grc1leg
// =============================================================================================

/// The `translate(tx ty)` of every combine cell in `svg`.
fn cell_origins(svg: &str) -> Vec<(f64, f64)> {
    svg.split("class=\"rs-combine-cell\"")
        .skip(1)
        .map(|rest| {
            let t = rest.split("translate(").nth(1).unwrap();
            let inner = t.split(')').next().unwrap();
            let v: Vec<f64> = inner
                .split([' ', ','])
                .filter(|s| !s.is_empty())
                .map(|s| s.parse().unwrap())
                .collect();
            (v[0], v[1])
        })
        .collect()
}

#[test]
fn graph_combine_lays_out_memory_graphs_and_gph_files() {
    let (_dir, mut s) = session_with(RANGE);
    run(&mut s, "scatter y x, name(g1) title(\"First\")");
    run(&mut s, "line z x, name(g2) title(\"Second\")");
    run(&mut s, "histogram y, bin(4) name(g3)");
    run(&mut s, "graph save g3 third.gph");

    run(
        &mut s,
        "graph combine g1 g2 \"third.gph\", title(\"Panel\") note(\"Source\")",
    );
    let spec = plot(&s).clone();
    let out = svg(&spec);
    assert_eq!(count(out, "class=\"rs-combine-cell\""), 3);
    assert!(out.contains(">Panel<") && out.contains(">Source<"));
    assert!(out.contains(">First<") && out.contains(">Second<"));
    assert_eq!(spec.metadata["combine"]["rows"], 2);
    assert_eq!(spec.metadata["combine"]["cols"], 2);
    let o = cell_origins(out);
    // Row-major 2 x 2: g1 and g2 share a row, the third graph starts the second.
    assert!(close(o[0].1, o[1].1, 1e-12) && o[1].0 > o[0].0);
    assert!(o[2].1 > o[0].1 && close(o[2].0, o[0].0, 1e-12));
    assert_eq!(spec.name.as_deref(), Some("Graph"));

    // colfirst fills columns; holes() skips cells.
    run(&mut s, "graph combine g1 g2 g3, rows(2) colfirst");
    let o = cell_origins(svg(plot(&s)));
    assert!(close(o[0].0, o[1].0, 1e-12) && o[1].1 > o[0].1);
    assert!(o[2].0 > o[0].0);
    run(&mut s, "graph combine g1 g2 g3, rows(2) holes(2)");
    let o = cell_origins(svg(plot(&s)));
    assert!(close(o[1].1, o[2].1, 1e-12) && o[1].1 > o[0].1);
    run(&mut s, "graph combine g1 g2 g3, cols(3)");
    let o = cell_origins(svg(plot(&s)));
    assert!(close(o[0].1, o[2].1, 1e-12) && o[2].0 > o[1].0 && o[1].0 > o[0].0);

    // xcommon / ycommon put every member on the union of their domains.
    run(&mut s, "scatter y x if x < 8, name(left)");
    run(&mut s, "scatter z x if x > 12, name(right)");
    run(
        &mut s,
        "graph combine left right, xcommon ycommon name(common)",
    );
    let spec = plot(&s).clone();
    let graphs = spec.metadata["graphs"].as_array().unwrap();
    assert_eq!(graphs.len(), 2);
    let range =
        |g: &Value, k: &str| -> (f64, f64) { serde_json::from_value(g[k].clone()).unwrap() };
    assert_eq!(range(&graphs[0], "x_range"), range(&graphs[1], "x_range"));
    assert_eq!(range(&graphs[0], "y_range"), range(&graphs[1], "y_range"));
    let (lo, hi) = range(&graphs[0], "x_range");
    assert!(lo <= 1.25 && hi >= 20.5, "{lo} {hi}");

    // A combined graph is a graph: it can be saved, reused and combined again.
    run(&mut s, "graph save common common.gph");
    run(&mut s, "graph combine common.gph g1, name(nested)");
    assert_eq!(count(svg(plot(&s)), "class=\"rs-combine-cell\""), 4);
}

#[test]
fn grc1leg_draws_one_shared_legend() {
    let (_dir, mut s) = session_with(RANGE);
    run(&mut s, "twoway (scatter y x) (line z x), name(a)");
    run(&mut s, "twoway (scatter y x) (lfit y x), name(b)");
    assert_eq!(count(svg(plot(&s)), "class=\"rs-legend\""), 1);
    run(&mut s, "graph combine a b");
    assert_eq!(count(svg(plot(&s)), "class=\"rs-legend\""), 2);
    run(&mut s, "grc1leg a b, legendfrom(b) title(\"Shared\")");
    let spec = plot(&s).clone();
    let out = svg(&spec);
    assert_eq!(count(out, "class=\"rs-legend\""), 1);
    assert_eq!(count(out, "class=\"rs-combine-cell\""), 2);
    assert!(out.contains(">Shared<"));
    assert_eq!(spec.metadata["legend_from"]["graph"], "b");
    assert!(spec.legend.labels.iter().any(|l| l == "Fitted values"));
    run(&mut s, "grc1leg a b, position(12) cols(1) name(top)");
    assert_eq!(plot(&s).name.as_deref(), Some("top"));
    assert_eq!(rc(&mut s, "grc1leg a b, legendfrom(c)"), 198);
}

// =============================================================================================
// Export formats
// =============================================================================================

/// CRC-32 (IEEE), independent of the kernel's encoder.
fn crc32(data: &[u8]) -> u32 {
    let mut crc = 0xFFFF_FFFFu32;
    for &b in data {
        crc ^= u32::from(b);
        for _ in 0..8 {
            crc = if crc & 1 != 0 {
                (crc >> 1) ^ 0xEDB8_8320
            } else {
                crc >> 1
            };
        }
    }
    !crc
}

struct BitReader<'a> {
    data: &'a [u8],
    pos: usize,
}

impl BitReader<'_> {
    fn bit(&mut self) -> u32 {
        let byte = self.data[self.pos / 8];
        let b = (byte >> (self.pos % 8)) & 1;
        self.pos += 1;
        u32::from(b)
    }

    fn bits(&mut self, n: u32) -> u32 {
        (0..n).fold(0, |acc, i| acc | (self.bit() << i))
    }
}

/// A canonical Huffman decoding table (`counts` per length, symbols by code).
struct Huffman {
    counts: [u16; 16],
    symbols: Vec<u16>,
}

impl Huffman {
    fn new(lengths: &[u8]) -> Self {
        let mut counts = [0u16; 16];
        for &l in lengths {
            counts[usize::from(l)] += 1;
        }
        counts[0] = 0;
        let mut offs = [0u16; 16];
        for len in 1..15 {
            offs[len + 1] = offs[len] + counts[len];
        }
        let mut symbols = vec![0u16; lengths.len()];
        for (sym, &l) in lengths.iter().enumerate() {
            if l != 0 {
                symbols[usize::from(offs[usize::from(l)])] = sym as u16;
                offs[usize::from(l)] += 1;
            }
        }
        Self { counts, symbols }
    }

    fn decode(&self, br: &mut BitReader<'_>) -> usize {
        let (mut code, mut first, mut index) = (0i32, 0i32, 0i32);
        for len in 1..16 {
            code |= br.bit() as i32;
            let count = i32::from(self.counts[len]);
            if code - count < first {
                return usize::from(self.symbols[(index + code - first) as usize]);
            }
            index += count;
            first = (first + count) << 1;
            code <<= 1;
        }
        panic!("invalid Huffman code");
    }
}

const LEN_BASE: [usize; 29] = [
    3, 4, 5, 6, 7, 8, 9, 10, 11, 13, 15, 17, 19, 23, 27, 31, 35, 43, 51, 59, 67, 83, 99, 115, 131,
    163, 195, 227, 258,
];
const LEN_EXTRA: [u32; 29] = [
    0, 0, 0, 0, 0, 0, 0, 0, 1, 1, 1, 1, 2, 2, 2, 2, 3, 3, 3, 3, 4, 4, 4, 4, 5, 5, 5, 5, 0,
];
const DIST_BASE: [usize; 30] = [
    1, 2, 3, 4, 5, 7, 9, 13, 17, 25, 33, 49, 65, 97, 129, 193, 257, 385, 513, 769, 1025, 1537,
    2049, 3073, 4097, 6145, 8193, 12289, 16385, 24577,
];
const DIST_EXTRA: [u32; 30] = [
    0, 0, 0, 0, 1, 1, 2, 2, 3, 3, 4, 4, 5, 5, 6, 6, 7, 7, 8, 8, 9, 9, 10, 10, 11, 11, 12, 12, 13,
    13,
];

/// RFC 1951 inflate (stored, fixed and dynamic blocks).
fn inflate(data: &[u8]) -> Vec<u8> {
    let mut br = BitReader { data, pos: 0 };
    let mut out: Vec<u8> = Vec::new();
    loop {
        let last = br.bit() == 1;
        match br.bits(2) {
            0 => {
                br.pos = br.pos.div_ceil(8) * 8;
                let i = br.pos / 8;
                let len = usize::from(u16::from_le_bytes([data[i], data[i + 1]]));
                out.extend_from_slice(&data[i + 4..i + 4 + len]);
                br.pos = (i + 4 + len) * 8;
            }
            kind @ (1 | 2) => {
                let (lit, dist) = if kind == 1 {
                    let mut l = vec![8u8; 288];
                    l[144..256].fill(9);
                    l[256..280].fill(7);
                    (Huffman::new(&l), Huffman::new(&[5u8; 30]))
                } else {
                    let hlit = br.bits(5) as usize + 257;
                    let hdist = br.bits(5) as usize + 1;
                    let hclen = br.bits(4) as usize + 4;
                    const ORDER: [usize; 19] = [
                        16, 17, 18, 0, 8, 7, 9, 6, 10, 5, 11, 4, 12, 3, 13, 2, 14, 1, 15,
                    ];
                    let mut cl = [0u8; 19];
                    for &o in &ORDER[..hclen] {
                        cl[o] = br.bits(3) as u8;
                    }
                    let clh = Huffman::new(&cl);
                    let mut lengths: Vec<u8> = Vec::with_capacity(hlit + hdist);
                    while lengths.len() < hlit + hdist {
                        match clh.decode(&mut br) {
                            sym @ 0..=15 => lengths.push(sym as u8),
                            16 => {
                                let prev = *lengths.last().expect("a previous length");
                                let n = 3 + br.bits(2) as usize;
                                lengths.extend(std::iter::repeat_n(prev, n));
                            }
                            17 => {
                                let n = 3 + br.bits(3) as usize;
                                lengths.extend(std::iter::repeat_n(0, n));
                            }
                            _ => {
                                let n = 11 + br.bits(7) as usize;
                                lengths.extend(std::iter::repeat_n(0, n));
                            }
                        }
                    }
                    (
                        Huffman::new(&lengths[..hlit]),
                        Huffman::new(&lengths[hlit..]),
                    )
                };
                loop {
                    let sym = lit.decode(&mut br);
                    match sym {
                        0..=255 => out.push(sym as u8),
                        256 => break,
                        _ => {
                            let li = sym - 257;
                            let len = LEN_BASE[li] + br.bits(LEN_EXTRA[li]) as usize;
                            let di = dist.decode(&mut br);
                            let d = DIST_BASE[di] + br.bits(DIST_EXTRA[di]) as usize;
                            assert!(d <= out.len(), "distance too far back");
                            for _ in 0..len {
                                out.push(out[out.len() - d]);
                            }
                        }
                    }
                }
            }
            _ => panic!("invalid block type"),
        }
        if last {
            return out;
        }
    }
}

/// A decoded PNG: `(width, height, RGBA pixels)`; every chunk CRC and the zlib checksum are
/// verified.
fn decode_png(bytes: &[u8]) -> (usize, usize, Vec<u8>) {
    assert_eq!(&bytes[..8], b"\x89PNG\r\n\x1a\n", "PNG signature");
    let mut pos = 8;
    let (mut w, mut h) = (0usize, 0usize);
    let mut idat = Vec::new();
    let mut seen_end = false;
    while pos < bytes.len() {
        let len = u32::from_be_bytes(bytes[pos..pos + 4].try_into().unwrap()) as usize;
        let kind = &bytes[pos + 4..pos + 8];
        let data = &bytes[pos + 8..pos + 8 + len];
        let crc = u32::from_be_bytes(bytes[pos + 8 + len..pos + 12 + len].try_into().unwrap());
        assert_eq!(crc, crc32(&bytes[pos + 4..pos + 8 + len]), "chunk CRC");
        match kind {
            b"IHDR" => {
                w = u32::from_be_bytes(data[0..4].try_into().unwrap()) as usize;
                h = u32::from_be_bytes(data[4..8].try_into().unwrap()) as usize;
                assert_eq!(&data[8..13], &[8, 6, 0, 0, 0], "8-bit RGBA, no interlace");
            }
            b"IDAT" => idat.extend_from_slice(data),
            b"IEND" => seen_end = true,
            _ => {}
        }
        pos += 12 + len;
    }
    assert!(seen_end && w > 0 && h > 0);
    assert_eq!(idat[0] & 0x0F, 8, "zlib deflate");
    assert_eq!((u16::from(idat[0]) * 256 + u16::from(idat[1])) % 31, 0);
    let raw = inflate(&idat[2..]);
    let (mut a, mut b) = (1u32, 0u32);
    for &x in &raw {
        a = (a + u32::from(x)) % 65_521;
        b = (b + a) % 65_521;
    }
    let tail = &idat[idat.len() - 4..];
    assert_eq!(
        u32::from_be_bytes(tail.try_into().unwrap()),
        (b << 16) | a,
        "Adler-32"
    );
    let stride = 4 * w;
    assert_eq!(raw.len(), h * (stride + 1), "filtered scanlines");
    let mut px = vec![0u8; h * stride];
    for r in 0..h {
        let filter = raw[r * (stride + 1)];
        for i in 0..stride {
            let x = raw[r * (stride + 1) + 1 + i];
            let left = if i >= 4 { px[r * stride + i - 4] } else { 0 };
            let up = if r > 0 { px[(r - 1) * stride + i] } else { 0 };
            let ul = if r > 0 && i >= 4 {
                px[(r - 1) * stride + i - 4]
            } else {
                0
            };
            let pred = match filter {
                0 => 0,
                1 => left,
                2 => up,
                3 => ((u16::from(left) + u16::from(up)) / 2) as u8,
                4 => {
                    let p = i16::from(left) + i16::from(up) - i16::from(ul);
                    let (pa, pb, pc) = (
                        (p - i16::from(left)).abs(),
                        (p - i16::from(up)).abs(),
                        (p - i16::from(ul)).abs(),
                    );
                    if pa <= pb && pa <= pc {
                        left
                    } else if pb <= pc {
                        up
                    } else {
                        ul
                    }
                }
                f => panic!("filter {f}"),
            };
            px[r * stride + i] = x.wrapping_add(pred);
        }
    }
    (w, h, px)
}

/// Share of non-white pixels in the columns `[x0, x1)` of an RGBA image.
fn ink(w: usize, h: usize, px: &[u8], x0: usize, x1: usize) -> f64 {
    let mut n = 0usize;
    for r in 0..h {
        for c in x0..x1 {
            let p = &px[(r * w + c) * 4..(r * w + c) * 4 + 3];
            if p.iter().any(|&v| v < 200) {
                n += 1;
            }
        }
    }
    n as f64 / (h * (x1 - x0)) as f64
}

/// The PDF's cross-reference table points at each object, and `startxref` at the table.
fn assert_pdf(bytes: &[u8], texts: &[&str]) {
    assert!(bytes.starts_with(b"%PDF-1.4\n"), "PDF header");
    assert!(bytes.ends_with(b"%%EOF\n"), "PDF trailer");
    // Byte offsets: keep one char per byte (the binary comment line is not UTF-8).
    let text: String = bytes
        .iter()
        .map(|&b| if b < 0x80 { char::from(b) } else { '?' })
        .collect();
    let start = text.rfind("startxref\n").unwrap() + "startxref\n".len();
    let xref: usize = text[start..].lines().next().unwrap().parse().unwrap();
    assert!(text[xref..].starts_with("xref\n0 "), "startxref offset");
    let header = text[xref..].lines().nth(1).unwrap();
    let n: usize = header.split(' ').nth(1).unwrap().parse().unwrap();
    for (i, line) in text[xref..].lines().skip(3).take(n - 1).enumerate() {
        let off: usize = line[..10].parse().unwrap();
        assert!(
            text[off..].starts_with(&format!("{} 0 obj\n", i + 1)),
            "object {} offset",
            i + 1
        );
    }
    assert!(text.contains("/MediaBox [0 0 720 "), "MediaBox");
    assert!(text.contains("/BaseFont /Helvetica"));
    // The content stream's /Length is exact.
    let s = text.find("/Length ").unwrap() + "/Length ".len();
    let len: usize = text[s..].split(' ').next().unwrap().parse().unwrap();
    let body = text[s..].find("stream\n").unwrap() + s + "stream\n".len();
    assert!(text[body + len..].starts_with("endstream"), "stream length");
    assert!(text[body..body + len].contains(" re ") || text[body..body + len].contains(" l "));
    for t in texts {
        assert!(text.contains(&format!("({t}) Tj")), "PDF text {t}");
    }
}

fn assert_ps(text: &str, eps: bool, texts: &[&str]) {
    if eps {
        assert!(text.starts_with("%!PS-Adobe-3.0 EPSF-3.0\n"), "EPS header");
    } else {
        assert!(text.starts_with("%!PS-Adobe-3.0\n"), "PS header");
    }
    let bbox = text
        .lines()
        .find_map(|l| l.strip_prefix("%%BoundingBox: "))
        .expect("BoundingBox");
    let v: Vec<i64> = bbox.split(' ').map(|s| s.parse().unwrap()).collect();
    if eps {
        assert_eq!(&v[..3], &[0, 0, 720]);
        assert!(v[3] > 0);
    } else {
        // Default PostScript page is US Letter (612 x 792 pt), matching StataNow/SE 19.5.
        assert_eq!(v, vec![0, 0, 612, 792]);
    }
    assert!(text.trim_end().ends_with("%%EOF"));
    assert_eq!(count(text, "gsave"), count(text, "grestore"));
    assert!(text.contains("showpage"));
    for t in texts {
        assert!(text.contains(&format!("({t})")), "PS text {t}");
    }
}

#[test]
fn graph_export_writes_pdf_eps_ps_png_and_svg() {
    let (dir, mut s) = session_with(RANGE);
    run(
        &mut s,
        "twoway (scatter y x) (qfitci y x), title(\"Dose response\") name(one)",
    );
    let h = {
        let svg_text = svg(plot(&s));
        let at = svg_text.find("height=\"").unwrap() + "height=\"".len();
        svg_text[at..]
            .split('"')
            .next()
            .unwrap()
            .parse::<f64>()
            .unwrap()
    };
    for ext in ["pdf", "eps", "ps", "png", "svg"] {
        let out = run(&mut s, &format!("graph export \"fig.{ext}\""));
        assert!(out.contains(&format!("fig.{ext}")), "{out}");
    }
    let pdf = fs::read(dir.path().join("fig.pdf")).unwrap();
    assert_pdf(&pdf, &["Dose response"]);
    let eps = fs::read_to_string(dir.path().join("fig.eps")).unwrap();
    assert_ps(&eps, true, &["Dose response"]);
    assert!(!eps.contains("setpagedevice"));
    let ps = fs::read_to_string(dir.path().join("fig.ps")).unwrap();
    assert_ps(&ps, false, &["Dose response"]);
    let svg_file = fs::read_to_string(dir.path().join("fig.svg")).unwrap();
    assert!(svg_file.contains("<svg") && svg_file.trim_end().ends_with("</svg>"));

    // PNG: twice the SVG size by default; width()/height() set the pixel size.
    let (w, hh, px) = decode_png(&fs::read(dir.path().join("fig.png")).unwrap());
    assert_eq!((w, hh), (1440, (2.0 * h).round() as usize));
    // A white canvas with drawn marks; the corners stay white.
    let share = ink(w, hh, &px, 0, w);
    assert!(share > 0.005 && share < 0.6, "ink {share}");
    assert!(px[..4].iter().all(|&v| v == 255));
    run(&mut s, "graph export \"w.png\", width(600)");
    let (w2, h2, _) = decode_png(&fs::read(dir.path().join("w.png")).unwrap());
    assert_eq!((w2, h2), (600, (h * 600.0 / 720.0).round() as usize));
    run(&mut s, "graph export \"wh.png\", width(300) height(200)");
    let (w3, h3, _) = decode_png(&fs::read(dir.path().join("wh.png")).unwrap());
    assert_eq!((w3, h3), (300, 200));
    assert_eq!(rc(&mut s, "graph export \"bad.png\", width(0)"), 198);

    // as() overrides the extension and never appends one; replace is required to overwrite.
    run(&mut s, "graph export \"noext\", as(pdf)");
    assert_pdf(&fs::read(dir.path().join("noext")).unwrap(), &[]);
    run(&mut s, "graph export \"looks.pdf\", as(png)");
    decode_png(&fs::read(dir.path().join("looks.pdf")).unwrap());
    assert_eq!(rc(&mut s, "graph export \"fig.pdf\""), 602);
    run(&mut s, "graph export \"fig.pdf\", replace");
    assert_eq!(rc(&mut s, "graph export \"fig.tif\""), 111);
    assert_eq!(rc(&mut s, "graph export \"fig.jpeg\""), 111);
    run(&mut s, "graph export \"fig.jpg\", quality(85)");
    let jpg_bytes = fs::read(dir.path().join("fig.jpg")).unwrap();
    assert_eq!(&jpg_bytes[..4], b"\xFF\xD8\xFF\xE0");
    assert_eq!(&jpg_bytes[jpg_bytes.len() - 2..], b"\xFF\xD9");
    assert_eq!(rc(&mut s, "graph export \"fig.bmp\""), 198);
    assert_eq!(rc(&mut s, "graph export \"nodir/fig.pdf\""), 603);
    // name() requires the named graph to be currently displayed (r(693) until `graph display`).
    run(&mut s, "histogram y, bin(4) name(hist)");
    assert_eq!(rc(&mut s, "graph export \"named.pdf\", name(one)"), 693);
    run(&mut s, "graph display one");
    run(&mut s, "graph export \"named.pdf\", name(one)");
    assert_pdf(
        &fs::read(dir.path().join("named.pdf")).unwrap(),
        &["Dose response"],
    );
    assert_eq!(rc(&mut s, "graph export \"x.pdf\", name(nosuch)"), 693);
}

/// A combined graph exports in all four formats with every panel drawn.
#[test]
fn graph_combine_exports_every_panel_in_every_format() {
    let (dir, mut s) = session_with(RANGE);
    run(&mut s, "scatter y x, name(g1) title(\"Left panel\")");
    run(
        &mut s,
        "twoway lpolyci y x, name(g2) title(\"Right panel\")",
    );
    run(&mut s, "graph combine g1 g2, rows(1) title(\"Both\")");
    for ext in ["pdf", "eps", "png", "svg"] {
        run(&mut s, &format!("graph export \"both.{ext}\""));
    }
    let texts = ["Left panel", "Right panel", "Both"];
    assert_pdf(&fs::read(dir.path().join("both.pdf")).unwrap(), &texts);
    assert_ps(
        &fs::read_to_string(dir.path().join("both.eps")).unwrap(),
        true,
        &texts,
    );
    let svg_file = fs::read_to_string(dir.path().join("both.svg")).unwrap();
    assert_eq!(count(&svg_file, "class=\"rs-combine-cell\""), 2);
    for t in texts {
        assert!(svg_file.contains(&format!(">{t}<")), "{t}");
    }
    let (w, h, px) = decode_png(&fs::read(dir.path().join("both.png")).unwrap());
    // Both halves of the canvas hold a drawn panel.
    let (left, right) = (ink(w, h, &px, 0, w / 2), ink(w, h, &px, w / 2, w));
    assert!(left > 0.005 && right > 0.005, "{left} {right}");

    // grc1leg exports too.
    run(&mut s, "grc1leg g1 g2");
    run(&mut s, "graph export \"leg.pdf\"");
    assert_pdf(
        &fs::read(dir.path().join("leg.pdf")).unwrap(),
        &["Left panel"],
    );
}

#[cfg(unix)]
#[test]
fn gph_and_export_files_are_confined_to_the_workspace_root() {
    let outer = tempdir().unwrap();
    let root = outer.path().join("root");
    let outside = outer.path().join("outside");
    fs::create_dir_all(&root).unwrap();
    fs::create_dir_all(&outside).unwrap();
    std::os::unix::fs::symlink(&outside, root.join("link")).unwrap();
    // A graph file outside the root exists but may not be read.
    {
        let mut free = StataSession::new(&outside);
        free.run_script(RANGE).unwrap();
        free.run_script("scatter y x\ngraph save \"g.gph\"")
            .unwrap();
    }
    let mut s = StataSession::new(&root);
    s.set_workspace_policy(WorkspaceRootPolicy::confined(&root).unwrap());
    run(&mut s, RANGE);
    run(&mut s, "scatter y x, name(a)");
    let before: Vec<_> = fs::read_dir(&outside)
        .unwrap()
        .map(|e| e.unwrap().path())
        .collect();
    for code in [
        "graph save \"../escape.gph\"",
        "graph save a \"link/escape.gph\", replace",
        "scatter y x, saving(\"../saved.gph\")",
        "graph bar (mean) y, saving(\"link/bar.gph\")",
        "graph use \"../outside/g.gph\"",
        "graph use \"link/g.gph\"",
        "graph combine a \"link/g.gph\"",
        "graph export \"../escape.pdf\"",
        "graph export \"link/escape.png\", replace",
        "graph export \"../escape.eps\", replace",
    ] {
        let err = s.eval(code).unwrap_err();
        assert_eq!(err.rc(), WORKSPACE_DENIED_RC, "{code}: {err}");
    }
    let after: Vec<_> = fs::read_dir(&outside)
        .unwrap()
        .map(|e| e.unwrap().path())
        .collect();
    assert_eq!(before, after, "nothing written outside the root");
    assert!(!outer.path().join("escape.gph").exists());
    assert!(!outer.path().join("escape.pdf").exists());
    // Inside the root everything works.
    run(
        &mut s,
        "graph save a \"inside.gph\"\ngraph use \"inside.gph\"",
    );
    run(&mut s, "graph export \"inside.png\"");
    assert!(root.join("inside.png").is_file());
    assert!(!Path::new(&outside.join("inside.png")).exists());
}

// =============================================================================================
// Dual axes, reference lines, marginsplot, bar charts and the standalone smoothers
// =============================================================================================

#[test]
fn dual_y_axes_draw_a_right_hand_axis() {
    let (_dir, mut s) = session_with(RANGE);
    run(
        &mut s,
        "twoway (scatter y x) (line z x, yaxis(2)), ytitle(\"Outcome\") ytitle(\"Index\", axis(2))",
    );
    let spec = plot(&s).clone();
    let axes: Vec<Vec<u8>> = serde_json::from_value(spec.metadata["layer_yaxis"].clone()).unwrap();
    assert_eq!(axes, [vec![1], vec![2]]);
    assert_eq!(spec.metadata["y2_title"], "Index");
    assert_eq!(layers(&spec).len(), 2);
    let out = svg(&spec);
    assert!(out.contains("rs-y2title") && out.contains(">Index<"));
    assert!(out.contains(">Outcome<"));
    // z spans 38.5..96.25: the right axis labels it; the left axis labels y (< 15).
    assert!(count(out, "rs-tick-y2") >= 3);
    assert!(out.contains(">80<"));

    // yaxis(1 2) draws on both axes; the axis-2 options apply to the right axis.
    run(
        &mut s,
        "twoway (scatter y x, yaxis(1 2)) (line z x, yaxis(2)), ylabel(0(20)100, axis(2))",
    );
    let spec = plot(&s).clone();
    let axes: Vec<Vec<u8>> = serde_json::from_value(spec.metadata["layer_yaxis"].clone()).unwrap();
    assert_eq!(axes, [vec![1, 2], vec![2]]);

    // Each further axis has its scale, labels and title; with `by()` once per row of panels.
    let command = "(scatter y x) (line z x, yaxis(2)) (line y x, yaxis(4)), ytitle(Far, axis(4))";
    for (by, rows) in [("", 1), (" by(g, cols(1))", 2)] {
        run(&mut s, "capture generate g = _n > _N / 2");
        run(&mut s, &format!("twoway {command}{by}"));
        let out = svg(plot(&s));
        assert!(count(out, "rs-tick-y2") >= 5 * rows, "{by}");
        assert!(out.contains(">Far<") && out.contains(">80<"), "{by}");
    }
}

#[test]
fn reference_lines_are_drawn_across_the_plot_region() {
    let (_dir, mut s) = session_with(RANGE);
    run(
        &mut s,
        "twoway scatter y x, xline(5 10, lpattern(dash)) yline(3)",
    );
    let spec = plot(&s);
    assert_eq!(spec.x_lines, [5.0, 10.0]);
    assert_eq!(spec.y_lines, [3.0]);
    assert_eq!(count(svg(spec), "class=\"rs-refline\""), 3);
    run(&mut s, "kdensity y, xline(5)");
    assert_eq!(count(svg(plot(&s)), "class=\"rs-refline\""), 1);
}

#[test]
fn marginsplot_draws_margins_with_confidence_intervals() {
    let (_dir, mut s) = session_with(BARS);
    run(&mut s, "quietly regress y c.z##i.h");
    run(&mut s, "quietly margins h, at(z = (10 20))");
    run(&mut s, "marginsplot");
    let spec = plot(&s).clone();
    let ls = layers(&spec);
    // One CI layer and one connected line per series.
    assert_eq!(ls.len(), 4);
    assert!(matches!(ls[0], PlotLayer::Rcap { .. }));
    assert!(matches!(ls[2], PlotLayer::Connected { .. }));
    assert_eq!(points(&ls[2]).len(), 2);
    let title = spec.title.clone().unwrap_or_default();
    assert!(title.contains("95% CIs"), "{title}");
    let wide: Vec<f64> = intervals(&ls[0]).iter().map(|v| v.2 - v.1).collect();

    run(&mut s, "marginsplot, level(90)");
    let narrow: Vec<f64> = intervals(&layers(plot(&s))[0])
        .iter()
        .map(|v| v.2 - v.1)
        .collect();
    assert!(wide.iter().zip(&narrow).all(|(w, n)| n < w));
    assert!(plot(&s).title.as_deref().unwrap_or("").contains("90% CIs"));

    run(&mut s, "marginsplot, noci");
    assert_eq!(layers(plot(&s)).len(), 2);
    run(&mut s, "marginsplot, recast(line) recastci(rarea)");
    let ls = layers(plot(&s));
    assert!(matches!(ls[0], PlotLayer::Rarea { .. }) && matches!(ls[2], PlotLayer::Line { .. }));
    run(&mut s, "marginsplot, horizontal");
    let spec = plot(&s).clone();
    assert_eq!(spec.metadata["kernel_drawn"], true);
    assert!(spec.layers.is_empty() && layers(&spec).len() == 4);
    assert_eq!(rc(&mut s, "marginsplot, addplot(scatter y z)"), 0);
}

#[test]
fn bar_charts_compute_statistics_by_category() {
    let (_dir, mut s) = session_with(BARS);
    run(&mut s, "graph bar (mean) y z, over(g)");
    let spec = plot(&s).clone();
    let bars = &spec.metadata["bars"];
    assert_eq!(
        bars["categories"],
        serde_json::json!(["Low", "Mid", "High"])
    );
    assert_eq!(
        bars["series"],
        serde_json::json!(["mean of y", "mean of z"])
    );
    let bar_rects: usize = svg(&spec)
        .split("class=\"rs-layer rs-bar\"")
        .skip(1)
        .map(|g| count(g.split("</g>").next().unwrap(), "<rect "))
        .sum();
    assert_eq!(bar_rects, 6);
    let ticks: Vec<&str> = spec.x_ticks.iter().map(|t| t.label.as_str()).collect();
    assert_eq!(ticks, ["Low", "Mid", "High"]);

    run(&mut s, "graph hbar (sum) y, over(g) over(h)");
    let spec = plot(&s).clone();
    assert_eq!(spec.orientation, Orientation::Horizontal);
    assert_eq!(spec.metadata["kernel_drawn"], true);
    assert_eq!(spec.metadata["rows"].as_array().unwrap().len(), 6);

    run(&mut s, "graph bar (count) y z, over(g) stack");
    let spec = plot(&s).clone();
    assert_eq!(spec.metadata["stacked"], true);
    // Stacked bars rest on the previous series: the top series ends at the total count.
    let ls = layers(&spec);
    let tops: Vec<f64> = ls
        .iter()
        .flat_map(|l| match l {
            PlotLayer::Bar { bars, .. } => bars.iter().map(|b| b.1).collect::<Vec<_>>(),
            _ => Vec::new(),
        })
        .collect();
    assert!(tops.contains(&15.0), "{tops:?}");
}

#[test]
fn standalone_smoothers_plot_generate_and_return_results() {
    let (_dir, mut s) = session_with(SMOOTH);
    let n_plots = s.plots().len();
    run(&mut s, "lowess y x, nograph generate(sm)");
    assert_eq!(s.plots().len(), n_plots, "nograph draws nothing");
    run(&mut s, "lowess y x");
    let spec = plot(&s).clone();
    assert_eq!(spec.layers.len(), 2);
    assert!(matches!(spec.layers[0], PlotLayer::Scatter { .. }));
    assert!(matches!(spec.layers[1], PlotLayer::Line { .. }));
    assert_eq!(spec.title.as_deref(), Some("Lowess smoother"));
    assert_eq!(rc(&mut s, "lowess y x, generate(sm)"), 110);

    run(&mut s, "lpoly y x, ci");
    let spec = plot(&s).clone();
    assert!(
        spec.layers
            .iter()
            .any(|l| matches!(l, PlotLayer::Rarea { .. }))
    );
    assert_eq!(spec.title.as_deref(), Some("Local polynomial smooth"));
    let r = s.r_returns();
    assert!(r.get_scalar("bwidth").is_some() && r.get_scalar("pwidth").is_some());

    run(&mut s, "kdensity x, normal");
    let spec = plot(&s).clone();
    assert_eq!(spec.layers.len(), 2);
    assert_eq!(spec.title.as_deref(), Some("Kernel density estimate"));
    let dens = points(&spec.layers[0]);
    assert_eq!(dens.len(), 25);
    // The density integrates to about one over its grid.
    let area: f64 = dens
        .windows(2)
        .map(|w| (w[1].0 - w[0].0) * (w[0].1 + w[1].1) / 2.0)
        .sum();
    assert!((area - 1.0).abs() < 0.1, "{area}");
    let n_plots = s.plots().len();
    run(&mut s, "kdensity x, nograph generate(gx gd)");
    assert_eq!(s.plots().len(), n_plots);
    assert_eq!(rc(&mut s, "kdensity x, generate(gx gd)"), 110);
    // kdensity with at() keeps its estimation behaviour (no graph).
    run(&mut s, "kdensity x, at(x) generate(ad) nograph");
    assert_eq!(s.plots().len(), n_plots);
}

/// The kernel names used in `r(kernel)` follow Stata's spelling.
#[test]
fn smoother_kernels_report_their_names() {
    let (_dir, mut s) = session_with(SMOOTH);
    let mut names = BTreeMap::new();
    for k in [
        "epanechnikov",
        "gaussian",
        "biweight",
        "epan2",
        "cosine",
        "parzen",
        "rectangle",
        "triangle",
    ] {
        run(&mut s, &format!("kdensity x, nograph kernel({k})"));
        names.insert(k, s.r_returns().get_macro("kernel").map(str::to_string));
    }
    for (k, v) in names {
        assert_eq!(v.as_deref(), Some(k), "{k}");
    }
}
