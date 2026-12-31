//! `graph pie`: one slice for each variable, or for each category of `over()`.
//!
//! Black-box Stata 19.5:
//! - Slices follow each other clockwise from the top; `angle0()` counts the other way, from the
//!   right. A slice of 0 is not drawn but keeps its color and its key in the legend.
//! - Values below 0 are allowed as long as no slice is below 0.
//! - Analytic weights are scaled to the number of observations with a value, for each variable.
//! - `plabel()` stands at two thirds of the radius, and `gap()` is a share of the diameter that the
//!   pie has when no slice moves.
//! - Slices that `explode` move out by a share of the diameter, and the pie shrinks by as much.

use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};

use super::bar::{Over, mask_of, parse_over};
use super::*;
use crate::estimation::sample::WeightKind;

/// Metadata key of the [`Chart`] of a graph whose bars are the slices of pies.
pub(super) const PIE: &str = "pie_chart";

/// How a pie is drawn.
#[derive(Debug, Default, Serialize, Deserialize)]
pub(super) struct Chart {
    /// Where the first slice starts, in degrees from the top.
    start: f64,
    counterclockwise: bool,
    /// The fill and the outline of each slice.
    colors: Vec<[String; 2]>,
    /// How far each slice moves out, as a share of the radius.
    moved: Vec<f64>,
    /// The texts on each pie.
    texts: Vec<Vec<PieText>>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct PieText {
    /// The slice it belongs to; the others stand at `angle` degrees.
    slice: Option<usize>,
    angle: f64,
    /// Its distance from the middle, as a share of the radius.
    radius: f64,
    /// What is added to it, as a share of the radius of a pie whose slices do not move.
    gap: f64,
    lines: Vec<String>,
    size: f64,
    color: Option<String>,
}

impl Chart {
    pub(super) fn of(spec: &PlotSpec) -> Option<Self> {
        serde_json::from_value(spec.metadata.get(PIE)?.clone()).ok()
    }

    /// The keys of the legend.
    pub(super) fn keys(&self) -> impl Iterator<Item = LayerStyle> + '_ {
        self.colors.iter().map(|[fill, outline]| LayerStyle {
            fill: Some(fill.clone()),
            outline: Some(outline.clone()),
            ..LayerStyle::default()
        })
    }

    /// Draw the pie of layer `i`, whose slices have the `shares` in percent, in the middle of `f`.
    pub(super) fn draw(&self, out: &mut String, i: usize, shares: &[(f64, f64)], f: &Frame) {
        let whole = 0.475 * (f.x1 - f.x0).min(f.y1 - f.y0);
        let middle = (f64::midpoint(f.x0, f.x1), f64::midpoint(f.y0, f.y1));
        let r = whole * (1.0 - self.moved.iter().copied().fold(0.0, f64::max)).max(0.0);
        let at = |(x, y): (f64, f64), angle: f64, far: f64| {
            let (sin, cos) = angle.to_radians().sin_cos();
            (x + far * sin, y - far * cos)
        };
        let turn = if self.counterclockwise { -3.6 } else { 3.6 };
        let mut from = self.start;
        let mut places = Vec::new();
        let _ = write!(out, "<g class=\"rs-layer rs-pie\" data-layer=\"{i}\">");
        for (k, &(_, share)) in shares.iter().enumerate() {
            let to = from + turn * share;
            let half = f64::midpoint(from, to);
            let moved = self.moved.get(k).copied().unwrap_or(0.0);
            let (x, y) = at(middle, half, moved * whole);
            places.push((share > 0.0).then_some((half, (x, y))));
            if share > 0.0 {
                let [fill, outline] = &self.colors[k];
                let shape = if share > 99.999 {
                    format!("<circle cx=\"{}\" cy=\"{}\" r=\"{}\"", c(x), c(y), c(r))
                } else {
                    let ((x1, y1), (x2, y2)) = (at((x, y), from, r), at((x, y), to, r));
                    format!(
                        "<path d=\"M{} {} L{} {} A{r} {r} 0 {} {} {} {} Z\"",
                        c(x),
                        c(y),
                        c(x1),
                        c(y1),
                        u8::from(share > 50.0),
                        u8::from(!self.counterclockwise),
                        c(x2),
                        c(y2),
                        r = c(r)
                    )
                };
                let _ = write!(
                    out,
                    "{shape} {} {} stroke-width=\"1\" stroke-linejoin=\"round\"/>",
                    colors::paint_attr("fill", fill),
                    colors::paint_attr("stroke", outline)
                );
            }
            from = to;
        }
        for text in self.texts.get(i).into_iter().flatten() {
            let place = match text.slice {
                Some(k) => places.get(k).copied().flatten(),
                None => Some((text.angle, middle)),
            };
            let Some((angle, from)) = place else { continue };
            let far = text.radius * r + text.gap * whole;
            let (x, y) = at(from, angle, far);
            let is_on_dark = (text.slice.filter(|_| far < r))
                .is_some_and(|k| colors::is_dark(&self.colors[k][0]));
            let usual = if is_on_dark { CANVAS } else { INK };
            let color = text.color.as_deref().unwrap_or(usual);
            let first = y - 0.6 * text.size * (text.lines.len() as f64 - 1.0) + 0.35 * text.size;
            for (n, line) in text.lines.iter().enumerate() {
                let _ = write!(
                    out,
                    "<text x=\"{}\" y=\"{}\" text-anchor=\"middle\" font-size=\"{}\" {} \
                     class=\"rs-slice-label\">{}</text>",
                    c(x),
                    c(first + 1.2 * text.size * n as f64),
                    c(text.size),
                    colors::paint_attr("fill", color),
                    esc(line)
                );
            }
        }
        out.push_str("</g>");
    }
}

