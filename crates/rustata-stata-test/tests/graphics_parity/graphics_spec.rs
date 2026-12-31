//! Acceptance tests for the structured graphics commands: `twoway`,
//! `histogram`, `binscatter`, `coefplot`, and `graph export` / `display` / `drop`.
//!
//! Every test runs the Rustata kernel directly (no Stata process): plotted coordinates are
//! checked against values recomputed here from the generating formulas, fitted lines against
//! `regress` / `reghdfe`, and confidence intervals against `e(b)`, `e(V)` and `e(df_r)`. The
//! exported SVG is checked structurally (well-formed XML, exact mark counts inside
//! `<g class="rs-marks">`, tick and title text, palette colours) and for workspace-root
//! confinement. The `histogram` bin rules were established by black-box runs of Stata 19.5.
//!
//! The first section of regressions adds two differential cases: the data
//! Stata 19.5 plots (its sersets, pinned as the run golden `graphics_review_p1_sersets`) are
//! compared with the kernel's PlotSpec, and the return codes run as a CLI workflow
//! (`graphics_review_p1_return_codes`). The second section
//! adds `graphics_review2_p1_sersets` (which also pins the view type each `recast()` draws)
//! and `graphics_review2_p1_return_codes`; binscatter and coefplot are not installed in the
//! reference Stata, so their tests are in-process. `RUSTATA_STATA_MODE=live`
//! re-runs every differential case against `stata-se`; `RUSTATA_UPDATE_GOLDEN=1` re-records
//! the goldens.

use std::fs;
use std::path::Path;

use rustata_kernel::{
    HistogramBin, HistogramScale, LegendPosition, MatrixCell, Orientation, PlotKind, PlotLayer,
    PlotSpec, StataScalar, StataSession, WORKSPACE_DENIED_RC, WorkspaceRootPolicy,
};
use rustata_stata_test::{
    CapturedObservation, DiffCase, DifferentialEngine, ExecutionMode, GoldenStore,
    LocalStataEngine, NumericCell, ScalarValue, StripedMatrix, load_run_golden,
    run_workflow_from_env, scalar_key, should_update_golden,
};
use tempfile::{TempDir, tempdir};

// =============================================================================================
// Fixtures and helpers
// =============================================================================================

/// 30 observations: `x = _n`, a noisy `y` with three missing values, a second outcome `z`,
/// an interval `lo`/`hi` around `y`, and a labelled three-level group `g`.
const MAIN_DATA: &str = "\
set obs 30
generate double x = _n
generate double y = mod(_n * 7, 11) + 0.5 * _n
replace y = . if mod(_n, 9) == 0
generate double z = 20 - 0.3 * _n + mod(_n, 4)
generate double lo = y - 1 - mod(_n, 3)
generate double hi = y + 2
generate double yneg = y - 12
generate byte g = mod(_n, 3) + 1
label define grp 1 \"Alpha\" 2 \"Beta\" 3 \"Gamma\"
label values g grp
label variable y \"Outcome\"
label variable x \"Dose\"
";

/// One observation of [`MAIN_DATA`] recomputed in Rust (1-based `n`).
#[derive(Debug, Clone, Copy)]
struct Row {
    x: f64,
    y: Option<f64>,
    z: f64,
    lo: Option<f64>,
    hi: Option<f64>,
    g: u8,
}

fn main_row(n: usize) -> Row {
    let nf = n as f64;
    let y = (!n.is_multiple_of(9)).then(|| ((n * 7) % 11) as f64 + 0.5 * nf);
    Row {
        x: nf,
        y,
        z: 20.0 - 0.3 * nf + (n % 4) as f64,
        lo: y.map(|v| v - 1.0 - (n % 3) as f64),
        hi: y.map(|v| v + 2.0),
        g: u8::try_from(n % 3 + 1).unwrap(),
    }
}

fn main_rows() -> Vec<Row> {
    (1..=30).map(main_row).collect()
}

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

fn svg(session: &StataSession) -> &str {
    plot(session).svg.as_deref().expect("a rendered SVG")
}

fn close(a: f64, b: f64, tol: f64) -> bool {
    (a - b).abs() <= tol * (1.0 + a.abs().max(b.abs()))
}

#[track_caller]
fn assert_close(actual: f64, expected: f64, tol: f64, what: &str) {
    assert!(
        close(actual, expected, tol),
        "{what}: {actual} != {expected} (tol {tol})"
    );
}

#[track_caller]
fn assert_points(actual: &[(f64, f64)], expected: &[(f64, f64)], what: &str) {
    assert_eq!(actual.len(), expected.len(), "{what}: point count");
    for (i, (a, e)) in actual.iter().zip(expected).enumerate() {
        assert_close(a.0, e.0, 1e-12, &format!("{what}[{i}].x"));
        assert_close(a.1, e.1, 1e-12, &format!("{what}[{i}].y"));
    }
}

/// Coordinates of an `(x, y)` layer.
fn points(layer: &PlotLayer) -> &[(f64, f64)] {
    match layer {
        PlotLayer::Scatter { points, .. }
        | PlotLayer::Line { points, .. }
        | PlotLayer::Connected { points, .. }
        | PlotLayer::Area { points, .. }
        | PlotLayer::Lfit { points, .. } => points,
        PlotLayer::Bar { bars, .. } => bars,
        PlotLayer::Binscatter { bins, .. } => bins,
        other => panic!("layer without (x, y) points: {other:?}"),
    }
}

fn label(layer: &PlotLayer) -> Option<&str> {
    match layer {
        PlotLayer::Scatter { label, .. }
        | PlotLayer::Line { label, .. }
        | PlotLayer::Connected { label, .. }
        | PlotLayer::Bar { label, .. }
        | PlotLayer::Rcap { label, .. }
        | PlotLayer::Rarea { label, .. }
        | PlotLayer::Rline { label, .. }
        | PlotLayer::Area { label, .. }
        | PlotLayer::Lfit { label, .. }
        | PlotLayer::Histogram { label, .. }
        | PlotLayer::Binscatter { label, .. }
        | PlotLayer::Coefplot { label, .. } => label.as_deref(),
    }
}

fn slots(spec: &PlotSpec) -> Vec<Option<u8>> {
    spec.layers.iter().map(PlotLayer::palette_slot).collect()
}

fn bins(layer: &PlotLayer) -> (&[HistogramBin], HistogramScale) {
    match layer {
        PlotLayer::Histogram { bins, scale, .. } => (bins, *scale),
        other => panic!("not a histogram layer: {other:?}"),
    }
}

/// `_b[term]` of the active estimates.
fn coef(session: &StataSession, term: &str) -> f64 {
    let b = session.e_returns().get_matrix("b").expect("e(b)");
    let j = b
        .col_stripes
        .iter()
        .position(|(_, t)| t == term)
        .unwrap_or_else(|| panic!("no e(b) column {term}"));
    match b.values[j] {
        MatrixCell::Finite(v) => v,
        MatrixCell::Missing(_) => panic!("missing _b[{term}]"),
    }
}

fn scalar(session: &StataSession, name: &str) -> f64 {
    match session.scalar(name) {
        Some(StataScalar::Float(v)) => *v,
        other => panic!("scalar {name}: {other:?}"),
    }
}

/// OLS `(slope, intercept)`.
fn ols(pairs: &[(f64, f64)]) -> (f64, f64) {
    let n = pairs.len() as f64;
    let mx = pairs.iter().map(|p| p.0).sum::<f64>() / n;
    let my = pairs.iter().map(|p| p.1).sum::<f64>() / n;
    let sxx: f64 = pairs.iter().map(|p| (p.0 - mx).powi(2)).sum();
    let sxy: f64 = pairs.iter().map(|p| (p.0 - mx) * (p.1 - my)).sum();
    let slope = sxy / sxx;
    (slope, my - slope * mx)
}

/// The inner markup of the `<g class="{class}">` group (nesting-aware).
fn group_body<'a>(svg: &'a str, class: &str) -> Option<&'a str> {
    let open = format!("<g class=\"{class}\"");
    let start = svg.find(&open)?;
    let body_start = start + svg[start..].find('>')? + 1;
    let mut depth = 1usize;
    let mut i = body_start;
    while i < svg.len() {
        let rest = &svg[i..];
        if rest.starts_with("</g>") {
            depth -= 1;
            if depth == 0 {
                return Some(&svg[body_start..i]);
            }
            i += 4;
        } else if rest.starts_with("<g ") || rest.starts_with("<g>") {
            depth += 1;
            i += 2;
        } else {
            i += rest.chars().next().map_or(1, char::len_utf8);
        }
    }
    None
}

/// `(circle, path, rect, line)` element counts inside `<g class="rs-marks">`.
fn mark_counts(svg: &str) -> (usize, usize, usize, usize) {
    let marks = group_body(svg, "rs-marks").expect("an rs-marks group");
    (
        marks.matches("<circle ").count(),
        marks.matches("<path ").count(),
        marks.matches("<rect ").count(),
        marks.matches("<line ").count(),
    )
}

/// Text content of every `<text ... class="{class}">` element.
fn texts(svg: &str, class: &str) -> Vec<String> {
    let needle = format!("class=\"{class}\">");
    let mut out = Vec::new();
    let mut rest = svg;
    while let Some(i) = rest.find(&needle) {
        let after = &rest[i + needle.len()..];
        let end = after.find("</text>").expect("closed text");
        out.push(after[..end].to_string());
        rest = &after[end..];
    }
    out
}

/// Values of attribute `name` on every `<{element}` inside `body`.
fn attr_values(body: &str, element: &str, name: &str) -> Vec<f64> {
    let mut out = Vec::new();
    let open = format!("<{element} ");
    for chunk in body.split(&open).skip(1) {
        let tag = &chunk[..chunk.find('>').unwrap()];
        let key = format!(" {name}=\"");
        let key_start = format!("{name}=\"");
        let pos = if tag.starts_with(&key_start) {
            Some(key_start.len())
        } else {
            tag.find(&key).map(|p| p + key.len())
        };
        if let Some(p) = pos {
            let v = &tag[p..p + tag[p..].find('"').unwrap()];
            out.push(v.parse().unwrap());
        }
    }
    out
}

/// A strict well-formedness check of the exported document: XML declaration, one `<svg>`
/// root, balanced tags, quoted unique attributes, and escaped character data.
fn assert_well_formed(svg: &str) {
    let decl = "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n";
    assert!(svg.starts_with(decl), "missing XML declaration");
    let body = &svg[decl.len()..];
    let check_entities = |text: &str| {
        for (i, _) in text.match_indices('&') {
            let rest = &text[i..];
            assert!(
                ["&amp;", "&lt;", "&gt;", "&quot;", "&apos;"]
                    .iter()
                    .any(|e| rest.starts_with(e)),
                "unescaped & in {text:?}"
            );
        }
    };
    let mut stack: Vec<String> = Vec::new();
    let mut roots = 0usize;
    let mut i = 0usize;
    while let Some(off) = body[i..].find('<') {
        let text = &body[i..i + off];
        check_entities(text);
        if stack.is_empty() {
            assert!(text.trim().is_empty(), "text outside the root: {text:?}");
        }
        let tag_start = i + off;
        let rest = &body[tag_start..];
        if let Some(close) = rest.strip_prefix("</") {
            let end = close.find('>').expect("closed end tag");
            let name = &close[..end];
            assert_eq!(stack.pop().as_deref(), Some(name), "mismatched </{name}>");
            i = tag_start + 2 + end + 1;
            continue;
        }
        let after = &rest[1..];
        let name_end = after
            .find(|c: char| c.is_whitespace() || c == '>' || c == '/')
            .expect("tag name");
        let name = &after[..name_end];
        assert!(
            !name.is_empty() && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '-'),
            "bad tag name {name:?}"
        );
        let mut j = name_end;
        let mut attrs: Vec<&str> = Vec::new();
        let self_closing;
        loop {
            let a = &after[j..];
            let trimmed = a.trim_start();
            j += a.len() - trimmed.len();
            if trimmed.starts_with("/>") {
                self_closing = true;
                j += 2;
                break;
            }
            if trimmed.starts_with('>') {
                self_closing = false;
                j += 1;
                break;
            }
            let eq = trimmed.find('=').expect("attribute =");
            let attr = &trimmed[..eq];
            assert!(
                !attr.is_empty()
                    && attr
                        .chars()
                        .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == ':'),
                "bad attribute name {attr:?} in <{name}>"
            );
            assert!(!attrs.contains(&attr), "duplicate {attr} in <{name}>");
            attrs.push(attr);
            let value = trimmed[eq + 1..]
                .strip_prefix('"')
                .expect("double-quoted attribute value");
            let vend = value.find('"').expect("closed attribute value");
            let v = &value[..vend];
            assert!(!v.contains('<'), "< inside attribute {attr}");
            check_entities(v);
            j += eq + 1 + 1 + vend + 1;
        }
        if stack.is_empty() {
            roots += 1;
            assert_eq!(name, "svg", "root element");
        }
        if !self_closing {
            stack.push(name.to_string());
        }
        i = tag_start + 1 + j;
    }
    assert!(body[i..].trim().is_empty(), "trailing content");
    assert!(stack.is_empty(), "unclosed elements {stack:?}");
    assert_eq!(roots, 1, "exactly one root element");
}

// =============================================================================================
// twoway
// =============================================================================================

#[test]
fn twoway_plottypes_keep_the_if_in_filtered_coordinates() {
    let (_dir, mut s) = session_with(MAIN_DATA);
    let rows = main_rows();
    // `if g != 2 in 4/27`: observations 4..=27 outside group 2.
    let kept: Vec<Row> = rows[3..27].iter().copied().filter(|r| r.g != 2).collect();
    let xy: Vec<(f64, f64)> = kept.iter().filter_map(|r| Some((r.x, r.y?))).collect();
    assert!(
        xy.len() >= 10 && xy.len() < kept.len(),
        "fixture drops missing y"
    );

    for (plottype, expected_marks) in [
        ("scatter", (xy.len(), 0, 0, 0)),
        ("line", (0, 1, 0, 0)),
        ("connected", (xy.len(), 1, 0, 0)),
        ("bar", (0, 0, xy.len(), 0)),
        ("area", (0, 2, 0, 0)),
    ] {
        run(&mut s, &format!("twoway {plottype} y x if g != 2 in 4/27"));
        let spec = plot(&s);
        assert_eq!(spec.kind, PlotKind::Twoway);
        // The kernel draws bars and areas whose axis leaves out their start.
        let layers = super::placement_and_overlays::layers(&s);
        assert_eq!(layers.len(), 1, "{plottype}");
        let layer = &layers[0];
        let kind_ok = matches!(
            (plottype, layer),
            ("scatter", PlotLayer::Scatter { .. })
                | ("line", PlotLayer::Line { .. })
                | ("connected", PlotLayer::Connected { .. })
                | ("bar", PlotLayer::Bar { .. })
                | ("area", PlotLayer::Area { .. })
        );
        assert!(kind_ok, "{plottype}: {layer:?}");
        assert_points(points(layer), &xy, plottype);
        assert_eq!(layer.palette_slot(), Some(0), "{plottype}");
        assert_eq!(mark_counts(svg(&s)), expected_marks, "{plottype} marks");
        assert!(
            svg(&s).contains(&format!(
                "class=\"rs-layer rs-{plottype}\" data-layer=\"0\""
            )),
            "{plottype} layer group"
        );
    }

    // rcap keeps (x, low, high).
    run(&mut s, "twoway rcap lo hi x if g != 2 in 4/27");
    let expected: Vec<(f64, f64, f64)> = kept
        .iter()
        .filter_map(|r| Some((r.x, r.lo?, r.hi?)))
        .collect();
    match &plot(&s).layers[..] {
        [PlotLayer::Rcap { intervals, .. }] => {
            assert_eq!(intervals.len(), expected.len());
            for (a, e) in intervals.iter().zip(&expected) {
                assert_close(a.0, e.0, 1e-12, "rcap x");
                assert_close(a.1, e.1, 1e-12, "rcap low");
                assert_close(a.2, e.2, 1e-12, "rcap high");
            }
        }
        other => panic!("rcap layers: {other:?}"),
    }
    assert_eq!(mark_counts(svg(&s)), (0, 0, 0, 3 * expected.len()));

    // lfit: the exact OLS line of the filtered sample, at min x, the midpoint and max x.
    run(&mut s, "twoway lfit y x if g != 2 in 4/27");
    let (slope, intercept) = ols(&xy);
    let lo = xy.iter().map(|p| p.0).fold(f64::INFINITY, f64::min);
    let hi = xy.iter().map(|p| p.0).fold(f64::NEG_INFINITY, f64::max);
    let mid = lo + (hi - lo) / 2.0;
    match &plot(&s).layers[..] {
        [
            layer @ PlotLayer::Lfit {
                slope: b,
                intercept: a,
                ..
            },
        ] => {
            assert_close(*b, slope, 1e-12, "lfit slope");
            assert_close(*a, intercept, 1e-12, "lfit intercept");
            assert_points(
                points(layer),
                &[
                    (lo, intercept + slope * lo),
                    (mid, intercept + slope * mid),
                    (hi, intercept + slope * hi),
                ],
                "lfit grid",
            );
            assert_eq!(label(layer), Some("Fitted values"));
        }
        other => panic!("lfit layers: {other:?}"),
    }
    assert_eq!(mark_counts(svg(&s)), (0, 1, 0, 0));
}

#[test]
fn twoway_layer_syntaxes_apply_global_and_per_layer_qualifiers() {
    let (_dir, mut s) = session_with(MAIN_DATA);
    let rows = main_rows();
    let pick = |range: std::ops::Range<usize>, g: u8, y: bool| -> Vec<(f64, f64)> {
        rows[range]
            .iter()
            .filter(|r| r.g == g)
            .filter_map(|r| Some((r.x, if y { r.y? } else { r.z })))
            .collect()
    };

    // `(p1) (p2)` with per-layer `if` and a global `in`.
    run(
        &mut s,
        "twoway (scatter y x if g == 1) (line z x if g == 3) in 1/20",
    );
    let spec = plot(&s);
    assert_eq!(spec.layers.len(), 2);
    assert!(matches!(spec.layers[0], PlotLayer::Scatter { .. }));
    assert!(matches!(spec.layers[1], PlotLayer::Line { .. }));
    assert_points(points(&spec.layers[0]), &pick(0..20, 1, true), "layer 1");
    assert_points(points(&spec.layers[1]), &pick(0..20, 3, false), "layer 2");
    assert_eq!(slots(spec), [Some(0), Some(1)]);

    // `||` separators with per-layer qualifiers; a global `if` combines with them.
    run(
        &mut s,
        "scatter y x if g == 2 || connected z x if g == 2 ||, title(\"Piped\")",
    );
    let spec = plot(&s);
    assert_eq!(spec.layers.len(), 2);
    assert!(matches!(spec.layers[1], PlotLayer::Connected { .. }));
    assert_points(points(&spec.layers[0]), &pick(0..30, 2, true), "piped 1");
    assert_points(points(&spec.layers[1]), &pick(0..30, 2, false), "piped 2");
    assert_eq!(spec.title.as_deref(), Some("Piped"));

    run(
        &mut s,
        "twoway (scatter y x if g == 2) (scatter z x) if x > 15",
    );
    let spec = plot(&s);
    let tail: Vec<(f64, f64)> = rows[15..]
        .iter()
        .filter(|r| r.g == 2)
        .filter_map(|r| Some((r.x, r.y?)))
        .collect();
    assert_points(points(&spec.layers[0]), &tail, "global if + layer if");
    assert_eq!(points(&spec.layers[1]).len(), 15);

    // Multiple y variables: one series each, sharing x.
    run(&mut s, "scatter y z x in 1/10");
    let spec = plot(&s);
    assert_eq!(spec.layers.len(), 2);
    assert_eq!(label(&spec.layers[0]), Some("Outcome"));
    assert_eq!(label(&spec.layers[1]), Some("z"));
    assert_eq!(points(&spec.layers[0]).len(), 10 - 1, "y(9) is missing");
    assert_eq!(points(&spec.layers[1]).len(), 10);
    assert_eq!(slots(spec), [Some(0), Some(1)]);

    // `sort` orders a line on x.
    run(
        &mut s,
        "generate double rev = 31 - x\nline z rev in 1/5, sort",
    );
    let xs: Vec<f64> = points(&plot(&s).layers[0]).iter().map(|p| p.0).collect();
    assert_eq!(xs, [26.0, 27.0, 28.0, 29.0, 30.0]);

    // Diagnostics: unknown plot type, too few / many variables, string variables.
    assert_eq!(rc(&mut s, "twoway foo y x"), 198);
    assert_eq!(rc(&mut s, "twoway scatter y"), 102);
    assert_eq!(rc(&mut s, "twoway rcap lo hi"), 102);
    assert_eq!(rc(&mut s, "twoway lfit y x z"), 103);
    run(&mut s, "generate str3 s = \"a\"");
    assert_eq!(rc(&mut s, "twoway scatter s x"), 109);
    // An empty sample draws an empty graph (Stata: rc 0).
    run(&mut s, "scatter y x if x > 100");
    assert!(points(&plot(&s).layers[0]).is_empty());
}

