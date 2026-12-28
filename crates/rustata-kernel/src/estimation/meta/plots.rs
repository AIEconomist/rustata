//! `meta forestplot` and `meta funnelplot`: option parsing, the pooled estimates behind the plots,
//! and their SVG drawings, registered as session graphs (`name()`, `saving()`, `graph export`).
//!
//! The plotted values are kept in the graph's metadata (`meta_forestplot`, `meta_funnelplot`), and
//! accepted options that do not change the drawing in `ignored_options`. Every rule marked
//! "Black-box Stata 19.5" was measured by running StataNow/SE 19.5.

use std::collections::{BTreeMap, BTreeSet};

use super::{
    MetaDecl, MetaFitResult, MetaGroupKey, MetaMethod, MetaModelKind, MetaSample, SeAdj, Tau2Iter,
    collect_meta_sample, collect_mh_cells, default_common_fixed_method, estype_bound,
    eval_meta_wls, grouped_estimate, meta_group_key, mh_weight, parse_model_option,
    parse_se_option, read_meta_decl, single_spaced, string_value, study_rank, summarize_slice,
    summarize_subset, t_crit, validate_method_for_decl, weighting_tau2, z_crit,
};
use crate::commands::graphics::{
    CANVAS, CANVAS_H, CANVAS_W, FONT_SANS, GRID, INK, INK_2, INK_3, REFLINE, REFLINE_DASH,
    SERIES_PALETTE, SPINE,
};
use crate::commands::{InRange, eval_row_mask, extract_if_in, split_options};
use crate::dataset::{StataNum, StataValue};
use crate::estimation::ml_common::{abbrev, chi2_tail};
use crate::estimation::result::{DEFAULT_CONFIDENCE_LEVEL, two_sided_tail};
use crate::plot::PlotLayer;
use crate::runtime::ado_loader::{OptionToken, split_option_tokens};
use crate::session::{SessionError, StataScalar, StataSession};

/// Option tables use Stata's own notation: the leading capitals (and digits) are the minimum
/// abbreviation, `()` marks a required argument and `[]` an optional one. Every minimum was
/// measured against StataNow/SE 19.5.
const FOREST_OPTS: &str = "\
    RANDOM[] COMMON[] FIXED[] TAU2() I2() PREDINTerval[] SE() TDISTribution SUBGRoup() \
    CUMULative() LEAVEONEout SORT() Level() NOMETASHOW METASHOW \
    NULLREFline[] ESREFline[] CROP() NOOHETstats NOOHOMtest NOOSIGtest NOGHETstats \
    NOGWHOMtests NOGBHOMtests NOGSIGtests NOGMARKers NOOMARKer NOMARKers NOWMARKers NOOVERall \
    NOHRULE NONOTEs HRULEopts() COLumnopts() CIBIND() SEBIND() ITEMopts() BODYopts() \
    COLTItleopts() GROUPopts() OVERALLopts() MARKeropts() OMARKeropts() GMARKeropts() INSIDEMARKer[] CIOPts() \
    OHETSTATSText() OHOMTESTTEXT() OSIGTESTTEXT() CUSTOMOVERall() ITERate() TOLerance() \
    NRTOLerance() NONRTOLerance FROM() SHOWTRACE LEGend()";
/// How effect sizes are shown: options of `meta forestplot` and `meta summarize`.
const DISPLAY_OPTS: &str = "EFORM[] OR RR TRANSForm() CORRelation";
const FUNNEL_OPTS: &str = "\
    RANDOM[] COMMON[] FIXED[] Metric() CONTOURs() N() Level() NOMETASHOW METASHOW \
    ESopts() CIopts() ADDPLOT() NOLOG";
/// The ones `meta trimfill, funnel()` refuses.
const TRIMFILL_REFUSED: &str = "RANDOM[] COMMON[] FIXED[] NOMETASHOW METASHOW By()";
/// Titles and regions; each may be repeated.
const TITLE_OPTS: &str = "\
    Title() SUBtitle() NOTE() CAPtion() T1title() T2title() B1title() B() B2title() L1title() \
    L2title() R1title() R() R2title() GRAPHRegion() PLOTRegion()";
/// Further graph-level options taken by both plots.
const GRAPH_OPTS: &str = "\
    NAME() SAVing() NODRAW XTitle() TTitle() XLabel() XSCale() XLine() XMLabel() XTick() \
    XMTick() TTick() LEGend() SCHeme() XSIZe() YSIZe() FXSIZe() FYSIZe()";
/// The graph options that may be given only once.
const ONCE_OPTS: &str = "\
    NAME() SAVing() NODRAW SCHeme() XSIZe() YSIZe() FXSIZe() FYSIZe() XAXis() YAXis() \
    ASPECTratio() SCALE() TEXT() TTEXT() SORT[] COMMONSCHEME XOVERHANGs PLAY()";
/// Further `twoway` options `meta funnelplot` passes through.
const TWOWAY_OPTS: &str = "\
    By() YTitle() YLabel() YSCale() YLine() YMLabel() YTick() YMTick() ASPECTratio() SCALE() TEXT() \
    TTEXT() SORT[] RECAST() JITTER() JITTERSEED() XAXis() YAXis() BGColor() COMMONSCHEME \
    XOVERHANGs PLAY()";
/// Line, area and marker styling suboptions.
const STYLE_OPTS: &str = "\
    LColor() LWidth() LPattern() LSTYle() LAlign() PSTYle() COLor() FColor() FIntensity() \
    ASTYle() ALColor() ALWidth() ALPattern() MColor() MFColor() MLColor() MLWidth() MLAlign() \
    MLSTYle() MSymbol() MSize() MStyle() MSAngle() MLABPosition() MLABSize() MLABColor() \
    MLABGap() MLABANGle() MLABStyle() MLABTextstyle() MLABFormat() MLABVposition() MLabel() \
    CMISsing() Connect() RECAST()";
/// Suboptions of titles and other text.
const TEXT_OPTS: &str = "\
    SIZe() COLor() JUSTification() ALignment() Margin() LINEGAP() WIDTH() HEIGHT() BOX NOBOX \
    BColor() FColor() LSTYle() LPattern() LWidth() LColor() BMargin() BEXpand PLacement() \
    POSition() RING() SPAN NOSPAN SUFFIX PREFIX TSTYle() STYle() ORIENTation() AXIS()";
const LABEL_OPTS: &str = "\
    ADD CUSTOM NORESCALE AXIS() ANGle() FORMAT() LABSize() LABColor() LABGap() LABSTYle() \
    LABels NOLABels VALUElabel ALTERNATE NOALTERNATE TICKs NOTICKs TLength() TPosition() \
    TLWidth() TLColor() TLSTYle() TSTYle() GRID NOGRID GMIN NOGMIN GMAX NOGMAX GEXTEND \
    NOGEXTEND GSTYle() GLWidth() GLColor() GLPattern() GLSTYle()";
const SCALE_OPTS: &str = "\
    Range() LOG NOLOG REVerse NOREVerse ON OFF FILL ALT NOALT FEXTEND EXTEND NOEXTEND \
    NOFEXTEND LINE NOLINE TITLEGap() OUTERGap() AXIS() LSTYle() LColor() LWidth() LPattern()";
const LEGEND_OPTS: &str = "\
    ON OFF ORDER() LABel() HOLES() ALL STYle() Cols() Rows() COLFirst NOCOLFirst TEXTFirst \
    NOTEXTFirst STACK NOSTACK ROWGap() COLGap() SYMPlacement() KEYGap() SYMYsize() SYMXsize() \
    TEXTWidth() FORCESIZE BMargin() TItle() SUBtitle() NOTE() CAPtion() POSition() RING() \
    BPLACEment() SPAN AT() SIZe() COLor() REGion() BEXpand";
/// `by()` suboptions of `meta funnelplot` besides titles and regions.
const BY_OPTS: &str = "\
    TOTal MISSing Cols() Rows() HOLes() ISCALE() SCALE() COMpact NOCOMpact STYLE() COLFirst \
    IMargin() XRescale YRescale REScale IXaxes IYaxes IXTitle IYTitle IXLabel IYLabel IXTIck \
    IYTIck EDGElabel LEGend()";
/// The ones that may be repeated.
const BY_OFF_OPTS: &str = "\
    NOEDGElabel NORescale NOXRescale NOYRescale NOIXaxes NOIYaxes NOIXTitle NOIYTitle NOIXLabel \
    NOIYLabel NOIXTIck NOIYTIck NOCOLFirst";
const COLUMN_OPTS: &str = "\
    Title() SUPERTitle() FORMAT() MASK() PLOTRegion() JUSTification()";

pub(super) fn bad_plot_option(what: &str) -> SessionError {
    SessionError::option_not_allowed(what)
}

/// Match one typed option against the tables, in order (option names are case-sensitive).
pub(super) fn match_plot_option(
    tables: &[&'static str],
    name: &str,
    has_arg: bool,
) -> Result<&'static str, SessionError> {
    for spec in tables.iter().flat_map(|t| t.split_whitespace()) {
        let (full, takes, needs) = match (spec.strip_suffix("()"), spec.strip_suffix("[]")) {
            (Some(n), _) => (n, true, true),
            (_, Some(n)) => (n, true, false),
            _ => (spec, false, false),
        };
        let min = full.bytes().take_while(|b| !b.is_ascii_lowercase()).count();
        if name.len() >= min
            && !name.bytes().any(|b| b.is_ascii_uppercase())
            && full.to_ascii_lowercase().starts_with(name)
        {
            if (has_arg && !takes) || (!has_arg && needs) {
                break;
            }
            return Ok(spec);
        }
    }
    Err(bad_plot_option(name))
}

fn in_table(table: &str, key: &str) -> bool {
    table.split_whitespace().any(|k| k == key)
}