/// The size of text that is `small`, the usual one of these labels.
const TEXT_PX: f64 = 11.0;
/// The sizes that have a name, in percent of the graph.
const SIZES: [(&str, f64); 18] = [
    ("zero", 0.0),
    ("minuscule", 0.347),
    ("quarter_tiny", 0.347),
    ("third_tiny", 0.463),
    ("half_tiny", 0.694),
    ("tiny", 1.389),
    ("vsmall", 2.083),
    ("small", SMALL),
    ("medsmall", 3.472),
    ("medium", MEDIUM),
    ("medlarge", 4.167),
    ("large", 4.861),
    ("vlarge", 5.556),
    ("huge", 6.944),
    ("vhuge", 9.722),
    ("third", 33.333),
    ("half", 50.0),
    ("full", 100.0),
];
const SMALL: f64 = 2.778;
const MEDIUM: f64 = 3.818;

/// The size that `text` names, where `usual` is the one without it. Another word is `medium`.
fn size(text: &str, usual: f64) -> f64 {
    let text = strip_enclosing_quotes(text.trim()).trim();
    let number = |text: &str| text.parse().ok().filter(|v: &f64| v.is_finite());
    let named = SIZES.iter().find(|(name, _)| *name == text);
    match (text.strip_prefix('*').and_then(number), named) {
        _ if text.is_empty() => usual,
        (Some(times), _) => times * usual,
        (_, Some((_, size))) => *size,
        _ => number(text)
            .or_else(|| Some(0.3089 * number(text.strip_suffix("pt")?)?))
            .unwrap_or(MEDIUM),
    }
}

/// What a label says.
enum Says {
    Percent,
    Sum,
    Name,
    Text(Vec<String>),
}

/// One `plabel()`.
struct Label {
    /// The number of its slice; all without one.
    slice: Option<usize>,
    says: Says,
    format: String,
    look: PieText,
}

/// Options of a text that are read, but not drawn.
const TEXT_LOOKS: &str = "orient.ation place.ment just.ification align.ment m.argin linegap \
     width height box nobox bc.olor fc.olor lc.olor lw.idth lp.attern ls.tyle la.lign bm.argin \
     bex.pand ts.tyle";