#[test]
fn line_type_layers_break_their_path_at_missing_values() {
    let (_dir, mut s) = session_with(MAIN_DATA);
    // y(9) and y(18) are missing: three subpaths of 8, 8 and 2 points.
    run(&mut s, "line y x in 1/20, cmissing(n)");
    assert_eq!(points(&plot(&s).layers[0]).len(), 18);
    let marks = group_body(svg(&s), "rs-marks").unwrap();
    let d = marks
        .split("d=\"")
        .nth(1)
        .unwrap()
        .split('"')
        .next()
        .unwrap();
    assert_eq!(d.matches('M').count(), 3, "{d}");
    assert_eq!(d.matches('L').count(), 15, "{d}");

    run(&mut s, "connected y x in 1/12, cmissing(n)");
    assert_eq!(mark_counts(svg(&s)), (11, 1, 0, 0));
    let marks = group_body(svg(&s), "rs-marks").unwrap();
    let d = marks
        .split("d=\"")
        .nth(1)
        .unwrap()
        .split('"')
        .next()
        .unwrap();
    assert_eq!(d.matches('M').count(), 2, "{d}");

    // area: the wash closes each subpath; the top line restarts after the gap.
    run(&mut s, "twoway area y x in 1/12, cmissing(n)");
    let doc = svg(&s);
    assert_eq!(mark_counts(doc), (0, 2, 0, 0));
    let fill = doc.split("class=\"rs-area-fill\" d=\"").nth(1).unwrap();
    let fill = &fill[..fill.find('"').unwrap()];
    assert_eq!(
        (fill.matches('M').count(), fill.matches('Z').count()),
        (2, 2)
    );
    let line = doc.split("class=\"rs-area-line\" d=\"").nth(1).unwrap();
    let line = &line[..line.find('"').unwrap()];
    assert_eq!(line.matches('M').count(), 2);

    // Without `cmissing(n)` or missing values one subpath remains; scatter is unaffected.
    run(&mut s, "line y x in 1/20");
    let marks = group_body(svg(&s), "rs-marks").unwrap();
    assert_eq!(marks.matches('M').count(), 1);
    run(&mut s, "line z x");
    let marks = group_body(svg(&s), "rs-marks").unwrap();
    assert_eq!(marks.matches('M').count(), 1);
    assert!(!plot(&s).metadata.contains_key("subpath_starts"));
}

#[test]
fn lfit_matches_regress_on_the_same_sample() {
    let (_dir, mut s) = session_with(MAIN_DATA);
    for qualifier in ["", "if g != 2 in 4/27", "if z > 12"] {
        run(&mut s, &format!("quietly regress y x {qualifier}"));
        let (b, a) = (coef(&s, "x"), coef(&s, "_cons"));
        run(&mut s, &format!("twoway lfit y x {qualifier}"));
        match &plot(&s).layers[0] {
            PlotLayer::Lfit {
                slope,
                intercept,
                points,
                ..
            } => {
                assert_close(*slope, b, 1e-10, "slope vs _b[x]");
                assert_close(*intercept, a, 1e-10, "intercept vs _b[_cons]");
                for &(px, py) in points {
                    assert_close(py, a + b * px, 1e-10, "endpoint on the fitted line");
                }
            }
            other => panic!("{other:?}"),
        }
    }
}

#[test]
fn palette_slots_pair_fits_and_intervals_with_their_series() {
    let (_dir, mut s) = session_with(MAIN_DATA);

    // A fit inherits the slot of the scatter it summarises; series advance the palette.
    run(
        &mut s,
        "twoway (scatter y x) (lfit y x) (scatter z x) (lfit z x)",
    );
    let spec = plot(&s);
    assert_eq!(slots(spec), [Some(0), Some(0), Some(1), Some(1)]);
    let marks = group_body(svg(&s), "rs-marks").unwrap();
    assert!(marks.contains("fill=\"#2953B4\""), "slot 0 cobalt marks");
    assert!(marks.contains("stroke=\"#2953B4\""), "slot 0 cobalt fit");
    assert!(marks.contains("fill=\"#C55638\""), "slot 1 oxide marks");
    assert!(marks.contains("stroke=\"#C55638\""), "slot 1 oxide fit");

    // An unpaired fit takes its own slot.
    run(&mut s, "twoway (scatter y x) (lfit z x)");
    assert_eq!(slots(plot(&s)), [Some(0), Some(1)]);

    // rcap after a bar (or alone) is neutral graphite; after a marker series it pairs.
    run(&mut s, "twoway (bar y x) (rcap lo hi x)");
    assert_eq!(slots(plot(&s)), [Some(0), Some(7)]);
    let marks = group_body(svg(&s), "rs-marks").unwrap();
    assert!(marks.contains("fill=\"#6583C9\""), "bar tint fill");
    assert!(marks.contains("stroke=\"#303745\""), "graphite whiskers");
    run(&mut s, "twoway (connected y x) (rcap lo hi x)");
    assert_eq!(slots(plot(&s)), [Some(0), Some(0)]);
    run(&mut s, "twoway rcap lo hi x");
    assert_eq!(slots(plot(&s)), [Some(7)]);

    // Beyond eight series the palette cycles and the style switches to hollow / dashed.
    run(
        &mut s,
        "forvalues k = 1/9 {\ngenerate double w`k' = x + `k'\n}\n\
         scatter w1 w2 w3 w4 w5 w6 w7 w8 w9 x",
    );
    let spec = plot(&s);
    assert_eq!(
        slots(spec),
        (0..9).map(|k| Some(k % 8)).collect::<Vec<Option<u8>>>()
    );
    match &spec.layers[8] {
        PlotLayer::Scatter { style, .. } => {
            assert_eq!(style.marker.as_deref(), Some("hollow"));
        }
        other => panic!("{other:?}"),
    }
    assert!(spec.legend.show);
}

#[test]
fn by_draws_one_panel_per_group_with_shared_axes() {
    let (_dir, mut s) = session_with(MAIN_DATA);
    let rows = main_rows();
    run(&mut s, "scatter y x if x <= 24, by(g)");
    let spec = plot(&s);
    assert_eq!(spec.by_groups, ["g"]);
    let labels: Vec<&str> = spec.panels.iter().map(|p| p.label.as_str()).collect();
    assert_eq!(labels, ["Alpha", "Beta", "Gamma"]);
    let ids: Vec<&str> = spec.panels.iter().map(|p| p.id.as_str()).collect();
    assert_eq!(ids, ["by-1", "by-2", "by-3"]);
    assert_eq!(spec.panels[1].by_values, ["2"]);
    assert_eq!(spec.layers.len(), 3);
    for (k, layer) in spec.layers.iter().enumerate() {
        let g = u8::try_from(k + 1).unwrap();
        assert_eq!(layer.panel(), Some(spec.panels[k].id.as_str()));
        let expected: Vec<(f64, f64)> = rows[..24]
            .iter()
            .filter(|r| r.g == g)
            .filter_map(|r| Some((r.x, r.y?)))
            .collect();
        assert_points(points(layer), &expected, &format!("panel {g}"));
        assert_eq!(layer.palette_slot(), Some(0), "one series, one colour");
    }
    let svg = svg(&s);
    assert_eq!(texts(svg, "rs-facet"), ["Alpha", "Beta", "Gamma"]);
    assert_eq!(
        svg.matches("<g class=\"rs-axes\"").count(),
        3,
        "one frame per panel"
    );
    assert_eq!(texts(svg, "rs-xtitle"), ["Dose"], "one shared x title");
    assert_eq!(texts(svg, "rs-ytitle"), ["Outcome"], "one shared y title");
    // Shared domains: every panel is drawn on the resolved axes.
    let x_axis = spec.x_axis.as_ref().unwrap();
    assert!(x_axis.domain[0] <= 1.0 && x_axis.domain[1] >= 24.0);
    // 3 panels: a 2 x 2 grid that is taller than one 16:10 canvas row would be.
    let height = svg
        .split("viewBox=\"0 0 720 ")
        .nth(1)
        .and_then(|r| r.split('"').next())
        .and_then(|h| h.parse::<f64>().ok())
        .unwrap();
    assert!(height > 300.0, "height {height}");

    // `total` appends a pooled panel; several series stay panel-major.
    run(&mut s, "twoway (scatter y x) (scatter z x), by(g, total)");
    let spec = plot(&s);
    assert_eq!(spec.panels.len(), 4);
    assert_eq!(spec.panels[3].label, "Total");
    assert_eq!(spec.layers.len(), 8);
    assert_eq!(spec.layers[6].panel(), Some("by-4"));
    assert_eq!(points(&spec.layers[7]).len(), 30);
    assert_eq!(slots(spec)[..2], [Some(0), Some(1)]);
}

#[test]
fn titles_axis_titles_and_legend_options() {
    let (_dir, mut s) = session_with(MAIN_DATA);

    // Defaults: variable labels as axis titles; a single series has no legend.
    run(&mut s, "scatter y x");
    let spec = plot(&s);
    assert_eq!(spec.x_title.as_deref(), Some("Dose"));
    assert_eq!(spec.y_title.as_deref(), Some("Outcome"));
    assert_eq!(spec.title, None);
    assert!(!spec.legend.show);
    assert!(!svg(&s).contains("rs-legend"));

    run(
        &mut s,
        "twoway (scatter y x) (scatter z x), title(\"Main title\") subtitle(\"Sub\") \
         xtitle(\"Dose (mg)\") ytitle(\"Response\") legend(order(2 1) label(2 \"Zed\"))",
    );
    let spec = plot(&s);
    assert_eq!(spec.title.as_deref(), Some("Main title"));
    assert_eq!(spec.subtitle.as_deref(), Some("Sub"));
    assert_eq!(spec.x_title.as_deref(), Some("Dose (mg)"));
    assert_eq!(spec.y_title.as_deref(), Some("Response"));
    assert!(spec.legend.show);
    assert_eq!(spec.legend.labels, ["Outcome", "Zed"]);
    assert_eq!(spec.legend.position, LegendPosition::Top);
    assert_eq!(spec.metadata["legend_order"], serde_json::json!([1, 0]));
    let doc = svg(&s);
    assert_eq!(texts(doc, "rs-legend-label"), ["Zed", "Outcome"]);
    assert_eq!(texts(doc, "rs-title"), ["Main title"]);
    assert_eq!(texts(doc, "rs-subtitle"), ["Sub"]);
    assert_eq!(texts(doc, "rs-xtitle"), ["Dose (mg)"]);
    assert_eq!(texts(doc, "rs-ytitle"), ["Response"]);

    // Different y variables: no default y title. legend(off) hides it; position(6) is bottom.
    run(&mut s, "twoway (scatter y x) (scatter z x), legend(off)");
    let spec = plot(&s);
    assert_eq!(spec.y_title, None);
    assert!(!spec.legend.show);
    assert!(!svg(&s).contains("rs-legend"));
    run(
        &mut s,
        "twoway (scatter y x) (scatter z x), legend(position(6))",
    );
    assert_eq!(plot(&s).legend.position, LegendPosition::Bottom);
    // Only lfit series: the y title is "Fitted values"; `legend(on)` shows one entry.
    run(&mut s, "twoway lfit y x, legend(on) yline(10) xline(5 15)");
    let spec = plot(&s);
    assert_eq!(spec.y_title.as_deref(), Some("Fitted values"));
    assert!(spec.legend.show);
    assert_eq!(spec.x_lines, [5.0, 15.0]);
    assert_eq!(spec.y_lines, [10.0]);
    let refs = group_body(svg(&s), "rs-refs").unwrap();
    assert_eq!(refs.matches("class=\"rs-refline\"").count(), 3);
    assert!(refs.contains("stroke-dasharray=\"4 3\""));
    // title("") suppresses; unknown cosmetic options are recorded, not fatal.
    run(
        &mut s,
        "scatter y x, title(\"\") scheme(s2color) xlabel(0(5)30)",
    );
    let spec = plot(&s);
    assert_eq!(spec.title, None);
    assert_eq!(
        spec.metadata["ignored_options"],
        serde_json::json!(["scheme"])
    );
    let labels: Vec<_> = spec
        .x_ticks
        .iter()
        .map(|tick| tick.label.as_str())
        .collect();
    assert_eq!(labels, ["0", "5", "10", "15", "20", "25", "30"]);
}

// =============================================================================================
// histogram
// =============================================================================================

#[track_caller]
fn assert_bins(spec: &PlotSpec, edges: &[(f64, f64)], counts: &[u64], n: f64) {
    let (bins, _) = bins(&spec.layers[0]);
    assert_eq!(bins.len(), edges.len(), "bin count");
    for (i, (bin, (&(a, b), &c))) in bins.iter().zip(edges.iter().zip(counts)).enumerate() {
        assert_close(bin.start, a, 1e-12, &format!("bin {i} start"));
        assert_close(bin.end, b, 1e-12, &format!("bin {i} end"));
        assert_eq!(bin.count, c, "bin {i} count");
        let width = b - a;
        assert_close(bin.density, c as f64 / (n * width), 1e-12, "density");
        assert_close(bin.fraction, c as f64 / n, 1e-12, "fraction");
    }
}

#[test]
fn histogram_bins_follow_the_stata_rules() {
    let (_dir, mut s) = session_with("set obs 6\ngenerate double v = _n - 1\n");

    // bin(5): [0,1) [1,2) [2,3) [3,4) [4,5] -- the last bin is closed.
    run(&mut s, "histogram v, bin(5) frequency");
    let spec = plot(&s);
    assert_eq!(spec.kind, PlotKind::Histogram);
    assert_bins(
        spec,
        &[(0., 1.), (1., 2.), (2., 3.), (3., 4.), (4., 5.)],
        &[1, 1, 1, 1, 2],
        6.0,
    );
    assert_eq!(bins(&spec.layers[0]).1, HistogramScale::Frequency);
    assert_eq!(spec.y_title.as_deref(), Some("Frequency"));
    assert_eq!(spec.x_title.as_deref(), Some("v"));
    assert_eq!(mark_counts(svg(&s)), (0, 0, 5, 0));
    assert!(svg(&s).contains("fill=\"#6583C9\""));
    assert_eq!(spec.layers[0].palette_slot(), Some(0));

    // width(2): ceil((max - start) / width) = 3 bins; density is the default scale.
    run(&mut s, "histogram v, width(2)");
    let spec = plot(&s);
    assert_bins(spec, &[(0., 2.), (2., 4.), (4., 6.)], &[2, 2, 2], 6.0);
    assert_eq!(bins(&spec.layers[0]).1, HistogramScale::Density);
    assert_eq!(spec.y_title.as_deref(), Some("Density"));

    // start() below the minimum.
    run(&mut s, "histogram v, start(-0.5) width(1) fraction");
    let spec = plot(&s);
    let edges: Vec<(f64, f64)> = (0..6)
        .map(|k| (f64::from(k) - 0.5, f64::from(k) + 0.5))
        .collect();
    assert_bins(spec, &edges, &[1; 6], 6.0);
    assert_eq!(spec.y_title.as_deref(), Some("Fraction"));

    // if / in restrict the sample: obs 2..=6 without v == 3 -> {1, 2, 4, 5}.
    run(&mut s, "histogram v if v != 3 in 2/6, bin(2) percent");
    let spec = plot(&s);
    assert_bins(spec, &[(1., 3.), (3., 5.)], &[2, 2], 4.0);
    assert_eq!(bins(&spec.layers[0]).1, HistogramScale::Percent);
    assert_eq!(spec.metadata["N"], serde_json::json!(4.0));

    // discrete: one bar per value, centred, of the minimum gap's width.
    run(&mut s, "histogram v, discrete frequency");
    let spec = plot(&s);
    assert_bins(spec, &edges, &[1; 6], 6.0);
    assert_eq!(spec.metadata["discrete"], serde_json::json!(true));

    // A constant variable: one bin of width 1.
    run(&mut s, "generate double one = 1\nhistogram one");
    assert_bins(plot(&s), &[(1., 2.)], &[6], 6.0);

    // Diagnostics (black-box Stata 19.5 return codes).
    assert_eq!(rc(&mut s, "histogram v, bin(3) width(1)"), 198);
    assert_eq!(rc(&mut s, "histogram v, start(1)"), 198);
    assert_eq!(rc(&mut s, "histogram v, bin(0)"), 125);
    assert_eq!(rc(&mut s, "histogram v, frequency fraction"), 198);
    assert_eq!(rc(&mut s, "histogram v one"), 103);
    assert_eq!(rc(&mut s, "histogram v if v > 100"), 2000);
}

#[test]
fn histogram_default_bin_count_and_by_panels() {
    // k = floor(min(sqrt(N), 10 ln(N) / ln(10))), evaluated in floating point.
    for (n, k) in [(50usize, 7usize), (99, 9), (100, 10), (1000, 29)] {
        let (_dir, mut s) =
            session_with(&format!("set obs {n}\ngenerate double v = sin(_n) * 10\n"));
        run(&mut s, "histogram v");
        let spec = plot(&s);
        assert_eq!(bins(&spec.layers[0]).0.len(), k, "N = {n}");
        let total: u64 = bins(&spec.layers[0]).0.iter().map(|b| b.count).sum();
        assert_eq!(usize::try_from(total).unwrap(), n);
        assert_eq!(spec.metadata["bin_count"], serde_json::json!(k));
    }

    // by(): shared bins from the whole sample, heights scaled by each panel's N.
    let (_dir, mut s) = session_with(
        "set obs 6\ngenerate double v = _n - 1\ngenerate byte half = v >= 3\n\
         label define halves 0 \"Low\" 1 \"High\"\nlabel values half halves\n",
    );
    run(&mut s, "histogram v, width(2) by(half) frequency");
    let spec = plot(&s);
    let labels: Vec<&str> = spec.panels.iter().map(|p| p.label.as_str()).collect();
    assert_eq!(labels, ["Low", "High"]);
    assert_eq!(spec.layers.len(), 2);
    let edges = [(0., 2.), (2., 4.), (4., 6.)];
    let first = PlotSpec {
        layers: vec![spec.layers[0].clone()],
        ..spec.clone()
    };
    assert_bins(&first, &edges, &[2, 1, 0], 3.0);
    let second = PlotSpec {
        layers: vec![spec.layers[1].clone()],
        ..spec.clone()
    };
    assert_bins(&second, &edges, &[0, 1, 2], 3.0);
    assert_eq!(mark_counts(svg(&s)), (0, 0, 6, 0));
    assert_eq!(texts(svg(&s), "rs-facet"), ["Low", "High"]);
}

// =============================================================================================
// binscatter
// =============================================================================================

const BIN_DATA: &str = "\
set obs 80
generate double xb = mod(_n * 17, 23) + 0.37 * _n
generate double cb = mod(_n * 5, 7) - 0.11 * _n
generate fe = mod(_n, 4) + 1
generate grp = (_n > 40) + 1
generate double yb = 2 + 0.8 * xb - 1.3 * cb + fe * 0.9 + mod(_n * 11, 13) / 4
";

struct BinRow {
    x: f64,
    c: f64,
    fe: usize,
    grp: usize,
    y: f64,
}

fn bin_rows() -> Vec<BinRow> {
    (1..=80usize)
        .map(|n| {
            let nf = n as f64;
            let x = ((n * 17) % 23) as f64 + 0.37 * nf;
            let c = ((n * 5) % 7) as f64 - 0.11 * nf;
            let fe = n % 4 + 1;
            let y = 2.0 + 0.8 * x - 1.3 * c + fe as f64 * 0.9 + ((n * 11) % 13) as f64 / 4.0;
            BinRow {
                x,
                c,
                fe,
                grp: usize::from(n > 40) + 1,
                y,
            }
        })
        .collect()
}

/// Residuals of `target` on the columns of `design` (normal equations, partial pivoting).
fn residualize(target: &[f64], design: &[Vec<f64>]) -> Vec<f64> {
    let k = design.len();
    let mut a = vec![vec![0.0; k + 1]; k];
    for i in 0..k {
        for j in 0..k {
            a[i][j] = design[i].iter().zip(&design[j]).map(|(p, q)| p * q).sum();
        }
        a[i][k] = design[i].iter().zip(target).map(|(p, q)| p * q).sum();
    }
    for col in 0..k {
        let pivot = (col..k)
            .max_by(|&p, &q| a[p][col].abs().total_cmp(&a[q][col].abs()))
            .unwrap();
        a.swap(col, pivot);
        let pivot_row = a[col].clone();
        for (row, values) in a.iter_mut().enumerate() {
            if row != col {
                let f = values[col] / pivot_row[col];
                for (v, p) in values[col..].iter_mut().zip(&pivot_row[col..]) {
                    *v -= f * p;
                }
            }
        }
    }
    let beta: Vec<f64> = (0..k).map(|i| a[i][k] / a[i][i]).collect();
    target
        .iter()
        .enumerate()
        .map(|(r, t)| t - (0..k).map(|j| beta[j] * design[j][r]).sum::<f64>())
        .collect()
}