pub(super) type PlotOpts = Vec<(&'static str, String)>;

/// Parse an option list strictly. An option of the first table may appear only once. `opt` and
/// `opt(arg)` count as two options: the bare one comes first so that the argument wins, and an
/// empty argument says nothing.
pub(super) fn parse_plot_opts(
    tables: &[&'static str],
    raw: &str,
) -> Result<PlotOpts, SessionError> {
    let mut out: PlotOpts = Vec::new();
    let mut seen = BTreeSet::new();
    for tok in split_option_tokens(raw) {
        let key = match_plot_option(tables, &tok.name, tok.arg.is_some())?;
        let once = in_table(tables[0], key) || in_table(ONCE_OPTS, key);
        let repeatable = matches!(
            key,
            "COLumnopts()" | "CUSTOMOVERall()" | "LABel()" | "NOMETASHOW" | "METASHOW"
        );
        // Black-box Stata 19.5: only the last of a repeated option may be empty, and that of a
        // title may not. `by()` is free.
        let blank = |arg: &str| arg.trim().is_empty();
        let last = in_table(TITLE_OPTS, key) && tok.arg.as_deref().is_some_and(blank);
        let empty = key.ends_with("()")
            && key != "By()"
            && out.iter().any(|(k, arg)| *k == key && (last || blank(arg)));
        let again = once && !repeatable && !seen.insert((key, tok.arg.is_some()));
        if empty || again {
            return Err(SessionError::runtime(
                198,
                format!("option {} specified more than once", tok.name),
            ));
        }
        match tok.arg {
            Some(arg) if key.ends_with("[]") && arg.trim().is_empty() => {}
            None if key.ends_with("[]") => out.insert(0, (key, String::new())),
            arg => out.push((key, arg.unwrap_or_default())),
        }
    }
    Ok(out)
}

/// The options of a plot command. Black-box Stata 19.5: its own options with an empty argument
/// count as not given.
pub(super) fn parse_command_opts(
    tables: &[&'static str],
    raw: &str,
) -> Result<PlotOpts, SessionError> {
    let mut opts = parse_plot_opts(tables, raw)?;
    opts.retain(|(key, arg)| {
        !(key.ends_with("()") && in_table(tables[0], key) && arg.trim().is_empty())
    });
    Ok(opts)
}

/// The quoted (or bare) lines of a `title()`-like argument; its suboptions are checked.
fn plot_text(raw: &str) -> Result<Vec<String>, SessionError> {
    let (main, sub) = split_options(raw);
    parse_plot_opts(&[TEXT_OPTS], sub)?;
    let main = main.trim();
    if main.starts_with('"') || main.starts_with("`\"") {
        crate::commands::split_quoted_tokens(main)?
            .iter()
            .map(|t| crate::commands::unquote_stata_string(t))
            .collect()
    } else if main.is_empty() {
        Ok(Vec::new())
    } else {
        Ok(vec![main.to_string()])
    }
}

/// `n` finite numbers (`.` allowed when `missing_ok`): `r(122)`/`r(123)` for a wrong count and
/// `r(121)` for a non-number, as Stata's numlist parser reports them.
fn plot_numbers(raw: &str, n: usize, missing_ok: bool) -> Result<Vec<f64>, SessionError> {
    let mut out = Vec::new();
    for tok in raw.split_whitespace() {
        out.push(match tok.parse::<f64>() {
            Ok(v) if v.is_finite() => v,
            _ if missing_ok && tok == "." => f64::NAN,
            _ => return Err(SessionError::runtime(121, "invalid numlist")),
        });
    }
    match out.len().cmp(&n) {
        std::cmp::Ordering::Less => Err(SessionError::runtime(122, "too few numbers in numlist")),
        std::cmp::Ordering::Greater => {
            Err(SessionError::runtime(123, "too many numbers in numlist"))
        }
        std::cmp::Ordering::Equal => Ok(out),
    }
}

/// Marker and line styling taken from `*opts()`.
#[derive(Debug, Clone)]
struct PlotStyle {
    color: Option<String>,
    width: Option<f64>,
    dash: Option<&'static str>,
    hollow: bool,
    symbol: Option<char>,
    size: f64,
}

impl Default for PlotStyle {
    fn default() -> Self {
        Self::PLAIN
    }
}

impl PlotStyle {
    const PLAIN: Self = Self {
        color: None,
        width: None,
        dash: None,
        hollow: false,
        symbol: None,
        size: 1.0,
    };
    const HOLLOW: Self = Self {
        hollow: true,
        ..Self::PLAIN
    };

    fn parse(raw: &str) -> Result<Self, SessionError> {
        let mut style = Self::default();
        for (key, arg) in parse_plot_opts(&[STYLE_OPTS], raw)? {
            style.take(key, &arg);
        }
        Ok(style)
    }

    /// Apply one [`STYLE_OPTS`] entry; `false` when the drawing does not depend on it.
    fn take(&mut self, key: &str, arg: &str) -> bool {
        use crate::commands::graphics::{parse_stata_width, resolve_stata_color};
        let arg = arg.trim();
        match key {
            "LColor()" | "COLor()" | "MColor()" | "FColor()" | "MFColor()" | "MLColor()" => {
                if let Some(c) = resolve_stata_color(arg) {
                    self.color = Some(c);
                }
            }
            "LWidth()" => self.width = parse_stata_width(arg),
            "LPattern()" => {
                self.dash = match arg {
                    "dash" | "longdash" | "_" => Some("6 3"),
                    "shortdash" | "-" => Some("3 2"),
                    "dot" | "." => Some("1.5 2.5"),
                    "dash_dot" | "longdash_dot" | "shortdash_dot" => Some("6 2.5 1.5 2.5"),
                    _ => None,
                };
            }
            "MSymbol()" => {
                self.hollow = arg.ends_with("_hollow") || matches!(arg, "Oh" | "Dh" | "Th" | "Sh");
                self.symbol = match arg {
                    "i" | "none" => Some('i'),
                    a if a.starts_with(['d', 'D']) => Some('d'),
                    a if a.starts_with(['t', 'T']) => Some('t'),
                    a if a.starts_with(['s', 'S']) => Some('s'),
                    a if a.starts_with(['o', 'O']) || a.contains("circle") => Some('o'),
                    _ => None,
                };
            }
            "MSize()" => {
                self.size = match arg {
                    "vtiny" | "tiny" | "vsmall" => 0.5,
                    "small" => 0.7,
                    "medsmall" => 0.85,
                    "medlarge" => 1.2,
                    "large" => 1.5,
                    "vlarge" | "huge" | "vhuge" => 2.0,
                    other => other.trim_start_matches('*').parse().unwrap_or(1.0),
                };
            }
            _ => return false,
        }
        true
    }

    fn color<'a>(&'a self, default: &'a str) -> &'a str {
        self.color.as_deref().unwrap_or(default)
    }

    fn scale(&self) -> f64 {
        if self.size > 0.0 && self.size.is_finite() {
            self.size.min(5.0)
        } else {
            1.0
        }
    }
}

/// `xlabel()` / `ylabel()`: explicit positions with optional labels, or no labels at all.
#[derive(Debug, Clone, Default)]
struct PlotAxis {
    labels: Option<Vec<(f64, Option<String>)>>,
    count: Option<usize>,
    format: Option<String>,
    range: Vec<f64>,
    reverse: Option<bool>,
    lines: Vec<f64>,
}

impl PlotAxis {
    fn take_labels(&mut self, raw: &str) -> Result<(), SessionError> {
        let bad = || SessionError::runtime(198, format!("invalid label specifier: {raw}"));
        let (main, sub) = split_options(raw);
        for (key, arg) in parse_plot_opts(&[LABEL_OPTS], sub)? {
            if key == "FORMAT()" {
                self.format = Some(arg.trim().to_string());
            }
        }
        let mut labels: Vec<(f64, Option<String>)> = Vec::new();
        let mut explicit = false;
        for tok in crate::commands::split_quoted_tokens(main)? {
            if tok.starts_with('"') || tok.starts_with("`\"") {
                let last = labels.last_mut().ok_or_else(bad)?;
                last.1 = Some(crate::commands::unquote_stata_string(&tok)?);
            } else if let Some(n) = tok.strip_prefix('#') {
                self.count = Some(n.trim_start_matches('#').parse().map_err(|_| bad())?);
            } else if tok == "none" {
                explicit = true;
            } else if tok != "minmax" && tok != "." {
                explicit = true;
                let vals = crate::runtime::ado_loader::expand_numlist(&tok).map_err(|_| bad())?;
                labels.extend(vals.into_iter().map(|v| (v, None)));
            }
        }
        if explicit {
            self.labels = Some(labels);
        }
        Ok(())
    }

    fn take_scale(&mut self, raw: &str) -> Result<(), SessionError> {
        for (key, arg) in parse_plot_opts(&[SCALE_OPTS], raw)? {
            match key {
                "Range()" => {
                    let vals = crate::runtime::ado_loader::expand_numlist(&arg)
                        .map_err(|_| SessionError::runtime(198, "invalid range()"))?;
                    self.range
                        .extend(vals.into_iter().filter(|v| v.is_finite()));
                }
                "REVerse" => self.reverse = Some(true),
                "NOREVerse" => self.reverse = Some(false),
                _ => {}
            }
        }
        Ok(())
    }

    fn take_lines(&mut self, raw: &str) -> Result<(), SessionError> {
        let (main, sub) = split_options(raw);
        parse_plot_opts(&[STYLE_OPTS, "NOEXTend EXTend STYle() AXIS()"], sub)?;
        let vals = crate::runtime::ado_loader::expand_numlist(main)
            .map_err(|_| SessionError::runtime(198, format!("invalid line argument: {main}")))?;
        self.lines
            .extend(vals.into_iter().filter(|v| v.is_finite()));
        Ok(())
    }

    /// Ticks over `[lo, hi]`: the given labels, or about `count` round values inside the range.
    fn ticks(&self, lo: f64, hi: f64) -> Vec<(f64, String)> {
        let text = |v: f64| {
            let fmt = self.format.as_deref().unwrap_or("%9.0g");
            plot_number(v, fmt)
        };
        if let Some(labels) = &self.labels {
            return labels
                .iter()
                .filter(|(v, _)| v.is_finite())
                .map(|(v, l)| (*v, l.clone().unwrap_or_else(|| text(*v))))
                .collect();
        }
        round_values(lo, hi, self.count.unwrap_or(5))
            .into_iter()
            .map(|v| (v, text(v)))
            .collect()
    }
}

/// Multiples of a 1/2/5 step inside `[lo, hi]`, about `n` of them.
fn round_values(lo: f64, hi: f64, n: usize) -> Vec<f64> {
    let span = hi - lo;
    if !(span.is_finite() && span > 0.0) {
        return if lo.is_finite() { vec![lo] } else { Vec::new() };
    }
    let raw = span / n.clamp(1, 50) as f64;
    let mag = 10f64.powf(raw.log10().floor());
    let step = [1.0, 2.0, 5.0, 10.0]
        .into_iter()
        .map(|m| m * mag)
        .find(|s| *s >= raw * 0.999)
        .unwrap_or(10.0 * mag);
    let first = (lo / step - 1e-9).ceil() as i64;
    let last = (hi / step + 1e-9).floor() as i64;
    let decimals = (-step.log10().floor()).max(0.0) as i32;
    let ten = 10f64.powi(decimals);
    (first..=last)
        .map(|i| (i as f64 * step * ten).round() / ten)
        .collect()
}

/// `v` in a Stata display format without padding.
pub(super) fn plot_number(v: f64, fmt: &str) -> String {
    let num = if v.is_finite() {
        StataNum::Finite(v)
    } else {
        StataNum::Missing(crate::session::StataMissing::Dot)
    };
    crate::runtime::expr_ext::format_display(num, fmt).map_or_else(
        || crate::session::format_stata_number(v),
        |s| s.trim().into(),
    )
}

/// Graph-level options shared by the two plots.
#[derive(Debug, Default)]
struct PlotChrome {
    /// Title-like texts by option key; a later option replaces an earlier one.
    texts: BTreeMap<&'static str, Vec<String>>,
    x: PlotAxis,
    y: PlotAxis,
    legend_off: bool,
    legend_labels: BTreeMap<usize, String>,
    legend_order: Option<Vec<usize>>,
    name: Option<(String, bool)>,
    saving: Option<(String, bool)>,
    nodraw: bool,
    /// Accepted options that do not change the drawing (`metadata.ignored_options`).
    ignored: Vec<String>,
}

impl PlotChrome {
    fn take(&mut self, key: &'static str, arg: &str) -> Result<(), SessionError> {
        use crate::commands::graphics::{parse_name_spec, parse_saving_spec};
        match key {
            "NAME()" => self.name = Some(parse_name_spec(arg)?),
            "SAVing()" => {
                if !arg.trim().is_empty() {
                    self.saving = Some(parse_saving_spec(arg, true, false)?);
                }
            }
            "NODRAW" => self.nodraw = true,
            "XLabel()" => self.x.take_labels(arg)?,
            "YLabel()" => self.y.take_labels(arg)?,
            "XSCale()" => self.x.take_scale(arg)?,
            "YSCale()" => self.y.take_scale(arg)?,
            "XLine()" => self.x.take_lines(arg)?,
            "YLine()" => self.y.take_lines(arg)?,
            "XSIZe()" | "YSIZe()" => {
                // Black-box Stata 19.5: a word is accepted; a number must lie in (0, 100].
                if arg
                    .trim()
                    .parse::<f64>()
                    .is_ok_and(|v| !(v > 0.0 && v <= 100.0))
                {
                    return Err(SessionError::runtime(198, format!("invalid size: {arg}")));
                }
                self.ignored.push(option_word(key));
            }
            "PLAY()" => {
                return Err(SessionError::runtime(
                    601,
                    format!("file {arg}.grec not found"),
                ));
            }
            "L1title()" | "L2title()" | "R1title()" | "R()" | "R2title()" => {
                plot_text(arg)?;
                self.ignored.push(option_word(key));
            }
            "TTitle()" => {
                self.texts.insert("XTitle()", plot_text(arg)?);
            }
            k if k.contains("itle()") || matches!(k, "B()" | "NOTE()" | "CAPtion()") => {
                self.texts.insert(key, plot_text(arg)?);
            }
            _ => self.ignored.push(option_word(key)),
        }
        Ok(())
    }

    fn take_legend(&mut self, arg: &str) -> Result<(), SessionError> {
        for (key, a) in parse_plot_opts(&[LEGEND_OPTS], arg)? {
            match key {
                "OFF" => self.legend_off = true,
                "ON" => self.legend_off = false,
                "ORDER()" | "LABel()" => {
                    let mut current = None;
                    let mut order = Vec::new();
                    for tok in crate::commands::split_quoted_tokens(&a)? {
                        if let Ok(k) = tok.parse::<usize>() {
                            current = Some(k);
                            order.push(k);
                        } else if let Some(k) = current {
                            let text = crate::commands::unquote_stata_string(&tok)?;
                            self.legend_labels.insert(k, text);
                        }
                    }
                    if key == "ORDER()" {
                        self.legend_order = Some(order);
                    }
                }
                _ => {}
            }
        }
        Ok(())
    }

    fn text(&self, key: &str) -> Option<&Vec<String>> {
        self.texts.get(key)
    }

    /// Register the finished drawing on the session (`name()`, `saving()`, `nodraw`).
    fn record(
        self,
        session: &mut StataSession,
        command: String,
        svg: String,
        data: (&str, serde_json::Value),
        layers: Vec<PlotLayer>,
    ) -> Result<(), SessionError> {
        use serde_json::json;
        let mut spec = crate::plot::PlotSpec::new("", crate::plot::PlotKind::Graph);
        let joined = |key: &str| {
            self.text(key)
                .filter(|t| !t.is_empty())
                .map(|t| t.join("\n"))
        };
        spec.title = joined("Title()");
        spec.subtitle = joined("SUBtitle()");
        spec.note = joined("NOTE()");
        spec.x_title = joined("XTitle()");
        spec.y_title = joined("YTitle()");
        spec.x_lines = self.x.lines.clone();
        spec.y_lines = self.y.lines.clone();
        spec.legend.show = !self.legend_off;
        spec.command = Some(command);
        spec.layers = layers;
        spec.svg = Some(svg);
        // The kernel draws these plots itself, so every front end shows `spec.svg`.
        spec.metadata.insert("composite".into(), json!(true));
        spec.metadata.insert("kernel_drawn".into(), json!(true));
        spec.metadata.insert(data.0.into(), data.1);
        if !self.ignored.is_empty() {
            spec.metadata
                .insert("ignored_options".into(), json!(self.ignored));
        }
        crate::commands::graphics::record_custom_plot_with_nodraw(
            session,
            spec,
            self.name,
            self.saving,
            self.nodraw,
        )
    }
}

/// `XSIZe()` -> `xsize`.
pub(super) fn option_word(key: &str) -> String {
    key.trim_end_matches(['(', ')', '[', ']'])
        .to_ascii_lowercase()
}

/// Text markup of the kernel's own strings: superscript, subscript and end marks taken from the
/// private use area, so no user text can contain them.
const SUP: char = '\u{E000}';
const SUB: char = '\u{E001}';
const END: char = '\u{E002}';

/// Color, width, and dash pattern of a line.
type Stroke<'a> = (&'a str, f64, Option<&'a str>);

/// Minimal SVG writer in the visual style of `commands::graphics`.
struct PlotSvg {
    body: String,
    width: f64,
}

impl PlotSvg {
    fn stroke(stroke: Option<Stroke>) -> String {
        let Some((color, width, dash)) = stroke else {
            return String::new();
        };
        let dash = dash.map_or(String::new(), |d| format!(" stroke-dasharray=\"{d}\""));
        format!(" stroke=\"{color}\" stroke-width=\"{width}\"{dash}")
    }

    /// A line from `[x1, y1]` to `[x2, y2]`; nothing where a scale is empty.
    fn line(&mut self, [x1, y1, x2, y2]: [f64; 4], stroke: Stroke) {
        if ![x1, y1, x2, y2].iter().all(|v| v.is_finite()) {
            return;
        }
        let stroke = Self::stroke(Some(stroke));
        self.body.push_str(&format!(
            "<line x1=\"{x1:.2}\" y1=\"{y1:.2}\" x2=\"{x2:.2}\" y2=\"{y2:.2}\"{stroke}/>\n"
        ));
    }

    /// A polyline (`fill` = `None`) or a filled polygon.
    fn path(&mut self, pts: &[(f64, f64)], fill: Option<&str>, stroke: Option<Stroke>) {
        // A band around a missing estimate has no place.
        if pts.len() < 2 || !pts.iter().all(|(x, y)| x.is_finite() && y.is_finite()) {
            return;
        }
        let list: Vec<String> = pts.iter().map(|(x, y)| format!("{x:.2},{y:.2}")).collect();
        let stroke = Self::stroke(stroke);
        self.body.push_str(&format!(
            "<{} points=\"{}\" fill=\"{}\"{stroke}/>\n",
            if fill.is_some() {
                "polygon"
            } else {
                "polyline"
            },
            list.join(" "),
            fill.unwrap_or("none")
        ));
    }

    /// One marker of half-width `r`.
    fn marker(&mut self, x: f64, y: f64, r: f64, style: &PlotStyle, symbol: char, color: &str) {
        let color = style.color(color);
        let r = r * style.scale();
        let (fill, stroke) = if style.hollow {
            ("#FFFFFF", Some((color, 1.25, None)))
        } else {
            (color, None)
        };
        let shape: &[(f64, f64)] = match style.symbol.unwrap_or(symbol) {
            'i' => return,
            'o' => {
                let edge = Self::stroke(stroke);
                self.body.push_str(&format!(
                    "<circle cx=\"{x:.2}\" cy=\"{y:.2}\" r=\"{r:.2}\" fill=\"{fill}\"{edge}/>\n"
                ));
                return;
            }
            's' => &[(-r, -r), (r, -r), (r, r), (-r, r)],
            't' => &[(0.0, -r), (r, r), (-r, r)],
            _ => &[(0.0, -r), (r, 0.0), (0.0, r), (-r, 0.0)],
        };
        let points: Vec<_> = shape.iter().map(|(dx, dy)| (x + dx, y + dy)).collect();
        self.path(&points, Some(fill), stroke);
    }

    /// Text with `anchor` `start`, `middle` or `end`; empty text draws nothing.
    fn text(&mut self, x: f64, y: f64, px: f64, anchor: &str, extra: &str, s: &str) {
        if s.is_empty() {
            return;
        }
        let shift = px * 0.32;
        let mut inner = String::new();
        let mut level = 0.0;
        let mut open = false;
        for ch in s.chars() {
            match ch {
                SUP | SUB | END => {
                    if open {
                        inner.push_str("</tspan>");
                    }
                    let (dy, size) = match ch {
                        SUP => (-shift, format!(" font-size=\"{:.1}\"", px * 0.7)),
                        SUB => (shift * 0.7, format!(" font-size=\"{:.1}\"", px * 0.7)),
                        _ => (-level, String::new()),
                    };
                    inner.push_str(&format!("<tspan dy=\"{dy:.2}\"{size}>"));
                    level = if ch == END { 0.0 } else { dy };
                    open = true;
                }
                '&' => inner.push_str("&amp;"),
                '<' => inner.push_str("&lt;"),
                '>' => inner.push_str("&gt;"),
                '"' => inner.push_str("&quot;"),
                c if c.is_control() => inner.push(' '),
                c => inner.push(c),
            }
        }
        if open {
            inner.push_str("</tspan>");
        }
        self.body.push_str(&format!(
            "<text x=\"{x:.2}\" y=\"{y:.2}\" font-size=\"{px:.1}\" text-anchor=\"{anchor}\"\
             {extra}>{inner}</text>\n"
        ));
    }

    /// Centred `title()`, `subtitle()` and `t1title()` lines from `y` down; returns the new `y`.
    fn head(&mut self, chrome: &PlotChrome, default_title: Option<&str>, mut y: f64) -> f64 {
        let default: Vec<String> = default_title.iter().map(|t| (*t).to_string()).collect();
        let titles = chrome.text("Title()").unwrap_or(&default);
        for line in titles {
            y += 18.0;
            let extra = format!(" font-weight=\"600\" fill=\"{INK}\"");
            self.text(self.width / 2.0, y, 15.0, "middle", &extra, line);
        }
        for key in ["SUBtitle()", "T1title()", "T2title()"] {
            for line in chrome.text(key).into_iter().flatten() {
                y += 15.0;
                let extra = format!(" fill=\"{INK_2}\"");
                self.text(self.width / 2.0, y, 12.0, "middle", &extra, line);
            }
        }
        y
    }

    /// Left-aligned note lines and captions from `y` down; returns the new `y`.
    fn foot(&mut self, chrome: &PlotChrome, default_note: &[String], mut y: f64) -> f64 {
        for key in ["B1title()", "B()", "B2title()"] {
            for line in chrome.text(key).into_iter().flatten() {
                y += 14.0;
                let extra = format!(" fill=\"{INK_2}\"");
                self.text(self.width / 2.0, y, 11.0, "middle", &extra, line);
            }
        }
        let notes = chrome.text("NOTE()").map_or(default_note, Vec::as_slice);
        for line in notes
            .iter()
            .chain(chrome.text("CAPtion()").into_iter().flatten())
        {
            y += 14.0;
            self.text(12.0, y, 11.0, "start", &format!(" fill=\"{INK_3}\""), line);
        }
        y
    }

    /// The finished standalone document.
    fn finish(self, height: f64, title: &str, command: &str) -> String {
        let esc = |s: &str| {
            let s = s
                .replace('&', "&amp;")
                .replace('<', "&lt;")
                .replace('>', "&gt;");
            s.replace(|c: char| c.is_control(), " ")
        };
        let (w, h) = (self.width.ceil(), height.ceil());
        format!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<svg xmlns=\"http://www.w3.org/2000/svg\" \
             width=\"{w}\" height=\"{h}\" viewBox=\"0 0 {w} {h}\" role=\"img\" \
             font-family=\"{FONT_SANS}\" font-size=\"11\" fill=\"{INK}\" \
             style=\"font-variant-numeric: tabular-nums\">\n<title>{}</title>\n<desc>{}</desc>\n\
             <rect class=\"rs-canvas\" width=\"{w}\" height=\"{h}\" fill=\"{CANVAS}\"/>\n\
             {}</svg>\n",
            esc(title),
            esc(command),
            self.body
        )
    }
}

/// Approximate width of `s` in the figure font.
fn plot_text_width(s: &str, px: f64) -> f64 {
    let units: f64 =
        s.chars()
            .map(|c| match c {
                SUP | SUB | END => 0.0,
                'i' | 'j' | 'l' | '.' | ',' | ':' | ';' | '|' | '\'' | '[' | ']' | '(' | ')'
                | ' ' => 0.3,
                'A'..='Z' | '%' | 'm' | 'w' => 0.72,
                c if (c as u32) < 0x2E80 => 0.56,
                _ => 1.0,
            })
            .sum();
    units * px
}

/// The `random()`, `common()`, or `fixed()` option of a plot, if given.
fn plot_model(
    opts: &PlotOpts,
    decl: &MetaDecl,
) -> Result<Option<(MetaModelKind, MetaMethod)>, SessionError> {
    let (mut model, mut method) = (None, None);
    for (key, arg) in opts {
        if matches!(*key, "RANDOM[]" | "COMMON[]" | "FIXED[]") {
            parse_model_option(&option_word(key), Some(arg), true, &mut model, &mut method)?;
        }
    }
    if method == Some(MetaMethod::Mhaenszel) && decl.datatype != "binary" {
        return Err(bad_plot_option("mhaenszel"));
    }
    let default = || default_common_fixed_method(&decl.datatype, &decl.estype);
    Ok(model.map(|kind| (kind, method.unwrap_or_else(default))))
}

/// Studies pooled by the plots, with everything a pooled fit needs.
struct MetaPool<'a> {
    es: &'a [f64],
    se: &'a [f64],
    cells: Option<Vec<[f64; 4]>>,
    estype: &'a str,
    model: MetaModelKind,
    method: MetaMethod,
    se_adj: SeAdj,
    tdist: bool,
    level: f64,
    /// `tau2(#)` (`false`) or `i2(#)` (`true`).
    fixed_tau: Option<(f64, bool)>,
    iter: Tau2Iter,
    pi_level: Option<f64>,
}

/// One pooled estimate on the effect-size scale.
#[derive(Clone)]
struct PooledFit {
    theta: f64,
    se: f64,
    lb: f64,
    ub: f64,
    p: f64,
    /// `z = -4.60, p = 0.00`.
    test: String,
    /// SE without the Knapp-Hartung adjustment (between-group test).
    raw_se: f64,
    pi: Option<(f64, f64)>,
    tau2: f64,
    i2: f64,
    h2: f64,
    /// `Q(11) = 155.80, p = 0.00`.
    q_test: String,
}

impl PooledFit {
    /// A single given estimate with its interval.
    fn given(theta: f64, se: f64, lb: f64, ub: f64) -> Self {
        Self {
            theta,
            se,
            lb,
            ub,
            p: f64::NAN,
            test: String::new(),
            raw_se: se,
            pi: None,
            tau2: f64::NAN,
            i2: f64::NAN,
            h2: f64::NAN,
            q_test: String::new(),
        }
    }
}

impl MetaPool<'_> {
    /// Pool the studies `idx` (positions into `es`).
    fn fit(&self, idx: &[usize]) -> Result<PooledFit, SessionError> {
        let es: Vec<f64> = idx.iter().map(|&i| self.es[i]).collect();
        let se: Vec<f64> = idx.iter().map(|&i| self.se[i]).collect();
        let cells: Option<Vec<[f64; 4]>> = self
            .cells
            .as_ref()
            .map(|c| idx.iter().map(|&i| c[i]).collect());
        let k = es.len();
        let run = |adj| match self.fixed_tau {
            Some((value, is_i2)) => Self::fit_known_tau2(&es, &se, value, is_i2, adj),
            None => summarize_subset(
                &es,
                &se,
                cells.as_deref(),
                self.model,
                self.method,
                self.iter.with(adj),
                self.estype,
            ),
        };
        let fit = run(self.se_adj)?;
        let sqrt_v = |f: &MetaFitResult| f.v_mat[0].sqrt();
        let raw_se = if self.se_adj == SeAdj::Default {
            sqrt_v(&fit)
        } else {
            sqrt_v(&run(SeAdj::Default)?)
        };
        let (theta, s) = (fit.b[0], sqrt_v(&fit));
        let df = (self.tdist || self.se_adj != SeAdj::Default).then_some((k - 1) as f64);
        let crit = df.map_or_else(|| z_crit(self.level), |d| t_crit(d, self.level));
        let stat = if s > 0.0 { theta / s } else { f64::NAN };
        // One study has no `t` reference distribution: `t(0) = -1.56, p = .`, with a normal
        // confidence interval.
        let p = match df {
            Some(0.0) => f64::NAN,
            _ => two_sided_tail(stat, df),
        };
        let name = df.map_or_else(|| "z".to_string(), |d| format!("t({d})"));
        // Prediction interval: `t(K - 2)` with `tau^2 + se^2`.
        let pi = self.pi_level.filter(|_| k > 2).map(|level| {
            let half = t_crit((k - 2) as f64, level) * (fit.tau2 + s * s).sqrt();
            (theta - half, theta + half)
        });
        // One study has no heterogeneity: 0% under the fixed-effects model, else missing.
        let (i2, h2) = match (k, self.model) {
            (1, MetaModelKind::Fixed) => (0.0, 1.0),
            (1, _) if self.fixed_tau.is_none() => (f64::NAN, f64::NAN),
            _ => (fit.i2, fit.h2),
        };
        Ok(PooledFit {
            theta,
            se: s,
            lb: theta - crit * s,
            ub: theta + crit * s,
            p,
            test: format!("{name} = {}, p = {}", fixed2(stat), fixed2(p)),
            raw_se,
            pi,
            tau2: fit.tau2,
            i2,
            h2,
            q_test: format!(
                "Q({}) = {}, p = {}",
                fit.df_q,
                fixed2(fit.q),
                fixed2(fit.p_q)
            ),
        })
    }

    /// Random-effects fit at a user-specified `tau^2` (or `I^2`).
    fn fit_known_tau2(
        es: &[f64],
        se: &[f64],
        value: f64,
        is_i2: bool,
        se_adj: SeAdj,
    ) -> Result<MetaFitResult, SessionError> {
        let k = es.len();
        let singular = || SessionError::runtime(430, "singular design matrix in meta model");
        let ones = vec![1.0; k];
        let v: Vec<f64> = se.iter().map(|s| s * s).collect();
        let mut fit = summarize_slice(
            es,
            se,
            MetaModelKind::Common,
            MetaMethod::Invvariance,
            SeAdj::Default,
        )?;
        // Typical within-study variance `(K - 1) / tr(P)`; there is none (and no `H^2`) unless two
        // studies have a sampling variance.
        let exact = fit.b[0].is_nan();
        let trace = if exact {
            0.0
        } else {
            let base = eval_meta_wls(&ones, es, &v, k, 1, 0.0).ok_or_else(singular)?;
            base.tr_p
        };
        let s2 = if trace > 0.0 {
            (k - 1) as f64 / trace
        } else {
            f64::NAN
        };
        fit.tau2 = if is_i2 {
            s2 * value / (100.0 - value)
        } else {
            value
        };
        fit.i2 = if is_i2 {
            value
        } else {
            100.0 * value / (value + s2)
        };
        fit.h2 = 1.0 + fit.tau2 / s2;
        if fit.tau2.is_nan() || (exact && fit.tau2 == 0.0) {
            (fit.b, fit.v_mat) = (vec![f64::NAN], vec![f64::NAN]);
            return Ok(fit);
        }
        let wls = eval_meta_wls(&ones, es, &v, k, 1, fit.tau2).ok_or_else(singular)?;
        let qkh = if k > 1 {
            wls.q_val / (k - 1) as f64
        } else {
            1.0
        };
        let scale = match se_adj {
            SeAdj::Default => 1.0,
            SeAdj::Khartung => qkh,
            SeAdj::TruncatedKhartung => qkh.max(1.0),
        };
        fit.v_mat = wls.xtwx_inv.iter().map(|c| c * scale).collect();
        fit.b = wls.b;
        Ok(fit)
    }

    /// Percent weight of the studies `idx` under the active model and method.
    fn weights(&self, idx: &[usize]) -> Vec<f64> {
        let raw: Vec<f64> = if let Some(cells) = &self.cells {
            idx.iter()
                .map(|&i| mh_weight(cells[i], self.estype))
                .collect()
        } else {
            let es: Vec<f64> = idx.iter().map(|&i| self.es[i]).collect();
            let se: Vec<f64> = idx.iter().map(|&i| self.se[i]).collect();
            let tau2 = weighting_tau2(&es, &se, self.model, self.method);
            se.iter().map(|s| 1.0 / (s * s + tau2)).collect()
        };
        // Black-box Stata 19.5: a study without sampling variance has no weight (`.`), and the
        // others share 100%.
        let total: f64 = raw.iter().filter(|w| w.is_finite()).sum();
        let share = |w: &f64| w.is_finite().then(|| 100.0 * w / total);
        raw.iter().map(|w| share(w).unwrap_or(f64::NAN)).collect()
    }
}

/// `%4.2f`, with `.` for a missing value.
fn fixed2(v: f64) -> String {
    plot_number(v, "%9.2f")
}

/// Fixed-effect Cochran `Q` between group summaries: `Q_b(2) = 23.94, p = 0.00`. A group without
/// an estimate still counts in the degrees of freedom.
fn between_group_test(fits: &[PooledFit]) -> String {
    let weighted = |f: &PooledFit| (1.0 / (f.raw_se * f.raw_se), f.theta);
    let groups: Vec<(f64, f64)> = (fits.iter().map(weighted))
        .filter(|(w, _)| w.is_finite())
        .collect();
    let sum: f64 = groups.iter().map(|(w, _)| w).sum();
    let mean = groups.iter().map(|(w, theta)| w * theta).sum::<f64>() / sum;
    let q: f64 = match groups.as_slice() {
        [] => f64::NAN,
        some => some
            .iter()
            .map(|(w, theta)| w * (theta - mean).powi(2))
            .sum(),
    };
    let df = fits.len() - 1;
    let p = if df > 0 {
        chi2_tail(df as f64, q)
    } else {
        f64::NAN
    };
    format!(
        "Test of group differences: Q{SUB}b{END}({df}) = {}, p = {}",
        fixed2(q),
        fixed2(p)
    )
}

/// Display scale of the effect sizes. The axis stays linear in the effect-size metric, so
/// `exp()` plots on a log axis.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum EsScale {
    Identity,
    Exp,
    Tanh,
    Invlogit,
    Efficacy,
}

impl EsScale {
    pub(super) fn apply(self, x: f64) -> f64 {
        match self {
            Self::Identity => x,
            Self::Exp => x.exp(),
            Self::Tanh => x.tanh(),
            Self::Invlogit => 1.0 / (1.0 + (-x).exp()),
            Self::Efficacy => 1.0 - x.exp(),
        }
    }

    /// Displayed standard error of an estimate. Black-box Stata 19.5: scaled by the derivative of
    /// `exp` and `efficacy` but by the square root of the derivative of `tanh` and `invlogit`.
    pub(super) fn se(self, theta: f64, se: f64) -> f64 {
        let shown = self.apply(theta);
        match self {
            Self::Identity => se,
            Self::Exp | Self::Efficacy => se * theta.exp(),
            Self::Tanh => se * (1.0 - shown * shown).sqrt(),
            Self::Invlogit => se * (shown * (1.0 - shown)).sqrt(),
        }
    }