/// The options of axes, which a pie does not have.
const AXIS_OPTIONS: &str = "xsc.ale ysc.ale tsc.ale xti.tle yti.tle tti.tle xla.bel yla.bel \
     tla.bel xtic.k ytic.k ttic.k xmla.bel ymla.bel tmla.bel xmti.ck ymti.ck tmti.ck xli.ne \
     yli.ne tli.ne text ttext aspect.ratio";

/// Black-box Stata 19.5: these options are r(198) the second time.
fn refuse_second(seen: &mut BTreeSet<String>, name: &str) -> Result<(), SessionError> {
    if seen.insert(name.to_string()) {
        return Ok(());
    }
    Err(SessionError::option_not_allowed(name))
}

/// The look that the options `text` of `plabel()` and `ptext()` give, and the `format()`.
fn text_look(
    text: &str,
    is_label: bool,
    ignored: &mut Vec<String>,
) -> Result<(PieText, Option<String>), SessionError> {
    let usual = if is_label { SMALL } else { 3.472 };
    let mut format = None;
    let mut look = PieText {
        slice: None,
        angle: 0.0,
        radius: 2.0 / 3.0,
        gap: 0.0,
        lines: Vec::new(),
        size: TEXT_PX * usual / SMALL,
        color: None,
    };
    let mut seen = BTreeSet::new();
    for opt in graph_options(text)? {
        let (n, arg) = (opt.name.as_str(), opt.arg.as_deref().unwrap_or(""));
        if opt_is(n, "color", 2) {
            look.color = colors::text_color(arg);
        } else if opt_is(n, "size", 2) {
            look.size = TEXT_PX * size(arg, usual) / SMALL;
        } else if n == "gap" && is_label {
            look.gap = size(arg, 0.0) / 50.0;
        } else if opt_is(n, "format", 4) && is_label {
            format = Some(strip_enclosing_quotes(arg.trim()).to_string());
        } else if is_in(TEXT_LOOKS, n) {
            ignored.push(opt.name.clone());
        } else {
            return Err(SessionError::option_not_allowed(n));
        }
        refuse_second(&mut seen, n)?;
    }
    Ok((look, format))
}

fn parse_label(arg: &str, ignored: &mut Vec<String>) -> Result<Option<Label>, SessionError> {
    let (main, sub) = split_options(arg);
    let main = main.trim();
    if main.is_empty() {
        return Ok(None);
    }
    let invalid = || SessionError::syntax("option plabel() invalid".to_string());
    let (which, what) = main.split_once(char::is_whitespace).ok_or_else(invalid)?;
    let slice = match which {
        "_all" => None,
        number => Some(number.parse().ok().filter(|n| *n > 0).ok_or_else(invalid)?),
    };
    let says = match what.trim() {
        text if text.starts_with(['"', '`']) => Says::Text(text_lines(Some(text))?),
        "sum" => Says::Sum,
        word if opt_is(word, "percent", 3) => Says::Percent,
        word if opt_is(word, "name", 2) => Says::Name,
        _ => return Err(invalid()),
    };
    let (look, format) = text_look(sub, true, ignored)?;
    Ok(Some(Label {
        slice,
        says,
        format: format.unwrap_or_else(|| "%6.4g".to_string()),
        look,
    }))
}

/// The texts of `ptext(angle radius "text" ...)`, where 0 degrees are on the right and a radius
/// of 50 is the edge.
fn free_texts(arg: &str, ignored: &mut Vec<String>) -> Result<Vec<PieText>, SessionError> {
    let (main, sub) = split_options(arg);
    let (look, _) = text_look(sub, false, ignored)?;
    let mut texts = Vec::new();
    for word in split_quoted_tokens(main)?.chunks(3) {
        let [angle, radius, text] = word else { break };
        if let (Ok(angle), Ok(radius)) = (angle.parse::<f64>(), radius.parse::<f64>()) {
            texts.push(PieText {
                angle: 90.0 - angle,
                radius: 0.0,
                gap: radius / 50.0,
                lines: text_lines(Some(text))?,
                ..look.clone()
            });
        }
    }
    Ok(texts)
}