/// Binned means of `(x, y)` in `nq` equal-count quantile groups (distinct x, `n % nq == 0`).
fn binned_means(x: &[f64], y: &[f64], nq: usize) -> Vec<(f64, f64)> {
    let mut order: Vec<usize> = (0..x.len()).collect();
    order.sort_by(|&a, &b| x[a].total_cmp(&x[b]));
    assert_eq!(x.len() % nq, 0);
    order
        .chunks(x.len() / nq)
        .map(|chunk| {
            let k = chunk.len() as f64;
            (
                chunk.iter().map(|&i| x[i]).sum::<f64>() / k,
                chunk.iter().map(|&i| y[i]).sum::<f64>() / k,
            )
        })
        .collect()
}

fn mean(v: &[f64]) -> f64 {
    v.iter().sum::<f64>() / v.len() as f64
}

#[test]
fn binscatter_bins_raw_data_into_quantile_means() {
    let (_dir, mut s) = session_with(BIN_DATA);
    let rows = bin_rows();
    let x: Vec<f64> = rows.iter().map(|r| r.x).collect();
    let y: Vec<f64> = rows.iter().map(|r| r.y).collect();

    run(&mut s, "binscatter yb xb, nquantiles(8)");
    let spec = plot(&s);
    assert_eq!(spec.kind, PlotKind::Binscatter);
    let expected = binned_means(&x, &y, 8);
    match &spec.layers[..] {
        [
            layer @ PlotLayer::Binscatter {
                fit_line: Some(fit),
                n_quantiles,
                ..
            },
        ] => {
            assert_eq!(*n_quantiles, 8);
            for (a, e) in points(layer).iter().zip(&expected) {
                assert_close(a.0, e.0, 1e-12, "bin mean x");
                assert_close(a.1, e.1, 1e-12, "bin mean y");
            }
            let pairs: Vec<(f64, f64)> = x.iter().copied().zip(y.iter().copied()).collect();
            let (slope, intercept) = ols(&pairs);
            assert_close(
                spec.metadata["fits"][0]["slope"].as_f64().unwrap(),
                slope,
                1e-10,
                "fit slope",
            );
            assert_eq!(fit.len(), 2);
            assert_close(fit[0].0, expected[0].0, 1e-12, "fit from the first bin");
            assert_close(fit[1].0, expected[7].0, 1e-12, "fit to the last bin");
            assert_close(fit[0].1, intercept + slope * fit[0].0, 1e-10, "fit start y");
        }
        other => panic!("{other:?}"),
    }
    // 8 bin markers and one fit path.
    assert_eq!(mark_counts(svg(&s)), (8, 1, 0, 0));
    assert_eq!(spec.x_title.as_deref(), Some("xb"));
    assert_eq!(spec.y_title.as_deref(), Some("yb"));

    // Default 20 quantiles; linetype(none) draws no line.
    run(&mut s, "binscatter yb xb, linetype(none)");
    match &plot(&s).layers[..] {
        [layer @ PlotLayer::Binscatter { fit_line: None, .. }] => {
            assert_eq!(points(layer).len(), 20);
            let expected = binned_means(&x, &y, 20);
            for (a, e) in points(layer).iter().zip(&expected) {
                assert_close(a.1, e.1, 1e-12, "20-bin mean y");
            }
        }
        other => panic!("{other:?}"),
    }
    assert_eq!(mark_counts(svg(&s)), (20, 0, 0, 0));
    assert_eq!(plot(&s).metadata["fits"], serde_json::json!([]));
}

#[test]
fn binscatter_residualizes_on_controls_and_absorbed_effects_within_by_groups() {
    let (_dir, mut s) = session_with(BIN_DATA);
    let rows = bin_rows();

    run(
        &mut s,
        "binscatter yb xb, controls(cb) absorb(fe) by(grp) nquantiles(5) linetype(lfit)",
    );
    let spec = plot(&s).clone();
    let rendered = svg(&s).to_string();
    assert_eq!(spec.layers.len(), 2);
    assert_eq!(slots(&spec), [Some(0), Some(1)]);
    assert_eq!(spec.legend.labels, ["grp = 1", "grp = 2"]);
    assert!(spec.legend.show);
    for (k, layer) in spec.layers.iter().enumerate() {
        let g = k + 1;
        let members: Vec<&BinRow> = rows.iter().filter(|r| r.grp == g).collect();
        // Design: the control and one dummy per absorbed level (no constant).
        let mut design = vec![members.iter().map(|r| r.c).collect::<Vec<f64>>()];
        for level in 1..=4 {
            design.push(
                members
                    .iter()
                    .map(|r| f64::from(u8::from(r.fe == level)))
                    .collect(),
            );
        }
        let xs: Vec<f64> = members.iter().map(|r| r.x).collect();
        let ys: Vec<f64> = members.iter().map(|r| r.y).collect();
        let (mx, my) = (mean(&xs), mean(&ys));
        let rx: Vec<f64> = residualize(&xs, &design).iter().map(|v| v + mx).collect();
        let ry: Vec<f64> = residualize(&ys, &design).iter().map(|v| v + my).collect();
        let expected = binned_means(&rx, &ry, 5);
        assert_eq!(points(layer).len(), 5, "group {g}");
        for (a, e) in points(layer).iter().zip(&expected) {
            assert_close(a.0, e.0, 1e-9, &format!("group {g} residualized bin x"));
            assert_close(a.1, e.1, 1e-9, &format!("group {g} residualized bin y"));
        }
        let fit = &spec.metadata["fits"][k];
        assert_eq!(fit["group"], serde_json::json!(format!("grp = {g}")));
        assert_eq!(fit["N"], serde_json::json!(40));
        let slope = fit["slope"].as_f64().unwrap();

        // The fitted slope is the x coefficient of reghdfe on the same group.
        run(
            &mut s,
            &format!("quietly reghdfe yb xb cb if grp == {g}, absorb(fe)"),
        );
        assert_close(slope, coef(&s, "xb"), 1e-8, "slope vs reghdfe");
        let pairs: Vec<(f64, f64)> = rx.iter().copied().zip(ry.iter().copied()).collect();
        assert_close(slope, ols(&pairs).0, 1e-9, "slope vs residualized OLS");
        match layer {
            PlotLayer::Binscatter {
                fit_line: Some(fit_line),
                controls,
                absorb,
                ..
            } => {
                assert_eq!(controls, &["cb"]);
                assert_eq!(absorb, &["fe"]);
                let intercept = spec.metadata["fits"][k]["intercept"].as_f64().unwrap();
                for &(px, py) in fit_line {
                    assert_close(py, intercept + slope * px, 1e-10, "fit line");
                }
            }
            other => panic!("{other:?}"),
        }
    }
    assert_eq!(mark_counts(&rendered), (10, 2, 0, 0));

    // Pooled: the slope equals reghdfe on the full sample.
    run(&mut s, "binscatter yb xb, controls(cb) absorb(fe)");
    let slope = plot(&s).metadata["fits"][0]["slope"].as_f64().unwrap();
    run(&mut s, "quietly reghdfe yb xb cb, absorb(fe)");
    assert_close(slope, coef(&s, "xb"), 1e-8, "pooled slope vs reghdfe");

    // Colour follows the group: filtering group 1 out keeps group 2 on slot 1.
    run(
        &mut s,
        "binscatter yb xb if grp == 2, by(grp) nquantiles(4)",
    );
    let spec = plot(&s);
    assert_eq!(spec.layers.len(), 1);
    assert_eq!(slots(spec), [Some(1)]);
    assert!(group_body(svg(&s), "rs-marks").unwrap().contains("#C55638"));

    // Controls only (no absorb): the slope equals regress.
    run(&mut s, "binscatter yb xb, controls(cb fe)");
    let slope = plot(&s).metadata["fits"][0]["slope"].as_f64().unwrap();
    run(&mut s, "quietly regress yb xb cb fe");
    assert_close(slope, coef(&s, "xb"), 1e-9, "controls slope vs regress");
}

// =============================================================================================
// coefplot
// =============================================================================================

fn coef_entries(layer: &PlotLayer) -> &[rustata_kernel::CoefEntry] {
    match layer {
        PlotLayer::Coefplot { entries, .. } => entries,
        other => panic!("not a coefplot layer: {other:?}"),
    }
}

fn terms(layer: &PlotLayer) -> Vec<String> {
    coef_entries(layer).iter().map(|e| e.term.clone()).collect()
}

/// Every entry of `layer` matches `e(b)` / `e(V)` of the estimates in `s` with `crit`.
#[track_caller]
fn assert_entries_match_estimates(s: &StataSession, layer: &PlotLayer, crit: f64) {
    let b = s.e_returns().get_matrix("b").unwrap().clone();
    let v = s.e_returns().get_matrix("V").unwrap().clone();
    for e in coef_entries(layer) {
        let j = b
            .col_stripes
            .iter()
            .position(|(eq, t)| *t == e.term && e.equation.as_deref().is_none_or(|q| q == eq))
            .unwrap();
        let MatrixCell::Finite(est) = b.values[j] else {
            panic!("missing b")
        };
        let MatrixCell::Finite(var) = v.values[j * v.cols + j] else {
            panic!("missing V")
        };
        assert_close(e.estimate, est, 1e-14, &format!("{} estimate", e.term));
        let se = e.se.expect("a standard error from e(V)");
        assert_close(se, var.sqrt(), 1e-14, &format!("{} se", e.term));
        assert_close(e.ci_low.unwrap(), est - crit * var.sqrt(), 1e-9, "ci low");
        assert_close(e.ci_high.unwrap(), est + crit * var.sqrt(), 1e-9, "ci high");
    }
}

#[test]
fn coefplot_plots_active_estimates_with_t_intervals() {
    let (_dir, mut s) = session_with(MAIN_DATA);
    assert_eq!(rc(&mut s, "coefplot"), 301, "no active estimates");

    run(
        &mut s,
        "quietly regress y x i.g\nscalar t95 = invttail(e(df_r), 0.025)\n\
         scalar t90 = invttail(e(df_r), 0.05)",
    );
    let df_r = match s.e_returns().get_scalar("df_r") {
        Some(StataScalar::Float(v)) => *v,
        other => panic!("{other:?}"),
    };
    assert_eq!(df_r, 23.0, "27 observations, 4 coefficients");

    run(&mut s, "coefplot");
    let spec = plot(&s);
    assert_eq!(spec.kind, PlotKind::Coefplot);
    assert_eq!(spec.orientation, Orientation::Horizontal);
    let layer = &spec.layers[0];
    // The base level 1b.g is skipped; stripes keep Stata's factor notation.
    assert_eq!(terms(layer), ["x", "2.g", "3.g", "_cons"]);
    assert!(coef_entries(layer).iter().all(|e| e.equation.is_none()));
    assert_entries_match_estimates(&s, layer, scalar(&s, "t95"));
    match layer {
        PlotLayer::Coefplot { level, model, .. } => {
            assert_close(*level, 95.0, 0.0, "level");
            assert_eq!(model, ".");
        }
        other => panic!("{other:?}"),
    }
    assert_eq!(spec.metadata["models"][0]["distribution"], "t");
    // One CI line and one marker per coefficient; one term label per row.
    assert_eq!(mark_counts(svg(&s)), (4, 0, 0, 4));
    assert_eq!(texts(svg(&s), "rs-term"), ["x", "2.g", "3.g", "_cons"]);
    assert!(!spec.legend.show, "one model, no legend");
    // The category axis carries the terms; the estimate axis is numeric.
    let y_axis = spec.y_axis.as_ref().unwrap();
    let ticks: Vec<&str> = y_axis.ticks.iter().map(|t| t.label.as_str()).collect();
    assert_eq!(ticks, ["x", "2.g", "3.g", "_cons"]);

    // level(90) uses the 90% Student-t critical value on e(df_r).
    run(&mut s, "coefplot, level(90)");
    assert_entries_match_estimates(&s, &plot(&s).layers[0], scalar(&s, "t90"));

    // keep / drop with wildcards and _cons; base levels on request.
    run(&mut s, "coefplot, drop(_cons *.g)");
    assert_eq!(terms(&plot(&s).layers[0]), ["x"]);
    run(&mut s, "coefplot, keep(*.g)");
    assert_eq!(terms(&plot(&s).layers[0]), ["2.g", "3.g"]);
    // As in the live `coefplot_option_scopes`: only `baselevels` shows them, without the mark.
    run(&mut s, "coefplot, keep(1b.g 1.g x)");
    assert_eq!(terms(&plot(&s).layers[0]), ["x"]);
    run(&mut s, "coefplot, baselevels drop(_cons)");
    let layer = &plot(&s).layers[0];
    assert_eq!(terms(layer), ["x", "1.g", "2.g", "3.g"]);
    let base = &coef_entries(layer)[1];
    assert_eq!((base.estimate, base.se), (0.0, Some(0.0)));
    assert_eq!((base.ci_low, base.ci_high), (Some(0.0), Some(0.0)));
}

#[test]
fn coefplot_orientation_and_reference_lines() {
    let (_dir, mut s) = session_with(MAIN_DATA);
    run(&mut s, "quietly regress y x i.g");

    // Horizontal (default): xline is a vertical reference on the estimate axis.
    run(&mut s, "coefplot, drop(_cons) xline(0)");
    let spec = plot(&s);
    assert_eq!(spec.x_lines, [0.0]);
    let refs = group_body(svg(&s), "rs-refs").unwrap();
    let x1 = attr_values(refs, "line", "x1");
    let x2 = attr_values(refs, "line", "x2");
    let y1 = attr_values(refs, "line", "y1");
    let y2 = attr_values(refs, "line", "y2");
    assert_eq!(x1.len(), 1);
    assert_eq!(x1, x2, "vertical reference line");
    assert_ne!(y1, y2);
    // Markers sit on rows: equal x for a CI line's two ends (horizontal CIs share y).
    let marks = group_body(svg(&s), "rs-marks").unwrap();
    let ci_y1 = attr_values(marks, "line", "y1");
    let ci_y2 = attr_values(marks, "line", "y2");
    assert_eq!(ci_y1, ci_y2, "horizontal CI segments");

    // Vertical: terms along x, yline on the estimate axis; xline has no numeric axis.
    run(&mut s, "coefplot, drop(_cons) vertical yline(0) xline(1)");
    let spec = plot(&s);
    assert_eq!(spec.orientation, Orientation::Vertical);
    let x_axis = spec.x_axis.as_ref().unwrap();
    let ticks: Vec<&str> = x_axis.ticks.iter().map(|t| t.label.as_str()).collect();
    assert_eq!(ticks, ["x", "2.g", "3.g"]);
    match &spec.layers[0] {
        PlotLayer::Coefplot { horizontal, .. } => assert!(!horizontal),
        other => panic!("{other:?}"),
    }
    let refs = group_body(svg(&s), "rs-refs").unwrap();
    let y1 = attr_values(refs, "line", "y1");
    assert_eq!(y1.len(), 1, "only the yline is drawn");
    assert_eq!(
        y1,
        attr_values(refs, "line", "y2"),
        "horizontal reference line"
    );
    let marks = group_body(svg(&s), "rs-marks").unwrap();
    assert_eq!(
        attr_values(marks, "line", "x1"),
        attr_values(marks, "line", "x2"),
        "vertical CI segments"
    );
    assert_eq!(texts(svg(&s), "rs-term"), ["x", "2.g", "3.g"]);
    // `horizontal` restores the default.
    run(&mut s, "coefplot, vertical horizontal");
    assert_eq!(plot(&s).orientation, Orientation::Horizontal);
}

#[test]
fn coefplot_compares_stored_models_with_dodged_rows() {
    let (_dir, mut s) = session_with(MAIN_DATA);
    run(
        &mut s,
        "quietly regress y x i.g\nestimates store full\nscalar t_full = invttail(e(df_r), 0.025)\n\
         quietly regress y x z\nestimates store short\nscalar t_short = invttail(e(df_r), 0.025)",
    );

    run(
        &mut s,
        "coefplot (full, label(\"Full model\")) (short, label(\"Short\")), keep(x _cons)",
    );
    let spec = plot(&s);
    assert_eq!(spec.layers.len(), 2);
    assert_eq!(slots(spec), [Some(0), Some(1)]);
    let models: Vec<&str> = spec
        .layers
        .iter()
        .map(|l| match l {
            PlotLayer::Coefplot { model, .. } => model.as_str(),
            other => panic!("{other:?}"),
        })
        .collect();
    assert_eq!(models, ["full", "short"]);
    assert_eq!(label(&spec.layers[0]), Some("Full model"));
    assert_eq!(label(&spec.layers[1]), Some("Short"));
    assert!(spec.legend.show);
    assert_eq!(spec.legend.labels, ["Full model", "Short"]);
    assert_eq!(terms(&spec.layers[0]), ["x", "_cons"]);
    assert_eq!(terms(&spec.layers[1]), ["x", "_cons"]);

    // Each model's entries match its own e(b), e(V), e(df_r).
    let first = spec.layers[0].clone();
    let second = spec.layers[1].clone();
    run(&mut s, "estimates restore full");
    assert_entries_match_estimates(&s, &first, scalar(&s, "t_full"));
    run(&mut s, "estimates restore short");
    assert_entries_match_estimates(&s, &second, scalar(&s, "t_short"));

    // Dodge: K = 2 models in a 30-px band are offset by -4.5 and +4.5 px.
    let svg_text = plot(&s).svg.clone();
    let svg_text = svg_text.as_deref().unwrap();
    let layer0 = group_body(svg_text, "rs-layer rs-coef\" data-layer=\"0").unwrap();
    let layer1 = group_body(svg_text, "rs-layer rs-coef\" data-layer=\"1").unwrap();
    let cy0 = attr_values(layer0, "circle", "cy");
    let cy1 = attr_values(layer1, "circle", "cy");
    assert_eq!(cy0.len(), 2);
    for (a, b) in cy0.iter().zip(&cy1) {
        assert_close(b - a, 9.0, 1e-9, "dodge distance");
    }
    assert_eq!(texts(svg_text, "rs-legend-label"), ["Full model", "Short"]);
    assert_eq!(texts(svg_text, "rs-term"), ["x", "_cons"]);

    // Rows are the union of the models' terms in first-appearance order.
    run(&mut s, "coefplot full short, drop(_cons)");
    let spec = plot(&s);
    assert_eq!(terms(&spec.layers[0]), ["x", "2.g", "3.g"]);
    assert_eq!(terms(&spec.layers[1]), ["x", "z"]);
    assert_eq!(texts(svg(&s), "rs-term"), ["x", "2.g", "3.g", "z"]);
    // Wildcards expand stored names; unknown names are r(111).
    run(&mut s, "coefplot *, keep(x)");
    assert_eq!(plot(&s).layers.len(), 2);
    assert_eq!(rc(&mut s, "coefplot nosuch"), 111);
}

#[test]
fn coefplot_keeps_equation_stripes_and_uses_normal_intervals_without_df_r() {
    let (_dir, mut s) = session_with(
        "program define posteq, eclass\n\
         matrix b = (0.5, 1.25, -0.4)\n\
         matrix colnames b = mean:x mean:_cons lnsig:_cons\n\
         matrix V = (0.04, 0, 0 \\ 0, 0.09, 0 \\ 0, 0, 0.01)\n\
         matrix colnames V = mean:x mean:_cons lnsig:_cons\n\
         matrix rownames V = mean:x mean:_cons lnsig:_cons\n\
         ereturn post b V\n\
         end\n\
         posteq\n\
         scalar z95 = invnormal(0.975)\n",
    );
    run(&mut s, "coefplot");
    let spec = plot(&s);
    let entries = coef_entries(&spec.layers[0]);
    let stripes: Vec<(Option<&str>, &str)> = entries
        .iter()
        .map(|e| (e.equation.as_deref(), e.term.as_str()))
        .collect();
    assert_eq!(
        stripes,
        [
            (Some("mean"), "x"),
            (Some("mean"), "_cons"),
            (Some("lnsig"), "_cons")
        ]
    );
    assert_entries_match_estimates(&s, &spec.layers[0], scalar(&s, "z95"));
    assert_eq!(spec.metadata["models"][0]["distribution"], "normal");
    // Equation headers group the rows in the horizontal layout.
    assert_eq!(texts(svg(&s), "rs-equation"), ["mean", "lnsig"]);
    assert_eq!(texts(svg(&s), "rs-term"), ["x", "_cons", "_cons"]);
    // Equation-qualified keep().
    run(&mut s, "coefplot, keep(lnsig:*)");
    let entries = coef_entries(&plot(&s).layers[0]);
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0].equation.as_deref(), Some("lnsig"));
}