    /// `r(transf)` and `r(invtransf)`.
    pub(super) fn functions(self) -> (&'static str, &'static str) {
        match self {
            Self::Identity => ("@", "atanh(@)"),
            Self::Exp => ("exp(@)", "log(@)"),
            Self::Tanh => ("tanh(@)", "atanh(@)"),
            Self::Invlogit => ("invlogit(@)", "logit(@)"),
            Self::Efficacy => ("-expm1(@)", "log1m(@)"),
        }
    }

    /// Axis position of an effect size (`Efficacy` decreases in it, so its axis is mirrored).
    fn linear(self, x: f64) -> f64 {
        if self == Self::Efficacy { -x } else { x }
    }

    /// Axis position of a displayed value; `NaN` outside the scale's range.
    fn position(self, shown: f64) -> f64 {
        match self {
            Self::Identity => shown,
            Self::Exp => shown.ln(),
            Self::Tanh => shown.atanh(),
            Self::Invlogit => (shown / (1.0 - shown)).ln(),
            Self::Efficacy => -(1.0 - shown).ln(),
        }
    }

    /// Displayed `(lower, upper)` of an interval on the effect-size scale.
    pub(super) fn interval(self, lb: f64, ub: f64) -> (f64, f64) {
        if self == Self::Efficacy {
            (self.apply(ub), self.apply(lb))
        } else {
            (self.apply(lb), self.apply(ub))
        }
    }

    fn ticks(self, axis: &PlotAxis, lo: f64, hi: f64) -> Vec<(f64, String)> {
        let shown = |v: f64| plot_number(v, axis.format.as_deref().unwrap_or("%9.2f"));
        if self == Self::Identity {
            return axis.ticks(lo, hi);
        }
        if let Some(labels) = &axis.labels {
            return labels
                .iter()
                .map(|(v, l)| (self.position(*v), l.clone().unwrap_or_else(|| shown(*v))))
                .filter(|(p, _)| p.is_finite())
                .collect();
        }
        if self == Self::Exp {
            // Powers of two (`1/8 1/4 1/2 1`), thinned to every 2nd, 4th, ... when many fit.
            let ln2 = std::f64::consts::LN_2;
            let (a, b) = (
                (lo / ln2 - 1e-9).ceil() as i64,
                (hi / ln2 + 1e-9).floor() as i64,
            );
            let mut step = 1;
            while (b - a) / step >= 5 {
                step *= 2;
            }
            let powers: Vec<i64> = (a..=b).filter(|e| e.rem_euclid(step) == 0).collect();
            if powers.len() > 1 {
                let tick = |e: i64| {
                    let label = if e < 0 && e > -53 {
                        format!("1/{}", 1i64 << -e)
                    } else {
                        plot_number((e as f64).exp2(), "%9.0g")
                    };
                    (e as f64 * ln2, label)
                };
                return powers.into_iter().map(tick).collect();
            }
        }
        round_values(lo, hi, axis.count.unwrap_or(5))
            .into_iter()
            .map(|p| (p, shown(self.apply(self.linear(p)))))
            .collect()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ForestCol {
    Id,
    Plot,
    /// The estimate, its limits, or its SE.
    Est,
    Weight,
    Pvalue,
    /// Studies in a `subgroup()` level.
    Size,
    /// A dataset variable.
    Var,
}

/// One displayed column.
#[derive(Debug, Clone)]
struct ForestColumn {
    kind: ForestCol,
    /// Every name `columnopts()` may use for it (`_a`, `_data1`, `_data`).
    names: Vec<String>,
    var: Option<String>,
    /// The numbers in one cell: `_esci` shows `_es`, `_lb`, and `_ub`, each with its own format.
    parts: Vec<ForestPart>,
    /// SVG text anchor.
    anchor: &'static str,
}

/// One number of a cell (`_es`, `_lb`, `_ub`, `_se`) with its `columnopts()` heading, format, and
/// mask.
#[derive(Debug, Clone)]
struct ForestPart {
    name: String,
    supertitle: Vec<String>,
    title: Vec<String>,
    format: Option<String>,
    /// The text before the number, its format, and the text after it.
    mask: Option<(String, String, String)>,
}

/// Values a column can show in one row.
#[derive(Default)]
struct ForestCells<'a> {
    row: Option<usize>,
    fit: Option<&'a PooledFit>,
    weight: Option<f64>,
    p: Option<f64>,
    size: Option<usize>,
}

/// The label of `var`, or its name.
fn plot_var_title(session: &StataSession, var: &str) -> String {
    let label = session
        .dataset()
        .variable(var)
        .and_then(|v| v.label.clone());
    label
        .filter(|l| !l.is_empty())
        .unwrap_or_else(|| var.to_string())
}

/// Text that `var`'s value label gives `x`: `Some(None)` when it does not name `x`, and `None`
/// when the variable has no value label.
fn plot_value_label<'a>(session: &'a StataSession, var: &str, x: f64) -> Option<Option<&'a str>> {
    let ds = session.dataset();
    let labels = ds
        .value_labels()
        .get(ds.variable(var)?.value_label_name.as_ref()?)?;
    let whole = x.fract() == 0.0 && x.abs() < f64::from(i32::MAX);
    Some(
        labels
            .get(&(x as i32))
            .filter(|_| whole)
            .map(String::as_str),
    )
}

/// Text of `var` in dataset row `row`: its value label or its display format.
fn plot_cell_text(session: &StataSession, var: &str, row: usize, fmt: Option<&str>) -> String {
    let Some(v) = session.dataset().variable(var) else {
        return String::new();
    };
    match v.data().get(row) {
        Some(StataValue::Numeric(StataNum::Finite(x))) => {
            match (fmt, plot_value_label(session, var, x)) {
                (None, Some(Some(text))) => text.to_string(),
                _ => plot_number(x, fmt.unwrap_or(&v.display_format)),
            }
        }
        value => string_value(value.as_ref()).unwrap_or_else(|| ".".to_string()),
    }
}

/// Group value of `var` in dataset row `row`: its value label or the unformatted number, and
/// `unlabeled` for a level that the variable's value label does not name.
pub(super) fn plot_group_text(
    session: &StataSession,
    var: &str,
    row: usize,
    unlabeled: Option<&str>,
) -> String {
    let value = session.dataset().variable(var).map(|v| v.data().get(row));
    let Some(Some(StataValue::Numeric(StataNum::Finite(x)))) = value else {
        return plot_cell_text(session, var, row, None);
    };
    match (plot_value_label(session, var, x), unlabeled) {
        (Some(Some(text)), _) | (Some(None), Some(text)) => text.to_string(),
        _ => plot_number(x, "%9.0g"),
    }
}

/// How the studies of a forest plot are analysed.
/// What `eform`, `or`, `rr`, `transform()`, and `correlation` say about the display.
pub(super) struct EsDisplay {
    pub scale: EsScale,
    /// Heading of the effect sizes, where `{}` stands for `ES` or, when every row is a pooled
    /// estimate, `theta`.
    pub title: String,
    /// The scale comes from `transform()` or `correlation`, not from `eform`, `or`, or `rr`.
    pub transformed: bool,
    /// `title` is the label typed in `transform()`.
    pub own_label: bool,
}

impl EsDisplay {
    /// Take the display options out of `raw`; also returns the other options.
    pub(super) fn parse(
        decl: &MetaDecl,
        raw: &str,
    ) -> Result<(Self, Vec<OptionToken>), SessionError> {
        let blank = |arg: &str| arg.trim().replace('"', "").is_empty();
        let (mut own, mut others) = (Vec::new(), Vec::new());
        for tok in split_option_tokens(raw) {
            match match_plot_option(&[DISPLAY_OPTS], &tok.name, tok.arg.is_some()) {
                // Black-box Stata 19.5: empty arguments say nothing, on any effect size.
                Ok("EFORM[]" | "TRANSForm()") if tok.arg.as_deref().is_some_and(blank) => {}
                Ok(key) => own.push((key, tok.arg.unwrap_or_default())),
                Err(_) => others.push(tok),
            }
        }
        let mut out = Self {
            scale: EsScale::Identity,
            title: decl.eslabel.clone(),
            transformed: false,
            own_label: false,
        };
        let estype = decl.estype.as_str();
        let (key, arg) = match own.as_slice() {
            [] => return Ok((out, others)),
            [one] => one,
            [(a, x), (b, y), ..] if a == b && x.is_empty() == y.is_empty() => {
                return Err(bad_plot_option(&option_word(a)));
            }
            [(a, _), (b, _), ..] => return Err(plot_conflict(a, b)),
        };
        match *key {
            // Correlations are shown as they are.
            "CORRelation" if estype == "correlation" => {}
            "TRANSForm()" => {
                (out.scale, out.title, out.own_label) = parse_plot_transform(arg, estype)?;
                out.transformed = true;
            }
            "CORRelation" if estype == "fisherz" => {
                (out.scale, out.title, _) = parse_plot_transform("corr", estype)?;
                out.transformed = true;
            }
            _ => {
                let allowed = match *key {
                    "OR" => estype == "lnoratio",
                    "RR" => estype == "lnrratio",
                    "EFORM[]" => {
                        matches!(estype, "Generic" | "lnoratio" | "lnrratio" | "lnorpeto")
                    }
                    _ => false,
                };
                if !allowed {
                    return Err(bad_plot_option(&option_word(key)));
                }
                out.scale = EsScale::Exp;
                out.title = if arg.is_empty() {
                    eform_title(decl)
                } else {
                    arg.replace('"', "")
                };
            }
        }
        Ok((out, others))
    }
}

/// How the studies of a forest plot are analysed.
#[derive(Debug, Clone, PartialEq)]
enum ForestMode {
    Standard,
    /// `subgroup()`: one variable gives study rows by group, several give one row per level.
    Subgroup(Vec<String>),
    /// `cumulative(var[, desc by(byvar)])`.
    Cumulative {
        var: String,
        desc: bool,
        by: Option<String>,
    },
    LeaveOneOut,
}