/// The share of the intensity in `intensity(text)`.
fn fill_intensity(text: &str) -> f64 {
    let text = text.trim();
    let times = text.strip_prefix('*').and_then(|n| n.parse::<f64>().ok());
    match (times, text.parse::<f64>()) {
        _ if text.is_empty() => 0.9,
        (_, Ok(number)) if number < 0.0 => 0.0,
        (Some(times), _) => (0.8 * times).max(0.0),
        _ => colors::intensity(text),
    }
}

/// The values behind the slices.
struct Slices<'a> {
    values: &'a [Vec<Option<f64>>],
    weights: Option<&'a [Option<f64>]>,
    is_analytic: bool,
    /// The category of each observation, with `over()`.
    categories: Option<&'a [Option<usize>]>,
    n: usize,
}

impl Slices<'_> {
    /// The sum of each slice in the observations `rows`; `None` without a value.
    fn sums(&self, rows: &[usize]) -> Vec<Option<f64>> {
        let mut sums = vec![None; self.n];
        // The observations with a value and their weight: of each variable, or of all categories.
        let mut used = vec![(0.0, 0.0); self.n];
        let has_categories = self.categories.is_some();
        for &row in rows {
            let weight = self.weights.map_or(1.0, |w| w[row].unwrap_or(0.0));
            let slices = match self.categories.map(|of| of[row]) {
                Some(None) => continue,
                Some(Some(k)) => k..k + 1,
                None => 0..self.n,
            };
            for k in slices {
                let of = if has_categories { 0 } else { k };
                let column = self.values.get(of);
                if let Some(value) = column.map_or(Some(1.0), |column| column[row]) {
                    *sums[k].get_or_insert(0.0) += value * weight;
                    used[of] = (used[of].0 + 1.0, used[of].1 + weight);
                }
            }
        }
        if self.is_analytic {
            for (k, sum) in sums.iter_mut().enumerate() {
                let (rows, weight) = used[if has_categories { 0 } else { k }];
                *sum = sum.map(|sum: f64| sum * rows / weight);
            }
        }
        sums
    }
}

/// The options of `graph pie` besides those of every graph.
#[derive(Default)]
struct PieOptions {
    over: Option<Over>,
    /// `sort` (empty) or `sort(varname)`.
    sort: Option<String>,
    descending: bool,
    missing: bool,
    all_categories: bool,
    casewise: bool,
    palette: colors::NumberedColors,
    intensity: Option<f64>,
    cycle: Option<usize>,
    line: Option<String>,
    /// How far slices move out, by their numbers.
    moved: Vec<(Option<Vec<f64>>, f64)>,
    labels: Vec<Label>,
    free: Vec<PieText>,
    seen: BTreeSet<String>,
}