// =============================================================================================
// graph export / display / drop
// =============================================================================================

#[test]
fn graph_export_writes_the_deterministic_svg_of_the_latest_graph() {
    let (dir, mut s) = session_with(MAIN_DATA);
    assert_eq!(
        rc(&mut s, "graph export none.svg"),
        601,
        "no graph in memory"
    );

    run(
        &mut s,
        "twoway (scatter yneg x) (lfit yneg x), title(\"Dose response\") subtitle(\"Synthetic\") \
         xtitle(\"Dose (mg)\") ytitle(\"Centred outcome\")",
    );
    let out = run(&mut s, "graph export \"plot.svg\"");
    assert!(out.contains("file plot.svg saved as SVG format"), "{out}");
    let path = dir.path().join("plot.svg");
    let written = fs::read_to_string(&path).unwrap();
    assert_eq!(written, svg(&s), "export writes the recorded rendering");
    assert_well_formed(&written);
    assert!(written.contains("<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"720\""));
    assert!(written.contains("viewBox=\"0 0 720 450\""));
    for forbidden in ["<style", "<defs", "<clipPath", " id=\""] {
        assert!(!written.contains(forbidden), "{forbidden}");
    }

    // Exact marks: 27 non-missing points and one fitted line.
    assert_eq!(mark_counts(&written), (27, 1, 0, 0));
    // Tick labels: negative values use U+2212.
    let ticks = texts(&written, "rs-tick");
    assert!(ticks.iter().any(|t| t.starts_with('\u{2212}')), "{ticks:?}");
    assert!(!ticks.iter().any(|t| t.starts_with('-')), "{ticks:?}");
    assert!(ticks.iter().any(|t| t == "0"), "{ticks:?}");
    assert_eq!(texts(&written, "rs-xtitle"), ["Dose (mg)"]);
    assert_eq!(texts(&written, "rs-ytitle"), ["Centred outcome"]);
    assert_eq!(texts(&written, "rs-title"), ["Dose response"]);
    assert_eq!(texts(&written, "rs-subtitle"), ["Synthetic"]);
    // Palette: the scatter and its paired fit share cobalt; gridlines, spines and ink colours.
    let marks = group_body(&written, "rs-marks").unwrap();
    assert!(marks.contains("fill=\"#2953B4\""));
    assert!(marks.contains("stroke=\"#2953B4\""));
    assert!(written.contains("<g class=\"rs-grid\" stroke=\"#E4E7EB\""));
    assert!(written.contains("<g class=\"rs-axes\" stroke=\"#8B93A0\""));
    assert!(written.contains("fill=\"#14181F\" class=\"rs-title\""));
    // Resolved axes are recorded on the spec; every tick lies inside its domain.
    let spec = plot(&s);
    for axis in [spec.x_axis.as_ref().unwrap(), spec.y_axis.as_ref().unwrap()] {
        assert!(axis.ticks.len() >= 2);
        for t in &axis.ticks {
            assert!(t.value >= axis.domain[0] && t.value <= axis.domain[1]);
        }
    }
    let y_labels: Vec<&str> = spec
        .y_axis
        .as_ref()
        .unwrap()
        .ticks
        .iter()
        .map(|t| t.label.as_str())
        .collect();
    assert!(y_labels.contains(&"\u{2212}5"), "{y_labels:?}");

    // Determinism: an identical session renders byte-identical SVG.
    let (_dir2, mut s2) = session_with(MAIN_DATA);
    run(
        &mut s2,
        "twoway (scatter yneg x) (lfit yneg x), title(\"Dose response\") subtitle(\"Synthetic\") \
         xtitle(\"Dose (mg)\") ytitle(\"Centred outcome\")",
    );
    assert_eq!(svg(&s2), written);

    // An existing file needs replace (r(602) leaves it untouched); replace rewrites it.
    run(&mut s, "histogram x, bin(4)");
    assert_eq!(rc(&mut s, "graph export plot.svg"), 602);
    assert_eq!(fs::read_to_string(&path).unwrap(), written);
    run(&mut s, "graph export plot.svg, replace");
    let replaced = fs::read_to_string(&path).unwrap();
    assert!(replaced.contains("rs-histogram"));
    assert_eq!(mark_counts(&replaced), (0, 0, 4, 0));
    assert_well_formed(&replaced);

    // Formats: SVG, PDF, EPS, PS and PNG; an extensionless name without as() is
    // r(198) as in Stata.
    run(&mut s, "graph export plot.png");
    assert!(
        fs::read(dir.path().join("plot.png"))
            .unwrap()
            .starts_with(b"\x89PNG")
    );
    assert_eq!(rc(&mut s, "graph export plot"), 198);
    // Black-box Stata 19.5: explicit `as(svg)` writes the exact filename without appending `.svg`.
    run(&mut s, "graph export plot2, as(svg)");
    assert!(dir.path().join("plot2").is_file());
    assert!(!dir.path().join("plot2.svg").exists());
    // A missing directory is r(603), as in Stata.
    assert_eq!(rc(&mut s, "graph export nodir/plot.svg, replace"), 603);
}

#[test]
fn svg_marks_match_every_layer_type() {
    let (_dir, mut s) = session_with(MAIN_DATA);
    let n_y = 27usize;
    for (command, expected) in [
        ("scatter y x", (n_y, 0, 0, 0)),
        ("line y x", (0, 1, 0, 0)),
        ("connected y x", (n_y, 1, 0, 0)),
        ("twoway bar y x", (0, 0, n_y, 0)),
        ("twoway area y x", (0, 2, 0, 0)),
        ("twoway rcap lo hi x", (0, 0, 0, 3 * n_y)),
        ("twoway lfit y x", (0, 1, 0, 0)),
        ("histogram x, bin(6)", (0, 0, 6, 0)),
        ("binscatter z x, nquantiles(5)", (5, 1, 0, 0)),
        (
            "twoway (scatter y x) (lfit y x) (rcap lo hi x) (line z x)",
            (n_y, 2, 0, 3 * n_y),
        ),
    ] {
        run(&mut s, command);
        let svg = svg(&s);
        assert_eq!(mark_counts(svg), expected, "{command}");
        assert_well_formed(svg);
        // Exactly one rs-layer group per layer, numbered in order.
        let spec = plot(&s);
        for i in 0..spec.layers.len() {
            assert_eq!(
                svg.matches(&format!("data-layer=\"{i}\"")).count(),
                usize::from(matches!(spec.layers[i], PlotLayer::Connected { .. })) + 1,
                "{command} layer {i}"
            );
        }
    }
    run(&mut s, "quietly regress y x z\ncoefplot");
    assert_eq!(mark_counts(svg(&s)), (3, 0, 0, 3));
    assert_well_formed(svg(&s));
}

#[test]
fn graph_names_display_and_drop() {
    let (dir, mut s) = session_with(MAIN_DATA);
    assert_eq!(rc(&mut s, "graph display"), 111, "no graph");
    run(&mut s, "graph drop _all");

    run(&mut s, "scatter y x, name(g1)\nhistogram x, name(g2)");
    assert_eq!(rc(&mut s, "scatter y x, name(g1)"), 110, "name exists");
    run(&mut s, "scatter z x, name(g1, replace)");
    let names: Vec<Option<&str>> = s.plots().iter().map(|p| p.name.as_deref()).collect();
    assert_eq!(names.last(), Some(&Some("g1")));

    // Displaying a graph makes it current: export writes it; exporting a non-displayed named
    // graph returns r(693) until displayed (matching StataNow/SE 19.5 batch semantics).
    run(&mut s, "graph display g2\ngraph export shown.svg");
    assert_eq!(plot(&s).name.as_deref(), Some("g2"));
    let shown = fs::read_to_string(dir.path().join("shown.svg")).unwrap();
    assert!(shown.contains("rs-histogram"));
    assert_eq!(rc(&mut s, "graph export named.svg, name(g1)"), 693);
    run(&mut s, "graph display g1\ngraph export named.svg, name(g1)");
    let named = fs::read_to_string(dir.path().join("named.svg")).unwrap();
    assert!(named.contains("rs-scatter"));
    assert_eq!(rc(&mut s, "graph export other.svg, name(nosuch)"), 693);

    assert_eq!(rc(&mut s, "graph drop nosuch"), 111);
    run(&mut s, "graph drop g2");
    assert!(s.plots().iter().all(|p| p.name.as_deref() != Some("g2")));
    assert_eq!(rc(&mut s, "graph display g2"), 111);
    run(&mut s, "graph drop _all");
    assert!(s.plots().is_empty());
    // Unimplemented graph families keep the distinct diagnostic.
    assert_eq!(rc(&mut s, "graph describe"), 199);
    // `graph box` / `graph hbox` / `graph pie` are implemented.
    assert_eq!(rc(&mut s, "graph box y, over(g)"), 0);
    assert_eq!(rc(&mut s, "graph pie y, over(g)"), 0);
}

#[cfg(unix)]
#[test]
fn graph_export_is_confined_to_the_workspace_root() {
    let outer = tempdir().unwrap();
    let root = outer.path().join("root");
    let outside = outer.path().join("outside");
    fs::create_dir_all(root.join("sub")).unwrap();
    fs::create_dir_all(&outside).unwrap();
    std::os::unix::fs::symlink(&outside, root.join("link")).unwrap();
    std::os::unix::fs::symlink(outside.join("target.svg"), root.join("dest.svg")).unwrap();

    let mut s = StataSession::new(&root);
    s.set_workspace_policy(WorkspaceRootPolicy::confined(&root).unwrap());
    run(&mut s, MAIN_DATA);
    run(&mut s, "scatter y x");

    let denied = |s: &mut StataSession, code: &str| {
        let err = s.eval(code).unwrap_err();
        assert_eq!(err.rc(), WORKSPACE_DENIED_RC, "{code}: {err}");
    };
    // Lexical traversal out of the root.
    denied(&mut s, "graph export \"../escape.svg\"");
    denied(&mut s, "graph export \"../escape.svg\", replace");
    assert!(!outer.path().join("escape.svg").exists());
    // A symlinked directory and a symlinked destination file that point outside.
    denied(&mut s, "graph export \"link/plot.svg\", replace");
    denied(&mut s, "graph export \"dest.svg\", replace");
    let leaked: Vec<_> = fs::read_dir(&outside).unwrap().collect();
    assert!(leaked.is_empty(), "nothing written outside the root");
    assert_no_svg_outside(outer.path(), &root);

    // Inside the root the export succeeds.
    run(&mut s, "graph export \"sub/plot.svg\", replace");
    let inside = fs::read_to_string(root.join("sub/plot.svg")).unwrap();
    assert_well_formed(&inside);
    assert_eq!(mark_counts(&inside), (27, 0, 0, 0));
}

/// No `.svg` file exists under `outer` except beneath `root`.
fn assert_no_svg_outside(outer: &Path, root: &Path) {
    for entry in fs::read_dir(outer).unwrap() {
        let path = entry.unwrap().path();
        if path == root {
            continue;
        }
        let meta = fs::symlink_metadata(&path).unwrap();
        if meta.is_dir() {
            assert_no_svg_outside(&path, root);
        } else {
            assert!(
                path.extension().is_none_or(|e| e != "svg"),
                "file written outside the root: {}",
                path.display()
            );
        }
    }
}

// =============================================================================================
// Graphics P1 #1-#7
// =============================================================================================
//
// Expected values were established by black-box `stata-se` 19.5 runs. The sersets Stata draws
// from are pinned as the run golden `graphics_review_p1_sersets` and compared with the kernel's
// PlotSpec in `graphics_review_sersets_match_stata`; the return codes are a differential
// workflow (`graphics_review_p1_return_codes`) run against the CLI engine.

/// `(x, low, high)` triples of a range layer.
fn intervals(layer: &PlotLayer) -> &[(f64, f64, f64)] {
    match layer {
        PlotLayer::Rcap { intervals, .. }
        | PlotLayer::Rarea { intervals, .. }
        | PlotLayer::Rline { intervals, .. } => intervals,
        other => panic!("not a range layer: {other:?}"),
    }
}

fn xs_of(points: &[(f64, f64)]) -> Vec<f64> {
    points.iter().map(|p| p.0).collect()
}

/// `n` evenly spaced values from `lo` to `hi`.
fn even_grid(lo: f64, hi: f64, n: usize) -> Vec<f64> {
    (0..n)
        .map(|i| lo + (hi - lo) * i as f64 / (n - 1) as f64)
        .collect()
}

/// The `d` attribute of every `<path` inside `body`.
fn path_ds(body: &str) -> Vec<&str> {
    body.split("<path ")
        .skip(1)
        .filter_map(|tag| {
            let tag = &tag[..tag.find('>')?];
            let d = &tag[tag
                .find(" d=\"")
                .map(|p| p + 4)
                .or_else(|| tag.starts_with("d=\"").then_some(3))?..];
            Some(&d[..d.find('"')?])
        })
        .collect()
}

/// `sqrt(e(V)[term, term])` of the active estimates.
fn std_error(session: &StataSession, term: &str) -> f64 {
    let v = session.e_returns().get_matrix("V").expect("e(V)");
    let j = v
        .col_stripes
        .iter()
        .position(|(_, t)| t == term)
        .unwrap_or_else(|| panic!("no e(V) column {term}"));
    match v.values[j * v.cols + j] {
        MatrixCell::Finite(var) => var.sqrt(),
        MatrixCell::Missing(_) => panic!("missing V[{term}]"),
    }
}

/// The `lfitci` band is regress's prediction interval on the evaluation grid.
#[test]
fn lfitci_draws_the_confidence_band_of_regress() {
    let (_dir, mut s) = session_with(MAIN_DATA);
    run(
        &mut s,
        "quietly regress y x\nscalar t95 = invttail(e(df_r), 0.025)\n\
         scalar t90 = invttail(e(df_r), 0.05)\nscalar rmse = e(rmse)",
    );
    let (b, a) = (coef(&s, "x"), coef(&s, "_cons"));
    let (t95, t90, rmse) = (scalar(&s, "t95"), scalar(&s, "t90"), scalar(&s, "rmse"));
    let sample: Vec<f64> = main_rows()
        .iter()
        .filter(|r| r.y.is_some())
        .map(|r| r.x)
        .collect();
    let n = sample.len() as f64;
    let xbar = sample.iter().sum::<f64>() / n;
    let sxx: f64 = sample.iter().map(|x| (x - xbar).powi(2)).sum();
    let stdp = |x: f64| rmse * (1.0 / n + (x - xbar).powi(2) / sxx).sqrt();
    let stdf = |x: f64| (stdp(x).powi(2) + rmse * rmse).sqrt();

    // Default: stdp at 95% on 100 points spanning the sample; the band, then the fitted line.
    run(&mut s, "twoway lfitci y x");
    let spec = plot(&s);
    let grid = even_grid(1.0, 30.0, 100);
    match &spec.layers[..] {
        [
            band @ PlotLayer::Rarea { .. },
            fit @ PlotLayer::Lfit {
                slope, intercept, ..
            },
        ] => {
            assert_close(*slope, b, 1e-10, "slope vs _b[x]");
            assert_close(*intercept, a, 1e-10, "intercept vs _b[_cons]");
            assert_eq!(intervals(band).len(), 100);
            for (&(x, lo, hi), &gx) in intervals(band).iter().zip(&grid) {
                assert_close(x, gx, 1e-12, "grid x");
                assert_close(lo, a + b * x - t95 * stdp(x), 1e-9, "stdp low");
                assert_close(hi, a + b * x + t95 * stdp(x), 1e-9, "stdp high");
            }
            let line: Vec<(f64, f64)> = grid.iter().map(|&x| (x, a + b * x)).collect();
            assert_eq!(points(fit).len(), 100);
            for (p, e) in points(fit).iter().zip(&line) {
                assert_close(p.0, e.0, 1e-12, "fit x");
                assert_close(p.1, e.1, 1e-10, "fit y");
            }
            assert_eq!(label(band), Some("95% CI"));
            assert_eq!(label(fit), Some("Fitted values"));
        }
        other => panic!("lfitci layers: {other:?}"),
    }
    assert_eq!(slots(spec), [Some(0), Some(0)]);
    let fits = &spec.metadata["fits"];
    assert_eq!(fits[0]["part"], "ci");
    assert_eq!(fits[1]["part"], "fit");
    assert_eq!(fits[0]["se"], "stdp");
    assert_close(fits[0]["critical_value"].as_f64().unwrap(), t95, 1e-12, "t");
    assert_eq!(spec.y_title.as_deref(), Some("Fitted values"));
    // One translucent, unstroked ribbon under one fitted path.
    let doc = svg(&s);
    assert_eq!(mark_counts(doc), (0, 2, 0, 0));
    let ribbon = group_body(doc, "rs-layer rs-rarea\" data-layer=\"0").unwrap();
    assert!(ribbon.contains("class=\"rs-rarea-fill\""), "{ribbon}");
    assert!(ribbon.contains("fill-opacity=\"0.16\""), "{ribbon}");
    assert!(!ribbon.contains("stroke"), "{ribbon}");
    assert_well_formed(doc);

    // stdf, level(90), and range() / n() for the grid.
    run(&mut s, "twoway lfitci y x, stdf level(90) range(40 0) n(5)");
    let spec = plot(&s);
    let band = intervals(&spec.layers[0]);
    assert_eq!(band.len(), 5);
    for (&(x, lo, hi), gx) in band.iter().zip(even_grid(0.0, 40.0, 5)) {
        assert_close(x, gx, 1e-12, "range grid");
        assert_close(lo, a + b * x - t90 * stdf(x), 1e-9, "stdf low");
        assert_close(hi, a + b * x + t90 * stdf(x), 1e-9, "stdf high");
    }
    assert_eq!(label(&spec.layers[0]), Some("90% CI"));
    assert_eq!(spec.metadata["fits"][0]["se"], "stdf");
    assert_eq!(spec.metadata["fits"][0]["level"], 90.0);

    // stdr: the residual standard error sqrt(s^2 - stdp^2).
    run(&mut s, "twoway lfitci y x, stdr n(3)");
    for &(x, lo, hi) in intervals(&plot(&s).layers[0]) {
        let half = t95 * (rmse * rmse - stdp(x).powi(2)).sqrt();
        assert_close(hi - lo, 2.0 * half, 1e-9, "stdr width");
    }

    // atobs: one point per observed x, in order.
    run(&mut s, "twoway lfitci y x, atobs");
    let band_x: Vec<f64> = intervals(&plot(&s).layers[0]).iter().map(|t| t.0).collect();
    assert_eq!(band_x, sample);

    // ciplot(): the band as two lines or capped spikes; nofit keeps only the band.
    run(&mut s, "twoway lfitci y x, ciplot(rline)");
    assert!(matches!(
        plot(&s).layers[..],
        [PlotLayer::Rline { .. }, PlotLayer::Lfit { .. }]
    ));
    assert_eq!(mark_counts(svg(&s)), (0, 3, 0, 0));
    run(&mut s, "twoway lfitci y x, ciplot(rcap) n(6)");
    assert!(matches!(
        plot(&s).layers[..],
        [PlotLayer::Rcap { .. }, PlotLayer::Lfit { .. }]
    ));
    assert_eq!(mark_counts(svg(&s)), (0, 1, 0, 18));
    run(&mut s, "twoway lfitci y x, nofit");
    assert!(matches!(plot(&s).layers[..], [PlotLayer::Rarea { .. }]));
    assert_eq!(mark_counts(svg(&s)), (0, 1, 0, 0));

    // estopts(noconstant): the band of the regression through the origin, closed at x = 0.
    run(
        &mut s,
        "quietly regress y x, noconstant\nscalar t0 = invttail(e(df_r), 0.025)\n\
         scalar rmse0 = e(rmse)",
    );
    let (b0, t0, rmse0) = (coef(&s, "x"), scalar(&s, "t0"), scalar(&s, "rmse0"));
    let sxx0: f64 = sample.iter().map(|x| x * x).sum();
    run(
        &mut s,
        "twoway lfitci y x, estopts(noconstant) range(0 30) n(4)",
    );
    let band = intervals(&plot(&s).layers[0]);
    assert_eq!(band[0], (0.0, 0.0, 0.0));
    for &(x, lo, hi) in band {
        let half = t0 * rmse0 * x.abs() / sxx0.sqrt();
        assert_close(lo, b0 * x - half, 1e-9, "noconstant low");
        assert_close(hi, b0 * x + half, 1e-9, "noconstant high");
    }

    // After a scatter of the same y and x, the band and line share its colour.
    run(&mut s, "twoway (scatter y x) (lfitci y x)");
    assert_eq!(slots(plot(&s)), [Some(0), Some(0), Some(0)]);

    for (command, code) in [
        ("twoway lfitci y x, estopts(foo)", 198),
        ("twoway lfitci y x, n(0)", 198),
        ("twoway lfitci y x, range(5)", 122),
        ("twoway lfitci y", 102),
    ] {
        assert_eq!(rc(&mut s, command), code, "{command}");
    }
}