/// Parsed `meta forestplot` options.
struct ForestSpec {
    mode: ForestMode,
    sort: Vec<String>,
    sort_desc: bool,
    show: EsDisplay,
    crop: (f64, f64),
    /// `None` = no reference line at no effect.
    nullref: Option<(PlotStyle, Vec<String>, Vec<String>)>,
    esref: Option<PlotStyle>,
    /// Flags given (`NOOHETstats`, `NOOVERall`, ...).
    flags: BTreeSet<&'static str>,
    cibind: (&'static str, &'static str),
    sebind: (&'static str, &'static str),
    study: PlotStyle,
    omarker: PlotStyle,
    gmarker: PlotStyle,
    ci: PlotStyle,
    hrule: PlotStyle,
    pi: PlotStyle,
    inside: Option<PlotStyle>,
    customs: Vec<(f64, f64, f64, String, PlotStyle)>,
    /// Replacement text of the statistics lines (`ohetstatstext()`, `ghetstats1text()`).
    line_text: BTreeMap<String, String>,
    columnopts: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ForestMark {
    None,
    /// Square, sized by the study's weight.
    Study,
    /// Circle of a cumulative, leave-one-out, or by-level estimate.
    Pooled,
    Group,
    Overall,
    Custom(usize),
}

/// One row of the table.
struct ForestRow {
    label: String,
    bold: bool,
    /// Extra space above the row.
    gap: bool,
    cells: Vec<String>,
    mark: ForestMark,
    /// `[es, se, lb, ub]` on the effect-size scale.
    est: Option<[f64; 4]>,
    pi: Option<(f64, f64)>,
    weight: Option<f64>,
    p: Option<f64>,
}

impl ForestRow {
    fn text(label: String) -> Self {
        Self {
            label,
            bold: false,
            gap: false,
            cells: Vec::new(),
            mark: ForestMark::None,
            est: None,
            pi: None,
            weight: None,
            p: None,
        }
    }
}

/// `(prefix, if, in)` of a plot command; weights are not allowed (`r(101)`).
#[allow(clippy::type_complexity)]
fn plot_qualifiers(
    main: &str,
) -> Result<(String, Option<String>, Option<crate::commands::InRange>), SessionError> {
    let (prefix, if_expr, in_range) = extract_if_in(main)?;
    if prefix.contains('[') {
        return Err(SessionError::runtime(101, "weights not allowed"));
    }
    Ok((prefix, if_expr, in_range))
}

fn plot_level(raw: &str) -> Result<f64, SessionError> {
    raw.trim()
        .parse::<f64>()
        .ok()
        .filter(|v| (10.0..=99.99).contains(v))
        .ok_or_else(|| SessionError::runtime(198, "level() must be between 10 and 99.99 inclusive"))
}

/// `varlist[, asc|desc]` of `sort()` and `cumulative()`: names, `descending`, `by()`.
fn parse_order_arg(
    session: &StataSession,
    raw: &str,
    allow_by: bool,
) -> Result<(Vec<String>, bool, Option<String>), SessionError> {
    let (main, sub) = split_options(raw);
    let table = if allow_by {
        "ASCending DESCending BY()"
    } else {
        "ASCending DESCending"
    };
    let opts = parse_plot_opts(&[table], sub)?;
    let has = |k: &str| opts.iter().any(|(key, _)| *key == k);
    if has("ASCending") && has("DESCending") {
        return Err(bad_plot_option("ascending descending"));
    }
    if main.trim_start().starts_with('-') {
        return Err(SessionError::runtime(198, format!("{main} invalid name")));
    }
    let one = |what: &str, raw: &str| {
        let vars = crate::commands::resolve_varlist(session.dataset(), raw, false)?;
        match vars.as_slice() {
            [v] => Ok(v.clone()),
            _ => Err(SessionError::runtime(
                103,
                format!("{what}: too many variables specified"),
            )),
        }
    };
    let by = match opts.iter().find(|(k, _)| *k == "BY()") {
        Some((_, v)) => Some(one("by()", v)?),
        None => None,
    };
    let vars = if allow_by {
        vec![one("cumulative()", main)?]
    } else {
        crate::commands::resolve_varlist(session.dataset(), main, false)?
    };
    Ok((vars, has("DESCending"), by))
}

/// `exp`, `"label": corr`, ... of `transform()`: the scale and its column heading, where `{}`
/// stands for `ES` or, when every row is a pooled estimate, `theta`; and whether the user typed it.
fn parse_plot_transform(raw: &str, estype: &str) -> Result<(EsScale, String, bool), SessionError> {
    let raw = raw.replace('"', "");
    let (label, func) = match raw.split_once(':') {
        Some((label, func)) => (single_spaced(label), func.trim()),
        None => (String::new(), raw.trim()),
    };
    let (scale, title) = match func {
        "exp" => match estype {
            "lnoratio" => (EsScale::Exp, "Odds ratio"),
            "lnrratio" => (EsScale::Exp, "Risk ratio"),
            _ => (EsScale::Exp, "exp({})"),
        },
        // Correlations are already on the correlation scale.
        "corr" if estype == "correlation" => (EsScale::Identity, "Correlation"),
        // Black-box Stata 19.5: other effect sizes need their own label to use `corr`.
        "corr" if !label.is_empty() || matches!(estype, "Generic" | "fisherz") => {
            (EsScale::Tanh, "Correlation")
        }
        "tanh" => (EsScale::Tanh, "tanh({})"),
        "invlogit" => (EsScale::Invlogit, "invlogit({})"),
        "efficacy" => (EsScale::Efficacy, "Efficacy"),
        _ => return Err(bad_plot_option(&format!("transform({raw})"))),
    };
    let own = !label.is_empty();
    let title = if own { label } else { title.to_string() };
    Ok((scale, title, own))
}

/// Heading of `eform`, `or`, and `rr`: a declared `eslabel()` inside `exp()`, or else the effect
/// size's own name when it is a log ratio.
fn eform_title(decl: &MetaDecl) -> String {
    match (decl.estype.as_str(), decl.eslabel.as_str()) {
        ("lnoratio", "Log odds-ratio") => "Odds ratio".to_string(),
        ("lnorpeto", "Log Peto's OR") => "Peto's OR".to_string(),
        ("lnrratio", "Log risk-ratio") => "Risk ratio".to_string(),
        (_, "Effect size") => "exp(ES)".to_string(),
        (_, label) => format!("exp({label})"),
    }
}

fn plot_conflict(a: &str, b: &str) -> SessionError {
    SessionError::runtime(
        184,
        format!(
            "options {} and {} may not be combined",
            option_word(a),
            option_word(b)
        ),
    )
}

/// Pairs of `meta forestplot` options that Stata 19.5 rejects with `r(184)`.
const FOREST_CONFLICTS: &[(&str, &str)] = &[
    ("TAU2()", "I2()"),
    ("SE()", "TDISTribution"),
    ("SUBGRoup()", "CUMULative()"),
    ("SUBGRoup()", "LEAVEONEout"),
    ("CUMULative()", "LEAVEONEout"),
];

/// Everything `meta forestplot`'s options say.
struct ForestOptions {
    spec: ForestSpec,
    chrome: PlotChrome,
    model: MetaModelKind,
    method: MetaMethod,
    level: f64,
    se_adj: SeAdj,
    tdist: bool,
    fixed_tau: Option<(f64, bool)>,
    iter: Tau2Iter,
    pi_level: Option<f64>,
    /// Whether an option of the x axis is given.
    x_axis: bool,
}

#[allow(clippy::too_many_lines)]
fn parse_forest_options(
    session: &StataSession,
    decl: &MetaDecl,
    opts_raw: &str,
) -> Result<ForestOptions, SessionError> {
    let (show, others) = EsDisplay::parse(decl, opts_raw)?;
    let mut spec = ForestSpec {
        mode: ForestMode::Standard,
        sort: Vec::new(),
        sort_desc: false,
        show,
        crop: (f64::NAN, f64::NAN),
        nullref: None,
        esref: None,
        flags: BTreeSet::new(),
        cibind: ("[", "]"),
        sebind: ("(", ")"),
        study: PlotStyle::default(),
        omarker: PlotStyle::default(),
        gmarker: PlotStyle::default(),
        ci: PlotStyle::default(),
        hrule: PlotStyle::default(),
        pi: PlotStyle::default(),
        inside: None,
        customs: Vec::new(),
        line_text: BTreeMap::new(),
        columnopts: Vec::new(),
    };
    // `ghetstats1text("...")` and its siblings carry the group number in the option name.
    let mut plain = Vec::new();
    for tok in others {
        let numbered = ["ghetstats", "gwhomtest", "gbhomtest", "gsigtest"]
            .iter()
            .any(|p| {
                tok.name
                    .strip_prefix(p)
                    .and_then(|r| r.strip_suffix("text"))
                    .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
            });
        match (&tok.arg, numbered) {
            (Some(arg), true) => {
                let text = plot_text(arg)?.join(" ");
                if !spec.line_text.contains_key(&tok.name) {
                    spec.line_text.insert(tok.name.clone(), text);
                } else if !tok.name.starts_with("gwhomtest") {
                    return Err(bad_plot_option(&tok.name));
                }
            }
            _ => plain.push(tok.raw),
        }
    }
    let tables = [FOREST_OPTS, GRAPH_OPTS, TITLE_OPTS];
    let opts = parse_command_opts(&tables, &plain.join(" "))?;
    let has = |k: &str| opts.iter().any(|(key, _)| *key == k);
    if let Some((a, b)) = FOREST_CONFLICTS.iter().find(|(a, b)| has(a) && has(b)) {
        return Err(plot_conflict(a, b));
    }
    let model_opt = plot_model(&opts, decl)?;
    let (model, method) = model_opt.unwrap_or((decl.model, decl.method));
    validate_method_for_decl(method, &decl.datatype, &decl.estype)
        .map_err(|_| bad_plot_option(method.stata_name()))?;

    let mut chrome = PlotChrome::default();
    let mut level = decl.level;
    let mut se_adj = SeAdj::Default;
    let mut fixed_tau = None;
    let mut iter = Tau2Iter::default();
    let mut pi_level = None;
    for (key, arg) in &opts {
        let arg = arg.as_str();
        let bad_arg = || bad_plot_option(&format!("{}({arg})", option_word(key)));
        match *key {
            "RANDOM[]" | "COMMON[]" | "FIXED[]" | "TDISTribution" | "NOMETASHOW" | "METASHOW" => {}
            "TAU2()" | "I2()" => {
                let v = arg.trim().parse::<f64>().map_err(|_| {
                    SessionError::runtime(7, format!("'{arg}' found where number expected"))
                })?;
                let is_i2 = *key == "I2()";
                if !(v >= 0.0 && v.is_finite()) || (is_i2 && v >= 100.0) {
                    return Err(bad_arg());
                }
                fixed_tau = Some((v, is_i2));
            }
            "PREDINTerval[]" => {
                let (num, sub) = split_options(arg);
                spec.pi = PlotStyle::parse(sub)?;
                // Black-box Stata 19.5: the default is 95 whatever `level()` or `set level` say.
                pi_level = Some(if num.trim().is_empty() {
                    DEFAULT_CONFIDENCE_LEVEL
                } else {
                    plot_level(num)?
                });
            }
            "SE()" => {
                se_adj = parse_se_option(Some(arg))?;
            }
            "SUBGRoup()" => {
                let vars = crate::commands::resolve_varlist(session.dataset(), arg, false)?;
                spec.mode = ForestMode::Subgroup(vars);
            }
            "CUMULative()" => {
                let (vars, desc, by) = parse_order_arg(session, arg, true)?;
                let var = vars.into_iter().next().unwrap_or_default();
                let col = session.dataset().variable(&var);
                if col.is_some_and(|v| !v.data().is_numeric()) {
                    return Err(SessionError::runtime(
                        109,
                        format!("string variable {var} not allowed in cumulative()"),
                    ));
                }
                spec.mode = ForestMode::Cumulative { var, desc, by };
            }
            "LEAVEONEout" => spec.mode = ForestMode::LeaveOneOut,
            "SORT()" => (spec.sort, spec.sort_desc, _) = parse_order_arg(session, arg, false)?,
            "Level()" => level = plot_level(arg)?,
            "NULLREFline[]" => {
                let extra = "FAVORSLeft() FAVORSRight()";
                let mut style = PlotStyle::default();
                let (mut left, mut right) = (Vec::new(), Vec::new());
                for (k, a) in parse_plot_opts(&[extra, STYLE_OPTS], arg)? {
                    match k {
                        "FAVORSLeft()" => left = plot_text(&a)?,
                        "FAVORSRight()" => right = plot_text(&a)?,
                        _ => {
                            style.take(k, &a);
                        }
                    }
                }
                spec.nullref = Some((style, left, right));
            }
            "ESREFline[]" => spec.esref = Some(PlotStyle::parse(arg)?),
            "CROP()" => {
                let v = plot_numbers(arg, 2, true)?;
                spec.crop = (v[0], v[1]);
            }
            "HRULEopts()" => spec.hrule = PlotStyle::parse(arg)?,
            "COLumnopts()" => spec.columnopts.push(arg.to_string()),
            "CIBIND()" | "SEBIND()" => {
                let bind = if *key == "CIBIND()" {
                    &mut spec.cibind
                } else {
                    &mut spec.sebind
                };
                match arg.split_whitespace().next().unwrap_or_default() {
                    "brackets" => *bind = ("[", "]"),
                    "none" => *bind = ("", ""),
                    w if abbrev(w, "parentheses", 5) => *bind = ("(", ")"),
                    _ => return Err(bad_arg()),
                }
            }
            "ITEMopts()" | "BODYopts()" | "COLTItleopts()" | "GROUPopts()" | "OVERALLopts()" => {
                parse_plot_opts(&[TEXT_OPTS], arg)?;
                chrome.ignored.push(option_word(key));
            }
            "MARKeropts()" => spec.study = PlotStyle::parse(arg)?,
            "OMARKeropts()" => spec.omarker = PlotStyle::parse(arg)?,
            "GMARKeropts()" => spec.gmarker = PlotStyle::parse(arg)?,
            // Black-box Stata 19.5: unknown `insidemarker()` styling is accepted.
            "INSIDEMARKer[]" => spec.inside = Some(PlotStyle::parse(arg).unwrap_or_default()),
            "CIOPts()" => spec.ci = PlotStyle::parse(arg)?,
            "OHETSTATSText()" | "OHOMTESTTEXT()" | "OSIGTESTTEXT()" => {
                let text = plot_text(arg)?.join(" ");
                spec.line_text.insert(option_word(key), text);
            }
            "CUSTOMOVERall()" => {
                let (nums, sub) = split_options(arg);
                let v = plot_numbers(nums, 3, false)?;
                if !(v[1] <= v[0] && v[0] <= v[2]) {
                    return Err(bad_arg());
                }
                let mut label = format!("Custom {}", spec.customs.len() + 1);
                let mut style = PlotStyle::default();
                // Black-box Stata 19.5: unknown suboptions are accepted.
                for tok in split_option_tokens(sub) {
                    let a = tok.arg.unwrap_or_default();
                    if tok.name == "label" {
                        label = plot_text(&a)?.join(" ");
                    } else if let Ok(k) = match_plot_option(&[STYLE_OPTS], &tok.name, true) {
                        style.take(k, &a);
                    }
                }
                spec.customs.push((v[0], v[1], v[2], label, style));
            }
            "ITERate()" | "TOLerance()" | "NRTOLerance()" | "FROM()" => {
                iter.take(&option_word(key), Some(arg))?;
            }
            "NONRTOLerance" | "SHOWTRACE" => {
                iter.take(&option_word(key), None)?;
            }
            // Black-box Stata 19.5: `meta forestplot` ignores `legend()`, valid or not.
            "LEGend()" => chrome.ignored.push("legend".to_string()),
            k if in_table(FOREST_OPTS, k) => {
                spec.flags.insert(k);
            }
            k => chrome.take(k, arg)?,
        }
    }

    // Combinations Stata 19.5 rejects.
    let not_random = model != MetaModelKind::Random;
    if not_random && (fixed_tau.is_some() || se_adj != SeAdj::Default) {
        return Err(if model_opt.is_some() {
            plot_conflict("common", "tau2(), i2(), or se()")
        } else {
            bad_plot_option("tau2(), i2(), or se()")
        });
    }
    if spec.mode != ForestMode::Standard && (fixed_tau.is_some() || has("TDISTribution")) {
        return Err(plot_conflict("subgroup", "tau2(), i2(), or tdistribution"));
    }
    if pi_level.is_some() && spec.mode.pooled_rows() {
        return Err(plot_conflict("PREDINTerval[]", "subgroup"));
    }
    if pi_level.is_some() && not_random {
        return Err(bad_plot_option("predinterval()"));
    }
    let refused: &[&str] = match &spec.mode {
        ForestMode::Cumulative { by: None, .. } => {
            &["INSIDEMARKer[]", "NOOVERall", "CUSTOMOVERall()", "SORT()"]
        }
        ForestMode::Cumulative { .. } => &[
            "INSIDEMARKer[]",
            "NOOVERall",
            "CUSTOMOVERall()",
            "SORT()",
            "ESREFline[]",
        ],
        ForestMode::LeaveOneOut => &["INSIDEMARKer[]", "NOOVERall", "CUSTOMOVERall()"],
        ForestMode::Subgroup(vars) if vars.len() > 1 => &[
            "INSIDEMARKer[]",
            "NOGHETstats",
            "NOGWHOMtests",
            "NOGSIGtests",
            "SORT()",
        ],
        _ => &[],
    };
    if let Some(k) = refused.iter().find(|k| has(k)) {
        return Err(bad_plot_option(&option_word(k)));
    }
    if has("NOMARKers") && has("NOWMARKers") {
        return Err(bad_plot_option("nowmarkers"));
    }
    if iter.given && fixed_tau.is_some() {
        return Err(SessionError::runtime(498, "tau2() and i2() do not iterate"));
    }
    iter.check(model, method)?;
    Ok(ForestOptions {
        spec,
        chrome,
        model,
        method,
        level,
        se_adj,
        tdist: has("TDISTribution"),
        fixed_tau,
        iter,
        pi_level,
        x_axis: opts
            .iter()
            .any(|(k, _)| (k.starts_with('X') || k.starts_with("TTi")) && *k != "XSIZe()"),
    })
}

/// The studies of a forest plot. Black-box Stata 19.5: those for which a variable of the data that
/// were declared is missing now, or is a string, are left out.
fn forest_sample(
    session: &StataSession,
    decl: &MetaDecl,
    (if_expr, in_range): (Option<&str>, Option<&InRange>),
) -> Result<MetaSample, SessionError> {
    let sample = collect_meta_sample(session, if_expr, in_range)?;
    let ds = session.dataset();
    let sources = crate::commands::resolve_varlist(ds, &decl.datavars, true)?;
    let known = |row: usize, name: &String| {
        let value = ds.variable(name).and_then(|v| v.data().get_num(row));
        matches!(value, Some(StataNum::Finite(_)))
    };
    let (rows, es, se) = sample;
    let kept = (rows.into_iter().zip(es).zip(se))
        .filter(|((row, _), _)| sources.iter().all(|name| known(*row, name)));
    let mut out = (Vec::new(), Vec::new(), Vec::new());
    for ((row, es), se) in kept {
        out.0.push(row);
        out.1.push(es);
        out.2.push(se);
    }
    if out.0.is_empty() {
        return Err(SessionError::runtime(2000, "no observations"));
    }
    Ok(out)
}

/// `meta forestplot [columns] [if] [in] [, options]`: the table of studies, pooled estimates and
/// heterogeneity statistics beside a plot of the effect sizes, registered as a session graph.
pub(super) fn exec_meta_forestplot(
    session: &mut StataSession,
    rest: &str,
) -> Result<(), SessionError> {
    // Black-box Stata 19.5: `meta forestplot` clears `r()` first and posts nothing.
    session.r_returns_mut().clear();
    let decl = read_meta_decl(session)?;
    // Black-box Stata 19.5: the declared data must still be in the dataset.
    crate::commands::resolve_varlist(session.dataset(), &decl.datavars, true)?;
    let (main_raw, opts_raw) = split_options(rest);
    let (_, if_expr, in_range) = plot_qualifiers(main_raw)?;
    let plot = |session: &mut StataSession| {
        forest_sample(session, &decl, (if_expr.as_deref(), in_range.as_ref()))?;
        let opt = parse_forest_options(session, &decl, opts_raw)?;
        plot_forest(session, &decl, rest, opt)
    };
    let typed = split_option_tokens(opts_raw);
    let filled = |arg: &Option<String>| arg.as_ref().is_some_and(|a| !a.trim().is_empty());
    if !typed.iter().any(|t| t.name == "sort" && filled(&t.arg)) {
        return plot(session);
    }
    // Black-box Stata 19.5: `sort()` declares the data anew for the plot, so effect sizes, study
    // labels, and study sizes follow the current values. It needs the study numbers, and the study
    // labels unless `studylabel()` makes them. Only errors in these options come first.
    let made = match decl.studylabel.as_str() {
        "" | "Generic" => "_meta_id _meta_studylabel",
        _ => "_meta_id",
    };
    crate::commands::resolve_varlist(session.dataset(), made, false)?;
    let first = typed
        .iter()
        .filter(|t| matches!(t.name.as_str(), "sort" | "level" | "cumulative"));
    let first: Vec<&str> = first.map(|t| t.raw.as_str()).collect();
    parse_forest_options(session, &decl, &first.join(" "))?;
    let data = session.dataset().clone();
    let shown = session.output_enabled();
    session.set_output_enabled(false);
    let declared = super::exec_meta_update(session, "");
    session.set_output_enabled(shown);
    let done = declared.and_then(|()| plot(session));
    session.set_dataset(data);
    done
}

fn plot_forest(
    session: &mut StataSession,
    decl: &MetaDecl,
    rest: &str,
    mut opt: ForestOptions,
) -> Result<(), SessionError> {
    let (cols_raw, if_expr, in_range) = plot_qualifiers(split_options(rest).0)?;
    let columns = forest_columns(
        session,
        decl,
        &cols_raw,
        &opt.spec,
        opt.level,
        &mut opt.chrome.ignored,
    )?;
    let plotted = columns.iter().any(|c| c.kind == ForestCol::Plot);
    if !plotted && (opt.x_axis || opt.pi_level.is_some()) {
        return Err(bad_plot_option(
            "without the column _plot, an x axis option",
        ));
    }
    let given = (if_expr.as_deref(), in_range.as_ref());
    let (rows, es, se) = forest_sample(session, decl, given)?;
    let cells = if opt.method == MetaMethod::Mhaenszel {
        Some(collect_mh_cells(session, &rows)?)
    } else {
        None
    };
    let pool = MetaPool {
        es: &es,
        se: &se,
        cells,
        estype: &decl.estype,
        model: opt.model,
        method: opt.method,
        se_adj: opt.se_adj,
        tdist: opt.tdist,
        level: opt.level,
        fixed_tau: opt.fixed_tau,
        iter: opt.iter,
        pi_level: opt.pi_level,
    };
    let (table, theta) = forest_rows(session, &opt.spec, &pool, &rows, &columns)?;
    // Black-box Stata 19.5: the markers of the studies need some weight.
    let markers = plotted && !opt.chrome.nodraw && !opt.spec.flags.contains("NOWMARKers");
    let studies = || table.iter().filter(|row| row.mark == ForestMark::Study);
    let weightless = |row: &ForestRow| row.weight.is_none_or(f64::is_nan);
    if markers && studies().count() > 0 && studies().all(weightless) {
        return Err(SessionError::runtime(198, "no study has a weight to plot"));
    }

    let mut notes = vec![plot_model_note(&pool)];
    match opt.se_adj {
        SeAdj::Default => {}
        SeAdj::Khartung => notes.push("Knapp\u{2013}Hartung standard errors".into()),
        SeAdj::TruncatedKhartung => {
            notes.push("Truncated Knapp\u{2013}Hartung standard errors".into());
        }
    }
    if !opt.spec.sort.is_empty() {
        notes.push(format!("Sorted by: {}", opt.spec.sort.join(" ")));
    }
    if let Some(l) = opt.pi_level {
        let plural = matches!(opt.spec.mode, ForestMode::Subgroup(_));
        notes.push(format!(
            "{}% prediction interval{}",
            plot_number(l, "%9.0g"),
            if plural { "s" } else { "" }
        ));
    }
    if opt.spec.flags.contains("NONOTEs") {
        notes.clear();
    }
    let command = format!("meta forestplot {}", rest.trim());
    let command = command.trim().to_string();
    let (svg, data) = draw_forest(
        &opt.spec,
        &opt.chrome,
        &columns,
        (&table, theta),
        &notes,
        &command,
    );
    opt.chrome
        .record(session, command, svg, ("meta_forestplot", data), Vec::new())
}

/// `Random-effects REML model`, `Common-effect Mantel-Haenszel model`, ...
fn plot_model_note(pool: &MetaPool) -> String {
    if let Some((_, is_i2)) = pool.fixed_tau {
        let what = if is_i2 { "I" } else { "τ" };
        return format!("Random-effects model; User-specified {what}{SUP}2{END}");
    }
    let method = match pool.method {
        MetaMethod::Eb => "empirical Bayes",
        MetaMethod::Invvariance | MetaMethod::Ivariance => "inverse-variance",
        m => m.label(),
    };
    format!("{} {method} model", pool.model.phrase())
}

/// `(name, arm, heading, characteristic holding the variable)` of the summary-data columns.
fn forest_data_columns(
    datatype: &str,
) -> &'static [(&'static str, usize, &'static str, &'static str)] {
    match datatype {
        "binary" => &[
            ("_a", 1, "Yes", "_meta_n11var"),
            ("_b", 1, "No", "_meta_n12var"),
            ("_c", 2, "Yes", "_meta_n21var"),
            ("_d", 2, "No", "_meta_n22var"),
        ],
        "continuous" => &[
            ("_n1", 1, "N", "_meta_n1var"),
            ("_mean1", 1, "Mean", "_meta_mean1var"),
            ("_sd1", 1, "SD", "_meta_sd1var"),
            ("_n2", 2, "N", "_meta_n2var"),
            ("_mean2", 2, "Mean", "_meta_mean2var"),
            ("_sd2", 2, "SD", "_meta_sd2var"),
        ],
        "correlation" => &[
            ("_r", 0, "Correlation", "_meta_rvar"),
            ("_n", 0, "Total", "_meta_nvar"),
        ],
        _ => &[],
    }
}

/// The words of a column list with abbreviations and wildcards written out. Black-box Stata 19.5:
/// the columns are looked up together with the variables of the dataset, `_meta_*` left out.
fn forest_column_names(
    session: &StataSession,
    raw: &str,
    built_in: &[&str],
) -> Result<Vec<String>, SessionError> {
    let ds = session.dataset();
    let mut out = Vec::new();
    for word in raw.split_whitespace() {
        if built_in.contains(&word) {
            out.push(word.to_string());
            continue;
        }
        let vars = crate::commands::resolve_varlist(ds, word, false).unwrap_or_default();
        let fits: Vec<_> = built_in.iter().filter(|c| c.starts_with(word)).collect();
        let hidden = |v: &String| v.starts_with("_meta_");
        match fits.as_slice() {
            // A variable's full name is not an abbreviation of a column.
            _ if vars.len() == 1 && vars[0] == word && !hidden(&vars[0]) => out.extend(vars),
            [name] if vars.is_empty() => out.push((**name).to_string()),
            [] if !vars.is_empty() && !vars.iter().any(hidden) => out.extend(vars),
            _ => {
                let message = format!("invalid column {word}");
                return Err(SessionError::runtime(198, message));
            }
        }
    }
    Ok(out)
}

/// Resolve the displayed columns and their `columnopts()`.
fn forest_columns(
    session: &StataSession,
    decl: &MetaDecl,
    raw: &str,
    spec: &ForestSpec,
    level: f64,
    ignored: &mut Vec<String>,
) -> Result<Vec<ForestColumn>, SessionError> {
    let pooled = spec.mode.pooled_rows();
    let by_level = pooled && !spec.mode.running();
    let data = forest_data_columns(&decl.datatype);
    let default = match &spec.mode {
        ForestMode::Cumulative { .. } => "_id _plot _esci _pvalue _order",
        ForestMode::LeaveOneOut => "_id _plot _esci _pvalue",
        ForestMode::Subgroup(_) if by_level => "_id _K _plot _esci _pvalue",
        _ if data.is_empty() => "_id _plot _esci _weight",
        _ => "_id _data _plot _esci _weight",
    };
    let mut built_in: Vec<&str> = "_id _plot _esci _esse _es _se _ci _lb _ub"
        .split(' ')
        .collect();
    if pooled {
        built_in.push("_pvalue");
    } else {
        built_in.push("_weight");
        built_in.extend(data.iter().map(|(name, ..)| *name));
        built_in.extend((!data.is_empty()).then_some("_data"));
        built_in.extend(
            data.iter()
                .any(|(_, arm, ..)| *arm > 0)
                .then_some(["_data1", "_data2"])
                .into_iter()
                .flatten(),
        );
    }
    built_in.extend(by_level.then_some(["_K", "_size"]).into_iter().flatten());
    built_in.extend(spec.mode.running().then_some("_order"));
    let raw = if raw.trim().is_empty() { default } else { raw };
    let names = forest_column_names(session, raw, &built_in)?;
    let names: Vec<&str> = names.iter().map(String::as_str).collect();
    let lvl = plot_number(level, "%9.0g");
    let es = spec
        .show
        .title
        .replace("{}", if pooled { "theta" } else { "ES" });
    let count = |name: &str| names.iter().filter(|n| **n == name).count();
    // Black-box Stata 19.5: a column group appears once, `_esci` excludes `_ci` and `_esse`, and
    // the group absorbs the single columns it covers. Any other repeated column is shown once.
    for group in ["_esci", "_esse", "_ci", "_data", "_data1", "_data2"] {
        if count(group) > 1 {
            return Err(SessionError::runtime(
                4023,
                format!("column {group} may appear only once"),
            ));
        }
    }
    let has = |name: &str| count(name) > 0;
    if has("_esci") && (has("_ci") || has("_esse")) {
        return Err(SessionError::runtime(
            198,
            "column _esci may not be combined with _ci or _esse",
        ));
    }
    let mut out: Vec<ForestColumn> = Vec::new();
    for name in names.iter().copied() {
        let absorbed = match name {
            "_es" => has("_esci") || has("_esse"),
            "_se" => has("_esse"),
            "_lb" | "_ub" => has("_esci") || has("_ci"),
            _ => false,
        };
        if absorbed {
            continue;
        }
        let bad = || SessionError::runtime(198, format!("invalid column {name}"));
        let column = |kind: ForestCol, over: &str, title: &str| ForestColumn {
            kind,
            names: vec![name.to_string()],
            var: None,
            parts: match name {
                "_esci" => vec!["_es", "_lb", "_ub"],
                "_esse" => vec!["_es", "_se"],
                "_ci" => vec!["_lb", "_ub"],
                _ => vec![name],
            }
            .into_iter()
            .map(|part| ForestPart {
                name: part.to_string(),
                supertitle: Vec::from_iter((!over.is_empty()).then(|| over.to_string())),
                title: vec![title.to_string()],
                format: None,
                mask: None,
            })
            .collect(),
            anchor: if kind == ForestCol::Id {
                "start"
            } else {
                "end"
            },
        };
        let next = match name {
            "_id" if spec.mode == ForestMode::LeaveOneOut => {
                column(ForestCol::Id, "", "Omitted study")
            }
            "_id" => column(ForestCol::Id, "", "Study"),
            "_plot" => column(ForestCol::Plot, "", ""),
            "_esci" => column(ForestCol::Est, &es, &format!("with {lvl}% CI")),
            "_esse" => column(ForestCol::Est, &es, "with SE"),
            "_es" => column(ForestCol::Est, "", &es),
            "_ci" => column(ForestCol::Est, "", &format!("{lvl}% CI")),
            "_lb" => column(ForestCol::Est, "", &format!("Lower {lvl}% limit")),
            "_ub" => column(ForestCol::Est, "", &format!("Upper {lvl}% limit")),
            "_se" => column(ForestCol::Est, "", "SE"),
            "_weight" if !pooled => column(ForestCol::Weight, "Weight", "(%)"),
            "_pvalue" if pooled => column(ForestCol::Pvalue, "", "p-value"),
            "_K" | "_size" if by_level => column(ForestCol::Size, "", "K"),
            "_order" => {
                let ForestMode::Cumulative { var, .. } = &spec.mode else {
                    return Err(bad());
                };
                let mut c = column(ForestCol::Var, "", var);
                c.var = Some(var.clone());
                c
            }
            _ => {
                let wanted = data.iter().filter(|_| !pooled).filter(|(n, arm, ..)| {
                    name == "_data" || name == *n || (*arm > 0 && name == format!("_data{arm}"))
                });
                let wanted: Vec<ForestColumn> = wanted
                    .map(|(n, arm, heading, holder)| {
                        let over = ["", "Treatment", "Control"][*arm];
                        let mut c = column(ForestCol::Var, over, heading);
                        c.names = vec![(*n).to_string(), "_data".into(), format!("_data{arm}")];
                        let var = session.dataset().characteristic("_dta", holder);
                        c.var = var.map(str::to_string);
                        c
                    })
                    .collect();
                if !wanted.is_empty() {
                    for c in wanted {
                        if !out.iter().any(|o| o.names[0] == c.names[0]) {
                            out.push(c);
                        }
                    }
                    continue;
                }
                if by_level {
                    return Err(bad());
                }
                let mut c = column(ForestCol::Var, "", &plot_var_title(session, name));
                c.var = Some(name.to_string());
                c
            }
        };
        if !out.iter().any(|c| c.names[0] == next.names[0]) {
            out.push(next);
        }
    }
    for raw in spec.columnopts.iter().filter(|r| !r.trim().is_empty()) {
        let (columns, opts) = split_options(raw);
        let columns = forest_column_names(session, columns, &built_in)?;
        apply_column_options(session, &mut out, &columns, opts, ignored)?;
    }
    Ok(out)
}