impl PieOptions {
    /// Take `opt`, unless it belongs to every graph.
    fn take(
        &mut self,
        session: &StataSession,
        opt: &ParsedOption,
        chart: &mut Chart,
        ignored: &mut Vec<String>,
    ) -> Result<bool, SessionError> {
        let n = opt.name.as_str();
        let arg = opt.arg.as_deref().unwrap_or("");
        let has_arg = opt.arg.is_some();
        let name = if n == "over" {
            if !split_options(arg).1.trim().is_empty() {
                return Err(SessionError::option_not_allowed("over(, ...)"));
            }
            self.over = Some(parse_over(session, arg)?);
            "over"
        } else if n == "sort" {
            self.sort = (!has_arg || !arg.trim().is_empty()).then(|| arg.trim().to_string());
            "sort"
        } else if opt_is(n, "descending", 3) {
            self.descending = true;
            "descending"
        } else if opt_is(n, "missing", 4) {
            self.missing = true;
            "missing"
        } else if n == "cw" {
            self.casewise = true;
            "cw"
        } else if opt_is(n, "noclockwise", 4) {
            chart.counterclockwise = true;
            "clockwise"
        } else if n == "clockwise" {
            n
        } else if opt_is(n, "allcategories", 6) {
            self.all_categories = true;
            "allcategories"
        } else if opt_is(n, "angle0", 3) && has_arg {
            chart.start = 90.0 - arg.trim().parse::<f64>().unwrap_or(90.0);
            "angle0"
        } else if opt_is(n, "intensity", 1) && has_arg {
            self.intensity = Some(fill_intensity(arg));
            "intensity"
        } else if opt_is(n, "pcycle", 4) {
            self.cycle = Some(parse_number(opt)?.max(0.0) as usize);
            "pcycle"
        } else if opt_is(n, "line", 2) && has_arg {
            for part in graph_options(arg)? {
                if !is_in("lc.olor lw.idth ls.tyle la.lign", &part.name) {
                    return Err(SessionError::option_not_allowed(&part.name));
                }
            }
            let given = colors::ColorOptions::read(arg)?.line(0, "#000000");
            self.line = given.filter(|color| color != "none");
            if self.line.is_none() {
                ignored.push(opt.name.clone());
            }
            "line"
        } else if n == "pie" {
            self.take_pie(opt)?;
            return Ok(true);
        } else if opt_is(n, "plabel", 2) {
            self.labels.extend(parse_label(arg, ignored)?);
            return Ok(true);
        } else if opt_is(n, "ptext", 2) {
            self.free.extend(free_texts(arg, ignored)?);
            return Ok(true);
        } else if is_in(AXIS_OPTIONS, n) {
            return Err(SessionError::option_not_allowed(n));
        } else {
            return Ok(false);
        };
        refuse_second(&mut self.seen, name)?;
        Ok(true)
    }

    /// `pie(numlist, color() explode)`.
    fn take_pie(&mut self, opt: &ParsedOption) -> Result<(), SessionError> {
        let (list, text) = split_options(opt.arg.as_deref().unwrap_or(""));
        if list.trim().is_empty() && text.trim().is_empty() {
            return Ok(());
        }
        let invalid = |e: SessionError| match e.rc() {
            100 => e,
            _ => SessionError::syntax("option pie() invalid".to_string()),
        };
        let numbers = colors::numbers(opt, true).map_err(invalid)?;
        let (mut color, mut seen) = (String::new(), BTreeSet::new());
        for part in graph_options(text)? {
            let value = part.arg.as_deref();
            if opt_is(&part.name, "color", 1) {
                color = format!("color({})", value.unwrap_or(""));
                refuse_second(&mut seen, "color")?;
            } else if part.name == "explode" {
                let usual = if value == Some("") { 0.0 } else { MEDIUM };
                let far = size(value.unwrap_or(""), usual) / 50.0;
                if far < 0.0 {
                    return Err(SessionError::runtime(121, "invalid explode()"));
                }
                self.moved.push((numbers.clone(), far));
                refuse_second(&mut seen, "explode")?;
            } else {
                return Err(SessionError::option_not_allowed(&part.name));
            }
        }
        self.palette.add(numbers, &color)
    }
}