/// `rarea` / `rline` draw `(y1, y2)` over x in data order (`sort` orders on x).
#[test]
fn rarea_and_rline_draw_range_bands() {
    let (_dir, mut s) = session_with(MAIN_DATA);
    run(&mut s, "generate double rev = 31 - x");
    let rows = main_rows();
    let first: Vec<(f64, f64, f64)> = rows[..6]
        .iter()
        .map(|r| (31.0 - r.x, r.lo.unwrap(), r.hi.unwrap()))
        .collect();
    run(&mut s, "twoway rarea lo hi rev in 1/6");
    match &plot(&s).layers[..] {
        [layer @ PlotLayer::Rarea { .. }] => assert_eq!(intervals(layer), first),
        other => panic!("rarea layers: {other:?}"),
    }
    assert_eq!(mark_counts(svg(&s)), (0, 1, 0, 0));
    run(&mut s, "twoway rarea lo hi rev in 1/6, sort");
    let sorted: Vec<(f64, f64, f64)> = first.iter().rev().copied().collect();
    assert_eq!(intervals(&plot(&s).layers[0]), sorted);

    // With `cmissing(n)` a missing bound (observation 9) splits the ribbon into two closed polygons.
    run(&mut s, "twoway rarea lo hi x in 1/12, cmissing(n)");
    assert_eq!(intervals(&plot(&s).layers[0]).len(), 11);
    let doc = svg(&s);
    assert_eq!(mark_counts(doc), (0, 1, 0, 0));
    let fill = path_ds(group_body(doc, "rs-marks").unwrap());
    assert_eq!(fill.len(), 1);
    assert_eq!(
        (fill[0].matches('M').count(), fill[0].matches('Z').count()),
        (2, 2)
    );

    // rline: the two bounds as lines, broken at the same gap.
    run(&mut s, "twoway rline lo hi x in 1/12, cmissing(n)");
    assert!(matches!(plot(&s).layers[..], [PlotLayer::Rline { .. }]));
    let marks = group_body(svg(&s), "rs-marks").unwrap();
    assert_eq!(mark_counts(svg(&s)), (0, 2, 0, 0));
    for d in path_ds(marks) {
        assert_eq!(d.matches('M').count(), 2, "{d}");
    }

    // Overlays take their own colours; the legend key of a ribbon is a translucent swatch.
    run(&mut s, "twoway (rarea lo hi x) (line y x)");
    let spec = plot(&s);
    assert_eq!(slots(spec), [Some(0), Some(1)]);
    assert!(spec.legend.show);
    let legend = group_body(svg(&s), "rs-legend").unwrap();
    assert!(legend.contains("fill-opacity=\"0.16\""), "{legend}");
    assert_well_formed(svg(&s));
    assert_eq!(rc(&mut s, "twoway rline lo hi x, bogus"), 198);
}

/// `twoway function` evaluates the expression on `n()` even points over `range()`.
// Good test, 2026-12-23: returning r(132) for every unmatched bracket broke `twoway function y =
// (x`, where Stata gives r(198).
#[test]
fn twoway_function_evaluates_on_an_even_grid() {
    let (_dir, mut s) = session_with(MAIN_DATA);
    run(&mut s, "twoway function y = x^2, range(-1 2) n(5)");
    let spec = plot(&s);
    match &spec.layers[..] {
        [layer @ PlotLayer::Line { .. }] => assert_points(
            points(layer),
            &[
                (-1.0, 1.0),
                (-0.25, 0.0625),
                (0.5, 0.25),
                (1.25, 1.5625),
                (2.0, 4.0),
            ],
            "y = x^2",
        ),
        other => panic!("function layers: {other:?}"),
    }
    assert_eq!(spec.x_title.as_deref(), Some("x"));
    assert_eq!(spec.y_title.as_deref(), Some("y"));
    assert_eq!(spec.metadata["series"][0]["type"], "function");
    assert_eq!(mark_counts(svg(&s)), (0, 1, 0, 0));
    assert_well_formed(svg(&s));

    // Defaults: 300 points on [0, 1] -- the variable x of the dataset is not consulted.
    run(&mut s, "twoway function y = 2*x + 1");
    let pts = points(&plot(&s).layers[0]);
    assert_eq!(pts.len(), 300);
    for (i, &(x, y)) in pts.iter().enumerate() {
        assert_close(x, i as f64 / 299.0, 1e-12, "default grid");
        assert_close(y, 2.0 * x + 1.0, 1e-12, "2x + 1");
    }

    // A bare expression with a reversed range; range(varname); n(1).
    run(&mut s, "twoway function x^2+1, range(4 0) n(3)");
    assert_points(
        points(&plot(&s).layers[0]),
        &[(0.0, 1.0), (2.0, 5.0), (4.0, 17.0)],
        "bare expression",
    );
    run(&mut s, "twoway function y = sqrt(x), range(x) n(4)");
    let expected: Vec<(f64, f64)> = even_grid(1.0, 30.0, 4)
        .into_iter()
        .map(|x| (x, x.sqrt()))
        .collect();
    assert_points(points(&plot(&s).layers[0]), &expected, "range(x)");
    run(&mut s, "twoway function y = 3, range(2 5) n(1)");
    assert_points(points(&plot(&s).layers[0]), &[(2.0, 3.0)], "n(1)");

    // With `cmissing(n)` a missing value (1/0) breaks the curve.
    run(
        &mut s,
        "twoway function y = 1/x, range(-1 1) n(3) cmissing(n)",
    );
    assert_points(
        points(&plot(&s).layers[0]),
        &[(-1.0, -1.0), (1.0, 1.0)],
        "1/x",
    );
    assert_eq!(
        plot(&s).metadata["subpath_starts"],
        serde_json::json!({"0": [1]})
    );
    let d = path_ds(group_body(svg(&s), "rs-marks").unwrap());
    assert_eq!(d[0].matches('M').count(), 2, "{}", d[0]);

    // Overlaid on data, a function keeps its own range and colour.
    run(
        &mut s,
        "twoway (scatter y x) (function y = 0.5*x, range(0 30))",
    );
    let spec = plot(&s);
    assert_eq!(slots(spec), [Some(0), Some(1)]);
    assert_eq!(points(&spec.layers[1]).len(), 300);
    assert_close(points(&spec.layers[1])[299].1, 15.0, 1e-12, "f(30)");

    for (command, code) in [
        ("twoway function", 100),
        ("twoway function y = x, n(0)", 198),
        ("twoway function y = x, n(2.5)", 198),
        ("twoway function y = x, range(1)", 122),
        ("twoway function y = nosuch", 111),
        ("twoway function y = x, bogus", 198),
        ("twoway function = x", 198),
        ("twoway function y =", 111),
        ("twoway function y = x +", 111),
        ("twoway function y = (x", 198),
    ] {
        assert_eq!(rc(&mut s, command), code, "{command}");
    }
}

/// `histogram, discrete` centres a bar of the minimum gap's width (or `width()`) on
/// each occupied value: start = min - w/2, bar = floor((v - start) / w).
#[test]
fn histogram_discrete_centres_bars_on_values() {
    // Review repro: -0.10, -0.08, -0.01 are three bars of one observation each.
    let (_dir, mut s) = session_with(
        "set obs 3\ngenerate double v = -0.10 in 1\nreplace v = -0.08 in 2\n\
         replace v = -0.01 in 3\n",
    );
    run(&mut s, "histogram v, discrete frequency");
    // The gap is that of the float-rounded values (0.020000003278...), and
    // the width and start are kept to 13 decimals as Stata 19.5 does.
    let w = 0.020_000_003_278_3;
    let start = -0.110_000_001_639_1;
    let edges: Vec<(f64, f64)> = [0.0, 1.0, 4.0]
        .iter()
        .map(|j| (start + j * w, start + (j + 1.0) * w))
        .collect();
    let spec = plot(&s);
    assert_bins(spec, &edges, &[1, 1, 1], 3.0);
    let centres: Vec<f64> = bins(&spec.layers[0])
        .0
        .iter()
        .map(|b| (b.start + b.end) / 2.0)
        .collect();
    for (c, e) in centres.iter().zip([-0.10, -0.08, -0.02]) {
        assert_close(*c, e, 1e-7, "centre");
    }
    assert_eq!(spec.metadata["discrete"], serde_json::json!(true));
    assert_eq!(mark_counts(svg(&s)), (0, 0, 3, 0));

    // Review repro: 0..5 with width(2) is three bars of 1, 2 and 3 observations.
    let (_dir, mut s) = session_with("set obs 6\ngenerate double v = _n - 1\n");
    run(&mut s, "histogram v, discrete width(2)");
    let spec = plot(&s);
    assert_bins(spec, &[(-1., 1.), (1., 3.), (3., 5.)], &[1, 2, 3], 6.0);
    assert_eq!(bins(&spec.layers[0]).1, HistogramScale::Density);
    let densities: Vec<f64> = bins(&spec.layers[0]).0.iter().map(|b| b.density).collect();
    assert_eq!(densities, [1.0 / 12.0, 2.0 / 12.0, 3.0 / 12.0]);
    run(&mut s, "histogram v, discrete width(3) frequency");
    assert_bins(
        plot(&s),
        &[(-1.5, 1.5), (1.5, 4.5), (4.5, 7.5)],
        &[2, 3, 1],
        6.0,
    );
    // start() at or below the minimum is ignored; above it (and bin()) is r(198).
    run(&mut s, "histogram v, discrete width(2) start(-10)");
    assert_bins(plot(&s), &[(-1., 1.), (1., 3.), (3., 5.)], &[1, 2, 3], 6.0);
    assert_eq!(rc(&mut s, "histogram v, discrete start(1)"), 198);
    assert_eq!(rc(&mut s, "histogram v, discrete bin(3)"), 198);

    // Only occupied bars are drawn; the minimum gap need not divide the others.
    for (data, option, expected, counts) in [
        (
            "set obs 3\ngenerate double v = 5 * (_n - 1)\n",
            "width(2)",
            vec![(-1., 1.), (5., 7.), (9., 11.)],
            vec![1, 1, 1],
        ),
        (
            "set obs 5\ngenerate double v = 1 in 1\nreplace v = 1.5 in 2\n\
             replace v = 2.5 in 3\nreplace v = 4 in 4/5\n",
            "width(1)",
            vec![(0.5, 1.5), (1.5, 2.5), (2.5, 3.5), (3.5, 4.5)],
            vec![1, 1, 1, 2],
        ),
    ] {
        let (_dir, mut s) = session_with(data);
        run(&mut s, &format!("histogram v, discrete {option} frequency"));
        let total = counts.iter().sum::<u64>() as f64;
        assert_bins(plot(&s), &expected, &counts, total);
    }
    let (_dir, mut s) = session_with(
        "set obs 3\ngenerate double v = 0 in 1\nreplace v = 0.3 in 2\nreplace v = 1 in 3\n",
    );
    run(&mut s, "histogram v, discrete");
    let centres: Vec<f64> = bins(&plot(&s).layers[0])
        .0
        .iter()
        .map(|b| (b.start + b.end) / 2.0)
        .collect();
    assert_eq!(centres.len(), 3);
    // The bar width is the gap of the float-rounded values, 0.3000000119209.
    for (c, e) in centres.iter().zip([0.0, 0.3, 0.9]) {
        assert_close(*c, e, 1e-7, "thirds centre");
    }
}

/// Absorbing two connected effects converges; a fully absorbed x has no slope.
#[test]
fn binscatter_absorbs_connected_two_way_effects_to_convergence() {
    // Review repro: a = ceil(_n/2), b = floor(_n/2) chain the 400 rows into one component;
    // x = b and y = 2b lie in the span of the absorbed effects, so nothing is left to bin.
    let (_dir, mut s) = session_with(
        "set obs 400\ngenerate a = ceil(_n/2)\ngenerate b = floor(_n/2)\n\
         generate double x = b\ngenerate double y = 2*b\n",
    );
    run(
        &mut s,
        "binscatter y x, absorb(a b) noaddmean nquantiles(2)",
    );
    let spec = plot(&s);
    match &spec.layers[..] {
        [layer @ PlotLayer::Binscatter { fit_line, .. }] => {
            assert!(fit_line.is_none(), "no fitted line once x is absorbed");
            assert!(!points(layer).is_empty());
            for &(bx, by) in points(layer) {
                assert!(bx.abs() < 1e-9 && by.abs() < 1e-9, "bin ({bx}, {by})");
            }
        }
        other => panic!("binscatter layers: {other:?}"),
    }
    let fit = &spec.metadata["fits"][0];
    assert_eq!(fit["x_collinear"], serde_json::json!(true));
    assert!(
        fit["slope"].is_null() && fit["intercept"].is_null(),
        "{fit}"
    );
    assert_eq!(
        mark_counts(svg(&s)),
        (points(&spec.layers[0]).len(), 0, 0, 0)
    );

    // A slower-mixing chain (blocks of 4) leaves variation: the slope is OLS on the dummies.
    run(
        &mut s,
        "generate c = ceil(_n/4)\ngenerate d = floor((_n + 1)/4)\n\
         generate double x2 = mod(_n * 7, 11) + d\n\
         generate double y2 = 3 * x2 - 2 * d + mod(_n * 5, 13)",
    );
    run(&mut s, "binscatter y2 x2, absorb(c d) nquantiles(4)");
    let fit = plot(&s).metadata["fits"][0].clone();
    assert_eq!(fit["x_collinear"], serde_json::json!(false));
    run(&mut s, "quietly regress y2 x2 i.c i.d");
    assert_close(
        fit["slope"].as_f64().unwrap(),
        coef(&s, "x2"),
        1e-8,
        "slope vs regress on the dummies",
    );
}

/// `lfit` honours `estopts(noconstant)`, `range()` and `n()`, and rejects the rest.
#[test]
fn lfit_honours_estopts_and_range() {
    // Review repro: y = _n, x = 4 - _n through the origin has slope 5/7, intercept 0.
    let (_dir, mut s) =
        session_with("set obs 3\ngenerate double y = _n\ngenerate double x = 4 - _n\n");
    for option in [
        "estopts(noconstant)",
        "estopts(noc)",
        "estopts(nocons level(90))",
    ] {
        run(&mut s, &format!("twoway lfit y x, {option}"));
        match &plot(&s).layers[..] {
            [
                layer @ PlotLayer::Lfit {
                    slope, intercept, ..
                },
            ] => {
                assert_close(*slope, 5.0 / 7.0, 1e-14, option);
                assert_eq!(*intercept, 0.0, "{option}");
                // Stata's default grid: min, midpoint and max of x.
                assert_points(
                    points(layer),
                    &[(1.0, 5.0 / 7.0), (2.0, 10.0 / 7.0), (3.0, 15.0 / 7.0)],
                    option,
                );
            }
            other => panic!("{option}: {other:?}"),
        }
        assert_eq!(plot(&s).metadata["fits"][0]["noconstant"], true);
    }

    // range(a b) in either order; n() sets the number of evaluation points.
    run(&mut s, "twoway lfit y x, range(1 5)");
    assert_points(
        points(&plot(&s).layers[0]),
        &[(1.0, 3.0), (3.0, 1.0), (5.0, -1.0)],
        "range",
    );
    run(&mut s, "twoway lfit y x, range(5 1) n(3)");
    assert_points(
        points(&plot(&s).layers[0]),
        &[(1.0, 3.0), (3.0, 1.0), (5.0, -1.0)],
        "range + n",
    );
    run(&mut s, "twoway lfit y x, estopts(noconstant) range(0 7)");
    assert_points(
        points(&plot(&s).layers[0]),
        &[(0.0, 0.0), (3.5, 2.5), (7.0, 5.0)],
        "noconstant over a range",
    );
    // Variance and display options leave the line unchanged.
    run(&mut s, "twoway lfit y x, estopts(vce(robust) noheader)");
    assert_close(
        plot(&s).metadata["fits"][0]["slope"].as_f64().unwrap(),
        -1.0,
        1e-14,
        "robust slope",
    );

    // On MAIN_DATA the slope through the origin is regress, noconstant.
    let (_dir, mut s) = session_with(MAIN_DATA);
    run(&mut s, "quietly regress y x, noconstant");
    let b0 = coef(&s, "x");
    run(&mut s, "twoway lfit y x, estopts(noconstant)");
    assert_close(
        plot(&s).metadata["fits"][0]["slope"].as_f64().unwrap(),
        b0,
        1e-12,
        "noconstant slope vs regress",
    );

    for (command, code) in [
        // Options Stata accepts but Rustata does not implement yet: r(199), not ignored.
        ("twoway lfit y x, predopts(stdp)", 199),
        ("twoway lfit y x, estopts(hascons)", 199),
        ("twoway contourline y g x, interp(none) ccuts(5)", 199),
        ("generate double tiny = x / 1e9", 0),
        ("twoway contour y tiny g, ccuts(5)", 199),
    ] {
        assert_eq!(rc(&mut s, command), code, "{command}");
    }
}

/// coefplot without usable variances draws points only; `eform` exponentiates.
#[test]
fn coefplot_without_variances_and_with_eform() {
    let (_dir, mut s) = session_with(
        "program define postb, eclass\nmatrix b = (0.5, -1.25, 2)\n\
         matrix colnames b = x z _cons\nereturn post b\nend\n\
         program define postbad, eclass\nmatrix b = (0.5, -1.25, 2)\n\
         matrix colnames b = x z _cons\nmatrix V = (0.04, 0, 0 \\ 0, -0.09, 0 \\ 0, 0, 0.01)\n\
         matrix colnames V = x z _cons\nmatrix rownames V = x z _cons\nereturn post b V\nend\n",
    );
    run(&mut s, "postb\ncoefplot");
    let entries = coef_entries(&plot(&s).layers[0]).to_vec();
    assert_eq!(entries.len(), 3);
    for e in &entries {
        assert_eq!(
            (e.se, e.ci_low, e.ci_high),
            (None, None, None),
            "{}",
            e.term
        );
        let wire = serde_json::to_value(e).unwrap();
        assert!(wire["se"].is_null() && wire["ci_low"].is_null(), "{wire}");
    }
    assert_eq!(
        mark_counts(svg(&s)),
        (3, 0, 0, 0),
        "markers, no interval lines"
    );
    assert_well_formed(svg(&s));

    // A negative variance is unusable for that coefficient only.
    run(&mut s, "postbad\nscalar z95 = invnormal(0.975)\ncoefplot");
    let z95 = scalar(&s, "z95");
    let entries = coef_entries(&plot(&s).layers[0]).to_vec();
    assert_eq!((entries[1].se, entries[1].ci_low), (None, None));
    assert_close(entries[0].se.unwrap(), 0.2, 1e-14, "se of x");
    assert_close(entries[0].ci_low.unwrap(), 0.5 - z95 * 0.2, 1e-12, "x low");
    assert_eq!(mark_counts(svg(&s)), (3, 0, 0, 2));

    // eform: exp(b), exp() of the interval bounds, and the delta-method se exp(b) * se.
    let (_dir, mut s) = session_with(MAIN_DATA);
    run(
        &mut s,
        "quietly regress y x i.g\nscalar t95 = invttail(e(df_r), 0.025)",
    );
    let t95 = scalar(&s, "t95");
    run(&mut s, "coefplot, eform drop(_cons)");
    let spec = plot(&s).clone();
    assert_eq!(spec.metadata["eform"], serde_json::json!([]));
    for e in coef_entries(&spec.layers[0]) {
        let (b, se) = (coef(&s, &e.term), std_error(&s, &e.term));
        assert_close(e.estimate, b.exp(), 1e-12, &format!("{} exp(b)", e.term));
        assert_close(e.se.unwrap(), b.exp() * se, 1e-12, "delta-method se");
        assert_close(e.ci_low.unwrap(), (b - t95 * se).exp(), 1e-9, "exp(low)");
        assert_close(e.ci_high.unwrap(), (b + t95 * se).exp(), 1e-9, "exp(high)");
    }
    // eform(patterns) transforms only the matching coefficients.
    run(&mut s, "coefplot, eform(*.g) drop(_cons)");
    let entries = coef_entries(&plot(&s).layers[0]).to_vec();
    assert_close(entries[0].estimate, coef(&s, "x"), 1e-14, "x untouched");
    assert_close(entries[1].estimate, coef(&s, "2.g").exp(), 1e-12, "2.g");
    assert_eq!(rc(&mut s, "coefplot, eform noeform"), 198);
    run(&mut s, "coefplot, noeform");
    assert!(!plot(&s).metadata.contains_key("eform"));
    assert_close(
        coef_entries(&plot(&s).layers[0])[0].estimate,
        coef(&s, "x"),
        1e-14,
        "noeform",
    );

    // Value-transforming options (`transform`, `rescale`, `citype`) now compute Stata-exact
    // transformed estimates and confidence intervals.
    run(&mut s, "coefplot, transform(* = exp(@)) drop(_cons)");
    let entries = coef_entries(&plot(&s).layers[0]).to_vec();
    assert_close(
        entries[0].estimate,
        coef(&s, "x").exp(),
        1e-12,
        "transform exp(x)",
    );
    run(&mut s, "coefplot, rescale(10) drop(_cons)");
    let entries = coef_entries(&plot(&s).layers[0]).to_vec();
    assert_close(
        entries[0].estimate,
        coef(&s, "x") * 10.0,
        1e-12,
        "rescale 10*x",
    );
    run(&mut s, "coefplot (., transform(* = 2*@)), drop(_cons)");
    let entries = coef_entries(&plot(&s).layers[0]).to_vec();
    assert_close(
        entries[0].estimate,
        coef(&s, "x") * 2.0,
        1e-12,
        "model transform 2*x",
    );
    assert_eq!(rc(&mut s, "coefplot, citype(logit)"), 0);
    assert_eq!(rc(&mut s, "coefplot, citype(bogus)"), 198);
}