/// `columnopts(columns, title() supertitle() format() mask() ...)`.
fn apply_column_options(
    session: &StataSession,
    columns: &mut [ForestColumn],
    names: &[String],
    opts: &str,
    ignored: &mut Vec<String>,
) -> Result<(), SessionError> {
    let opts = parse_plot_opts(&[COLUMN_OPTS], opts)?;
    if names.is_empty() {
        return Err(bad_plot_option("columnopts()"));
    }
    for name in names {
        let mut found = false;
        for col in columns.iter_mut() {
            let whole = col.names.iter().any(|n| n == name);
            if !whole && !col.parts.iter().any(|p| p.name == *name) {
                continue;
            }
            found = true;
            let shares_format = whole && col.parts.len() > 1;
            let text_var = |v: &String| {
                let var = session.dataset().variable(v);
                var.is_some_and(|v| !v.data().is_numeric())
            };
            let numeric = !matches!(col.kind, ForestCol::Id | ForestCol::Plot)
                && !col.var.as_ref().is_some_and(text_var);
            for (key, arg) in &opts {
                let parts = col.parts.iter_mut().filter(|p| whole || p.name == *name);
                match *key {
                    "Title()" => {
                        let text = plot_text(arg)?;
                        parts.for_each(|p| p.title.clone_from(&text));
                    }
                    "SUPERTitle()" => {
                        let text = plot_text(arg)?;
                        parts.for_each(|p| p.supertitle.clone_from(&text));
                    }
                    "FORMAT()" => {
                        let f = arg.trim().trim_matches('"');
                        if f.is_empty() {
                            continue;
                        }
                        // Black-box Stata 19.5: text formats are for `_id`, numeric ones for
                        // every other column, and the numbers of a composite are not dates.
                        let id = col.kind == ForestCol::Id;
                        if !(if id {
                            text_format_ok(f)
                        } else {
                            number_format_ok(f)
                        }) {
                            return Err(SessionError::runtime(7, format!("invalid format {f}")));
                        }
                        if shares_format && f.contains(['t', 'd']) {
                            return Err(bad_plot_option(&format!("format({f})")));
                        }
                        parts.for_each(|p| p.format = Some(f.to_string()));
                    }
                    "MASK()" => {
                        let mask = plot_text(arg)?.join(" ");
                        // Black-box Stata 19.5: only the masks of numbers are checked.
                        if numeric && !mask.is_empty() {
                            let bad = || SessionError::runtime(198, "invalid mask()");
                            let mask = split_mask(&mask).ok_or_else(bad)?;
                            parts.for_each(|p| p.mask = Some(mask.clone()));
                        }
                    }
                    "JUSTification()" if whole => {
                        col.anchor = match arg.trim() {
                            "left" => "start",
                            "center" => "middle",
                            _ => "end",
                        };
                    }
                    _ => {
                        plot_text(arg)?;
                        ignored.push(format!("columnopts({name}, {}())", option_word(key)));
                    }
                }
            }
        }
        if !found {
            return Err(SessionError::runtime(
                198,
                format!("columnopts(): column {name} is not displayed"),
            ));
        }
    }
    Ok(())
}

/// A numeric or date display format (`%9.2f`, `%td`).
pub(super) fn number_format_ok(f: &str) -> bool {
    crate::runtime::expr_ext::format_display(StataNum::Finite(1.0), f).is_some()
}

/// A string display format (`%-10s`).
fn text_format_ok(f: &str) -> bool {
    let width = f.strip_prefix('%').and_then(|r| r.strip_suffix('s'));
    let width = width.map(|w| w.trim_start_matches(['-', '~']));
    width.is_some_and(|w| !w.is_empty() && w.bytes().all(|b| b.is_ascii_digit()))
}

/// The one number format in a mask, with the text around it (`w = %5.1f%%`).
fn split_mask(mask: &str) -> Option<(String, String, String)> {
    let escaped = mask.replace("%%", "\u{E003}");
    let (before, rest) = escaped.split_at(escaped.find('%')?);
    let kind = rest.find(|c: char| c.is_ascii_alphabetic())?;
    let len = match &rest[kind..=kind] {
        "t" => rest.find(char::is_whitespace).unwrap_or(rest.len()),
        _ => kind + 1 + usize::from(rest[kind + 1..].starts_with('c')),
    };
    let (format, after) = rest.split_at(len);
    let text = |t: &str| t.replace('\u{E003}', "%");
    (number_format_ok(format) && !after.contains('%'))
        .then(|| (text(before), format.to_string(), text(after)))
}

impl ForestPart {
    /// `v` in the part's format or mask (`w = %5.1f%%`).
    fn number(&self, v: f64, default: &str) -> String {
        match &self.mask {
            Some((before, format, after)) => format!("{before}{}{after}", plot_number(v, format)),
            None => plot_number(v, self.format.as_deref().unwrap_or(default)),
        }
    }
}

impl ForestColumn {
    /// Heading lines over the cell: neighboring numbers share an equal heading, and different
    /// ones stand side by side.
    fn heading(&self, of: impl Fn(&ForestPart) -> &Vec<String>) -> Vec<String> {
        let mut texts: Vec<&Vec<String>> = self.parts.iter().map(of).collect();
        texts.dedup();
        let lines = texts.iter().map(|t| t.len()).max().unwrap_or(0);
        (0..lines)
            .map(|i| {
                let line =
                    |t: &&Vec<String>| (i + t.len()).checked_sub(lines).map(|k| t[k].clone());
                let words: Vec<String> = texts.iter().filter_map(line).collect();
                words.join("  ")
            })
            .collect()
    }

    fn title(&self) -> Vec<String> {
        self.heading(|p| &p.title)
    }

    fn supertitle(&self) -> Vec<String> {
        self.heading(|p| &p.supertitle)
    }

    /// `-0.89 [-2.01, 0.23]` or `-0.89 (0.57)`. A mask also replaces the punctuation around its
    /// own number, and beside an estimate a missing limit or SE leaves its place blank.
    fn estimate(&self, spec: &ForestSpec, fit: &PooledFit, pooled: bool) -> String {
        let scale = spec.show.scale;
        let (lb, ub) = scale.interval(fit.lb, fit.ub);
        let with_se = self.parts.iter().any(|p| p.name == "_se");
        let (open, close) = if with_se { spec.sebind } else { spec.cibind };
        let mut out = String::new();
        for (i, part) in self.parts.iter().enumerate() {
            let (value, given) = match part.name.as_str() {
                "_es" => (scale.apply(fit.theta), fit.theta),
                "_lb" => (lb, lb),
                "_ub" => (ub, ub),
                _ => (spec.shown_se(fit.theta, fit.se, pooled), fit.se),
            };
            let text = part.number(value, "%9.2f");
            let masked = part.mask.is_some() || self.parts.len() == 1;
            let blank = given.is_nan() && !fit.theta.is_nan();
            out.push_str(&match part.name.as_str() {
                "_lb" if blank && i == 0 => open.to_string(),
                _ if blank => String::new(),
                _ if masked => text + " ",
                "_es" => format!("{text} {open}"),
                "_lb" if i == 0 => format!("{open}{text}, "),
                "_lb" => format!("{text}, "),
                _ => format!("{text}{close}"),
            });
        }
        out.trim_end().to_string()
    }

    /// The column's text in one row.
    fn cell(&self, session: &StataSession, spec: &ForestSpec, c: &ForestCells) -> String {
        let part = &self.parts[0];
        let number = |v: Option<f64>, fmt: &str| v.map(|v| part.number(v, fmt));
        match self.kind {
            ForestCol::Id | ForestCol::Plot => None,
            ForestCol::Est => c
                .fit
                .map(|fit| self.estimate(spec, fit, c.weight.is_none())),
            ForestCol::Weight => number(c.weight, "%9.2f"),
            ForestCol::Pvalue => number(c.p, "%9.3f"),
            ForestCol::Size => c.size.map(|k| k.to_string()),
            ForestCol::Var => c
                .row
                .zip(self.var.as_ref())
                .map(|(row, var)| plot_cell_text(session, var, row, part.format.as_deref())),
        }
        .unwrap_or_default()
    }
}

/// Grouping of dataset row `row` by `vars`; `None` when any value is missing.
fn plot_row_key(session: &StataSession, vars: &[String], row: usize) -> Option<Vec<MetaGroupKey>> {
    let ds = session.dataset();
    vars.iter()
        .map(|v| meta_group_key(ds.variable(v)?.data().get(row)))
        .collect()
}

/// Positions `idx` grouped by `vars`, groups ascending; missing values are dropped.
fn plot_groups(
    session: &StataSession,
    vars: &[String],
    rows: &[usize],
    idx: &[usize],
) -> Vec<Vec<usize>> {
    let mut groups: BTreeMap<Vec<MetaGroupKey>, Vec<usize>> = BTreeMap::new();
    for &i in idx {
        if let Some(key) = plot_row_key(session, vars, rows[i]) {
            groups.entry(key).or_default().push(i);
        }
    }
    groups.into_values().collect()
}

/// The rows of a forest table while they are laid out.
struct ForestTable<'a> {
    session: &'a StataSession,
    spec: &'a ForestSpec,
    pool: &'a MetaPool<'a>,
    /// Dataset rows of the pooled studies.
    rows: &'a [usize],
    columns: &'a [ForestColumn],
    /// Percent weight of each study of the sample.
    weights: BTreeMap<usize, f64>,
    out: Vec<ForestRow>,
}

/// Lay out every row of the forest table; also returns the overall estimate.
fn forest_rows(
    session: &StataSession,
    spec: &ForestSpec,
    pool: &MetaPool,
    rows: &[usize],
    columns: &[ForestColumn],
) -> Result<(Vec<ForestRow>, f64), SessionError> {
    // Black-box Stata 19.5: studies with a missing `sort()` value leave the sample; those with a
    // missing `subgroup()` or `cumulative()` value are only hidden, so the weights still count them.
    let present = |vars: &[String], i: usize| plot_row_key(session, vars, rows[i]).is_some();
    let mut sample: Vec<usize> = (0..rows.len())
        .filter(|&i| present(&spec.sort, i))
        .collect();
    // Black-box Stata 19.5: the rows follow `_meta_id`, which breaks ties too; only `leaveoneout`
    // without `sort()` keeps the order of the dataset.
    let by_levels = matches!(&spec.mode, ForestMode::Subgroup(vars) if vars.len() > 1);
    if session.dataset().variable("_meta_id").is_none() && !by_levels {
        let rc = if spec.sort.is_empty() { 3598 } else { 111 };
        return Err(SessionError::runtime(rc, "variable _meta_id not found"));
    }
    if spec.mode != ForestMode::LeaveOneOut || !spec.sort.is_empty() {
        sample.sort_by_key(|&i| study_rank(session, rows[i]));
    }
    let (shown_by, rc) = match &spec.mode {
        ForestMode::Subgroup(v) => (v.clone(), if v.len() > 1 { 3301 } else { 3300 }),
        ForestMode::Cumulative { var, by, .. } => (
            std::iter::once(var).chain(by).cloned().collect(),
            if by.is_some() { 3300 } else { 2000 },
        ),
        _ => (Vec::new(), 2000),
    };
    let no_obs = |rc| SessionError::runtime(rc, "no observations");
    if sample.is_empty() {
        return Err(no_obs(2000));
    }
    // The model must fit the whole sample, even when the plot does not show that estimate.
    pool.fit(&sample)?;
    let weights = pool.weights(&sample);
    let mut table = ForestTable {
        session,
        spec,
        pool,
        rows,
        columns,
        weights: sample.iter().copied().zip(weights).collect(),
        out: Vec::new(),
    };
    let mut keep = sample;
    keep.retain(|&i| present(&shown_by, i));
    if keep.is_empty() {
        return Err(no_obs(rc));
    }
    if keep.len() == 1 && pool.se_adj != SeAdj::Default {
        // Black-box Stata 19.5: Knapp-Hartung analyses by group or in sequence need two studies.
        match &spec.mode {
            ForestMode::Subgroup(_) => return Err(no_obs(3200)),
            ForestMode::Cumulative { .. } => return Err(no_obs(3301)),
            _ => {}
        }
    }
    // Black-box Stata 19.5: there must be more studies than `customoverall()` options, or with
    // several grouping variables more levels after the first of each.
    let levels = |v: &String| plot_groups(session, std::slice::from_ref(v), rows, &keep).len();
    let room = match &spec.mode {
        ForestMode::Subgroup(vars) if by_levels => vars.iter().map(|v| levels(v) - 1).sum(),
        ForestMode::Standard => keep.len(),
        _ => usize::MAX,
    };
    if spec.customs.len() >= room {
        return Err(bad_plot_option("so many customoverall() or so few levels"));
    }
    spec.check_line_text(match &spec.mode {
        ForestMode::Subgroup(vars) => levels(&vars[0]),
        _ => 0,
    })?;
    if !spec.sort.is_empty() {
        // `sort(, descending)` keeps the order of tied studies.
        keep.sort_by(|&a, &b| {
            let key = |i: usize| plot_row_key(session, &spec.sort, rows[i]);
            let ord = key(a).cmp(&key(b));
            if spec.sort_desc { ord.reverse() } else { ord }
        });
    }

    match &spec.mode {
        ForestMode::Standard => keep.iter().for_each(|&i| table.study(i)),
        ForestMode::Subgroup(vars) if vars.len() == 1 => table.by_group(&vars[0], &keep)?,
        ForestMode::Subgroup(vars) => {
            for (g, var) in vars.iter().enumerate() {
                table.by_level(g, var, &keep)?;
            }
        }
        ForestMode::Cumulative { var, desc, by } => {
            let groups = match by {
                Some(by) => table.groups(by, &keep),
                None => vec![keep.clone()],
            };
            if pool.se_adj != SeAdj::Default && groups.iter().all(|idx| idx.len() < 2) {
                return Err(no_obs(3200));
            }
            for (g, mut idx) in groups.into_iter().enumerate() {
                let key = |i: usize| plot_row_key(session, std::slice::from_ref(var), rows[i]);
                idx.sort_by_key(|&i| key(i));
                // `cumulative(, descending)` reverses tied studies too, unlike `sort()`.
                if *desc {
                    idx.reverse();
                }
                if let Some(by) = by {
                    table.heading(table.group_label(by, &idx), g == 0);
                }
                table.cumulative(&idx)?;
            }
        }
        ForestMode::LeaveOneOut => {
            for &i in &keep {
                let others: Vec<usize> = keep.iter().copied().filter(|&j| j != i).collect();
                if others.is_empty() {
                    return Err(SessionError::runtime(2001, "insufficient observations"));
                }
                let fit = pool.fit(&others)?;
                table.estimate(table.study_label(i), &fit, Some(i), None);
            }
        }
    }
    let theta = table.overall(&keep)?;
    Ok((table.out, theta))
}

impl ForestTable<'_> {
    fn study_label(&self, i: usize) -> String {
        plot_cell_text(self.session, "_meta_studylabel", self.rows[i], None)
    }

    /// Positions `idx` grouped by one variable.
    fn groups(&self, var: &String, idx: &[usize]) -> Vec<Vec<usize>> {
        plot_groups(self.session, std::slice::from_ref(var), self.rows, idx)
    }

    fn group_label(&self, var: &str, idx: &[usize]) -> String {
        plot_group_text(self.session, var, self.rows[idx[0]], Some(""))
    }

    fn heading(&mut self, label: String, first: bool) {
        self.out.push(ForestRow {
            bold: true,
            gap: !first,
            ..ForestRow::text(label)
        });
    }

    fn row(
        &self,
        label: String,
        cells: &ForestCells,
        fit: &PooledFit,
        mark: ForestMark,
    ) -> ForestRow {
        let render = |col: &ForestColumn| col.cell(self.session, self.spec, cells);
        ForestRow {
            cells: self.columns.iter().map(render).collect(),
            mark,
            est: Some([fit.theta, fit.se, fit.lb, fit.ub]),
            pi: fit.pi,
            p: cells.p,
            weight: cells.weight,
            ..ForestRow::text(label)
        }
    }

    fn study(&mut self, i: usize) {
        let (es, se) = (self.pool.es[i], self.pool.se[i]);
        let half = z_crit(self.pool.level) * se;
        let bound = estype_bound(self.pool.estype);
        let [lb, ub] = [es - half, es + half].map(|x| x.clamp(-bound, bound));
        let fit = PooledFit::given(es, se, lb, ub);
        let cells = ForestCells {
            row: Some(self.rows[i]),
            fit: Some(&fit),
            weight: self.weights.get(&i).copied(),
            ..ForestCells::default()
        };
        let row = self.row(self.study_label(i), &cells, &fit, ForestMark::Study);
        self.out.push(row);
    }

    /// An estimate with its p-value: of a level with `size` studies, or beside study `i`.
    fn estimate(&mut self, label: String, fit: &PooledFit, i: Option<usize>, size: Option<usize>) {
        // Black-box Stata 19.5: in a sequence, a single study keeps its normal test.
        let p = match i {
            Some(_) if fit.p.is_nan() => two_sided_tail(fit.theta / fit.se, None),
            _ => fit.p,
        };
        let cells = ForestCells {
            row: i.map(|i| self.rows[i]),
            fit: Some(fit),
            p: Some(p),
            size,
            ..ForestCells::default()
        };
        let row = self.row(label, &cells, fit, ForestMark::Pooled);
        self.out.push(row);
    }

    /// `Test of group differences` line of the `g`-th grouping variable.
    fn group_difference(&mut self, g: usize, fits: &[PooledFit], gap: bool) {
        if !self.spec.flags.contains("NOGBHOMtests") {
            let custom = self.spec.line_text.get(&format!("gbhomtest{}text", g + 1));
            let text = custom.cloned().unwrap_or_else(|| between_group_test(fits));
            self.out.push(ForestRow {
                gap,
                ..ForestRow::text(text)
            });
        }
    }

    /// `subgroup(var)`: the studies of each group and their estimate.
    fn by_group(&mut self, var: &String, keep: &[usize]) -> Result<(), SessionError> {
        let groups = self.groups(var, keep);
        if self.pool.pi_level.is_some() && groups.iter().all(|idx| idx.len() < 2) {
            return Err(bad_plot_option("predinterval"));
        }
        for (g, idx) in groups.iter().enumerate() {
            self.heading(self.group_label(var, idx), g == 0);
            idx.iter().for_each(|&i| self.study(i));
            let fit = self.pool.fit(idx)?;
            let sizes = (idx.len(), keep.len());
            grouped_estimate(fit.theta, sizes, self.pool.model, self.pool.method)?;
            let lines = self
                .spec
                .stat_lines(self.pool.model, &fit, Some(g + 1), true);
            let mut lines = lines.into_iter();
            let cells = ForestCells {
                fit: Some(&fit).filter(|fit| !fit.theta.is_nan()),
                ..ForestCells::default()
            };
            // The estimate stands beside the first statistics line.
            let first = lines.next().unwrap_or_default();
            let row = self.row(first, &cells, &fit, ForestMark::Group);
            self.out.push(row);
            self.out.extend(lines.map(ForestRow::text));
        }
        Ok(())
    }

    /// `subgroup(a b ...)`: one estimate per level of each variable.
    fn by_level(&mut self, g: usize, var: &String, keep: &[usize]) -> Result<(), SessionError> {
        self.heading(var.clone(), g == 0);
        let mut fits = Vec::new();
        for idx in self.groups(var, keep) {
            let fit = self.pool.fit(&idx)?;
            self.estimate(self.group_label(var, &idx), &fit, None, Some(idx.len()));
            fits.push(fit);
        }
        self.group_difference(g, &fits, false);
        Ok(())
    }

    /// The estimates of the first 1, 2, ... studies of `idx`.
    fn cumulative(&mut self, idx: &[usize]) -> Result<(), SessionError> {
        for (n, &i) in idx.iter().enumerate() {
            let fit = self.pool.fit(&idx[..=n])?;
            self.estimate(self.study_label(i), &fit, Some(i), None);
        }
        Ok(())
    }

    /// The overall estimate with its statistics; cumulative and leave-one-out tables show none.
    fn overall(&mut self, keep: &[usize]) -> Result<f64, SessionError> {
        let (spec, pool) = (self.spec, self.pool);
        let mut fit = pool.fit(keep)?;
        if spec.mode.running() {
            return Ok(fit.theta);
        }
        let by_level = spec.mode.pooled_rows();
        let adjusted = pool.se_adj != SeAdj::Default;
        if keep.len() == 1 && (pool.tdist || adjusted) {
            // One study has no `t(0)` limits, and no Knapp-Hartung standard error.
            (fit.lb, fit.ub) = (f64::NAN, f64::NAN);
            if adjusted {
                fit.se = f64::NAN;
                fit.test = "t(0) = ., p = .".to_string();
            }
        }
        let row = if spec.flags.contains("NOOVERall") {
            ForestRow::text(String::new())
        } else {
            let cells = ForestCells {
                fit: Some(&fit).filter(|fit| !fit.theta.is_nan()),
                p: (by_level && !fit.theta.is_nan()).then_some(fit.p),
                ..ForestCells::default()
            };
            self.row("Overall".to_string(), &cells, &fit, ForestMark::Overall)
        };
        self.out.push(ForestRow {
            bold: true,
            gap: true,
            ..row
        });
        for (k, (theta, lb, ub, label, _)) in spec.customs.iter().enumerate() {
            let fit = PooledFit::given(*theta, f64::NAN, *lb, *ub);
            let cells = ForestCells {
                fit: Some(&fit),
                ..ForestCells::default()
            };
            let row = self.row(label.clone(), &cells, &fit, ForestMark::Custom(k));
            self.out.push(row);
        }
        let lines = spec.stat_lines(pool.model, &fit, None, !by_level);
        self.out.extend(lines.into_iter().map(ForestRow::text));
        if let (ForestMode::Subgroup(vars), false) = (&spec.mode, by_level) {
            let groups = self.groups(&vars[0], keep);
            let fits: Result<Vec<_>, _> = groups.iter().map(|idx| pool.fit(idx)).collect();
            self.group_difference(0, &fits?, true);
        }
        Ok(fit.theta)
    }
}

impl ForestMode {
    /// Every row is a pooled estimate instead of a study.
    fn pooled_rows(&self) -> bool {
        match self {
            Self::Standard => false,
            Self::Subgroup(vars) => vars.len() > 1,
            Self::Cumulative { .. } | Self::LeaveOneOut => true,
        }
    }

    /// Cumulative and leave-one-out analyses.
    fn running(&self) -> bool {
        matches!(self, Self::Cumulative { .. } | Self::LeaveOneOut)
    }
}

impl ForestSpec {
    /// Displayed SE; `pooled` tells an estimate from a study. Black-box Stata 19.5: `transform()`
    /// shows none for studies.
    fn shown_se(&self, theta: f64, se: f64, pooled: bool) -> f64 {
        if self.show.transformed && !pooled {
            return f64::NAN;
        }
        self.show.scale.se(theta, se)
    }

    /// Refuse the text of a line the table does not have; `subgroup()` of one variable makes
    /// `groups` groups.
    fn check_line_text(&self, groups: usize) -> Result<(), SessionError> {
        let vars = match &self.mode {
            ForestMode::Subgroup(vars) => vars.len(),
            _ => 0,
        };
        for name in self.line_text.keys() {
            let number = name.trim_matches(|c: char| !c.is_ascii_digit());
            let known = match number.parse::<usize>() {
                Ok(n) if name.starts_with("gbhomtest") => (1..=vars).contains(&n),
                Ok(n) => vars == 1 && (1..=groups).contains(&n),
                Err(_) => !self.mode.running() && (vars < 2 || name != "osigtesttext"),
            };
            if !known {
                return Err(bad_plot_option(name));
            }
        }
        Ok(())
    }