/// `graph pie varlist [if] [in] [weight] [, options]` or `graph pie [varname] [if] [in] [weight],
/// over(varname) [options]`.
pub(super) fn exec_graph_pie(session: &mut StataSession, rest: &str) -> Result<(), SessionError> {
    let (main_raw, opts_raw) = split_options(rest);
    let (main_no_wt, weight_spec) = crate::estimation::sample::extract_weight_clause(main_raw)?;
    let (vars_raw, if_expr, in_range) = extract_if_in(&main_no_wt)?;
    let mut gopts = GraphOptions::default();
    let (mut opts, mut chart) = (PieOptions::default(), Chart::default());
    for opt in graph_options(opts_raw)? {
        if !opts.take(session, &opt, &mut chart, &mut gopts.ignored)? && !gopts.take(&opt, true)? {
            return Err(SessionError::option_not_allowed(&opt.name));
        }
    }
    let condition = (if_expr.as_deref(), in_range.as_ref());
    let mask = mask_of(session, gopts.by.as_ref(), condition, None)?;
    let weights = crate::commands::data_glue::weight_values(
        session,
        weight_spec.as_ref(),
        &[
            WeightKind::Frequency,
            WeightKind::Analytic,
            WeightKind::Probability,
        ],
    )?;
    let yvars = if vars_raw.trim().is_empty() {
        Vec::new()
    } else {
        crate::commands::resolve_varlist_repeats(session.dataset(), &vars_raw)?
    };
    let values: Vec<Vec<Option<f64>>> = yvars
        .iter()
        .map(|v| numeric_column(session, v))
        .collect::<Result<_, _>>()?;
    let refused = match (&opts.over, yvars.len()) {
        (Some(_), 2..) => Some("too many variables specified with over()"),
        (None, 0) => Some("graph pie requires varlist or over()"),
        _ => None,
    };
    if let Some(message) = refused {
        return Err(SessionError::runtime(198, message));
    }
    let sort_by = opts.sort.as_ref().filter(|by| !by.is_empty());
    let sort_by = sort_by.map(|by| key_column(session, by)).transpose()?;
    let n_obs = mask.len();
    let eligible: Vec<bool> = (0..n_obs)
        .map(|r| {
            let has_weight = |w: &Vec<Option<f64>>| w[r].is_some_and(|w| w > 0.0);
            let is_whole = !opts.casewise || values.iter().all(|column| column[r].is_some());
            mask[r] && weights.as_ref().is_none_or(has_weight) && is_whole
        })
        .collect();
    let all_rows: Vec<usize> = (0..n_obs).filter(|&r| eligible[r]).collect();
    let panels: Vec<(Option<PlotPanel>, Vec<usize>)> = match &gopts.by {
        Some(by) => by_panels(session, by, &eligible)?
            .into_iter()
            .map(|(p, rows)| (Some(p), rows))
            .collect(),
        None => vec![(None, all_rows.clone())],
    };

    let by: &[String] = gopts.by.as_ref().map_or(&[], |by| &by.vars);
    session.inner_sort_by_names(by);
    if let Some(over) = &opts.over {
        let over = std::slice::from_ref(&over.var);
        let several = group_rows(session, over, &eligible, true)?.len() > 1;
        for _ in &panels {
            session.inner_sort_after(by, over);
            session.skip_sort(if several { n_obs } else { 0 });
        }
    }

    // The names of the slices, and the category of each observation.
    let mut names: Vec<String> = yvars.iter().map(|v| var_label(session, v)).collect();
    let mut categories = None;
    let mut first_rows = Vec::new();
    if let Some(over) = &opts.over {
        let vars = std::slice::from_ref(&over.var);
        let mut of = vec![None; n_obs];
        names.clear();
        let everywhere = vec![true; n_obs];
        let among = if opts.all_categories {
            &everywhere
        } else {
            &eligible
        };
        for (key, rows) in group_rows(session, vars, among, opts.missing)? {
            let (raw, label) = atom_text(session, &over.var, &key[0]);
            rows.iter().for_each(|&row| of[row] = Some(names.len()));
            names.push(label.unwrap_or(raw));
            first_rows.extend(rows.first().copied());
        }
        categories = Some(of);
    }
    let slices = Slices {
        values: &values,
        weights: weights.as_deref(),
        is_analytic: weight_spec.is_some_and(|spec| spec.kind == WeightKind::Analytic),
        categories: categories.as_deref(),
        n: names.len(),
    };
    // All panels have the slices in the same order. Categories without a value are left out.
    let pooled = slices.sums(&all_rows);
    let has_over = opts.over.is_some();
    let mut order: Vec<usize> = (0..names.len())
        .filter(|&k| !has_over || opts.all_categories || pooled[k].is_some())
        .collect();
    if let Some(keys) = &sort_by {
        // With several variables Stata puts them in no order that has to do with `sort()`.
        if has_over {
            order.sort_by(|&a, &b| keys[first_rows[a]].cmp_key(&keys[first_rows[b]]));
        }
    } else if opts.sort.is_some() {
        let size = |k: usize| pooled[k].unwrap_or(0.0);
        order.sort_by(|&a, &b| size(a).total_cmp(&size(b)));
    }
    if opts.descending && opts.sort.is_some() {
        order.reverse();
    }
    let names: Vec<String> = order.iter().map(|&k| names[k].clone()).collect();

    let mut spec = PlotSpec::new("", PlotKind::Graph);
    let tick = |(i, name): (usize, &String)| AxisTick {
        value: i as f64 + 1.0,
        label: name.clone(),
    };
    spec.x_ticks = names.iter().enumerate().map(tick).collect();
    let mut panel_meta: Vec<serde_json::Value> = Vec::new();
    for (panel, rows) in panels {
        let sums = slices.sums(&rows);
        let sums: Vec<f64> = order.iter().map(|&k| sums[k].unwrap_or(0.0)).collect();
        if sums.iter().any(|sum| *sum < 0.0) {
            let message = "negative values not allowed in graph pie";
            return Err(SessionError::runtime(459, message));
        }
        let total: f64 = sums.iter().sum();
        let share = |k: usize| {
            if total > 0.0 {
                100.0 * sums[k] / total
            } else {
                0.0
            }
        };
        let mut texts = Vec::new();
        for label in &opts.labels {
            let format = |v| {
                let text =
                    crate::runtime::expr_ext::format_display(StataNum::Finite(v), &label.format);
                text.unwrap_or_default().trim().to_string()
            };
            let its = |k: &usize| label.slice.is_none_or(|n| n == k + 1);
            texts.extend((0..sums.len()).filter(its).map(|k| PieText {
                slice: Some(k),
                lines: match &label.says {
                    Says::Percent => vec![format!("{}%", format(share(k)))],
                    Says::Sum => vec![format(sums[k])],
                    Says::Name => vec![names[k].clone()],
                    Says::Text(lines) => lines.clone(),
                },
                ..label.look.clone()
            }));
        }
        texts.extend(opts.free.iter().cloned());
        chart.texts.push(texts);
        spec.layers.push(PlotLayer::Bar {
            label: Some("pie".to_string()),
            bars: (0..sums.len())
                .map(|k| (k as f64 + 1.0, share(k)))
                .collect(),
            bar_width: Some(0.7),
            panel: panel.as_ref().map(|p| p.id.clone()),
            style: LayerStyle::default(),
            palette_slot: Some(0),
        });
        let slices: Vec<_> = (names.iter().zip(&sums))
            .map(|(name, sum)| json!({"label": name, "value": sum}))
            .collect();
        let mut meta = json!({"slices": slices, "total": total});
        if let Some(panel) = &panel {
            meta["panel"] = json!(panel.label);
        }
        panel_meta.push(meta);
        spec.panels.extend(panel);
    }
    let intensity = opts.intensity.unwrap_or(0.9);
    for k in 0..names.len() {
        let usual = match opts.cycle {
            Some(0) => CANVAS,
            Some(n) => color((k % n % SERIES_PALETTE.len()) as u8),
            None => color((k % SERIES_PALETTE.len()) as u8),
        };
        let [fill, outline] = opts.palette.of(k + 1).slice(usual, intensity);
        let outline = opts.line.clone().unwrap_or(outline);
        chart.colors.push([fill, outline]);
        let names_it = |of: &&(Option<Vec<f64>>, f64)| {
            let has = |numbers: &Vec<f64>| numbers.contains(&(k as f64 + 1.0));
            of.0.as_ref().is_none_or(has)
        };
        let far = opts.moved.iter().rfind(names_it);
        chart.moved.push(far.map_or(0.0, |of| of.1));
    }
    apply_graph_options(session, &mut spec, &gopts, None, None)?;
    let (legend, legend_order) = resolve_legend(&gopts.legend, &names);
    spec.legend = legend;
    let pies = if panel_meta.len() == 1 {
        panel_meta.remove(0)
    } else {
        json!({ "panels": panel_meta })
    };
    spec.metadata.extend([
        ("legend_order".to_string(), json!(legend_order)),
        (PIE.to_string(), json!(chart)),
        (KERNEL_DRAWN.to_string(), json!(true)),
        ("pie".to_string(), pies),
    ]);
    record_plot(session, spec, gopts.target())
}