/// `sort(...)` fixture: distinct `(group, x)` pairs, a sysmiss and an extended-missing group.
const SORT_DATA: &str = "\
set obs 7
generate double y = 10 * _n
generate double x = 3 in 1
replace x = 2 in 2
replace x = 1 in 3
replace x = 0 in 4
replace x = 5 in 5
replace x = 4 in 6
replace x = 6 in 7
generate double group = 2 in 1
replace group = 1 in 2
replace group = 2 in 3
replace group = .b in 4
replace group = 1 in 5
replace group = 1 in 6
generate str1 s = \"b\"
replace s = \"a\" in 4/7
";

/// `sort(varlist)` orders lexicographically (missing last, `.` before `.b`).
#[test]
fn sort_option_orders_on_several_keys() {
    // Review repro: a constant first key leaves x to order the line.
    let (_dir, mut s) = session_with(
        "set obs 3\ngenerate double y = _n\ngenerate double x = 4 - _n\n\
         generate double group = 1\n",
    );
    run(&mut s, "twoway line y x, sort(group x)");
    assert_eq!(xs_of(points(&plot(&s).layers[0])), [1.0, 2.0, 3.0]);
    // Anything but plain variable names is a clean r(198).
    for bad in [
        "sort(x-group)",
        "sort(group-x)",
        "sort(y-x)",
        "sort(nosuch)",
        "sort(x+1)",
        "sort(gro*)",
    ] {
        assert_eq!(rc(&mut s, &format!("twoway line y x, {bad}")), 198, "{bad}");
    }

    let (_dir, mut s) = session_with(SORT_DATA);
    let by_group = [
        (2., 20.),
        (4., 60.),
        (5., 50.),
        (1., 30.),
        (3., 10.),
        (6., 70.),
        (0., 40.),
    ];
    let by_x = [
        (0., 40.),
        (1., 30.),
        (2., 20.),
        (3., 10.),
        (4., 60.),
        (5., 50.),
        (6., 70.),
    ];
    let data_order = [
        (3., 10.),
        (2., 20.),
        (1., 30.),
        (0., 40.),
        (5., 50.),
        (4., 60.),
        (6., 70.),
    ];
    let by_string = [
        (0., 40.),
        (5., 50.),
        (4., 60.),
        (6., 70.),
        (3., 10.),
        (2., 20.),
        (1., 30.),
    ];
    for (command, expected) in [
        ("line y x, sort(group x)", &by_group),
        ("line y x, sort(gr x)", &by_group),
        ("line y x, sort(x) sort(group x)", &by_group),
        ("connected y x, sort(group x)", &by_group),
        ("twoway area y x, sort(group x)", &by_group),
        ("line y x, sort", &by_x),
        ("line y x, sort(x x)", &by_x),
        ("line y x, sort()", &data_order),
        ("line y x", &data_order),
        ("line y x, sort(s y)", &by_string),
    ] {
        run(&mut s, command);
        assert_points(points(&plot(&s).layers[0]), expected, command);
    }
    run(&mut s, "twoway rarea y y x, sort(group x)");
    let xs: Vec<f64> = intervals(&plot(&s).layers[0]).iter().map(|t| t.0).collect();
    assert_eq!(xs, by_group.map(|p| p.0));
}

/// Repeated operands are kept; empty expansions are clean errors; nothing panics.
#[test]
fn repeated_operands_and_empty_varlists() {
    let (_dir, mut s) = session_with(MAIN_DATA);
    let diagonal: Vec<(f64, f64)> = (1..=30).map(|n| (f64::from(n), f64::from(n))).collect();
    for command in ["scatter x x", "line x x", "twoway connected x x"] {
        run(&mut s, command);
        let spec = plot(&s);
        assert_eq!(spec.layers.len(), 1, "{command}");
        assert_points(points(&spec.layers[0]), &diagonal, command);
    }
    run(&mut s, "scatter y y x");
    let spec = plot(&s);
    assert_eq!(spec.layers.len(), 2);
    assert_eq!(points(&spec.layers[0]), points(&spec.layers[1]));
    assert_eq!(slots(spec), [Some(0), Some(1)]);
    run(&mut s, "twoway rarea x x x");
    let expected: Vec<(f64, f64, f64)> = diagonal.iter().map(|p| (p.0, p.0, p.0)).collect();
    assert_eq!(intervals(&plot(&s).layers[0]), expected);

    // Malformed input never panics: every one of these returns an error code.
    for command in [
        "twoway line y x, sort(",
        "twoway line y x, sort(x-",
        "twoway function y =",
        "twoway function y = x, range(a b)",
        "twoway function y = x, n(1e9)",
        "twoway lfitci y x, level()",
        "twoway lfitci y x, range()",
        "twoway lfit y x, estopts(",
        "histogram x, discrete width(0)",
        "histogram x, discrete width(-1)",
        "coefplot, eform(",
        "twoway rarea lo hi x, sort(lo-)",
    ] {
        assert_ne!(rc(&mut s, command), 0, "{command}");
    }
}

// ---------------------------------------------------------------------------------------------
// Live Stata parity
// ---------------------------------------------------------------------------------------------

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

/// What a Stata serset holds, by plot type.
#[derive(Debug, Clone, Copy)]
enum Serset {
    /// `(height, 0, centre)`; a trailing row with a missing height records the start.
    Histogram,
    /// `(yhat, x)` on lfit's evaluation grid.
    Lfit,
    /// `(yhat, low, high, x)` on lfitci's evaluation grid.
    Lfitci,
    /// `(y1, y2, x)` in drawing order.
    Range,
    /// `(y, x)` in drawing order.
    Path,
}

const FIT6: &str = "set obs 6\ngenerate double x = _n\ngenerate double y = x\n\
replace y = 3 in 2\nreplace y = 2 in 3\nreplace y = 5 in 4\nreplace y = 4 in 5\n\
generate double xr = 7 - x\ngenerate double lo = y - 1\ngenerate double hi = y + x / 2\n\
replace hi = . in 3";
const FIT3: &str = "set obs 3\ngenerate double y = _n\ngenerate double x = 4 - _n";
const HIST_REPRO: &str =
    "set obs 3\ngenerate double v = -0.10 in 1\nreplace v = -0.08 in 2\nreplace v = -0.01 in 3";
const HIST_SEQ: &str = "set obs 6\ngenerate double v = _n - 1";
const HIST_GAPS: &str = "set obs 5\ngenerate double v = 1 in 1\nreplace v = 1.5 in 2\n\
replace v = 2.5 in 3\nreplace v = 4 in 4/5";
const HIST_THIRDS: &str =
    "set obs 3\ngenerate double v = 0 in 1\nreplace v = 0.3 in 2\nreplace v = 1 in 3";
const HIST_SPARSE: &str = "set obs 3\ngenerate double v = 5 * (_n - 1)";

/// `(tag, data, command, serset)`: each graph is drawn on fresh data in both engines.
const SERSET_CASES: &[(&str, &str, &str, Serset)] = &[
    (
        "ci1",
        FIT6,
        "twoway lfitci y x, range(0 7) n(4)",
        Serset::Lfitci,
    ),
    (
        "ci2",
        FIT6,
        "twoway lfitci y x, range(0 7) n(4) stdf",
        Serset::Lfitci,
    ),
    (
        "ci3",
        FIT6,
        "twoway lfitci y x, range(0 7) n(4) stdr",
        Serset::Lfitci,
    ),
    (
        "ci4",
        FIT6,
        "twoway lfitci y x, range(0 7) n(4) level(90) estopts(noconstant)",
        Serset::Lfitci,
    ),
    ("ci5", FIT6, "twoway lfitci y x", Serset::Lfitci),
    ("ci6", FIT6, "twoway lfitci y x, atobs", Serset::Lfitci),
    (
        "ci7",
        FIT6,
        "twoway lfitci y x, ciplot(rline) n(5)",
        Serset::Lfitci,
    ),
    (
        "ci8",
        FIT3,
        "twoway lfitci y x, estopts(noconstant) n(3)",
        Serset::Lfitci,
    ),
    ("lf1", FIT6, "twoway lfit y x, range(1 5)", Serset::Lfit),
    ("lf2", FIT6, "twoway lfit y x, n(5)", Serset::Lfit),
    (
        "lf3",
        FIT3,
        "twoway lfit y x, estopts(noconstant)",
        Serset::Lfit,
    ),
    (
        "lf4",
        FIT3,
        "twoway lfit y x, estopts(noc) range(1 5)",
        Serset::Lfit,
    ),
    (
        "fn1",
        FIT6,
        "twoway function y = x^2, range(-1 2) n(5)",
        Serset::Path,
    ),
    (
        "fn2",
        FIT6,
        "twoway function x^2+1, range(0 4) n(3)",
        Serset::Path,
    ),
    (
        "fn3",
        FIT6,
        "twoway function y = 1/x, range(0 1) n(3)",
        Serset::Path,
    ),
    ("fn4", FIT6, "twoway function y = sqrt(x)", Serset::Path),
    (
        "fn5",
        FIT6,
        "twoway function y = sin(x), range(x) n(7)",
        Serset::Path,
    ),
    (
        "fn6",
        FIT6,
        "twoway function y = x, range(2 -1) n(4)",
        Serset::Path,
    ),
    ("ra1", FIT6, "twoway rarea lo hi xr", Serset::Range),
    ("ra2", FIT6, "twoway rarea lo hi xr, sort", Serset::Range),
    ("ra3", FIT6, "twoway rline lo hi xr, sort", Serset::Range),
    ("ra4", FIT6, "twoway rarea x x x", Serset::Range),
    (
        "so1",
        SORT_DATA,
        "twoway line y x, sort(group x)",
        Serset::Path,
    ),
    (
        "so2",
        SORT_DATA,
        "twoway line y x, sort(gr x)",
        Serset::Path,
    ),
    ("so3", SORT_DATA, "twoway line y x, sort", Serset::Path),
    ("so4", SORT_DATA, "twoway line y x, sort()", Serset::Path),
    (
        "so5",
        SORT_DATA,
        "twoway connected y x, sort(s y)",
        Serset::Path,
    ),
    ("rp1", FIT6, "twoway scatter x x", Serset::Path),
    (
        "hi1",
        HIST_REPRO,
        "histogram v, discrete frequency",
        Serset::Histogram,
    ),
    (
        "hi2",
        HIST_SEQ,
        "histogram v, discrete width(2)",
        Serset::Histogram,
    ),
    (
        "hi3",
        HIST_SEQ,
        "histogram v, discrete width(2) frequency",
        Serset::Histogram,
    ),
    (
        "hi4",
        HIST_SEQ,
        "histogram v, discrete width(3) frequency",
        Serset::Histogram,
    ),
    (
        "hi5",
        HIST_GAPS,
        "histogram v, discrete width(1) frequency",
        Serset::Histogram,
    ),
    (
        "hi6",
        HIST_THIRDS,
        "histogram v, discrete fraction",
        Serset::Histogram,
    ),
    (
        "hi7",
        HIST_SPARSE,
        "histogram v, discrete width(2) percent",
        Serset::Histogram,
    ),
];