    /// Heterogeneity, homogeneity, and significance lines of a group or of the overall estimate.
    fn stat_lines(
        &self,
        model: MetaModelKind,
        fit: &PooledFit,
        group: Option<usize>,
        with_test: bool,
    ) -> Vec<String> {
        let (het, hom, sig) = if group.is_some() {
            ("NOGHETstats", "NOGWHOMtests", "NOGSIGtests")
        } else {
            ("NOOHETstats", "NOOHOMtest", "NOOSIGtest")
        };
        let given = |overall: &str, within: &str| {
            let key = group.map_or_else(|| overall.to_string(), |g| format!("{within}{g}text"));
            self.line_text.get(&key).cloned()
        };
        let mut out = Vec::new();
        if model != MetaModelKind::Common {
            if !self.flags.contains(het) {
                let tau2 = if model == MetaModelKind::Random {
                    format!("τ{SUP}2{END} = {}, ", fixed2(fit.tau2))
                } else {
                    String::new()
                };
                out.push(given("ohetstatstext", "ghetstats").unwrap_or_else(|| {
                    format!(
                        "Heterogeneity: {tau2}I{SUP}2{END} = {}%, H{SUP}2{END} = {}",
                        fixed2(fit.i2),
                        fixed2(fit.h2)
                    )
                }));
            }
            if !self.flags.contains(hom) {
                out.push(given("ohomtesttext", "gwhomtest").unwrap_or_else(|| {
                    format!("Test of θ{SUB}i{END} = θ{SUB}j{END}: {}", fit.q_test)
                }));
            }
        }
        if with_test && !self.flags.contains(sig) {
            out.push(
                given("osigtesttext", "gsigtest")
                    .unwrap_or_else(|| format!("Test of θ = 0: {}", fit.test)),
            );
        }
        out
    }

    /// `[es, lower arrow, lower spike, upper arrow, upper spike]` of an estimate and its interval
    /// under `crop()`, which applies to the displayed values.
    fn cropped(&self, es: f64, lb: f64, ub: f64) -> [ForestPoint; 5] {
        let (lo, hi) = self.crop;
        let point = |x: f64| ForestPoint {
            shown: self.show.scale.apply(x),
            at: self.show.scale.linear(x),
        };
        let edge = |shown: f64| ForestPoint {
            shown,
            at: self.show.scale.position(shown),
        };
        let none = edge(f64::NAN);
        let (es, mut lb, mut ub) = (point(es), point(lb), point(ub));
        if self.show.scale == EsScale::Efficacy {
            std::mem::swap(&mut lb, &mut ub);
        }
        if ub.shown < lo || lb.shown > hi {
            return [none; 5];
        }
        let cut = |cut: bool, end: ForestPoint, at: f64| {
            if cut { [edge(at), none] } else { [none, end] }
        };
        let [low_arrow, low] = cut(lb.shown < lo, lb, lo);
        let [high_arrow, high] = cut(ub.shown > hi, ub, hi);
        let outside = es.shown < lo || es.shown > hi;
        let es = if outside { none } else { es };
        [es, low_arrow, low, high_arrow, high]
    }
}

/// `s` without the kernel's own super- and subscript marks.
fn plain_text(s: &str) -> String {
    s.replace([SUP, SUB, END], "")
}

/// JSON number, or `null` for a missing value.
fn plot_json(v: f64) -> serde_json::Value {
    serde_json::json!(v.is_finite().then_some(v))
}

/// A displayed value and its position on the linear axis, which a transformation can round away
/// (`tanh(20)` is 1). `NaN` where nothing is drawn.
#[derive(Clone, Copy)]
struct ForestPoint {
    shown: f64,
    at: f64,
}

/// The plotted intervals of one row: see [`ForestSpec::cropped`].
struct ForestSpan {
    row: usize,
    mark: ForestMark,
    ci: [ForestPoint; 5],
    pi: Option<[ForestPoint; 5]>,
}

/// A heading over the columns `a..=b`.
struct ForestHead {
    a: usize,
    b: usize,
    lines: Vec<String>,
    anchor: &'static str,
}

impl ForestHead {
    /// The headings of one tier; adjacent columns with the same text share one.
    fn tier(columns: &[ForestColumn], of: impl Fn(&ForestColumn) -> Vec<String>) -> Vec<Self> {
        let mut out: Vec<Self> = Vec::new();
        for (j, col) in columns.iter().enumerate() {
            let lines = of(col);
            match out.last_mut() {
                _ if lines.iter().all(String::is_empty) => {}
                Some(last) if last.b + 1 == j && last.lines == lines => {
                    last.b = j;
                    last.anchor = "middle";
                }
                _ => out.push(Self {
                    a: j,
                    b: j,
                    lines,
                    anchor: col.anchor,
                }),
            }
        }
        out
    }
}

impl ForestRow {
    /// Text of the row in column `j`.
    fn text_in(&self, columns: &[ForestColumn], j: usize) -> &str {
        if columns[j].kind == ForestCol::Id {
            &self.label
        } else {
            self.cells.get(j).map_or("", String::as_str)
        }
    }
}

/// Font size and columns of the table.
struct ForestLayout {
    px: f64,
    width: f64,
    left: Vec<f64>,
    widths: Vec<f64>,
}

impl ForestLayout {
    const PAD: f64 = 10.0;
    const MARGIN: f64 = 12.0;
    const MIN_PLOT: f64 = 200.0;

    /// Shrink the font until the table fits the canvas, then give the plot the free width.
    fn new(columns: &[ForestColumn], rows: &[ForestRow], heads: &[Vec<ForestHead>; 2]) -> Self {
        let is_plot = |c: &&ForestColumn| c.kind == ForestCol::Plot;
        let n_plots = columns.iter().filter(is_plot).count();
        let fixed = 2.0 * Self::MARGIN + if n_plots > 0 { Self::MIN_PLOT } else { 0.0 };
        let needed = |w: &[f64]| w.iter().sum::<f64>() + fixed;
        let mut px = 11.0;
        let mut widths = Self::measure(columns, rows, heads, px);
        while needed(&widths) > CANVAS_W && px > 7.5 {
            px -= 0.5;
            widths = Self::measure(columns, rows, heads, px);
        }
        let width = needed(&widths).max(CANVAS_W);
        let free = width - 2.0 * Self::MARGIN - widths.iter().sum::<f64>();
        let mut left = Vec::new();
        let mut x = Self::MARGIN;
        for (w, col) in widths.iter_mut().zip(columns) {
            if is_plot(&col) {
                *w = free / n_plots as f64;
            }
            left.push(x);
            x += *w;
        }
        Self {
            px,
            width,
            left,
            widths,
        }
    }

    /// Width of each text column at font size `px`.
    fn measure(
        columns: &[ForestColumn],
        rows: &[ForestRow],
        heads: &[Vec<ForestHead>; 2],
        px: f64,
    ) -> Vec<f64> {
        // Group headings and statistics lines spill over the blank cells to their right.
        let spills = |r: &&ForestRow| matches!(r.mark, ForestMark::None | ForestMark::Group);
        let is_id = |j: usize| columns[j].kind == ForestCol::Id;
        let is_plot = |j: usize| columns[j].kind == ForestCol::Plot;
        let mut widths: Vec<f64> = (0..columns.len())
            .map(|j| {
                rows.iter()
                    .filter(|r| !(is_plot(j) || is_id(j) && spills(r)))
                    .map(|r| plot_text_width(r.text_in(columns, j), px) + Self::PAD)
                    .fold(0.0, f64::max)
            })
            .collect();
        for h in heads.iter().flatten().filter(|h| !is_plot(h.a)) {
            let text = h.lines.iter().map(|t| plot_text_width(t, px * 1.06));
            let need = text.fold(0.0, f64::max) + Self::PAD;
            widths[h.b] += (need - widths[h.a..=h.b].iter().sum::<f64>()).max(0.0);
        }
        for j in (0..columns.len()).filter(|&j| is_id(j)) {
            let short = |r: &ForestRow| {
                let end = (j + 1..columns.len())
                    .find(|&k| is_plot(k) || !r.text_in(columns, k).is_empty())
                    .unwrap_or(columns.len());
                plot_text_width(&r.label, px) + Self::PAD - widths[j..end].iter().sum::<f64>()
            };
            widths[j] += rows.iter().filter(spills).map(short).fold(0.0, f64::max);
        }
        widths
    }

    /// Anchor point of a text over the columns `a..=b`.
    fn text_x(&self, a: usize, b: usize, anchor: &str) -> f64 {
        let end = self.left[b] + self.widths[b];
        match anchor {
            "start" => self.left[a],
            "middle" => (self.left[a] + end - Self::PAD) / 2.0,
            _ if b + 1 == self.left.len() => end,
            _ => end - Self::PAD / 2.0,
        }
    }
}

/// One plot column: positions `lo..=hi` of the linear effect-size metric over `x0..=x1`.
struct ForestAxis<'a> {
    spec: &'a ForestSpec,
    lo: f64,
    hi: f64,
    x0: f64,
    x1: f64,
}

impl ForestAxis<'_> {
    /// Horizontal place of a linear position.
    fn x(&self, p: f64) -> f64 {
        self.x0 + (p.clamp(self.lo, self.hi) - self.lo) / (self.hi - self.lo) * (self.x1 - self.x0)
    }

    /// Linear positions of the `[estimate, lower end, upper end]` of a [`ForestSpan`], and
    /// whether each end is an arrow.
    fn ends(v: &[ForestPoint; 5]) -> ([f64; 3], [bool; 2]) {
        let [es, la, ls, ua, us] = v.map(|p| p.at);
        let end = |arrow: f64, spike: f64| if arrow.is_nan() { spike } else { arrow };
        ([es, end(la, ls), end(ua, us)], [!la.is_nan(), !ua.is_nan()])
    }

    /// A confidence or prediction interval, with arrow heads where `crop()` cut it.
    fn interval(&self, svg: &mut PlotSvg, v: &[ForestPoint; 5], y: f64, r: f64, style: &PlotStyle) {
        let ([_, a, b], arrows) = Self::ends(v);
        if a.is_nan() || b.is_nan() {
            return;
        }
        let color = style.color(SERIES_PALETTE[0]);
        let ends = [self.x(a), self.x(b)];
        let width = style.width.unwrap_or(1.2);
        svg.line([ends[0], y, ends[1], y], (color, width, style.dash));
        for ((end, dir), _) in ends.iter().zip([-1.0, 1.0]).zip(arrows).filter(|t| t.1) {
            let back = end - dir * r * 1.6;
            let head = [(end + dir * r * 0.4, y), (back, y - r), (back, y + r)];
            svg.path(&head, Some(color), None);
        }
    }

    /// A pooled estimate: a diamond as wide as its confidence interval.
    fn diamond(
        &self,
        svg: &mut PlotSvg,
        v: &[ForestPoint; 5],
        y: f64,
        half: f64,
        style: (&str, bool),
    ) {
        let ([es, a, b], _) = Self::ends(v);
        // `min`/`max` skip the missing limits of a single study.
        let (a, b, es) = (self.x(a.min(es)), self.x(b.max(es)), self.x(es));
        let points = [(a, y), (es, y - half), (b, y), (es, y + half)];
        let (color, hollow) = style;
        let fill = if hollow { "#FFFFFF" } else { color };
        svg.path(&points, Some(fill), Some((color, 1.0, None)));
    }

    /// The marks of one row; `share` is its weight relative to the largest one.
    fn mark(&self, svg: &mut PlotSvg, span: &ForestSpan, share: f64, y: f64, row_h: f64) {
        let spec = self.spec;
        let (style, off, color) = match span.mark {
            ForestMark::Group => (&spec.gmarker, "NOGMARKers", SERIES_PALETTE[1]),
            ForestMark::Overall => (&spec.omarker, "NOOMARKer", SERIES_PALETTE[2]),
            ForestMark::Custom(k) => (&spec.customs[k].4, "", SERIES_PALETTE[3]),
            ForestMark::Pooled => (&spec.study, "NOMARKers", SERIES_PALETTE[2]),
            _ => (&spec.study, "NOMARKers", SERIES_PALETTE[0]),
        };
        let tip = row_h * 0.17;
        if let Some(pi) = &span.pi {
            self.interval(svg, pi, y, tip, &spec.pi);
        }
        let study = span.mark == ForestMark::Study;
        let point = study || span.mark == ForestMark::Pooled;
        if point {
            self.interval(svg, &span.ci, y, tip, &spec.ci);
        }
        let es = span.ci[0].at;
        if es.is_nan() || spec.flags.contains(off) {
            return;
        }
        if !point {
            let half = row_h * 0.34 * style.scale();
            let look = (style.color(color), style.hollow);
            return self.diamond(svg, &span.ci, y, half, look);
        }
        let r = match study {
            false => row_h * 0.2,
            true if spec.flags.contains("NOWMARKers") || share.is_nan() => row_h * 0.22,
            true => row_h * (0.09 + 0.27 * share.sqrt()),
        };
        let symbol = if study { 's' } else { 'o' };
        svg.marker(self.x(es), y, r, style, symbol, color);
        if let Some(inside) = &spec.inside {
            let r = (r * 0.4).max(1.0);
            svg.marker(self.x(es), y, r, inside, 'o', SERIES_PALETTE[1]);
        }
    }

    /// A vertical reference line at a linear position inside the axis.
    fn vertical(&self, svg: &mut PlotSvg, p: f64, y: [f64; 2], style: &PlotStyle, dash: bool) {
        if p >= self.lo && p <= self.hi {
            let dash = style.dash.or(dash.then_some(REFLINE_DASH));
            let line = [self.x(p), y[0], self.x(p), y[1]];
            svg.line(
                line,
                (style.color(REFLINE), style.width.unwrap_or(1.0), dash),
            );
        }
    }
}

/// Draw the table and the plot column; also returns the plotted values.
fn draw_forest(
    spec: &ForestSpec,
    chrome: &PlotChrome,
    columns: &[ForestColumn],
    (rows, theta): (&[ForestRow], f64),
    notes: &[String],
    command: &str,
) -> (String, serde_json::Value) {
    let spans: Vec<ForestSpan> = rows
        .iter()
        .enumerate()
        .filter(|(_, r)| r.mark != ForestMark::None)
        .filter_map(|(row, r)| {
            let [es, _, lb, ub] = r.est?;
            Some(ForestSpan {
                row,
                mark: r.mark,
                ci: spec.cropped(es, lb, ub),
                pi: r.pi.map(|(lb, ub)| spec.cropped(es, lb, ub)),
            })
        })
        .collect();

    // Axis range (linear in the effect-size metric). As in Stata, reference lines never widen it.
    let mut anchors: Vec<f64> = spans
        .iter()
        .flat_map(|s| s.ci.iter().chain(s.pi.iter().flatten()))
        .map(|p| p.at)
        .chain(chrome.x.range.iter().map(|v| spec.show.scale.position(*v)))
        .collect();
    if chrome.x.labels.is_some() {
        anchors.extend(
            spec.show
                .scale
                .ticks(&chrome.x, 0.0, 1.0)
                .iter()
                .map(|t| t.0),
        );
    }
    let (lo, hi) = plot_range(anchors.into_iter());
    let ticks = spec.show.scale.ticks(&chrome.x, lo, hi);

    let heads = [
        ForestHead::tier(columns, ForestColumn::supertitle),
        ForestHead::tier(columns, ForestColumn::title),
    ];
    let layout = ForestLayout::new(columns, rows, &heads);
    let px = layout.px;
    let line_h = px * 1.35;
    let row_h = px * 1.65;
    let mut svg = PlotSvg {
        body: String::new(),
        width: layout.width,
    };

    // Header: the lines of a heading sit at the bottom of its tier.
    let mut head_y = svg.head(chrome, None, 6.0) + 6.0;
    let bold = format!(" font-weight=\"600\" fill=\"{INK}\"");
    for tier in &heads {
        let tall = tier.iter().map(|h| h.lines.len()).max().unwrap_or(0);
        head_y += tall as f64 * line_h;
        for h in tier {
            let x = layout.text_x(h.a, h.b, h.anchor);
            for (i, t) in h.lines.iter().rev().enumerate() {
                svg.text(x, head_y - i as f64 * line_h, px, h.anchor, &bold, t);
            }
        }
    }
    let rule_y = head_y + px * 0.5;
    let hrule = |svg: &mut PlotSvg, y: f64| {
        if !spec.flags.contains("NOHRULE") {
            let w = spec.hrule.width.unwrap_or(0.8);
            let p = [
                ForestLayout::MARGIN,
                y,
                layout.width - ForestLayout::MARGIN,
                y,
            ];
            svg.line(p, (spec.hrule.color(SPINE), w, spec.hrule.dash));
        }
    };
    hrule(&mut svg, rule_y);

    let mut centers = Vec::with_capacity(rows.len());
    let mut y = rule_y + 4.0;
    for (i, r) in rows.iter().enumerate() {
        if r.gap && i > 0 {
            y += row_h * 0.55;
        }
        centers.push(y + row_h / 2.0);
        y += row_h;
    }
    let plots: Vec<usize> = (0..columns.len())
        .filter(|&j| columns[j].kind == ForestCol::Plot)
        .collect();
    let mut bottom = y + 4.0;
    if let (Some((_, l, r)), false) = (&spec.nullref, plots.is_empty()) {
        bottom += l.len().max(r.len()) as f64 * line_h;
    }

    let faint = format!(" fill=\"{INK_2}\"");
    let x_title = chrome.text("XTitle()");
    let top_weight = rows.iter().filter_map(|r| r.weight).fold(0.0, f64::max);
    for &j in &plots {
        let axis = ForestAxis {
            spec,
            lo,
            hi,
            x0: layout.left[j] + ForestLayout::PAD,
            x1: layout.left[j] + layout.widths[j] - 2.0 * ForestLayout::PAD,
        };
        let span = [rule_y + 2.0, bottom];
        if let Some((style, l, r)) = &spec.nullref {
            axis.vertical(&mut svg, 0.0, span, style, false);
            for (lines, anchor, dx) in [(l, "end", -5.0), (r, "start", 5.0)] {
                for (i, t) in lines.iter().enumerate() {
                    let ty = y + 2.0 + (i as f64 + 0.8) * line_h;
                    svg.text(axis.x(0.0) + dx, ty, px * 0.95, anchor, &faint, t);
                }
            }
        }
        if spec.esref.is_some() || spec.mode == ForestMode::LeaveOneOut {
            let style = spec.esref.clone().unwrap_or_default();
            axis.vertical(&mut svg, spec.show.scale.linear(theta), span, &style, true);
        }
        for v in &chrome.x.lines {
            let at = spec.show.scale.position(*v);
            axis.vertical(&mut svg, at, span, &PlotStyle::default(), true);
        }
        for s in &spans {
            let share = rows[s.row].weight.unwrap_or(0.0) / top_weight;
            axis.mark(&mut svg, s, share, centers[s.row], row_h);
        }

        svg.line([axis.x0, bottom, axis.x1, bottom], (SPINE, 1.0, None));
        let inside = |p: f64| p >= lo - 1e-9 && p <= hi + 1e-9;
        for (p, t) in ticks.iter().filter(|t| inside(t.0)) {
            let x = axis.x(*p);
            svg.line([x, bottom, x, bottom + 4.0], (SPINE, 1.0, None));
            svg.text(x, bottom + 5.0 + px, px, "middle", &faint, t);
        }
        for (i, t) in x_title.into_iter().flatten().enumerate() {
            let ty = bottom + 5.0 + px + (i + 1) as f64 * line_h;
            let extra = format!(" fill=\"{INK}\"");
            svg.text((axis.x0 + axis.x1) / 2.0, ty, px, "middle", &extra, t);
        }
    }

    // Cells, on top of the plot.
    for (r, cy) in rows.iter().zip(&centers) {
        for (j, col) in columns.iter().enumerate() {
            let strong = r.bold && col.kind == ForestCol::Id;
            let weight = if strong { " font-weight=\"600\"" } else { "" };
            let x = layout.text_x(j, j, col.anchor);
            let t = r.text_in(columns, j);
            svg.text(x, cy + px * 0.35, px, col.anchor, weight, t);
        }
    }
    if plots.is_empty() {
        hrule(&mut svg, bottom);
    } else {
        bottom += 9.0 + px + x_title.map_or(0, Vec::len) as f64 * line_h;
    }
    let height = svg.foot(chrome, notes, bottom) + 10.0;

    let data = serde_json::json!({
        "columns": columns.iter().map(|c| serde_json::json!({
            "name": c.names[0],
            "supertitle": plain_text(&c.supertitle().join(" ")),
            "title": plain_text(&c.title().join(" ")),
        })).collect::<Vec<_>>(),
        "rows": rows.iter().enumerate().map(|(i, r)| {
            r.json(spec, spans.iter().find(|s| s.row == i))
        }).collect::<Vec<_>>(),
        "theta": plot_json(spec.show.scale.apply(theta)),
        "x_ticks": ticks,
        "notes": notes.iter().map(|n| plain_text(n)).collect::<Vec<_>>(),
    });
    let title = chrome
        .text("Title()")
        .map_or_else(|| "Forest plot".to_string(), |t| t.join(" "));
    (svg.finish(height, &title, command), data)
}

impl ForestRow {
    /// The row's cells and unrounded values, for the graph's metadata.
    fn json(&self, spec: &ForestSpec, span: Option<&ForestSpan>) -> serde_json::Value {
        let [es, se, lb, ub] = self.est.map_or([f64::NAN; 4], |[es, se, lb, ub]| {
            let (lb, ub) = spec.show.scale.interval(lb, ub);
            let se = spec.shown_se(es, se, self.weight.is_none());
            [spec.show.scale.apply(es), se, lb, ub]
        });
        let points = |v: &[ForestPoint; 5]| v.map(|p| plot_json(p.shown)).to_vec();
        serde_json::json!({
            "label": plain_text(&self.label),
            "bold": self.bold,
            "cells": self.cells,
            "mark": match self.mark {
                ForestMark::None => "none",
                ForestMark::Study => "study",
                ForestMark::Pooled => "pooled",
                ForestMark::Group => "group",
                ForestMark::Overall => "overall",
                ForestMark::Custom(_) => "custom",
            },
            "es": plot_json(es),
            "se": plot_json(se),
            "lb": plot_json(lb),
            "ub": plot_json(ub),
            "weight": self.weight.map(plot_json),
            "p": self.p.map(plot_json),
            // `[es, lower arrow, lower spike, upper arrow, upper spike]`.
            "plotted": span.map(|s| points(&s.ci)),
            "pi": span.and_then(|s| s.pi.as_ref()).map(points),
        })
    }
}

/// Range of the finite `values`, padded by 3%.
fn plot_range(values: impl Iterator<Item = f64>) -> (f64, f64) {
    let (lo, hi) = values
        .filter(|v| v.is_finite())
        .fold((f64::INFINITY, f64::NEG_INFINITY), |(a, b), v| {
            (a.min(v), b.max(v))
        });
    if lo > hi {
        return (-1.0, 1.0);
    }
    let span = if hi > lo { hi - lo } else { lo.abs().max(1.0) };
    (lo - 0.03 * span, hi + 0.03 * span)
}

/// Precision metric of the funnel plot's y axis.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum FunnelMetric {
    Se,
    InvSe,
    Var,
    InvVar,
    N,
    InvN,
}

impl FunnelMetric {
    fn parse(raw: &str) -> Result<Self, SessionError> {
        Ok(match raw.trim() {
            "" | "se" => Self::Se,
            "invse" => Self::InvSe,
            "var" => Self::Var,
            "invvar" => Self::InvVar,
            "n" => Self::N,
            "invn" => Self::InvN,
            _ => return Err(bad_plot_option(&format!("metric({raw})"))),
        })
    }

    /// `(r(metric), axis title)`.
    fn names(self) -> (&'static str, &'static str) {
        match self {
            Self::Se => ("se", "Standard error"),
            Self::InvSe => ("invse", "Inverse standard error"),
            Self::Var => ("var", "Variance"),
            Self::InvVar => ("invvar", "Inverse variance"),
            Self::N => ("n", "Sample size"),
            Self::InvN => ("invn", "Inverse sample size"),
        }
    }

    fn value(self, se: f64, n: f64) -> f64 {
        match self {
            Self::Se => se,
            Self::InvSe => 1.0 / se,
            Self::Var => se * se,
            Self::InvVar => 1.0 / (se * se),
            Self::N => n,
            Self::InvN => 1.0 / n,
        }
    }

    /// The SE at metric value `y`; `None` for the sample-size metrics.
    fn se(self, y: f64) -> Option<f64> {
        match self {
            Self::Se => Some(y),
            Self::InvSe => Some(1.0 / y),
            Self::Var => Some(y.sqrt()),
            Self::InvVar => Some(1.0 / y.sqrt()),
            Self::N | Self::InvN => None,
        }
    }

    /// The most precise studies are at the top.
    fn reversed(self) -> bool {
        matches!(self, Self::Se | Self::Var | Self::InvN)
    }

    /// Range of the plotted values. Studies without sampling variance have no inverse one and are
    /// left out.
    fn range(self, y: &[f64]) -> (f64, f64) {
        let finite = || y.iter().copied().filter(|v| v.is_finite());
        let lowest = match self {
            Self::Se | Self::Var => 0.0,
            _ => finite().fold(f64::NAN, f64::min),
        };
        (lowest, finite().fold(f64::NAN, f64::max))
    }
}

/// `contours(numlist[, lower|upper lines ...])`: significance contours around no effect.
struct FunnelContours {
    /// `r(contours)`: the argument as typed.
    text: String,
    levels: Vec<f64>,
    /// `-1` lower-tailed, `1` upper-tailed, `0` two-sided.
    side: i8,
    lines: bool,
    style: PlotStyle,
}

impl FunnelContours {
    fn parse(raw: &str) -> Result<Self, SessionError> {
        let bad = || bad_plot_option(&format!("contours({raw})"));
        let (main, sub) = split_options(raw);
        let mut out = Self {
            text: raw.split_whitespace().collect::<Vec<_>>().join(" "),
            levels: crate::runtime::ado_loader::expand_numlist(main).map_err(|_| bad())?,
            side: 0,
            lines: false,
            style: PlotStyle::default(),
        };
        // Black-box Stata 19.5: at most eight whole levels below 50, drawn in ascending order.
        let valid = |c: &f64| *c > 0.0 && *c < 50.0 && c.fract() == 0.0;
        if !(1..=8).contains(&out.levels.len()) || !out.levels.iter().all(valid) {
            return Err(bad());
        }
        out.levels.sort_by(f64::total_cmp);
        out.levels.dedup();
        for (key, arg) in parse_plot_opts(&["LOWER UPPER LINES", STYLE_OPTS], sub)? {
            match key {
                "LOWER" | "UPPER" if out.side != 0 => return Err(bad()),
                "LOWER" => out.side = -1,
                "UPPER" => out.side = 1,
                "LINES" => out.lines = true,
                _ => {
                    out.style.take(key, &arg);
                }
            }
        }
        Ok(out)
    }

    /// Legend text of contour `i`.
    fn label(&self, i: usize) -> String {
        let pct = |v: f64| plot_number(v, "%9.0g");
        let c = pct(self.levels[i]);
        match self.levels.get(i + 1) {
            _ if self.lines => format!("{c}% Significance"),
            Some(next) => format!("{c}% < p < {}%", pct(*next)),
            None => format!("p > {c}%"),
        }
    }
}

/// Everything `meta funnelplot`'s options say.
struct FunnelOptions {
    chrome: PlotChrome,
    model: MetaModelKind,
    method: MetaMethod,
    metric: FunnelMetric,
    contours: Option<FunnelContours>,
    /// `by()` variables and suboptions.
    by: Option<(Vec<String>, PlotOpts)>,
    /// `n()`: points along each curve.
    n_points: usize,
    level: f64,
    study: PlotStyle,
    ci: PlotStyle,
    es: PlotStyle,
    /// `(effect size, metric)` of the studies `meta trimfill` imputed.
    imputed: Vec<(f64, f64)>,
    /// The plots of `addplot()` as typed, and their layers once drawn.
    addplots: Vec<String>,
    addplot: Vec<PlotLayer>,
}

/// `trimfill` is the pooling method when the plot belongs to `meta trimfill`.
fn parse_funnel_options(
    session: &StataSession,
    decl: &MetaDecl,
    raw: &str,
    trimfill: Option<(MetaModelKind, MetaMethod)>,
) -> Result<FunnelOptions, SessionError> {
    let tables = [FUNNEL_OPTS, GRAPH_OPTS, TITLE_OPTS, TWOWAY_OPTS, STYLE_OPTS];
    let mut opts = parse_command_opts(&tables, raw)?;
    opts.retain(|(key, arg)| *key != "By()" || !arg.trim().is_empty());
    let count = |k: &str| opts.iter().filter(|(key, _)| *key == k).count();
    if count("METASHOW") > 1 || (count("METASHOW") > 0 && count("NOMETASHOW") > 0) {
        return Err(bad_plot_option("metashow"));
    }
    let refused = |(key, _): &&(&str, String)| in_table(TRIMFILL_REFUSED, key);
    if let Some((key, _)) = opts.iter().find(refused).filter(|_| trimfill.is_some()) {
        return Err(bad_plot_option(&option_word(key)));
    }
    // Black-box Stata 19.5: the plot is common-effect unless told otherwise, whatever `meta set`
    // declared.
    let default = trimfill.unwrap_or((MetaModelKind::Common, MetaMethod::Invvariance));
    let (model, method) = plot_model(&opts, decl)?.unwrap_or(default);
    let mut out = FunnelOptions {
        chrome: PlotChrome::default(),
        model,
        method,
        metric: FunnelMetric::Se,
        contours: None,
        by: None,
        n_points: FUNNEL_POINTS,
        level: decl.level,
        study: PlotStyle::default(),
        ci: PlotStyle::default(),
        es: PlotStyle::default(),
        imputed: Vec::new(),
        addplots: Vec::new(),
        addplot: Vec::new(),
    };
    let mut added = Vec::new();
    let mut by_sub = String::new();
    for (key, arg) in &opts {
        let arg = arg.as_str();
        match *key {
            "RANDOM[]" | "COMMON[]" | "FIXED[]" | "NOMETASHOW" | "METASHOW" | "NOLOG" => {}
            "Metric()" => out.metric = FunnelMetric::parse(arg)?,
            "CONTOURs()" => out.contours = Some(FunnelContours::parse(arg)?),
            "By()" => {
                // A repeated `by()` may change the variables and adds to the suboptions.
                let (vars, sub) = split_options(arg);
                by_sub = format!("{by_sub} {sub}");
                let sub = parse_plot_opts(&[BY_OPTS, BY_OFF_OPTS, TITLE_OPTS], &by_sub)?;
                let has = |k: &str| sub.iter().any(|(key, _)| *key == k);
                let empty = |(k, arg): &(&str, String)| {
                    k.ends_with("()") && in_table(TITLE_OPTS, k) && arg.trim().is_empty()
                };
                let clash =
                    (has("COMpact") && has("NOCOMpact")) || (has("COLFirst") && has("NOCOLFirst"));
                if clash || sub.iter().any(empty) {
                    return Err(bad_plot_option(&format!("by({arg})")));
                }
                let vars = match &out.by {
                    Some((before, _)) if vars.trim().is_empty() => before.clone(),
                    None if vars.trim().is_empty() => return Err(bad_plot_option("by()")),
                    _ => crate::commands::resolve_varlist(session.dataset(), vars, false)?,
                };
                out.by = Some((vars, sub));
            }
            "N()" => {
                let n = arg.trim().parse::<usize>().ok().filter(|n| *n > 0);
                let n = n.ok_or_else(|| bad_plot_option(&format!("n({arg})")))?;
                // More points would not change the drawing.
                out.n_points = n.min(2000);
            }
            "Level()" => out.level = plot_level(arg)?,
            "ESopts()" => out.es = PlotStyle::parse(arg)?,
            "CIopts()" => out.ci = PlotStyle::parse(arg)?,
            "ADDPLOT()" => (out.addplots, added) = parse_addplot(session, arg)?,
            "LEGend()" => out.chrome.take_legend(arg)?,
            "MLabel()" => {
                crate::commands::resolve_varlist(session.dataset(), arg, false)?;
                out.chrome.ignored.push("mlabel".to_string());
            }
            k if in_table(STYLE_OPTS, k) && !in_table(TWOWAY_OPTS, k) => {
                if !out.study.take(k, arg) {
                    out.chrome.ignored.push(option_word(k));
                }
            }
            k => out.chrome.take(k, arg)?,
        }
    }
    // Black-box Stata 19.5: the graph options of the added plots win.
    for (key, arg) in &added {
        match *key {
            "LEGend()" => out.chrome.take_legend(arg)?,
            k => out.chrome.take(k, arg)?,
        }
    }
    let sample_size = matches!(out.metric, FunnelMetric::N | FunnelMetric::InvN);
    if sample_size && trimfill.is_some() {
        return Err(bad_plot_option("metric()"));
    }
    if sample_size && session.dataset().variable("_meta_studysize").is_none() {
        return Err(SessionError::runtime(111, "study sizes not declared"));
    }
    // Black-box Stata 19.5: at most one of `level()`, `contours()`, and a sample-size metric.
    let level_given = opts.iter().any(|(key, _)| *key == "Level()");
    if [level_given, out.contours.is_some(), sample_size]
        .into_iter()
        .filter(|given| *given)
        .count()
        > 1
    {
        return Err(bad_plot_option("level(), contours(), or metric()"));
    }
    Ok(out)
}

/// The plots of `addplot((plot) (plot) ..., options)` or `addplot(plot || plot ...)`, each
/// checked, and the graph options they carry.
fn parse_addplot(
    session: &StataSession,
    raw: &str,
) -> Result<(Vec<String>, PlotOpts), SessionError> {
    let mut parts = Vec::new();
    let (mut start, mut depth, mut quoted) = (0, 0, false);
    for (i, c) in raw.char_indices() {
        let end = match c {
            '"' => {
                quoted = !quoted;
                continue;
            }
            '(' if !quoted => {
                depth += 1;
                continue;
            }
            ')' if !quoted => {
                depth -= 1;
                if depth != 0 || !raw[start..].trim_start().starts_with('(') {
                    continue;
                }
                i + 1
            }
            '|' if !quoted && depth == 0 => i,
            _ => continue,
        };
        parts.push(&raw[start..end]);
        start = i + 1;
    }
    parts.push(&raw[start..]);

    let (mut plots, mut graph) = (Vec::new(), Vec::new());
    for part in parts.into_iter().map(str::trim).filter(|p| !p.is_empty()) {
        let inner = part.strip_prefix('(').and_then(|p| p.strip_suffix(')'));
        let part = inner.unwrap_or(part).trim();
        let own_options = part.starts_with(',');
        if !own_options {
            crate::commands::graphics::validate_twoway_addplot_segment(session, part)?;
        }
        let (plot, options) = split_options(part);
        let mut layer = format!("{plot},");
        for tok in split_option_tokens(options) {
            let has_arg = tok.arg.is_some();
            match match_plot_option(&[GRAPH_OPTS, TITLE_OPTS, TWOWAY_OPTS], &tok.name, has_arg) {
                // Black-box Stata 19.5: an added plot does not name or save the graph.
                Ok("NAME()" | "SAVing()" | "NODRAW") => continue,
                Ok(key) => graph.push((key, tok.arg.unwrap_or_default())),
                Err(e) if own_options => return Err(e),
                Err(_) => {}
            }
            layer = format!("{layer} {}", tok.raw);
        }
        if !own_options {
            plots.push(format!("({layer})"));
        }
    }
    Ok((plots, graph))
}

/// The layers `twoway` draws for `plots`, leaving the graphs in memory as they were; `None` when
/// this renderer has no equivalent plot type.
fn addplot_layers(session: &mut StataSession, plots: &[String]) -> Option<Vec<PlotLayer>> {
    const TEMP: &str = "__meta_addplot";
    if plots.is_empty() {
        return Some(Vec::new());
    }
    let current = session.current_plot_name().map(str::to_string);
    let graphs = session.plots().to_vec();
    let command = format!("{}, name({TEMP}, replace) nodraw", plots.join(" "));
    let drawn = crate::commands::graphics::exec_twoway(session, &command).is_ok();
    let mut temp = session.plots().iter().rev();
    let temp = temp.find(|p| drawn && p.name.as_deref() == Some(TEMP));
    let layers = temp.map(|p| crate::commands::graphics::drawable(p).layers);
    session.set_plots_only(graphs);
    session.set_current_plot_name(current);
    layers
}

/// One curve pair of the funnel: the pseudo confidence interval or a significance contour.
struct FunnelBand {
    label: String,
    /// `(metric, lower x, upper x)`.
    points: Vec<(f64, f64, f64)>,
}

/// One panel: all studies, or one `by()` group.
struct FunnelPanel {
    title: Option<String>,
    theta: f64,
    /// `(effect size, metric)`.
    studies: Vec<(f64, f64)>,
    bands: Vec<FunnelBand>,
}

/// The panels and their arrangement.
#[derive(Default)]
struct FunnelPage {
    panels: Vec<FunnelPanel>,
    /// Range of the metric.
    y: (f64, f64),
    x_title: String,
    n_cols: Option<usize>,
    note: Vec<String>,
    /// Lines above and below every panel.
    head: Vec<String>,
    foot: Vec<String>,
}

/// Panel title of the `by()` group holding `row`.
fn funnel_panel_title(session: &StataSession, vars: &[String], row: usize) -> String {
    let text = |var: &String| {
        if plot_row_key(session, std::slice::from_ref(var), row).is_none() {
            "(missing)".to_string()
        } else {
            plot_group_text(session, var, row, None)
        }
    };
    vars.iter().map(text).collect::<Vec<_>>().join(", ")
}

/// `Graphs by a, b, and c`, with the variables' labels.
fn funnel_by_note(session: &StataSession, vars: &[String]) -> String {
    let mut names: Vec<String> = vars.iter().map(|v| plot_var_title(session, v)).collect();
    if names.len() > 2 {
        // Black-box Stata 19.5: the first of three or more variables goes by its name.
        names[0].clone_from(&vars[0]);
    }
    let list = match names.as_slice() {
        [first @ .., a, b] if !first.is_empty() => format!("{}, {a}, and {b}", first.join(", ")),
        names => names.join(" and "),
    };
    format!("Graphs by {list}")
}

/// The dataset rows of the `by()` groups in order; with `missing`, a missing value sorts after the
/// others.
fn funnel_groups(
    session: &StataSession,
    vars: &[String],
    rows: &[usize],
    missing: bool,
) -> Vec<Vec<usize>> {
    let mut groups: BTreeMap<_, Vec<usize>> = BTreeMap::new();
    for &row in rows {
        let key: Vec<_> = vars
            .iter()
            .map(|v| plot_row_key(session, std::slice::from_ref(v), row))
            .map(|key| (key.is_none(), key))
            .collect();
        if missing || !key.iter().any(|(absent, _)| *absent) {
            groups.entry(key).or_default().push(row);
        }
    }
    groups.into_values().collect()
}

/// `meta funnelplot [if] [in] [, options]`: effect sizes against a precision metric with the
/// pseudo confidence interval or significance contours, registered as a session graph.
pub(super) fn exec_meta_funnelplot(
    session: &mut StataSession,
    rest: &str,
) -> Result<(), SessionError> {
    session.r_returns_mut().clear();
    let decl = read_meta_decl(session)?;
    let (main_raw, opts_raw) = split_options(rest);
    // Black-box Stata 19.5: one or two numeric variables are accepted and unused.
    let (unused, if_expr, in_range) = plot_qualifiers(main_raw)?;
    if !unused.trim().is_empty() {
        let names = crate::commands::resolve_varlist(session.dataset(), &unused, false)?;
        let first = session.dataset().variable(&names[0]);
        if first.is_some_and(|v| !v.data().is_numeric()) {
            return Err(SessionError::runtime(109, "string variable not allowed"));
        }
        if names.len() > 2 {
            return Err(SessionError::runtime(103, "too many variables"));
        }
    }
    let mut opt = parse_funnel_options(session, &decl, opts_raw, None)?;

    // An empty sample gives an empty plot, not an error.
    let (rows, es, se) = match collect_meta_sample(session, if_expr.as_deref(), in_range.as_ref()) {
        Err(e) if e.rc() == 2000 => Default::default(),
        other => other?,
    };
    let value = |name: &str, row: usize| {
        let var = session.dataset().variable(name);
        match var.and_then(|v| v.data().get_num(row)) {
            Some(StataNum::Finite(v)) => v,
            _ => f64::NAN,
        }
    };
    let metric = opt.metric;
    let y_of = |&row: &usize| {
        let [se, size] = ["_meta_se", "_meta_studysize"].map(|name| value(name, row));
        metric.value(se, size)
    };
    let y: Vec<f64> = rows.iter().map(y_of).collect();
    // Black-box Stata 19.5: the range also counts the studies without an effect size.
    let mask = eval_row_mask(session, if_expr.as_deref(), in_range.as_ref())?;
    let sampled: Vec<usize> = (0..mask.len()).filter(|&row| mask[row]).collect();
    let y_range = metric.range(&sampled.iter().map(y_of).collect::<Vec<_>>());

    let pool = MetaPool {
        es: &es,
        se: &se,
        cells: None,
        estype: &decl.estype,
        model: opt.model,
        // Black-box Stata 19.5: the estimate is inverse-variance even when `r(method)` says
        // `mhaenszel`.
        method: match opt.method {
            MetaMethod::Mhaenszel => MetaMethod::Invvariance,
            method => method,
        },
        se_adj: SeAdj::Default,
        tdist: false,
        level: opt.level,
        fixed_tau: None,
        iter: Tau2Iter::default(),
        pi_level: None,
    };
    let panel = |title: Option<String>, idx: &[usize]| -> Result<FunnelPanel, SessionError> {
        // Black-box Stata 19.5: an estimate that does not converge leaves the plot without one.
        let theta = match idx {
            [] => f64::NAN,
            _ => match pool.fit(idx) {
                Err(e) if e.rc() == 430 => f64::NAN,
                fit => fit?.theta,
            },
        };
        Ok(FunnelPanel {
            title,
            theta,
            studies: idx.iter().map(|&i| (es[i], y[i])).collect(),
            bands: funnel_bands(&opt, y_range, theta),
        })
    };
    let every: Vec<usize> = (0..rows.len()).collect();
    let overall = panel(None, &every)?;
    // Black-box Stata 19.5: with incomplete studies in the sample `r(theta)`, unlike the drawn
    // estimate, takes `tau2` as 0 and divides by the weights of all studies with a standard error.
    let theta = if sampled.len() == rows.len() {
        overall.theta
    } else {
        let (mut sum, mut total) = (0.0, 0.0);
        for &row in &sampled {
            let [es, se] = ["_meta_es", "_meta_se"].map(|name| value(name, row));
            let weight = se.powi(-2);
            if weight.is_finite() {
                total += weight;
                sum += if es.is_finite() { weight * es } else { 0.0 };
            }
        }
        sum / total
    };
    let mut page = FunnelPage {
        y: y_range,
        x_title: decl.eslabel.clone(),
        ..FunnelPage::default()
    };
    if let Some((vars, sub)) = &opt.by {
        let has = |k: &str| sub.iter().any(|(key, _)| *key == k);
        // Black-box Stata 19.5: a group of incomplete studies has an empty panel, but some study
        // needs a value of the metric.
        let groups = funnel_groups(session, vars, &sampled, has("MISSing"));
        if groups.is_empty() {
            return Err(bad_plot_option("by()"));
        }
        if !sampled.iter().any(|row| y_of(row).is_finite()) {
            return Err(SessionError::runtime(7, "no studies to plot"));
        }
        let mut shown = Vec::new();
        for group in &groups {
            let title = funnel_panel_title(session, vars, group[0]);
            let of = |row: &usize| rows.binary_search(row).ok();
            let idx: Vec<usize> = group.iter().filter_map(of).collect();
            page.panels.push(panel(Some(title), &idx)?);
            shown.extend(idx);
        }
        if has("TOTal") {
            // Black-box Stata 19.5: the studies of the other panels.
            shown.sort_unstable();
            page.panels.push(panel(Some("Total".to_string()), &shown)?);
        }
        page.note.push(funnel_by_note(session, vars));
    } else {
        page.panels.push(overall);
    }
    if let Some((_, sub)) = &opt.by {
        page.take_by_options(&mut opt.chrome, sub)?;
    }

    // `r(xmin)` and `r(xmax)` cover the whole dataset, not just the plotted studies.
    let all_es = collect_meta_sample(session, None, None).map_or_else(|_| Vec::new(), |s| s.1);
    let r_macros = [
        ("model", opt.model.name().to_string()),
        ("method", opt.method.stata_name().to_string()),
        ("metric", opt.metric.names().0.to_string()),
    ];
    let contours = opt.contours.as_ref().map(|c| c.text.clone());
    let command = format!("meta funnelplot {}", rest.trim());
    record_funnel(session, opt, &page, command.trim())?;
    let r = session.r_returns_mut();
    r.clear();
    for (name, v) in [
        ("theta", theta),
        ("xmin", all_es.iter().copied().fold(f64::NAN, f64::min)),
        ("xmax", all_es.iter().copied().fold(f64::NAN, f64::max)),
        ("ymin", y_range.0),
        ("ymax", y_range.1),
    ] {
        r.set_scalar(name, StataScalar::from_f64(v));
    }
    for (name, text) in r_macros {
        r.set_macro(name, text);
    }
    if let Some(text) = contours {
        r.set_macro("contours", text);
    }
    Ok(())
}