/// Saves serset 0 of the latest graph as matrix `<tag>_s0`.
const SERSET_PRELUDE: &str = r"capture program drop dumpss
program define dumpss
  args tag
  capture serset set 0
  if _rc == 0 {
    preserve
    serset use, clear
    mkmat _all, matrix(`tag'_s0)
    restore
  }
end
capture program drop fresh
program define fresh
  capture graph drop _all
  capture serset clear
  capture serset reset_id
end
";

fn serset_case() -> DiffCase {
    let mut script = String::from(SERSET_PRELUDE);
    for (tag, data, command, _) in SERSET_CASES {
        script.push_str(&format!(
            "clear\n{data}\nfresh\ncapture {command}\nscalar {tag}_rc = _rc\ndumpss {tag}\n"
        ));
    }
    script.push_str("* @OBSERVE\n");
    DiffCase::workflow("graphics_review_p1_sersets", script)
        .optional_scalars(
            SERSET_CASES
                .iter()
                .map(|c| scalar_key::scalar(&format!("{}_rc", c.0))),
        )
        .optional_matrices(SERSET_CASES.iter().map(|c| format!("{}_s0", c.0)))
}

/// Rows of `m` without a missing cell.
fn complete_rows(m: &StripedMatrix) -> Vec<Vec<f64>> {
    (0..m.rows)
        .filter_map(|r| {
            (0..m.cols)
                .map(|c| match m.values[r * m.cols + c] {
                    NumericCell::Finite(v) => Some(v),
                    NumericCell::Missing(_) => None,
                })
                .collect()
        })
        .collect()
}

/// The kernel's PlotSpec draws what Stata's serset holds (sersets store floats: 1e-6).
fn assert_serset_matches(tag: &str, kind: Serset, serset: &StripedMatrix, spec: &PlotSpec) {
    let rows = complete_rows(serset);
    let near = |kernel: f64, stata: f64, what: &str| {
        assert!(
            close(kernel, stata, 1e-6),
            "{tag} {what}: kernel {kernel} vs Stata {stata}"
        );
    };
    assert!(!rows.is_empty(), "{tag}: empty serset");
    match kind {
        Serset::Histogram => {
            // Stata's serset holds the occupied bars only.
            let (bins, scale) = bins(&spec.layers[0]);
            let bins: Vec<&HistogramBin> = bins.iter().filter(|b| b.count > 0).collect();
            assert_eq!(bins.len(), rows.len(), "{tag}: bars");
            for (bin, row) in bins.iter().zip(&rows) {
                let height = match scale {
                    HistogramScale::Density => bin.density,
                    HistogramScale::Fraction => bin.fraction,
                    HistogramScale::Frequency => bin.count as f64,
                    HistogramScale::Percent => 100.0 * bin.fraction,
                };
                near(height, row[0], "height");
                near((bin.start + bin.end) / 2.0, row[2], "centre");
            }
        }
        Serset::Lfit => {
            let [
                PlotLayer::Lfit {
                    points,
                    slope,
                    intercept,
                    ..
                },
            ] = &spec.layers[..]
            else {
                panic!("{tag}: {:?}", spec.layers)
            };
            // Every point of Stata's grid lies on the kernel's line, and the grids agree.
            for row in &rows {
                near(intercept + slope * row[1], row[0], "yhat");
            }
            assert_eq!(points.len(), rows.len(), "{tag}: grid points");
            for (p, row) in points.iter().zip(&rows) {
                near(p.0, row[1], "x");
                near(p.1, row[0], "yhat");
            }
        }
        Serset::Lfitci => {
            let [band, PlotLayer::Lfit { points: fit, .. }] = &spec.layers[..] else {
                panic!("{tag}: {:?}", spec.layers)
            };
            let band = intervals(band);
            assert_eq!((band.len(), fit.len()), (rows.len(), rows.len()), "{tag}");
            for ((&(x, lo, hi), &(fx, yhat)), row) in band.iter().zip(fit).zip(&rows) {
                near(x, row[3], "x");
                near(fx, row[3], "fit x");
                near(yhat, row[0], "yhat");
                near(lo, row[1], "low");
                near(hi, row[2], "high");
            }
        }
        Serset::Range => {
            let band = intervals(&spec.layers[0]);
            assert_eq!(band.len(), rows.len(), "{tag}");
            for (&(x, y1, y2), row) in band.iter().zip(&rows) {
                near(y1, row[0], "y1");
                near(y2, row[1], "y2");
                near(x, row[2], "x");
            }
        }
        Serset::Path => {
            let pts = points(&spec.layers[0]);
            assert_eq!(pts.len(), rows.len(), "{tag}");
            for (&(x, y), row) in pts.iter().zip(&rows) {
                near(y, row[0], "y");
                near(x, row[1], "x");
            }
        }
    }
}

/// Against the plotted data of Stata 19.5 (serset contents).
#[test]
fn graphics_review_sersets_match_stata() {
    let stata = stata_reference(&serset_case());
    for &(tag, data, command, kind) in SERSET_CASES {
        let key = scalar_key::scalar(&format!("{tag}_rc"));
        assert!(
            matches!(stata.scalars.get(&key), Some(ScalarValue::Float(v)) if *v == 0.0),
            "{tag}: Stata {:?}",
            stata.scalars.get(&key)
        );
        let serset = stata
            .matrices
            .get(&format!("{tag}_s0"))
            .unwrap_or_else(|| panic!("{tag}: no serset"));
        let (_dir, mut s) = session_with(data);
        run(&mut s, command);
        assert_serset_matches(tag, kind, serset, plot(&s));
    }
}

/// `(tag, command, Stata rc)` on [`FIT6`] plus `group` / `z`.
const RC_CASES: &[(&str, &str, i32)] = &[
    ("lf_estopts_foo", "twoway lfit y x, estopts(foo)", 198),
    ("lf_bogus", "twoway lfit y x, bogus", 198),
    ("lf_noc", "twoway lfit y x, estopts(noconstant)", 0),
    ("lf_noc_abbrev", "twoway lfit y x, estopts(noc)", 0),
    ("lf_vce", "twoway lfit y x, estopts(vce(robust))", 0),
    ("lf_range_one", "twoway lfit y x, range(5)", 122),
    ("lf_range_three", "twoway lfit y x, range(1 2 3)", 123),
    ("lf_n0", "twoway lfit y x, n(0)", 198),
    ("lf_stdf", "twoway lfit y x, stdf", 198),
    ("ci_stdp_stdf", "twoway lfitci y x, stdp stdf", 198),
    ("ci_rline", "twoway lfitci y x, ciplot(rline)", 0),
    ("ci_rcap", "twoway lfitci y x, ciplot(rcap)", 0),
    ("ci_nofit", "twoway lfitci y x, nofit", 0),
    ("ci_atobs", "twoway lfitci y x, atobs", 0),
    ("ci_bogus", "twoway lfitci y x, bogus", 198),
    ("ci_three", "twoway lfitci y x z", 103),
    ("fn_bare", "twoway function", 100),
    ("fn_n0", "twoway function y = x, n(0)", 198),
    ("fn_nfrac", "twoway function y = x, n(2.5)", 198),
    ("fn_unknown", "twoway function y = nosuch", 111),
    ("fn_ok", "twoway function y = x^2, range(-1 2) n(5)", 0),
    ("fn_range_var", "twoway function y = x, range(x)", 0),
    ("fn_range_one", "twoway function y = x, range(1)", 122),
    ("fn_bogus", "twoway function y = x, bogus", 198),
    ("fn_no_name", "twoway function = x", 198),
    ("fn_no_expr", "twoway function y =", 111),
    ("fn_trailing_op", "twoway function y = x +", 111),
    ("fn_unbalanced", "twoway function y = (x", 198),
    ("fn_bare_equals", "twoway function =", 198),
    ("ra_two", "twoway rarea lo hi", 102),
    ("ra_four", "twoway rarea lo hi x z", 103),
    ("ra_same", "twoway rarea x x x", 0),
    ("ra_sort", "twoway rarea lo hi xr, sort", 0),
    ("rl_ok", "twoway rline lo hi x", 0),
    ("ra_bogus", "twoway rarea lo hi x, n(5)", 198),
    ("rep_scatter", "scatter x x", 0),
    ("rep_line", "line x x", 0),
    ("rep_two_y", "scatter y y x", 0),
    ("so_multi", "twoway line y x, sort(group x)", 0),
    ("so_abbrev", "twoway line y x, sort(gr x)", 0),
    ("so_twice", "twoway line y x, sort(x x)", 0),
    ("so_empty", "twoway line y x, sort()", 0),
    ("so_range", "twoway line y x, sort(x-group)", 198),
    ("so_range_rev", "twoway line y x, sort(group-x)", 198),
    ("so_unknown", "twoway line y x, sort(nosuch)", 198),
    ("so_expr", "twoway line y x, sort(x+1)", 198),
    ("so_wild", "twoway line y x, sort(gro*)", 198),
    ("hi_disc_bin", "histogram x, discrete bin(3)", 198),
    ("hi_disc_start", "histogram x, discrete start(2)", 198),
    ("hi_disc_low", "histogram x, discrete start(-5)", 0),
    ("hi_disc_width", "histogram x, discrete width(2)", 0),
    ("hi_two_vars", "histogram x y", 103),
];

/// Run after `clear`: wildcard varlists expand to nothing.
const RC_EMPTY_CASES: &[(&str, &str, i32)] = &[
    ("e_hist_star", "histogram *", 111),
    ("e_hist_bare", "histogram", 100),
    ("e_scatter", "scatter *", 102),
    ("e_tw_scatter", "twoway scatter *", 102),
    ("e_line", "line *", 102),
    ("e_rarea", "twoway rarea *", 102),
    ("e_lfitci", "twoway lfitci *", 102),
];

const RC_DATA_EXTRA: &str = "generate double group = mod(_n, 2)\ngenerate double z = 2 * x";

/// Return codes for P1 #1, #2, #4, #6 and #7: the in-process kernel, and the CLI engine
/// against Stata 19.5 (live) or its run golden.
// Good test, 2026-12-23: returning r(132) for every unmatched bracket broke `twoway function y =
// (x`, where Stata gives r(198).
#[test]
fn graphics_review_return_codes_match_stata() {
    let (_dir, mut s) = session_with(&format!("{FIT6}\n{RC_DATA_EXTRA}\n"));
    for &(tag, command, code) in RC_CASES {
        assert_eq!(rc(&mut s, command), code, "{tag}: {command}");
    }
    run(&mut s, "clear");
    for &(tag, command, code) in RC_EMPTY_CASES {
        assert_eq!(rc(&mut s, command), code, "{tag}: {command}");
    }

    // Every case starts from fresh data: in Stata 19.5 a failed `twoway lfit y x, n(0)` leaves
    // state behind that makes a later `twoway rarea lo hi xr, sort` fail with r(111).
    let mut script = format!(
        "capture program drop mk\nprogram define mk\nclear\n{FIT6}\n{RC_DATA_EXTRA}\nend\n"
    );
    let mut keys = Vec::new();
    for (cases, setup) in [(RC_CASES, "mk"), (RC_EMPTY_CASES, "clear")] {
        for (tag, command, _) in cases {
            script.push_str(&format!(
                "{setup}\ncapture {command}\nscalar rc_{tag} = _rc\n"
            ));
            keys.push(scalar_key::scalar(&format!("rc_{tag}")));
        }
    }
    script.push_str("* @OBSERVE\n");
    let case = DiffCase::workflow("graphics_review_p1_return_codes", script).optional_scalars(keys);
    let candidate = run_workflow_from_env(&case, &GoldenStore::workspace_default())
        .unwrap_or_else(|e| panic!("parity: {e:?}"));
    // The reference agrees with the codes above (compare_runs checked candidate == reference).
    let observed = &candidate.checkpoints[0].scalars;
    for &(tag, _, code) in RC_CASES.iter().chain(RC_EMPTY_CASES) {
        let key = scalar_key::scalar(&format!("rc_{tag}"));
        assert!(
            matches!(observed.get(&key), Some(ScalarValue::Float(v)) if *v == f64::from(code)),
            "{tag}: {:?}",
            observed.get(&key)
        );
    }
}

// ---------------------------------------------------------------------------------------------
// Graphics P1 #2-#8
// ---------------------------------------------------------------------------------------------

/// Repro data: `x = 1..6`, `y = x` except `y[6] = 60`, the cluster `g = 1 1 2 2 3 .`
/// and its string copy `sg` (`""` where `g` is missing).
const REV2: &str = "set obs 6\ngenerate double x = _n\ngenerate double y = x\n\
replace y = 60 in 6\ngenerate double g = ceil(_n/2)\nreplace g = . in 6\n\
generate str1 sg = cond(missing(g), \"\", string(g))";
/// `x = .15, .16, ..., .20`.
const HIST_DEC: &str = "set obs 6\ngenerate double x = (15+(_n-1))/100";
/// The same values stored as float (the `generate` default).
const HIST_DEC_FLOAT: &str = "set obs 6\ngenerate x = (15+(_n-1))/100";
/// Values above 1e13, where the start keeps 9 significant digits.
const HIST_BIG: &str = "set obs 5\ngenerate double x = 12345678901234.5 + 1000 * _n";

/// `(tag, data, command, serset)` of the Review #2 parity case.
const SERSET2_CASES: &[(&str, &str, &str, Serset)] = &[
    (
        "hd1",
        HIST_DEC,
        "histogram x, discrete width(.02) frequency",
        Serset::Histogram,
    ),
    (
        "hd2",
        HIST_DEC,
        "histogram x, discrete width(.02)",
        Serset::Histogram,
    ),
    (
        "hd3",
        HIST_DEC,
        "histogram x, discrete width(.02) fraction",
        Serset::Histogram,
    ),
    (
        "hd4",
        HIST_DEC,
        "histogram x, discrete width(.02) percent",
        Serset::Histogram,
    ),
    (
        "hd5",
        HIST_DEC,
        "histogram x, discrete frequency",
        Serset::Histogram,
    ),
    (
        "hd6",
        HIST_DEC,
        "histogram x, discrete width(.03) frequency",
        Serset::Histogram,
    ),
    (
        "hd7",
        HIST_DEC,
        "histogram x, width(.02) frequency",
        Serset::Histogram,
    ),
    (
        "hd8",
        HIST_DEC,
        "histogram x, width(.01) start(.14) frequency",
        Serset::Histogram,
    ),
    (
        "hd9",
        HIST_DEC,
        "histogram x, bin(4) frequency",
        Serset::Histogram,
    ),
    (
        "hd10",
        HIST_DEC_FLOAT,
        "histogram x, discrete width(.02) frequency",
        Serset::Histogram,
    ),
    (
        "hd11",
        HIST_DEC_FLOAT,
        "histogram x, discrete frequency",
        Serset::Histogram,
    ),
    (
        "hb1",
        HIST_BIG,
        "histogram x, width(1500) frequency",
        Serset::Histogram,
    ),
    (
        "hb2",
        HIST_BIG,
        "histogram x, bin(3) frequency",
        Serset::Histogram,
    ),
    (
        "lv1",
        REV2,
        "twoway lfit y x, estopts(vce(cluster g))",
        Serset::Lfit,
    ),
    (
        "lv2",
        REV2,
        "twoway lfit y x, estopts(cluster(g))",
        Serset::Lfit,
    ),
    (
        "lv3",
        REV2,
        "twoway lfit y x, estopts(vce(cluster sg))",
        Serset::Lfit,
    ),
    (
        "lv4",
        REV2,
        "twoway lfit y x, estopts(vce(hc2 g))",
        Serset::Lfit,
    ),
    (
        "lv5",
        REV2,
        "twoway lfit y x, estopts(vce(robust))",
        Serset::Lfit,
    ),
    (
        "lv6",
        REV2,
        "twoway lfit y x, estopts(vce(jackknife))",
        Serset::Lfit,
    ),
    ("lv7", REV2, "twoway lfit y x", Serset::Lfit),
    ("lv8", REV2, "twoway lfit y x, atobs n(5)", Serset::Lfit),
    ("rc1", REV2, "twoway lfit y x, recast(line)", Serset::Path),
    (
        "rc2",
        REV2,
        "twoway lfit y x, recast(scatter)",
        Serset::Path,
    ),
    (
        "rc3",
        REV2,
        "twoway lfit y x, recast(connected)",
        Serset::Path,
    ),
    ("rc4", REV2, "twoway lfit y x, recast(area)", Serset::Path),
    ("rc5", REV2, "twoway lfit y x, recast(bar)", Serset::Path),
    ("rc6", REV2, "twoway lfit y x, recast(nosuch)", Serset::Path),
    ("rc7", REV2, "twoway lfit y x, recast(conn)", Serset::Path),
    ("rc8", REV2, "twoway lfit y x, recast(l)", Serset::Path),
    (
        "rc9",
        REV2,
        "twoway lfit y x, recast(line) range(0 8) n(5)",
        Serset::Path,
    ),
    (
        "rc10",
        REV2,
        "twoway lfit y x, estopts(vce(cluster g)) recast(connected)",
        Serset::Path,
    ),
    (
        "rc11",
        REV2,
        "twoway scatter y x, recast(lfit)",
        Serset::Path,
    ),
    (
        "rc12",
        REV2,
        "twoway function y = x, recast(scatter) range(1 3) n(3)",
        Serset::Path,
    ),
    (
        "fo1",
        REV2,
        "twoway function y = x + g, range(1 6) n(6)",
        Serset::Path,
    ),
    (
        "fo2",
        REV2,
        "twoway function y = x + g, range(1 6) n(8)",
        Serset::Path,
    ),
    (
        "fo3",
        REV2,
        "twoway function y = _n + _N / 100, range(0 1) n(8)",
        Serset::Path,
    ),
    (
        "fo4",
        REV2,
        "twoway function y = y - x, range(1 6) n(4)",
        Serset::Path,
    ),
];

/// [`SERSET2_CASES`] in one Stata run: serset 0 as `<tag>_s0` and the view type of the first
/// plot as the string scalar `<tag>_view`.
fn serset2_case() -> DiffCase {
    let mut script = String::from(SERSET_PRELUDE);
    for (tag, data, command, _) in SERSET2_CASES {
        script.push_str(&format!(
            "clear\n{data}\nfresh\ncapture {command}\nscalar {tag}_rc = _rc\ndumpss {tag}\n\
             capture scalar {tag}_view = \"`.Graph.plotregion1.plot1.type.snm'\"\n"
        ));
    }
    script.push_str("* @OBSERVE\n");
    DiffCase::workflow("graphics_review2_p1_sersets", script)
        .optional_scalars(SERSET2_CASES.iter().flat_map(|c| {
            [
                scalar_key::scalar(&format!("{}_rc", c.0)),
                scalar_key::scalar(&format!("{}_view", c.0)),
            ]
        }))
        .optional_matrices(SERSET2_CASES.iter().map(|c| format!("{}_s0", c.0)))
}

/// The Stata view type that draws a kernel `(x, y)` layer.
fn view_type(layer: &PlotLayer) -> &'static str {
    match layer {
        PlotLayer::Scatter { .. } => "scatter",
        PlotLayer::Line { .. } | PlotLayer::Lfit { .. } => "line",
        PlotLayer::Connected { .. } => "connected",
        PlotLayer::Area { .. } => "area",
        PlotLayer::Bar { .. } => "bar",
        other => panic!("no view type: {other:?}"),
    }
}

/// Against what Stata 19.5 plots (serset contents) and
/// how it draws it (the view type of `recast()`).
#[test]
fn graphics_review2_sersets_match_stata() {
    let stata = stata_reference(&serset2_case());
    for &(tag, data, command, kind) in SERSET2_CASES {
        let key = scalar_key::scalar(&format!("{tag}_rc"));
        assert!(
            matches!(stata.scalars.get(&key), Some(ScalarValue::Float(v)) if *v == 0.0),
            "{tag}: Stata {:?}",
            stata.scalars.get(&key)
        );
        let serset = stata
            .matrices
            .get(&format!("{tag}_s0"))
            .unwrap_or_else(|| panic!("{tag}: no serset"));
        let (_dir, mut s) = session_with(data);
        run(&mut s, command);
        let spec = plot(&s);
        assert_serset_matches(tag, kind, serset, spec);
        if !matches!(kind, Serset::Histogram) {
            let view = stata
                .scalars
                .get(&scalar_key::scalar(&format!("{tag}_view")));
            let kernel = view_type(&spec.layers[0]);
            assert!(
                matches!(view, Some(ScalarValue::String(v)) if v == kernel),
                "{tag}: Stata view {view:?}, kernel {kernel}"
            );
        }
    }
}

/// `(tag, command, Stata rc)` on [`REV2`].
const RC2_CASES: &[(&str, &str, i32)] = &[
    // The variance options of `regress`.
    (
        "lf_vce_unknown",
        "twoway lfit y x, estopts(vce(unknown))",
        198,
    ),
    (
        "lf_vce_conventional",
        "twoway lfit y x, estopts(vce(conventional))",
        198,
    ),
    ("lf_vce_oim", "twoway lfit y x, estopts(vce(oim))", 198),
    (
        "lf_vce_cluster_bare",
        "twoway lfit y x, estopts(vce(cluster))",
        198,
    ),
    (
        "lf_vce_cluster_nosuch",
        "twoway lfit y x, estopts(vce(cluster nosuch))",
        111,
    ),
    (
        "lf_cluster_nosuch",
        "twoway lfit y x, estopts(cluster(nosuch))",
        198,
    ),
    (
        "lf_vce_robust_var",
        "twoway lfit y x, estopts(vce(robust g))",
        198,
    ),
    (
        "lf_vce_twice",
        "twoway lfit y x, estopts(vce(ols) vce(robust))",
        198,
    ),
    (
        "lf_vce_and_robust",
        "twoway lfit y x, estopts(vce(cluster g) robust)",
        198,
    ),
    (
        "lf_vce_range",
        "twoway lfit y x, estopts(vce(cluster g) range(0 9))",
        198,
    ),
    (
        "lf_vce_cluster",
        "twoway lfit y x, estopts(vce(cluster g))",
        0,
    ),
    ("lf_vce_cl", "twoway lfit y x, estopts(vce(cl g))", 0),
    (
        "lf_vce_cluster_two",
        "twoway lfit y x, estopts(vce(cluster g x))",
        0,
    ),
    (
        "lf_vce_cluster_str",
        "twoway lfit y x, estopts(vce(cluster sg))",
        0,
    ),
    ("lf_cluster", "twoway lfit y x, estopts(cluster(g))", 0),
    ("lf_vce_hc2_var", "twoway lfit y x, estopts(vce(hc2 g))", 0),
    ("lf_vce_hc3", "twoway lfit y x, estopts(vce(hc3))", 0),
    ("lf_vce_ols", "twoway lfit y x, estopts(vce(ols))", 0),
    ("lf_vce_empty", "twoway lfit y x, estopts(vce())", 0),
    ("lf_vce_jack", "twoway lfit y x, estopts(vce(jackknife))", 0),
    ("lf_robust", "twoway lfit y x, estopts(robust)", 0),
    ("lf_mse1", "twoway lfit y x, estopts(mse1)", 0),
    (
        "ci_vce_unknown",
        "twoway lfitci y x, estopts(vce(unknown))",
        198,
    ),
    (
        "ci_vce_conventional",
        "twoway lfitci y x, estopts(vce(conventional))",
        198,
    ),
    (
        "ci_vce_cluster_bare",
        "twoway lfitci y x, estopts(vce(cluster))",
        198,
    ),
    (
        "ci_vce_cluster_nosuch",
        "twoway lfitci y x, estopts(vce(cluster nosuch))",
        111,
    ),
    (
        "ci_vce_cluster_stdf",
        "twoway lfitci y x, estopts(vce(cluster g)) stdf",
        198,
    ),
    (
        "ci_robust_stdr",
        "twoway lfitci y x, estopts(vce(robust)) stdr",
        198,
    ),
    ("ci_vce_ols", "twoway lfitci y x, estopts(vce(ols))", 0),
    // recast().
    ("lf_recast_line", "twoway lfit y x, recast(line)", 0),
    ("lf_recast_nosuch", "twoway lfit y x, recast(nosuch)", 0),
    ("lf_recast_lfitci", "twoway lfit y x, recast(lfitci)", 0),
    ("ci_recast_line", "twoway lfitci y x, recast(line)", 198),
    ("ci_recast_lfitci", "twoway lfitci y x, recast(lfitci)", 198),
    ("ci_recast_nosuch", "twoway lfitci y x, recast(nosuch)", 198),
    ("ci_recast_empty", "twoway lfitci y x, recast()", 0),
    ("sc_recast_lfit", "twoway scatter y x, recast(lfit)", 0),
    ("ln_recast_lfitci", "twoway line y x, recast(lfitci)", 0),
    (
        "fn_recast_scatter",
        "twoway function y = x, recast(scatter)",
        0,
    ),
    // atobs with range().
    ("lf_atobs_range", "twoway lfit y x, atobs range(0 3)", 198),
    ("ci_atobs_range", "twoway lfitci y x, atobs range(0 3)", 198),
    ("lf_atobs_n", "twoway lfit y x, atobs n(5)", 0),
    ("ci_atobs", "twoway lfitci y x, atobs", 0),
    // Dataset references in twoway function.
    (
        "fn_obs_ref",
        "twoway function y = x + g, range(1 6) n(6)",
        0,
    ),
    (
        "fn_obs_ref_extend",
        "twoway function y = x + g, range(1 6) n(8)",
        0,
    ),
    ("fn_string_var", "twoway function y = x + sg", 109),
];

/// Return codes for Review #2 P1 #3, #5, #6 and #7: the in-process kernel, and the CLI
/// engine against Stata 19.5 (live) or its run golden.
#[test]
fn graphics_review2_return_codes_match_stata() {
    let (_dir, mut s) = session_with(REV2);
    for &(tag, command, code) in RC2_CASES {
        assert_eq!(rc(&mut s, command), code, "{tag}: {command}");
    }
    let mut script = format!("capture program drop mk\nprogram define mk\nclear\n{REV2}\nend\n");
    let mut keys = Vec::new();
    for (tag, command, _) in RC2_CASES {
        script.push_str(&format!("mk\ncapture {command}\nscalar rc_{tag} = _rc\n"));
        keys.push(scalar_key::scalar(&format!("rc_{tag}")));
    }
    script.push_str("* @OBSERVE\n");
    let case =
        DiffCase::workflow("graphics_review2_p1_return_codes", script).optional_scalars(keys);
    let candidate = run_workflow_from_env(&case, &GoldenStore::workspace_default())
        .unwrap_or_else(|e| panic!("parity: {e:?}"));
    let observed = &candidate.checkpoints[0].scalars;
    for &(tag, _, code) in RC2_CASES {
        let key = scalar_key::scalar(&format!("rc_{tag}"));
        assert!(
            matches!(observed.get(&key), Some(ScalarValue::Float(v)) if *v == f64::from(code)),
            "{tag}: {:?}",
            observed.get(&key)
        );
    }
}

/// P1 #2: `.15, ..., .20` with `discrete width(.02)` are three bars of two
/// observations (Stata 19.5), not `[1, 2, 2, 1]`: the start `.15 - .01` is kept to 13
/// decimals (`.14`) before binning.
#[test]
fn review2_histogram_bins_decimal_values_like_stata() {
    let (_dir, mut s) = session_with(HIST_DEC);
    run(&mut s, "histogram x, discrete width(.02) frequency");
    // .15 - .01 = 0.13999999999999999 is kept to 13 decimals: the start is .14, so .18 (whose
    // offset from .14 is 1.999999999999999 widths) shares the middle bar with .17.
    let start = 0.14;
    let edges: Vec<(f64, f64)> = (0..3)
        .map(|j| (start + 0.02 * f64::from(j), start + 0.02 * f64::from(j + 1)))
        .collect();
    assert_bins(plot(&s), &edges, &[2, 2, 2], 6.0);
    for (scale, height) in [
        ("density", 2.0 / (6.0 * 0.02)),
        ("fraction", 2.0 / 6.0),
        ("percent", 200.0 / 6.0),
    ] {
        run(&mut s, &format!("histogram x, discrete width(.02) {scale}"));
        let (bins, _) = bins(&plot(&s).layers[0]);
        assert_eq!(bins.iter().map(|b| b.count).collect::<Vec<_>>(), [2, 2, 2]);
        let value = match scale {
            "density" => bins[0].density,
            "fraction" => bins[0].fraction,
            _ => 100.0 * bins[0].fraction,
        };
        assert_close(value, height, 1e-9, scale);
    }
    // Without width(): bars of the (float) minimum gap, one per value.
    run(&mut s, "histogram x, discrete frequency");
    let (bins, _) = bins(&plot(&s).layers[0]);
    assert_eq!(bins.iter().map(|b| b.count).collect::<Vec<_>>(), [1; 6]);
}

/// cluster variables in `estopts()` restrict lfit's estimation sample to
/// non-missing clusters (y = x on observations 1-5, not the outlier at 6).
#[test]
fn review2_lfit_drops_observations_with_a_missing_cluster() {
    let (_dir, mut s) = session_with(REV2);
    for option in [
        "vce(cluster g)",
        "vce(cl g)",
        "cluster(g)",
        "cl(g)",
        "vce(cluster sg)",
        "vce(cluster g x)",
        "vce(hc2 g)",
    ] {
        run(&mut s, &format!("twoway lfit y x, estopts({option})"));
        match &plot(&s).layers[..] {
            [
                layer @ PlotLayer::Lfit {
                    slope, intercept, ..
                },
            ] => {
                assert_close(*slope, 1.0, 1e-12, option);
                assert!(intercept.abs() < 1e-12, "{option}: {intercept}");
                assert_points(points(layer), &[(1.0, 1.0), (3.0, 3.0), (5.0, 5.0)], option);
            }
            other => panic!("{option}: {other:?}"),
        }
    }
    // Variance types without a cluster variable keep the whole sample: regress y x.
    run(&mut s, "quietly regress y x");
    let (b, a) = (coef(&s, "x"), coef(&s, "_cons"));
    for option in [
        "vce(robust)",
        "vce(hc3)",
        "vce(jackknife)",
        "robust",
        "mse1",
    ] {
        run(&mut s, &format!("twoway lfit y x, estopts({option})"));
        assert_points(
            points(&plot(&s).layers[0]),
            &[(1.0, a + b), (3.5, a + 3.5 * b), (6.0, a + 6.0 * b)],
            option,
        );
    }
    // Invalid variance types are r(198) like regress, for lfit and lfitci alike.
    for kind in ["lfit", "lfitci"] {
        for option in ["vce(unknown)", "vce(conventional)", "vce(cluster)"] {
            let command = format!("twoway {kind} y x, estopts({option})");
            assert_eq!(rc(&mut s, &command), 198, "{command}");
        }
    }
    // The bands under other variances are compared with Stata in `aie271_m29_twoway`.
    for option in [
        "vce(cluster g)",
        "cluster(g)",
        "vce(robust)",
        "robust",
        "vce(hc2)",
    ] {
        let command = format!("twoway lfitci y x, estopts({option})");
        assert_eq!(rc(&mut s, &command), 0, "{command}");
    }
    assert_eq!(rc(&mut s, "twoway lfitci y x, estopts(vce(ols))"), 0);
}

/// Absorbing `a` removes `1e10 * a` exactly, whatever its scale.
#[test]
fn review2_binscatter_absorb_is_scale_invariant() {
    let (_dir, mut s) = session_with(
        "set obs 4\ngenerate a = (_n > 2)\ngenerate double x = 1e10*a + mod(_n, 2)\n\
         generate double y = 2*mod(_n, 2)\n",
    );
    run(&mut s, "binscatter y x, absorb(a) discrete noaddmean");
    let spec = plot(&s);
    match &spec.layers[..] {
        [layer @ PlotLayer::Binscatter { fit_line, .. }] => {
            assert_points(points(layer), &[(-0.5, -1.0), (0.5, 1.0)], "bins");
            assert!(fit_line.is_some(), "a fitted line");
        }
        other => panic!("binscatter layers: {other:?}"),
    }
    let fit = &spec.metadata["fits"][0];
    assert_eq!(fit["x_collinear"], serde_json::json!(false));
    assert_close(fit["slope"].as_f64().unwrap(), 2.0, 1e-12, "slope");

    // Two crossed effects: x = 1e10 a + u bins exactly like u.
    let (_dir, mut s) = session_with(
        "set obs 24\ngenerate a = ceil(_n/8)\ngenerate b = mod(_n, 3)\n\
         generate double u = mod(_n*7, 5) + mod(_n, 2) / 4\ngenerate double x = 1e10*a + u\n\
         generate double y = 2*u + b + mod(_n*3, 4)\n",
    );
    run(
        &mut s,
        "binscatter y u, absorb(a b) noaddmean nquantiles(4)",
    );
    let reference = plot(&s).clone();
    run(
        &mut s,
        "binscatter y x, absorb(a b) noaddmean nquantiles(4)",
    );
    let shifted = plot(&s);
    let (expected, actual) = (points(&reference.layers[0]), points(&shifted.layers[0]));
    assert_eq!(actual.len(), expected.len(), "bins");
    for (p, e) in actual.iter().zip(expected) {
        assert!(
            (p.0 - e.0).abs() < 1e-6 && (p.1 - e.1).abs() < 1e-9,
            "{p:?} vs {e:?}"
        );
    }
    assert_close(
        shifted.metadata["fits"][0]["slope"].as_f64().unwrap(),
        reference.metadata["fits"][0]["slope"].as_f64().unwrap(),
        1e-6,
        "slope",
    );

    // A rescaled chained design is still collinear: nothing is left to fit.
    let (_dir, mut s) = session_with(
        "set obs 400\ngenerate a = ceil(_n/2)\ngenerate b = floor(_n/2)\n\
         generate double x = 1e10*b\ngenerate double y = 2e10*b\n",
    );
    run(
        &mut s,
        "binscatter y x, absorb(a b) noaddmean nquantiles(2)",
    );
    let spec = plot(&s);
    assert!(matches!(
        &spec.layers[..],
        [PlotLayer::Binscatter { fit_line: None, .. }]
    ));
    assert_eq!(
        spec.metadata["fits"][0]["x_collinear"],
        serde_json::json!(true)
    );
}

/// `twoway function` evaluates dataset references at observation i of the
/// grid; observations past `_N` are missing, and missing results are gaps.
#[test]
fn review2_function_evaluates_dataset_references_at_each_observation() {
    let (_dir, mut s) = session_with(REV2);
    // g = 1 1 2 2 3 . -> y = 2 3 5 6 8 . (the sixth point is not drawn).
    run(&mut s, "twoway function y = x + g, range(1 6) n(6)");
    assert_points(
        points(&plot(&s).layers[0]),
        &[(1.0, 2.0), (2.0, 3.0), (3.0, 5.0), (4.0, 6.0), (5.0, 8.0)],
        "x + g",
    );
    // n > _N: observations 7 and 8 do not exist; x is the grid value, not the variable.
    run(&mut s, "twoway function y = x + g, range(1 6) n(8)");
    let grid = even_grid(1.0, 6.0, 8);
    let expected: Vec<(f64, f64)> = grid
        .iter()
        .zip([1.0, 1.0, 2.0, 2.0, 3.0])
        .map(|(&x, g)| (x, x + g))
        .collect();
    assert_points(points(&plot(&s).layers[0]), &expected, "n > _N");
    // _n is the grid index and _N the extended number of observations.
    run(&mut s, "twoway function y = _n + _N / 100, range(0 1) n(8)");
    let expected: Vec<(f64, f64)> = even_grid(0.0, 1.0, 8)
        .iter()
        .enumerate()
        .map(|(i, &x)| (x, (i + 1) as f64 + 0.08))
        .collect();
    assert_points(points(&plot(&s).layers[0]), &expected, "_n, _N");
    assert_eq!(s.dataset().n_obs(), 6, "the dataset is not extended");
}

/// `lfit, recast()` draws the fitted values with the new view, never
/// the raw y; `lfitci` rejects `recast()`; `atobs` and `range()` are exclusive.
#[test]
fn review2_recast_lfit_draws_fitted_values() {
    let (_dir, mut s) = session_with(REV2);
    run(&mut s, "quietly regress y x");
    let (b, a) = (coef(&s, "x"), coef(&s, "_cons"));
    let fitted = [(1.0, a + b), (3.5, a + 3.5 * b), (6.0, a + 6.0 * b)];
    for (view, drawn) in [
        ("line", "line"),
        ("scatter", "scatter"),
        ("sc", "scatter"),
        ("connected", "connected"),
        ("conn", "connected"),
        ("area", "area"),
        ("bar", "bar"),
        // Abbreviations Stata does not take, and other plot types, fall back to scatter.
        ("l", "scatter"),
        ("lfitci", "scatter"),
        ("nosuch", "scatter"),
    ] {
        run(&mut s, &format!("twoway lfit y x, recast({view})"));
        let spec = plot(&s);
        assert_eq!(spec.layers.len(), 1, "{view}");
        assert_eq!(view_type(&spec.layers[0]), drawn, "{view}");
        assert_points(points(&spec.layers[0]), &fitted, view);
        assert_eq!(spec.metadata["series"][0]["recast"], drawn, "{view}");
    }
    for view in ["line", "lfitci", "rarea", "nosuch"] {
        let command = format!("twoway lfitci y x, recast({view})");
        assert_eq!(rc(&mut s, &command), 198, "{command}");
    }

    // A data plot recast to a fit type draws its data as a scatter.
    run(&mut s, "twoway scatter y x, recast(lfit)");
    let raw: Vec<(f64, f64)> = (1..=6)
        .map(|i| (f64::from(i), if i == 6 { 60.0 } else { f64::from(i) }))
        .collect();
    match &plot(&s).layers[..] {
        [layer @ PlotLayer::Scatter { .. }] => assert_points(points(layer), &raw, "raw data"),
        other => panic!("{other:?}"),
    }

    // atobs ignores n(): the fit is evaluated at the observed x.
    run(&mut s, "twoway lfit y x, atobs n(5)");
    let at_obs: Vec<(f64, f64)> = (1..=6)
        .map(|i| (f64::from(i), a + b * f64::from(i)))
        .collect();
    assert_points(points(&plot(&s).layers[0]), &at_obs, "atobs");
}

/// Model-level `eform` / `eform(patterns)` override the global
/// option for that model; unsupported model-level transforms are r(199).
#[test]
fn review2_coefplot_applies_model_level_eform() {
    let (_dir, mut s) = session_with(MAIN_DATA);
    run(
        &mut s,
        "quietly regress y x z\nestimates store m2\nquietly regress y x i.g\n\
         estimates store m1",
    );
    let (bx1, b2g) = (coef(&s, "x"), coef(&s, "2.g"));

    // (., eform) transforms the active estimates exactly as the global eform.
    run(&mut s, "coefplot, eform drop(_cons)");
    let global = coef_entries(&plot(&s).layers[0]).to_vec();
    run(&mut s, "coefplot (., eform), drop(_cons)");
    let spec = plot(&s);
    assert_eq!(coef_entries(&spec.layers[0]), &global[..]);
    assert_close(global[0].estimate, bx1.exp(), 1e-12, "exp(_b[x])");
    assert_eq!(spec.metadata["models"][0]["eform"], serde_json::json!([]));

    // Per model: only m2 is transformed.
    run(&mut s, "estimates restore m2");
    let bx2 = coef(&s, "x");
    run(&mut s, "coefplot (m1) (m2, eform), keep(x)");
    let spec = plot(&s);
    assert_close(coef_entries(&spec.layers[0])[0].estimate, bx1, 1e-14, "m1");
    assert_close(
        coef_entries(&spec.layers[1])[0].estimate,
        bx2.exp(),
        1e-12,
        "m2",
    );
    assert!(spec.metadata["models"][0]["eform"].is_null());
    assert_eq!(spec.metadata["models"][1]["eform"], serde_json::json!([]));

    // eform(patterns) overrides the global eform for its model. noeform does nothing, as in the live
    // `coefplot_option_scopes`.
    run(
        &mut s,
        "coefplot (m1, eform(*.g)) (m2, noeform), eform keep(x 2.g)",
    );
    let spec = plot(&s);
    let m1 = coef_entries(&spec.layers[0]);
    assert_close(m1[0].estimate, bx1, 1e-14, "m1 x untouched");
    assert_close(m1[1].estimate, b2g.exp(), 1e-12, "m1 exp(_b[2.g])");
    assert_close(
        coef_entries(&spec.layers[1])[0].estimate,
        bx2.exp(),
        1e-12,
        "m2 noeform",
    );
    assert_eq!(
        spec.metadata["models"][0]["eform"],
        serde_json::json!(["*.g"])
    );
    assert_eq!(spec.metadata["models"][1]["eform"], serde_json::json!([]));

    // Model-level `transform`, `rescale`, and `citype` override global defaults cleanly (M14).
    run(&mut s, "coefplot (., transform(* = 2*@)), keep(x)");
    assert_close(
        coef_entries(&plot(&s).layers[0])[0].estimate,
        bx2 * 2.0,
        1e-12,
        "model transform 2*bx2",
    );
    run(&mut s, "coefplot (m1, rescale(10)) (m2), keep(x)");
    let spec = plot(&s);
    assert_close(
        coef_entries(&spec.layers[0])[0].estimate,
        bx1 * 10.0,
        1e-12,
        "m1 rescale(10)",
    );
    assert_close(
        coef_entries(&spec.layers[1])[0].estimate,
        bx2,
        1e-14,
        "m2 unrescaled",
    );
    assert_eq!(rc(&mut s, "coefplot (m1, citype(logit))"), 0);
    assert_eq!(rc(&mut s, "coefplot (m1, citype(bogus))"), 198);
}

/// `binscatter, absorb()` must be invariant to adding a large constant offset
/// (`1e12`) even when within-group variation is sparse (`u = (mod(_n, 256) == 0)` on 512 rows).
#[test]
fn review3_binscatter_absorb_keeps_sparse_variation_under_large_shift() {
    let (_dir, mut s) = session_with(
        "set obs 512\n\
         generate byte a = (_n > 256)\n\
         generate double u = (mod(_n, 256) == 0)\n\
         generate double x = 1e12 + u\n\
         generate double y = 2 * u\n",
    );
    run(&mut s, "binscatter y x, absorb(a) discrete noaddmean");
    let spec = plot(&s);
    match &spec.layers[..] {
        [layer @ PlotLayer::Binscatter { fit_line, .. }] => {
            let bins = points(layer);
            assert_eq!(bins.len(), 2, "expected 2 residual bins, got {bins:?}");
            let dx = bins[1].0 - bins[0].0;
            let dy = bins[1].1 - bins[0].1;
            assert_close(dy / dx, 2.0, 1e-9, "bin slope");
            assert!(fit_line.is_some(), "expected fitted line");
        }
        other => panic!("binscatter layers: {other:?}"),
    }
    let fit = &spec.metadata["fits"][0];
    assert_eq!(fit["x_collinear"], serde_json::json!(false));
    assert_close(fit["slope"].as_f64().unwrap(), 2.0, 1e-9, "fit slope");

    // Genuinely absorbed constant within each group still suppresses the slope.
    run(&mut s, "replace x = 1e12 * a");
    run(&mut s, "binscatter y x, absorb(a) discrete noaddmean");
    let spec = plot(&s);
    assert!(matches!(
        &spec.layers[..],
        [PlotLayer::Binscatter { fit_line: None, .. }]
    ));
    assert_eq!(
        spec.metadata["fits"][0]["x_collinear"],
        serde_json::json!(true)
    );

    // 512-row and 2000-row chained two-way absorbed designs (x = b, 1e10*b,
    // and x = a + b where neither single effect alone absorbs x) must detect x_collinear == true.
    for (n, expr) in [
        (512, "b"),
        (512, "1e10 * b"),
        (512, "a + b"),
        (2000, "b"),
        (2000, "a + b"),
    ] {
        let (_dir, mut s) = session_with(&format!(
            "set obs {n}\n\
             generate double a = ceil(_n / 2)\n\
             generate double b = floor(_n / 2)\n\
             generate double x = {expr}\n\
             generate double y = 2 * x\n"
        ));
        run(
            &mut s,
            "binscatter y x, absorb(a b) noaddmean nquantiles(2)",
        );
        let spec = plot(&s);
        assert!(
            matches!(
                &spec.layers[..],
                [PlotLayer::Binscatter { fit_line: None, .. }]
            ),
            "n={n} expr={expr} unexpectedly published a fit line"
        );
        assert_eq!(
            spec.metadata["fits"][0]["x_collinear"],
            serde_json::json!(true),
            "n={n} expr={expr}"
        );
    }

    // `absorb(a b)` and `absorb(b a)` must agree regardless of which effect
    // carries a large 1e10 offset (including when both carry 1e10 offsets).
    for expr in ["1e10*b + u", "1e10*a + 1e10*b + u"] {
        let (_dir, mut s) = session_with(&format!(
            "set obs 8\n\
             generate a = floor((_n - 1) / 4)\n\
             generate b = mod(floor((_n - 1) / 2), 2)\n\
             generate double u = 2 * mod(_n, 2) - 1\n\
             generate double x = {expr}\n\
             generate double y = 2 * u\n"
        ));
        for order in ["a b", "b a"] {
            run(
                &mut s,
                &format!("binscatter y x, absorb({order}) noaddmean nquantiles(2)"),
            );
            let spec = plot(&s);
            match &spec.layers[..] {
                [layer @ PlotLayer::Binscatter { fit_line, .. }] => {
                    assert_points(
                        points(layer),
                        &[(-1.0, -2.0), (1.0, 2.0)],
                        &format!("{expr} absorb({order})"),
                    );
                    assert!(fit_line.is_some(), "{expr} absorb({order})");
                }
                other => panic!("{expr} absorb({order}): {other:?}"),
            }
            let fit = &spec.metadata["fits"][0];
            assert_eq!(
                fit["x_collinear"],
                serde_json::json!(false),
                "{expr} absorb({order})"
            );
            assert_close(
                fit["slope"].as_f64().unwrap(),
                2.0,
                1e-9,
                &format!("{expr} absorb({order})"),
            );
        }
    }
}

/// `twoway lfit, estopts(vce(...))`
/// matches Stata 19.5's exact `hc2`/`hc3`/`cluster` plain-identifier (including Unicode names)
/// and suboption rules (`dfadjust`, `hansen`).
#[test]
fn review3_lfit_accepts_hc2_hc3_suboptions_and_rejects_invalid_ones() {
    let (_dir, mut s) = session_with(
        "set obs 30\n\
         generate double x = _n\n\
         generate double y = x + mod(_n, 5)\n\
         generate double group = ceil(_n / 3)\n",
    );
    // Add a Unicode variable name directly to the dataset (as loaded from a `.dta` file).
    let mut region = s.dataset().variable("group").unwrap().clone();
    region.name = "región".to_string();
    s.dataset_mut().add_variable(region).unwrap();
    for valid in [
        "vce(hc2 group, dfadjust)",
        "vce(hc2 gr, dfadjust)",
        "vce(hc3 group, hansen)",
        "vce(hc3 group, dfadjust)",
        "vce(hc3 group, dfadjust hansen)",
        "vce(hc2, dfadjust)",
        "vce(hc3, dfadjust)",
        "vce(hc3, hansen)",
        "vce(hc)",
        "vce(cluster group x)",
        "vce(cluster gr)",
        "vce(cluster región)",
        "vce(hc2 región, dfadjust)",
        "vce(hc3 región, hansen)",
        "vce(hc2 reg, dfadjust)",
    ] {
        let cmd = format!("twoway lfit y x, estopts({valid})");
        run(&mut s, &cmd);
        let pts = points(&plot(&s).layers[0]);
        assert_close(pts[0].0, 1.0, 1e-12, valid);
        assert_close(pts[0].1, 3.0, 1e-9, valid);
        assert_close(pts.last().unwrap().0, 30.0, 1e-12, valid);
        assert_close(pts.last().unwrap().1, 32.0, 1e-9, valid);
    }
    for invalid in [
        "vce(hc2 group, hansen)",
        "vce(hc2 group, bogus)",
        "vce(hc2 group, df)",
        "vce(hc2 group, dfadjust dfadjust)",
        "vce(hc2, dfadjust(1))",
        "vce(hc2 group x)",
        "vce(hc2 group x, dfadjust)",
        "vce(hc2 x-group, dfadjust)",
        "vce(hc2 group-group, dfadjust)",
        "vce(hc2 *, dfadjust)",
        "vce(hc2 group*, dfadjust)",
        "vce(hc2 grou?, dfadjust)",
        "vce(hc3 x-group, hansen)",
        "vce(hc3 group, han)",
        "vce(hc3 group, bogus)",
        "vce(hc3 group, hansen hansen)",
        "vce(hc3, hansen(1))",
        "vce(hc3 group x)",
        "vce(hc group)",
        "vce(hc, dfadjust)",
        "vce(hc group, dfadjust)",
        "vce(ols, dfadjust)",
        "vce(robust, dfadjust)",
        "vce(cluster group, dfadjust)",
        "vce(cluster x-group)",
        "vce(cluster *)",
        "vce(cluster group*)",
        "vce(cluster g~p)",
    ] {
        let cmd = format!("twoway lfit y x, estopts({invalid})");
        assert_eq!(rc(&mut s, &cmd), 198, "{cmd}");
    }
    assert_eq!(
        rc(
            &mut s,
            "twoway lfit y x, estopts(vce(hc2 nosuch, dfadjust))"
        ),
        111
    );
}