/// Draw the page with its `addplot()` layers and register it as a session graph.
fn record_funnel(
    session: &mut StataSession,
    mut opt: FunnelOptions,
    page: &FunnelPage,
    command: &str,
) -> Result<(), SessionError> {
    match addplot_layers(session, &opt.addplots) {
        Some(layers) => opt.addplot = layers,
        None => opt.chrome.ignored.push("addplot".to_string()),
    }
    let (svg, data) = draw_funnel(&opt, page, command);
    let data = ("meta_funnelplot", data);
    opt.chrome
        .record(session, command.to_string(), svg, data, opt.addplot)
}

/// Result of `meta trimfill` for its `funnel` plot.
pub(super) struct TrimfillFunnel<'a> {
    /// The observed studies, then the imputed ones.
    pub es: &'a [f64],
    pub se: &'a [f64],
    pub n_observed: usize,
    /// Pooled estimate of all of them and its method.
    pub theta: f64,
    pub method: (MetaModelKind, MetaMethod),
}

/// `meta trimfill, funnel[(options)]`: the funnel plot around the estimate that includes the
/// imputed studies, which have their own legend key.
pub(super) fn trimfill_funnel(
    session: &mut StataSession,
    decl: &MetaDecl,
    options: &str,
    fill: &TrimfillFunnel,
    command: &str,
) -> Result<(), SessionError> {
    let mut opt = parse_funnel_options(session, decl, options, Some(fill.method))?;
    let y: Vec<f64> = fill.se.iter().map(|&s| opt.metric.value(s, 0.0)).collect();
    let y_range = opt.metric.range(&y);
    let mut studies: Vec<_> = fill.es.iter().copied().zip(y).collect();
    opt.imputed = studies.split_off(fill.n_observed);
    let page = FunnelPage {
        panels: vec![FunnelPanel {
            title: None,
            theta: fill.theta,
            studies,
            bands: funnel_bands(&opt, y_range, fill.theta),
        }],
        y: y_range,
        x_title: decl.eslabel.clone(),
        ..FunnelPage::default()
    };
    record_funnel(session, opt, &page, command)
}

impl FunnelPage {
    /// Graph options with `by()`: the ones inside it describe the whole graph; titles and notes
    /// outside it belong to each panel, where `subtitle()` replaces the name of the group, and an
    /// outside `legend(off)` has no effect.
    fn take_by_options(
        &mut self,
        chrome: &mut PlotChrome,
        sub: &PlotOpts,
    ) -> Result<(), SessionError> {
        let mut take = |key: &str| chrome.texts.remove(key);
        self.head = take("Title()").unwrap_or_default();
        self.foot = take("NOTE()").unwrap_or_default();
        self.foot.extend(take("CAPtion()").unwrap_or_default());
        if let Some(text) = take("SUBtitle()") {
            let panels = self.panels.iter_mut();
            panels.for_each(|p| p.title = Some(text.join(" ")));
        }
        chrome.legend_off = false;
        for (key, arg) in sub {
            let count = || arg.trim().parse::<usize>().ok().filter(|n| *n > 0);
            match *key {
                "Cols()" => self.n_cols = count(),
                "Rows()" => self.n_cols = count().map(|r| self.panels.len().div_ceil(r)),
                "NOTE()" => self.note = plot_text(arg)?,
                k if k.contains("itle()") || k == "CAPtion()" => {
                    chrome.texts.insert(k, plot_text(arg)?);
                }
                "LEGend()" => chrome.take_legend(arg)?,
                _ => {}
            }
        }
        Ok(())
    }
}

/// Points along each curve unless `n()` says otherwise.
const FUNNEL_POINTS: usize = 300;

/// Curves of one funnel panel over the metric range `(y0, y1)`: the contours around zero, or
/// the pseudo confidence interval around `theta`. An empty sample keeps the labels of its curves.
fn funnel_bands(opt: &FunnelOptions, (y0, y1): (f64, f64), theta: f64) -> Vec<FunnelBand> {
    let n = match opt.metric {
        FunnelMetric::N | FunnelMetric::InvN => return Vec::new(),
        _ if !y1.is_finite() => 0,
        // The curves are straight lines in the SE itself.
        FunnelMetric::Se => opt.n_points.min(2),
        // Black-box Stata 19.5: `n()` has no effect on one-sided contours.
        _ if opt.contours.as_ref().is_some_and(|c| c.side != 0) => FUNNEL_POINTS,
        _ => opt.n_points,
    };
    let band = |label: String, lower: f64, upper: f64, center: f64| {
        let point = |i: usize| {
            let y = y0 + (y1 - y0) * i as f64 / (n.max(2) - 1) as f64;
            let se = opt.metric.se(y)?;
            Some((y, center - lower * se, center + upper * se))
        };
        let points = (0..n).filter_map(point).collect();
        FunnelBand { label, points }
    };
    let Some(c) = &opt.contours else {
        let z = z_crit(opt.level);
        let label = format!("Pseudo {}% CI", plot_number(opt.level, "%9.0g"));
        return vec![band(label, z, z, theta)];
    };
    let curve = |(i, p): (usize, &f64)| {
        let (two, one) = (z_crit(100.0 - p), z_crit(100.0 - 2.0 * p));
        let (lower, upper) = match c.side {
            0 => (two, two),
            -1 => (one, 0.0),
            _ => (0.0, one),
        };
        band(c.label(i), lower, upper, 0.0)
    };
    c.levels.iter().enumerate().map(curve).collect()
}

/// The points of an `addplot()` layer, its label, and whether it has a line and markers.
type FunnelOverlay<'a> = (&'a [(f64, f64)], Option<&'a str>, bool, bool);

fn funnel_overlay(layer: &PlotLayer) -> Option<FunnelOverlay<'_>> {
    let (points, label, line, dots) = match layer {
        PlotLayer::Scatter { points, label, .. } => (points, label, false, true),
        PlotLayer::Line { points, label, .. } => (points, label, true, false),
        PlotLayer::Connected { points, label, .. } => (points, label, true, true),
        _ => return None,
    };
    Some((points, label.as_deref(), line, dots))
}

/// Symbol of a legend key.
#[derive(Clone, Copy)]
enum FunnelGlyph<'a> {
    Area,
    Line(f64, Option<&'a str>),
    Point(&'a PlotStyle),
}

/// A legend key: symbol, color, and text.
type FunnelKey<'a> = (FunnelGlyph<'a>, &'a str, String);

impl FunnelOptions {
    /// Contours drawn as shaded regions.
    fn filled(&self) -> bool {
        self.contours.as_ref().is_some_and(|c| !c.lines)
    }

    fn band_style(&self) -> &PlotStyle {
        self.contours.as_ref().map_or(&self.ci, |c| &c.style)
    }

    fn band_color(&self, i: usize) -> &str {
        /// Contour fills, from the most to the least significant region.
        const FILLS: [&str; 8] = [
            "#EEF1F5", "#DCE2E9", "#CAD2DC", "#B8C2CF", "#A6B3C2", "#94A3B5", "#8294A8", "#70849B",
        ];
        let default = if self.filled() {
            FILLS[i.min(7)]
        } else {
            "#8B93A0"
        };
        self.band_style().color(default)
    }

    fn study_color(&self) -> &str {
        self.study.color(SERIES_PALETTE[0])
    }

    fn theta_color(&self) -> &str {
        self.es.color(SERIES_PALETTE[1])
    }

    fn overlay_color(i: usize) -> &'static str {
        SERIES_PALETTE[(i + 2) % SERIES_PALETTE.len()]
    }

    /// Legend keys after `legend(order() label())`.
    fn legend_keys(&self, bands: &[FunnelBand]) -> Vec<FunnelKey<'_>> {
        let mut keys = Vec::new();
        for (i, b) in bands.iter().enumerate() {
            let glyph = if self.filled() {
                FunnelGlyph::Area
            } else {
                FunnelGlyph::Line(1.4, self.band_style().dash)
            };
            keys.push((glyph, self.band_color(i), b.label.clone()));
        }
        let studies = FunnelGlyph::Point(&self.study);
        let observed = if self.imputed.is_empty() {
            "Studies"
        } else {
            "Observed studies"
        };
        keys.push((studies, self.study_color(), observed.to_string()));
        let subscript = match self.method {
            MetaMethod::Reml => "REML",
            MetaMethod::Ml => "MLE",
            MetaMethod::Eb => "EB",
            MetaMethod::Pmandel => "PM",
            MetaMethod::Dlaird => "DL",
            MetaMethod::Sjonkman => "SJ",
            MetaMethod::Hedges => "HE",
            MetaMethod::Hschmidt => "HS",
            MetaMethod::Mhaenszel => "MH",
            MetaMethod::Invvariance | MetaMethod::Ivariance => "IV",
        };
        let theta = FunnelGlyph::Line(1.6, self.es.dash);
        let text = format!("Estimated θ{SUB}{subscript}{END}");
        keys.push((theta, self.theta_color(), text));
        if !self.imputed.is_empty() {
            let glyph = FunnelGlyph::Point(&PlotStyle::HOLLOW);
            keys.push((glyph, SERIES_PALETTE[1], "Imputed studies".to_string()));
        }
        for (i, layer) in self.addplot.iter().enumerate() {
            if let Some((_, label, line, _)) = funnel_overlay(layer) {
                let glyph = if line {
                    FunnelGlyph::Line(1.6, None)
                } else {
                    FunnelGlyph::Point(&PlotStyle::PLAIN)
                };
                keys.push((
                    glyph,
                    Self::overlay_color(i),
                    label.unwrap_or("y").to_string(),
                ));
            }
        }
        for (k, text) in &self.chrome.legend_labels {
            if let Some(key) = k.checked_sub(1).and_then(|k| keys.get_mut(k)) {
                key.2.clone_from(text);
            }
        }
        let Some(order) = &self.chrome.legend_order else {
            return keys;
        };
        let pick = |k: &usize| keys.get(k.checked_sub(1)?).cloned();
        order.iter().filter_map(pick).collect()
    }

    /// Draw the legend from `top` down, as many keys on a line as fit; returns the new `top`.
    fn draw_legend(&self, svg: &mut PlotSvg, keys: &[FunnelKey<'_>], mut top: f64) -> f64 {
        let width = |k: &FunnelKey<'_>| 40.0 + plot_text_width(&k.2, 11.0);
        let muted = format!(" fill=\"{INK_2}\"");
        let mut rest = keys;
        while !rest.is_empty() && !self.chrome.legend_off {
            let mut total = 0.0;
            let fits = |k: &&FunnelKey<'_>| {
                total += width(k);
                total < CANVAS_W - 40.0
            };
            let n = rest.iter().take_while(fits).count().max(1);
            let (line, after) = rest.split_at(n);
            let mut x = (CANVAS_W - line.iter().map(width).sum::<f64>()) / 2.0;
            let y = top + 8.0;
            for key in line {
                let (glyph, color, text) = key;
                match *glyph {
                    FunnelGlyph::Area => {
                        let (a, b) = (y - 5.0, y + 5.0);
                        let p = [(x, a), (x + 20.0, a), (x + 20.0, b), (x, b)];
                        svg.path(&p, Some(color), Some((SPINE, 0.5, None)));
                    }
                    FunnelGlyph::Line(w, dash) => {
                        svg.line([x, y, x + 20.0, y], (color, w, dash));
                    }
                    FunnelGlyph::Point(style) => svg.marker(x + 10.0, y, 3.2, style, 'o', color),
                }
                svg.text(x + 26.0, y + 4.0, 11.0, "start", &muted, text);
                x += width(key);
            }
            top += 18.0;
            rest = after;
        }
        top
    }
}

/// The data range shared by all funnel panels.
struct FunnelFrame {
    x: (f64, f64),
    y: (f64, f64),
    /// Range of the plotted studies' metric.
    metric: (f64, f64),
    /// The metric grows downwards.
    reversed: bool,
    x_ticks: Vec<(f64, String)>,
    y_ticks: Vec<(f64, String)>,
}

impl FunnelFrame {
    fn new(opt: &FunnelOptions, page: &FunnelPage) -> Self {
        let chrome = &opt.chrome;
        let given = |a: &PlotAxis| -> Vec<f64> {
            let labels = a.labels.iter().flatten().map(|l| l.0);
            labels.chain(a.range.iter().copied()).collect()
        };
        let (mut xs, mut ys) = (given(&chrome.x), given(&chrome.y));
        ys.extend([page.y.0, page.y.1]);
        for p in &page.panels {
            xs.push(p.theta);
            xs.extend(p.studies.iter().map(|s| s.0));
            let bands = p.bands.iter().flat_map(|b| &b.points);
            xs.extend(bands.flat_map(|(_, l, u)| [*l, *u]));
        }
        let added = opt.addplot.iter().filter_map(funnel_overlay).map(|o| o.0);
        for (x, y) in added.flatten().chain(&opt.imputed) {
            xs.push(*x);
            ys.push(*y);
        }
        let (x, y) = (plot_range(xs.into_iter()), plot_range(ys.into_iter()));
        let shown = |axis: &PlotAxis, (lo, hi): (f64, f64)| {
            let mut ticks = axis.ticks(lo, hi);
            ticks.retain(|t| t.0 >= lo && t.0 <= hi);
            ticks
        };
        Self {
            x,
            y,
            metric: page.y,
            reversed: chrome.y.reverse.unwrap_or(opt.metric.reversed()),
            x_ticks: shown(&chrome.x, x),
            y_ticks: shown(&chrome.y, y),
        }
    }

    /// Draw one panel into the box `[x0, y0, x1, y1]`; the outer panels label the axes.
    fn draw(
        &self,
        svg: &mut PlotSvg,
        opt: &FunnelOptions,
        p: &FunnelPanel,
        [x0, y0, x1, y1]: [f64; 4],
        (label_x, label_y): (bool, bool),
    ) {
        let sx = |v: f64| x0 + (v - self.x.0) / (self.x.1 - self.x.0) * (x1 - x0);
        let sy = |v: f64| {
            let t = (v - self.y.0) / (self.y.1 - self.y.0) * (y1 - y0);
            if self.reversed { y0 + t } else { y1 - t }
        };
        let muted = format!(" fill=\"{INK_2}\"");
        for (v, text) in &self.y_ticks {
            svg.line([x0, sy(*v), x1, sy(*v)], (GRID, 1.0, None));
            if label_y {
                svg.text(x0 - 7.0, sy(*v) + 4.0, 11.0, "end", &muted, text);
            }
        }
        let style = opt.band_style();
        // One-sided contours have a single curve.
        let side = opt.contours.as_ref().map_or(0, |c| c.side);
        for (i, band) in p.bands.iter().enumerate() {
            let points = band.points.iter();
            let lower: Vec<_> = points.clone().map(|(y, l, _)| (sx(*l), sy(*y))).collect();
            let upper: Vec<_> = points.map(|(y, _, u)| (sx(*u), sy(*y))).collect();
            let color = opt.band_color(i);
            if opt.filled() {
                let ring: Vec<_> = lower.iter().chain(upper.iter().rev()).copied().collect();
                svg.path(&ring, Some(color), None);
                continue;
            }
            for (curve, shown) in [(lower, side <= 0), (upper, side >= 0)] {
                if shown {
                    let stroke = (color, style.width.unwrap_or(1.4), style.dash);
                    svg.path(&curve, None, Some(stroke));
                }
            }
        }
        let inside = |v: f64, (lo, hi): (f64, f64)| v >= lo && v <= hi;
        let refline = (REFLINE, 1.0, Some(REFLINE_DASH));
        for v in opt.chrome.x.lines.iter().filter(|v| inside(**v, self.x)) {
            svg.line([sx(*v), y0, sx(*v), y1], refline);
        }
        for v in opt.chrome.y.lines.iter().filter(|v| inside(**v, self.y)) {
            svg.line([x0, sy(*v), x1, sy(*v)], refline);
        }
        if p.theta.is_finite() {
            let x = sx(p.theta);
            let stroke = (opt.theta_color(), opt.es.width.unwrap_or(1.6), opt.es.dash);
            svg.line([x, sy(self.metric.0), x, sy(self.metric.1)], stroke);
        }
        for (es, y) in p.studies.iter().filter(|s| s.1.is_finite()) {
            svg.marker(sx(*es), sy(*y), 3.2, &opt.study, 'o', opt.study_color());
        }
        for (es, y) in opt.imputed.iter().filter(|s| s.1.is_finite()) {
            let color = SERIES_PALETTE[1];
            svg.marker(sx(*es), sy(*y), 3.2, &PlotStyle::HOLLOW, 'o', color);
        }
        for (i, layer) in opt.addplot.iter().enumerate() {
            let Some((points, _, line, dots)) = funnel_overlay(layer) else {
                continue;
            };
            let color = FunnelOptions::overlay_color(i);
            let points: Vec<_> = points.iter().map(|(x, y)| (sx(*x), sy(*y))).collect();
            if line {
                svg.path(&points, None, Some((color, 1.6, None)));
            }
            for (x, y) in points.into_iter().filter(|_| dots) {
                svg.marker(x, y, 3.2, &PlotStyle::PLAIN, 'o', color);
            }
        }
        svg.line([x0, y0, x0, y1], (SPINE, 1.0, None));
        svg.line([x0, y1, x1, y1], (SPINE, 1.0, None));
        for (v, text) in self.x_ticks.iter().filter(|_| label_x) {
            svg.line([sx(*v), y1, sx(*v), y1 + 4.0], (SPINE, 1.0, None));
            svg.text(sx(*v), y1 + 16.0, 11.0, "middle", &muted, text);
        }
    }
}

/// Draw the funnel panels; also returns the plotted values.
fn draw_funnel(
    opt: &FunnelOptions,
    page: &FunnelPage,
    command: &str,
) -> (String, serde_json::Value) {
    use serde_json::json;
    const LEFT: f64 = 66.0;
    const RIGHT: f64 = 16.0;
    const GAP: f64 = 16.0;
    let chrome = &opt.chrome;
    let frame = FunnelFrame::new(opt, page);
    let mut svg = PlotSvg {
        body: String::new(),
        width: CANVAS_W,
    };
    let default_title = if opt.contours.is_some() {
        "Contour-enhanced funnel plot"
    } else {
        "Funnel plot"
    };
    let top = svg.head(chrome, Some(default_title), 8.0) + 8.0;
    let keys = opt.legend_keys(&page.panels[0].bands);
    let top = opt.draw_legend(&mut svg, &keys, top) + 8.0;

    let text_or = |key: &str, default: &str| -> Vec<String> {
        let given = chrome.text(key).cloned();
        given.unwrap_or_else(|| vec![default.to_string()])
    };
    let x_title = text_or("XTitle()", &page.x_title);
    let y_title = text_or("YTitle()", opt.metric.names().1);
    let n = page.panels.len();
    let n_cols = page
        .n_cols
        .unwrap_or_else(|| (n as f64).sqrt().ceil() as usize)
        .clamp(1, n);
    let n_rows = n.div_ceil(n_cols);
    let titled = page.panels[0].title.is_some();
    let over = if titled {
        18.0 + 14.0 * page.head.len() as f64
    } else {
        0.0
    };
    let under = 14.0 * page.foot.len() as f64;
    let feet = chrome.text("NOTE()").unwrap_or(&page.note).len()
        + chrome.text("CAPtion()").map_or(0, Vec::len);
    let below = 36.0 + 15.0 * x_title.len() as f64 + 14.0 * feet as f64;
    let min_h = if n_rows > 1 { 150.0 } else { 220.0 };
    let pitch = ((CANVAS_H - top - below) / n_rows as f64).max(min_h + over + under + GAP);
    let panel_h = pitch - over - under - GAP;
    let panel_w = (CANVAS_W - LEFT - RIGHT - GAP * (n_cols - 1) as f64) / n_cols as f64;
    let bottom = top + pitch * n_rows as f64 - GAP;
    let (ink, muted) = (format!(" fill=\"{INK}\""), format!(" fill=\"{INK_2}\""));
    let bold = format!(" font-weight=\"600\"{ink}");
    for (k, p) in page.panels.iter().enumerate() {
        let x0 = LEFT + (k % n_cols) as f64 * (panel_w + GAP);
        let y0 = top + (k / n_cols) as f64 * pitch + over;
        let (x1, y1) = (x0 + panel_w, y0 + panel_h);
        if let Some(title) = &p.title {
            for (i, line) in page.head.iter().chain([title]).enumerate() {
                let y = y0 - 6.0 - 14.0 * (page.head.len() - i) as f64;
                svg.text((x0 + x1) / 2.0, y, 11.5, "middle", &bold, line);
            }
            for (i, line) in page.foot.iter().enumerate() {
                let y = y1 + 30.0 + 14.0 * i as f64;
                svg.text(x0, y, 10.5, "start", &muted, line);
            }
        }
        let labels = (k + n_cols >= n, k % n_cols == 0);
        frame.draw(&mut svg, opt, p, [x0, y0, x1, y1], labels);
    }
    let mut y = bottom + 20.0;
    for line in &x_title {
        y += 14.0;
        let mid = (LEFT + CANVAS_W - RIGHT) / 2.0;
        svg.text(mid, y, 12.0, "middle", &ink, line);
    }
    let y_mid = (top + bottom) / 2.0;
    for (i, line) in y_title.iter().enumerate() {
        let x = 16.0 + 14.0 * i as f64;
        let turn = format!("{ink} transform=\"rotate(-90 {x:.2} {y_mid:.2})\"");
        svg.text(x, y_mid, 12.0, "middle", &turn, line);
    }
    let height = svg.foot(chrome, &page.note, y + 2.0) + 12.0;

    let points = |v: &[(f64, f64)]| -> Vec<_> {
        let point = |(x, y): &(f64, f64)| [plot_json(*x), plot_json(*y)];
        v.iter().map(point).collect()
    };
    let panel_json = |p: &FunnelPanel| {
        let band = |b: &FunnelBand| {
            // `[metric, lower, upper]` along each curve.
            let points = b.points.iter().map(|&(y, l, u)| [y, l, u].map(plot_json));
            json!({ "label": b.label, "points": points.collect::<Vec<_>>() })
        };
        json!({
            "title": p.title,
            "theta": plot_json(p.theta),
            "studies": points(&p.studies),
            "bands": p.bands.iter().map(band).collect::<Vec<_>>(),
        })
    };
    let data = json!({
        "metric": opt.metric.names().0,
        "x_title": x_title.join(" "),
        "y_title": y_title.join(" "),
        "y_reversed": frame.reversed,
        "legend": keys.iter().map(|k| plain_text(&k.2)).collect::<Vec<_>>(),
        "panels": page.panels.iter().map(panel_json).collect::<Vec<_>>(),
        "imputed": points(&opt.imputed),
    });
    let title = chrome
        .text("Title()")
        .map_or_else(|| default_title.to_string(), |t| t.join(" "));
    (svg.finish(height, &title, command), data)
}
