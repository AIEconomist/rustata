//! What `mi estimate` prints: the header, the table of coefficients and the notes below it.
//!
//! Every width, break and word is that of black-box StataNow/SE 19.5 at a line size of 80.

use super::{Options, floats, scalar};
use crate::commands::result_tables::show;
use crate::dataset::{StataDataset, StataNum};
use crate::estimation::estout::abbrev_row_label;
use crate::session::{MatrixCell, ReturnStore, StataMatrix, StataMissing};
use std::collections::{BTreeMap, BTreeSet};

const LINE: usize = 78;
const MEANS: [&str; 4] = ["mean", "total", "proportion", "ratio"];

/// The options for ratios: how the ratios and those of the constant are called, and the commands.
pub(super) const RATIOS: [(&str, &str, &str, &str, &str); 5] = [
    (
        "or",
        "Odds ratio",
        "odds ratios",
        "odds",
        "logit logistic ologit clogit xtlogit fracreg meglm melogit meologit xtologit meqrlogit \
         xtmelogit",
    ),
    (
        "irr",
        "IRR",
        "incidence-rate ratios",
        "incidence rate",
        "poisson nbreg gnbreg xtpoisson xtnbreg zip zinb mepoisson menbreg meqrpoisson \
         xtmepoisson cpoisson tpoisson ztp tnbreg ztnb etpoisson",
    ),
    (
        "hr",
        "Haz. ratio",
        "hazard ratios",
        "hazard",
        "stcox streg mestreg",
    ),
    ("shr", "SHR", "subhazard ratios", "", "stcrreg"),
    ("rrr", "RRR", "relative-risk ratios", "", "mlogit"),
];

/// The counts of a fit, and what the note calls those that vary between imputations.
pub(super) const COUNTS: [(&str, &str); 10] = [
    ("N_g", "Number of groups"),
    ("g_min", ""),
    ("g_avg", ""),
    ("g_max", "Number of observations per group"),
    ("N_clust", "Number of clusters"),
    ("N_strata", "Number of strata"),
    ("N_psu", "Number of primary clusters"),
    ("N_pop", "Population size"),
    ("N_subpop", "Subpopulation size"),
    ("N_sub", "Number of observations in a subpopulation"),
];

/// The parameters that have rows below the table for `exp(power * x)`: the name of the parameter,
/// that of the row, the power and the commands.
const DERIVED: [(&str, &str, f64, &str); 9] = [
    ("lnalpha", "alpha", 1.0, "nbreg tnbreg zinb xtpoisson"),
    ("lndelta", "delta", 1.0, "nbreg"),
    ("ln_r", "r", 1.0, "xtnbreg"),
    ("ln_s", "s", 1.0, "xtnbreg"),
    (
        "lnsig2u",
        "sigma_u",
        0.5,
        "xtlogit xtprobit xtcloglog xtpoisson",
    ),
    ("lnsigma", "sigma", 1.0, "streg intreg"),
    ("ln_p", "p", 1.0, "streg"),
    ("ln_p", "1/p", -1.0, "streg"),
    ("lngamma", "gamma", 1.0, "streg"),
];

/// A part of a coefficient's name: `2` and `o` of `2o.g`, `c` and `L` of `cL.x`.
struct Part<'a> {
    level: Option<i64>,
    marks: &'a str,
    series: &'a str,
    variable: &'a str,
}

impl<'a> Part<'a> {
    fn of(text: &'a str) -> Self {
        let split = text.rsplit_once('.').filter(|_| !text.contains('('));
        let (operator, variable) = split.unwrap_or(("", text));
        let marks = operator.trim_start_matches(|c: char| c.is_ascii_digit());
        let series = marks.trim_start_matches(|c: char| c.is_ascii_lowercase());
        Self {
            level: operator[..operator.len() - marks.len()].parse().ok(),
            marks: &marks[..marks.len() - series.len()],
            series,
            variable,
        }
    }

    fn is_base(&self) -> bool {
        self.marks.contains('b') && !self.marks.contains("bn")
    }

    fn is_omitted(&self) -> bool {
        self.marks.contains('o')
    }
}

/// How the rows of a term look.
#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Plain,
    /// A variable with a time-series operator.
    Series,
    Factor,
    /// A product with factor levels.
    Interaction,
    /// A product of continuous variables.
    Product,
}

struct Term<'a> {
    parts: Vec<Part<'a>>,
    kind: Kind,
    /// The variables of the name in the pieces that a line can end with: `g#`, `c.x`.
    pieces: Vec<String>,
}

impl<'a> Term<'a> {
    fn of(name: &'a str) -> Self {
        let texts: Vec<&str> = name.split_inclusive(['#', '@']).collect();
        let parts = texts
            .iter()
            .map(|text| Part::of(text.trim_end_matches(['#', '@'])));
        let parts: Vec<Part> = parts.collect();
        let kind = match (&parts[..], parts.iter().any(|part| part.level.is_some())) {
            ([_], true) => Kind::Factor,
            ([part], false) if part.series.is_empty() => Kind::Plain,
            ([_], false) => Kind::Series,
            (_, true) => Kind::Interaction,
            (_, false) => Kind::Product,
        };
        let pieces = parts.iter().zip(&texts).map(|(part, text)| {
            let continuous = parts.len() > 1 && part.level.is_none();
            let operator = match (continuous, kind) {
                (true, _) => format!("c{}.", part.series),
                (_, Kind::Series) => String::new(),
                _ if part.series.is_empty() => String::new(),
                _ => format!("{}.", part.series),
            };
            let mark = &text[text.trim_end_matches(['#', '@']).len()..];
            format!("{operator}{}{mark}", part.variable)
        });
        let pieces = pieces.collect();
        Self {
            parts,
            kind,
            pieces,
        }
    }

    /// The parts without their levels.
    fn shape(&self) -> Vec<(bool, &'a str, &'a str)> {
        let shape = |part: &Part<'a>| (part.level.is_some(), part.series, part.variable);
        self.parts.iter().map(shape).collect()
    }

    fn levels(&self) -> impl Iterator<Item = (i64, &'a str)> + '_ {
        let parts = self.parts.iter();
        parts.filter_map(|part| Some((part.level?, part.variable)))
    }

    /// Whether the rows of both stand below one heading.
    fn is_like(&self, other: &Self) -> bool {
        let alone = |kind| matches!(kind, Kind::Plain | Kind::Series);
        self.pieces == other.pieces
            && (self.kind == other.kind || alone(self.kind) && alone(other.kind))
    }
}

/// A line of the first column, and what separates it from the bar.
type Name = (String, &'static str);

/// How the rows are called.
struct Names<'a> {
    data: &'a StataDataset,
    variables: Vec<String>,
    /// The characters that the first column may have.
    widest: usize,
    /// The levels of each variable in the model.
    levels: BTreeMap<&'a str, BTreeSet<i64>>,
}

impl Names<'_> {
    fn short(&self, name: &str, width: usize) -> String {
        abbrev_row_label(name, width, true, &self.variables)
    }

    fn label(&self, level: i64, variable: &str) -> Option<String> {
        let name = self.data.variable(variable)?.value_label_name.as_ref()?;
        let labels = self.data.value_labels().get(name)?;
        labels.get(&i32::try_from(level).ok()?).cloned()
    }

    fn has_labels(&self, variable: &str) -> bool {
        let name = self.data.variable(variable);
        let name = name.and_then(|column| column.value_label_name.as_ref());
        name.is_some_and(|name| self.data.value_labels().contains_key(name))
    }

    /// The variables of a term, on several lines if they need them.
    fn heading(&self, term: &Term) -> Vec<Name> {
        let limit = self.widest - 1;
        let mut lines: Vec<String> = Vec::new();
        let mut open = false;
        for piece in &term.pieces {
            let length = piece.chars().count();
            match lines.last_mut() {
                Some(line) if open && line.chars().count() + length <= limit => {
                    line.push_str(piece)
                }
                _ if length <= limit => {
                    lines.push(piece.clone());
                    open = true;
                }
                // The operator of a long name has a line of its own.
                _ => {
                    let name = piece.trim_end_matches(['#', '@']);
                    let (operator, variable) = name.rsplit_once('.').unwrap_or(("", name));
                    lines.extend((!operator.is_empty()).then(|| format!("{operator}.")));
                    lines.push(self.short(variable, limit) + &piece[name.len()..]);
                    open = false;
                }
            }
        }
        let end = |line: &String| if line.ends_with(['#', '@']) { "" } else { " " };
        let lines = lines.into_iter().map(|line| (line.clone(), end(&line)));
        lines.collect()
    }

    /// The levels of a term, on several lines if labels or large numbers need them.
    fn levels(&self, term: &Term) -> Vec<Name> {
        let room = self.widest - 2;
        let labels = term
            .levels()
            .map(|(level, variable)| self.label(level, variable));
        let labels: Vec<Option<String>> = labels.collect();
        let labelled = labels.iter().any(Option::is_some);
        let single = labels.len() == 1;
        let texts = term.levels().zip(labels).map(|((level, variable), label)| {
            let most = self.levels[variable].last().filter(|_| !single);
            let digits = most.map_or(0, |level| level.to_string().len());
            let text = label.unwrap_or_else(|| format!("{level:>digits$}"));
            let length = text.chars().count();
            match text.contains(' ') || length > 32 {
                _ if length <= room => text,
                true => text.chars().take(room - 2).chain("..".chars()).collect(),
                false => crate::commands::inspect::abbreviated_name(&text, room),
            }
        });
        let texts: Vec<String> = texts.collect();
        // The shares of a variable by groups: `women 1#low`.
        let shares = term.parts[0].level.is_some() && term.pieces[0].ends_with('@');
        let mut whole = texts[0].clone();
        for (i, text) in texts.iter().enumerate().skip(1) {
            whole += [" ", "#"][usize::from(labelled && !(shares && i == 1))];
            whole += text;
        }
        if whole.chars().count() <= room {
            return vec![(whole, "  ")];
        }
        if labelled {
            let last = texts.len() - 1;
            let end = |i| match i {
                _ if i == last => "  ",
                0 => " #",
                _ if shares => " @",
                _ => " #",
            };
            let texts = texts.into_iter().enumerate();
            return texts.map(|(i, text)| (text, end(i))).collect();
        }
        let mut lines: Vec<Name> = Vec::new();
        for text in texts {
            match lines.last_mut() {
                Some((line, _)) if line.chars().count() + 1 + text.len() <= room => {
                    *line += &format!(" {text}");
                }
                _ => lines.push((text, "  ")),
            }
        }
        lines
    }
}

enum Line {
    Divider,
    /// The name of an equation, and what is behind the bar.
    Equation(String, &'static str),
    Row(Name, String),
}

/// The titles above the numbers, and the numbers of each coefficient.
struct Columns {
    titles: Vec<String>,
    cells: Vec<String>,
}

pub(super) struct Report<'a> {
    pub(super) e: &'a ReturnStore,
    pub(super) data: &'a StataDataset,
    /// `r(table)`, also where Stata does not leave it.
    pub(super) table: &'a StataMatrix,
    pub(super) level: f64,
    pub(super) options: &'a Options,
    /// How the ratios are called, if the table has them.
    pub(super) eform: Option<&'a str>,
}

impl Report<'_> {
    fn text(&self, name: &str) -> &str {
        self.e.get_macro(name).unwrap_or_default()
    }

    fn is(&self, commands: &[&str]) -> bool {
        commands.contains(&self.text("cmd_mi"))
    }

    pub(super) fn lines(&self) -> Vec<String> {
        let hidden = ["nocoef", "notable", "nocitable"];
        let table = !hidden.iter().any(|name| self.options.has(name));
        let header = !self.options.has("noheader");
        let mut lines = if header { self.header() } else { Vec::new() };
        if table {
            let table = self.table();
            let width = table[0].len();
            lines.push(String::new());
            if let Some(clusters) = scalar(self.e, "N_clust_mi") {
                let (clusters, name) = (show(clusters, "%9.0g"), self.text("clustvar"));
                let clusters = clusters.trim();
                let text = format!("(Within VCE adjusted for {clusters} clusters in {name})");
                lines.push(format!("{text:>width$}"));
            }
            lines.extend(table);
        }
        lines
    }

    /// The numbers of observations, groups and imputations, the degrees of freedom and the test.
    fn header(&self) -> Vec<String> {
        let get = |name: &str| scalar(self.e, name);
        let narrow = self.is(&MEANS);
        let (left, name) = if narrow { (34, 16) } else { (48, 18) };
        let row = |text: &str, title: &str, value: String| {
            format!("{text:<left$}{title:<name$}= {value}")
        };
        let count = |x: f64| show(x, "%10.0fc");
        let title = self.title();
        let own = title.len() > left - 2;
        let mut lines = vec![String::new()];
        if own {
            lines.extend([
                self.text("title_mi").to_string(),
                title.clone(),
                String::new(),
            ]);
        }
        let texts = if own {
            ["", ""]
        } else {
            [self.text("title_mi"), &title]
        };
        let sizes = [("Imputations", "M_mi"), ("Number of obs", "N_mi")];
        for (text, (title, value)) in texts.iter().zip(sizes) {
            lines.push(row(text, title, count(get(value).unwrap_or(f64::NAN))));
        }
        // `mixed` has matrices, with a column for each level.
        let mixed = self.is(&["mixed", "xtmixed"]);
        let get = |name: &str| match self.e.get_matrix(name).map(floats).as_deref() {
            Some([only]) if mixed => Some(*only),
            _ => get(name),
        };
        if let Some(groups) = get("N_g_mi").filter(|_| !self.options.has("nogroup")) {
            let variable = self.text(if mixed { "ivars" } else { "ivar" });
            let variable = format!("Group variable: {variable}");
            let effects = match (
                self.text("distrib"),
                self.text("cmd_mi"),
                self.text("model"),
            ) {
                ("", "xtlogit" | "xtprobit" | "xtcloglog", "re") => "Gaussian",
                ("", "xtnbreg", "re") => "Beta",
                (distribution, ..) => distribution,
            };
            let effects = match effects {
                "" => String::new(),
                distribution => format!("Random effects u_i ~ {distribution}"),
            };
            let points = get("n_quad").map(|n| format!("Integration points = {n}"));
            let points = points.unwrap_or_default();
            lines.push(String::new());
            lines.push(row(&variable, "Number of groups", count(groups)));
            lines.push(format!("{effects:<48}Obs per group:"));
            for (text, title) in [("", "min"), (&*points, "avg"), ("", "max")] {
                let format = if title == "avg" { "%10.1fc" } else { "%10.0fc" };
                let value = show(get(&format!("g_{title}_mi")).unwrap_or(f64::NAN), format);
                lines.push(format!("{text:<62}{title} = {value}"));
            }
        }
        if get("N_strata_mi").is_some() && get("N_psu_mi").is_some() {
            let whole = |name: &str| show(get(name).unwrap_or(f64::NAN), "%9.0fc");
            let strata = format!("Number of strata  = {}", whole("N_strata_mi"));
            let units = format!("Number of PSUs    = {}", whole("N_psu_mi"));
            let size = |name: &str| get(name).map(|x| show(x, "%10.0gc"));
            lines.push(String::new());
            lines.push(row(
                &strata,
                "Population size",
                size("N_pop_mi").unwrap_or_default(),
            ));
            match (size("N_sub_mi"), size("N_subpop_mi")) {
                (Some(rows), Some(population)) => {
                    lines.push(row(&units, "Subpop. no. obs", rows));
                    lines.push(row("", "Subpop. size", population));
                }
                _ => lines.push(units),
            }
        }
        let fraction = |name: &str| show(get(name).unwrap_or(f64::NAN), "%10.4f");
        lines.push(row("", "Average RVI", fraction("rvi_avg_mi")));
        lines.push(row("", "Largest FMI", fraction("fmi_max_mi")));
        lines.extend(get("df_c_mi").map(|df| row("", "Complete DF", count(df))));

        let adjust = format!("DF adjustment:   {}", self.text("dfadjust_mi"));
        let vce = self.vce();
        let model = get("df_m_mi").filter(|_| !narrow);
        // Without a test the names on the left move down.
        let tested = get("F_mi").is_some();
        let sides = match model {
            Some(_) if tested => [&*adjust, "", ""],
            Some(_) => ["", "", &adjust],
            None => [&*adjust, "", &vce],
        };
        let names = ["DF:     min", "        avg", "        max"];
        let values = ["df_min_mi", "df_avg_mi", "df_max_mi"];
        for ((side, name), value) in sides.iter().zip(names).zip(values) {
            let value = show(get(value).unwrap_or(f64::NAN), "%10.2fc");
            lines.push(row(side, name, value));
        }
        if let Some(model) = model {
            let (df, value) = (get("df_r_mi"), get("F_mi").unwrap_or(f64::NAN));
            let df = show(df.filter(|_| tested).unwrap_or(f64::NAN), "%7.1f");
            let test = format!("F({model:>4},{df})");
            let side = if tested {
                "Model F test:       Equal FMI"
            } else {
                ""
            };
            lines.push(row(side, &test, show(value, "%10.2f")));
            lines.push(row(&vce, "Prob > F", fraction("p_mi")));
        }
        lines
    }

    fn title(&self) -> String {
        let title = self.text("title").to_string();
        let own = match (self.text("cmd_mi"), self.text("model")) {
            _ if !title.is_empty() => &title,
            ("xtreg", "fe") => "Fixed-effects (within) regression",
            ("xtreg", "re") => "Random-effects GLS regression",
            ("xtreg", "be") => "Between regression (regression on group means)",
            ("xtreg", "ml") => "Random-effects ML regression",
            ("clogit", _) => "Conditional (fixed-effects) logistic regression",
            ("stcox", _) => match (self.text("strata"), self.text("ties")) {
                ("", "efron") => "Cox regression: Efron method for ties",
                ("", _) => "Cox regression: Breslow method for ties",
                (_, "efron") => "Stratified Cox regr.: Efron method for ties",
                _ => "Stratified Cox regr.: Breslow method for ties",
            },
            ("qreg", _) => match scalar(self.e, "q") {
                Some(0.5) => "Median regression",
                Some(q) => return format!("{} Quantile regression", show(q, "%9.0g").trim()),
                None => "",
            },
            _ => "",
        };
        own.to_string()
    }

    fn vce(&self) -> String {
        let name = match self.text("wvce_mi") {
            "" => return String::new(),
            name @ ("ols" | "oim" | "opg" | "eim" | "iid") => name.to_uppercase(),
            _ if !self.text("vcetype").is_empty() => self.text("vcetype").to_string(),
            name => {
                let first = name.chars().take(1).flat_map(char::to_uppercase);
                first.chain(name.chars().skip(1)).collect()
            }
        };
        format!("Within VCE type: {name:>12}")
    }

    /// The numbers behind the bar.
    fn columns(&self) -> Columns {
        let narrow = self.is(&MEANS);
        let command = self.text("cmd_mi");
        let (k, values) = (self.table.cols, &self.table.values);
        let title = match (narrow, self.eform) {
            (true, _) => command[..1].to_uppercase() + &command[1..],
            (_, title) => title.unwrap_or("Coefficient").to_string(),
        };
        let mut first = format!("{title:>11}   Std. err.");
        if title == "Coefficient" {
            first = format!(" {title}  Std. err.");
        }
        let limits = format!("[{}% conf. interval]", self.level);
        let mut titles = Vec::new();
        if command == "proportion" {
            titles.push(format!("{:35}Normal", ""));
        }
        titles.push(match narrow {
            true => format!("{first}{limits:>25}"),
            false => format!("{first}      t    P>|t|{limits:>25}"),
        });
        let mut shown = vec![
            (0, "%9.0g", 11),
            (1, "%9.0g", 11),
            (2, "%8.2f", 9),
            (3, "%5.3f", 8),
            (4, "%9.0g", 13),
            (5, "%9.0g", 12),
        ];
        if narrow {
            shown.drain(2..4);
            shown[2].2 = 14;
        }
        let cells = (0..k).map(|j| {
            let cells = shown.iter().map(|(row, format, width)| {
                let text = match values[row * k + j] {
                    MatrixCell::Finite(x) => show(x, format),
                    MatrixCell::Missing(StataMissing::B) => String::new(),
                    MatrixCell::Missing(_) => ".".to_string(),
                };
                format!("{text:>width$}")
            });
            cells.collect()
        });
        let cells = cells.collect();
        Columns { titles, cells }
    }

    /// Whether no row has the levels of the term.
    fn is_empty(&self, term: &Term) -> bool {
        let columns = term
            .parts
            .iter()
            .filter(|part| part.level.is_some())
            .map(|part| {
                let plain = part.series.is_empty();
                let column = self.data.variable(part.variable).filter(|_| plain)?;
                Some((StataNum::from_f64(part.level? as f64), column.data()))
            });
        let columns: Option<Vec<_>> = columns.collect();
        let rows = self.data.n_obs();
        columns.is_some_and(|columns| {
            let held = |row| {
                columns
                    .iter()
                    .all(|(level, data)| data.get_num(row) == Some(*level))
            };
            rows > 0 && !(0..rows).any(held)
        })
    }

    fn table(&self) -> Vec<String> {
        let Columns { titles, cells } = self.columns();
        let body = if self.is(&MEANS) { 48 } else { 64 };
        let stripes = &self.table.col_stripes;
        let terms: Vec<Term> = stripes.iter().map(|(_, name)| Term::of(name)).collect();
        let variables = self.data.variables().iter().map(|v| v.name.clone());
        let mut names = Names {
            data: self.data,
            variables: variables.collect(),
            widest: LINE - body,
            levels: BTreeMap::new(),
        };
        for (level, variable) in terms.iter().flat_map(Term::levels) {
            names.levels.entry(variable).or_default().insert(level);
        }
        let zero = |part: &Part| part.is_omitted() || part.is_base();
        let empty = terms
            .iter()
            .map(|term| term.parts.iter().any(zero) && self.is_empty(term));
        let empty: Vec<bool> = empty.collect();
        let known = terms.iter().zip(stripes);
        let known: BTreeSet<_> = known.map(|(term, own)| (&own.0, term.shape())).collect();
        // A cell with base levels, if a term without some or all of them is in the model. A cell
        // of bases only, unless no row has these levels.
        let hidden = |j: usize| {
            let (term, equation) = (&terms[j], &stripes[j].0);
            let own = term.shape();
            let rest = own.iter().zip(&term.parts);
            let rest = rest.filter(|(_, part)| !part.is_base());
            let rest: Vec<_> = rest.map(|(own, _)| *own).collect();
            let covers = |(of, other): &(&String, Vec<_>)| {
                let less = *of == equation && other.len() < own.len();
                less && within(other, &own) && within(&rest, other)
            };
            let some = rest.len() < own.len() && !empty[j];
            let bases = rest.is_empty() && !(own.len() > 1 && empty[j]);
            bases || some && known.iter().any(covers)
        };
        let v = self.e.get_matrix("V_mi").map(floats).unwrap_or_default();
        let ratios = |j: usize| self.table.values[8 * terms.len() + j] == MatrixCell::Finite(1.0);
        let shown = |j: usize| {
            let nothing = self.table.values[j] == MatrixCell::Finite(0.0)
                && v.get(j * (terms.len() + 1)) == Some(&0.0);
            let parts = &terms[j].parts;
            let without = parts.iter().any(Part::is_omitted) || parts.iter().all(Part::is_base);
            let note = match () {
                () if without => match empty[j] {
                    true => "(empty)",
                    false => "(omitted)",
                },
                () if nothing && self.is(&["mean", "total", "proportion"]) => "(no observations)",
                () => return cells[j].clone(),
            };
            let value = if ratios(j) { 1 } else { 0 };
            format!("{value:>11}  {note}")
        };

        let own = |j: &usize| stripes[*j].0 != "/";
        let mut equations: Vec<&str> = (0..terms.len())
            .filter(own)
            .map(|j| &*stripes[j].0)
            .collect();
        equations.dedup();
        let offset = |names_of: &[&str]| {
            let name = names_of.iter().map(|name| self.text(name));
            let name = name.into_iter().find(|name| !name.is_empty())?;
            let note = ["(offset)", "(exposure)"][usize::from(name.starts_with("ln("))];
            let name = (names.short(name, 12), " ");
            Some(Line::Row(name, format!("{:>11}  {note}", 1)))
        };
        // Those of the first two equations.
        let mut offsets = [offset(&["offset", "offset1"]), offset(&["offset2"])].into_iter();
        let outcomes = self.is(&["mlogit", "mprobit"]);
        let base_outcome = scalar(self.e, "ibaseout").or_else(|| scalar(self.e, "i_base"));
        let mut lines = Vec::new();
        let (mut start, mut place) = (0, 0.0);
        while start < terms.len() {
            let equation = &stripes[start].0;
            place += 1.0;
            if start == 0
                && equation == "/"
                && let Some(row) = offsets.next().flatten()
            {
                lines.extend([Line::Divider, row]);
            }
            let end = (start..terms.len())
                .take_while(|j| stripes[*j].0 == *equation)
                .count()
                + start;
            lines.push(Line::Divider);
            let base = (start..end).all(|j| terms[j].parts.iter().any(zero));
            // Other outcomes without estimates only have their name.
            let base = base && outcomes && base_outcome.is_none_or(|base| base == place);
            if equations.len() > 1 && equation != "/" {
                let note = if base { "  (base outcome)" } else { "" };
                lines.push(Line::Equation(equation.clone(), note));
            }
            if !base {
                self.rows(&names, &terms, start..end, &hidden, &shown, &mut lines);
            }
            if equation != "/" {
                lines.extend(offsets.next().flatten());
            }
            start = end;
        }
        lines.extend(self.derived());
        self.draw(&names, &titles, body, lines)
    }

    /// The means of the standard deviations of `xtreg, fe` and `xtreg, re`.
    fn deviations(&self) -> Option<(f64, f64)> {
        let known = ["fe", "re"].contains(&self.text("model"));
        let get = |name| scalar(self.e, name).filter(|_| known);
        Some((get("sigma_u_mi")?, get("sigma_e_mi")?))
    }

    /// The rows below the coefficients.
    fn derived(&self) -> Vec<Line> {
        let row = |name: &str, numbers| Line::Row((name.to_string(), " "), numbers);
        let mut lines = Vec::new();
        if let Some((u, e)) = self.deviations() {
            let shown = |x: f64| format!("{:>11}", show(x, "%10.0g"));
            let share = shown(u * u / (u * u + e * e)) + "   (fraction of variance due to u_i)";
            lines.extend([
                row("sigma_u", shown(u)),
                row("sigma_e", shown(e)),
                row("rho", share),
            ]);
        }
        let command = self.text("cmd_mi");
        let (k, values) = (self.table.cols, floats(self.table));
        let stripes = &self.table.col_stripes;
        let own = |j: usize| {
            let (equation, name) = &stripes[j];
            let bare = name.trim_start_matches('/');
            (equation == "/" || bare != name).then_some(bare)
        };
        if k > 1 && [own(k - 2), own(k - 1)] == [Some("sigma_u"), Some("sigma_e")] {
            let v = self.e.get_matrix("V_mi").map(floats).unwrap_or_default();
            let v = |i: usize, j: usize| v[(k - i) * k + k - j];
            let (u, e) = (values[k - 2], values[k - 1]);
            let total = u * u + e * e;
            let (by_u, by_e) = (
                2.0 * u * e * e / total.powi(2),
                2.0 * u * u * e / total.powi(2),
            );
            let variance =
                by_u * by_u * v(2, 2) + by_e * by_e * v(1, 1) - 2.0 * by_u * by_e * v(2, 1);
            let [share, se] = [u * u / total, variance.sqrt()].map(|x| show(x, "%9.0g"));
            lines.push(row(
                "rho",
                match u == 0.0 {
                    true => format!("{share:>11}  (omitted)"),
                    false => format!("{share:>11}{se:>11}"),
                },
            ));
        }
        for (j, own) in (0..k).filter_map(|j| Some((j, own(j)?))) {
            let [b, se, low, high] = [0, 1, 4, 5].map(|row| values[row * k + j]);
            // `slope` is the size of the derivative of `f`.
            let mut push = |name: &str, f: &dyn Fn(f64) -> f64, slope: f64| {
                let limits = [f(low), f(high)];
                let [low, high] = [limits[0].min(limits[1]), limits[0].max(limits[1])];
                let cells = [(f(b), 11), (slope * se, 11), (low, 30), (high, 12)];
                let cells = cells.map(|(x, width)| format!("{:>width$}", show(x, "%9.0g")));
                lines.push(row(name, cells.concat()));
            };
            for (parameter, name, power, commands) in DERIVED {
                if parameter == own && commands.split(' ').any(|name| name == command) {
                    let f = |x: f64| (power * x).exp();
                    push(name, &f, f(b) * power.abs());
                }
            }
            let noise = match command {
                _ if own != "lnsig2u" => continue,
                "xtlogit" => std::f64::consts::PI.powi(2) / 3.0,
                "xtprobit" => 1.0,
                "xtcloglog" => std::f64::consts::PI.powi(2) / 6.0,
                _ => continue,
            };
            let share = |x: f64| 1.0 / (1.0 + noise * (-x).exp());
            push("rho", &share, share(b) * (1.0 - share(b)));
        }
        // `xtreg, mle` has the share right below the deviations.
        if !lines.is_empty() && (command != "xtreg" || self.deviations().is_some()) {
            lines.insert(0, Line::Divider);
        }
        lines
    }

    /// The rows of an equation.
    fn rows(
        &self,
        names: &Names,
        terms: &[Term],
        columns: std::ops::Range<usize>,
        hidden: &dyn Fn(usize) -> bool,
        shown: &dyn Fn(usize) -> String,
        lines: &mut Vec<Line>,
    ) {
        let blank = || Line::Row((String::new(), ""), String::new());
        let first = lines.len();
        // Whether a blank line follows before the next plain variable.
        let mut pending = false;
        let mut start = columns.start;
        while start < columns.end {
            let like = |j: &usize| terms[start].is_like(&terms[*j]);
            let end = (start..columns.end).take_while(like).count() + start;
            let rows: Vec<usize> = (start..end).filter(|j| !hidden(*j)).collect();
            let series = (start..end).any(|j| terms[j].kind == Kind::Series);
            let group = std::mem::replace(&mut start, end)..end;
            let term = &terms[rows.first().copied().unwrap_or(group.start)];
            // The only level of a factor without value labels needs no heading.
            let labelled = term
                .levels()
                .any(|(_, variable)| names.has_labels(variable));
            let small = term.levels().all(|(level, _)| level < 1000);
            let Some(&top) = rows.first() else {
                // A base alone has no row, but it separates its neighbours like a heading.
                let many = |(_, variable)| names.levels[variable].len() > 2;
                let heads = labelled || !small || term.levels().any(many);
                pending |= term.kind == Kind::Factor && heads && lines.len() > first;
                continue;
            };
            let kind = if series { Kind::Series } else { term.kind };
            // Whether other terms have more levels of the factor.
            let more = |(_, variable)| names.levels[variable].len() > group.len();
            let more = kind == Kind::Factor && term.levels().any(more);
            let few = rows.len() == 1 && group.len() <= 2 && !more;
            let alone = few && small && !labelled;
            if kind == Kind::Plain || kind == Kind::Factor && alone {
                for &j in &rows {
                    if std::mem::take(&mut pending) {
                        lines.push(blank());
                    }
                    let part = &terms[j].parts[0];
                    let level = part.level.map(|level| format!("{level}."));
                    let name = level.unwrap_or_default() + &terms[j].pieces[0];
                    let ancillary = self.table.col_stripes[j].0 == "/";
                    let slash = ancillary && !name.starts_with('/') && !name.contains('(');
                    let name = if slash { format!("/{name}") } else { name };
                    let end = if name.ends_with(')') { "" } else { " " };
                    let width = names.widest - end.len();
                    lines.push(Line::Row((names.short(&name, width), end), shown(j)));
                }
                continue;
            }
            let leads = lines.len() == first;
            if !leads {
                lines.push(blank());
            }
            let mut push = |mut name: Vec<Name>, numbers: String| {
                let last = name.pop();
                lines.extend(name.into_iter().map(|name| Line::Row(name, String::new())));
                lines.extend(last.map(|name| Line::Row(name, numbers)));
            };
            if kind == Kind::Product {
                for &j in &rows {
                    push(names.heading(term), shown(j));
                }
                pending = true;
                continue;
            }
            push(names.heading(term), String::new());
            for &j in &rows {
                let name = match terms[j].parts[0].series {
                    _ if kind != Kind::Series => names.levels(&terms[j]),
                    "" => vec![("--.".to_string(), " ")],
                    operator if operator.len() == 1 => vec![(format!("{operator}1."), " ")],
                    operator => vec![(format!("{operator}."), " ")],
                };
                push(name, shown(j));
            }
            pending = match kind {
                Kind::Series => rows.last().is_some_and(|j| terms[*j].kind == Kind::Series),
                Kind::Factor => {
                    let hides_last = group.end - 1 > top && !(leads && rows.len() == 1);
                    more || hides_last || !(labelled && small)
                }
                _ => true,
            };
        }
    }

    /// The table with its rules and notes. The first column grows for long names and labels.
    fn draw(&self, names: &Names, titles: &[String], body: usize, lines: Vec<Line>) -> Vec<String> {
        let widths = lines.iter().map(|line| match line {
            Line::Row((name, end), _) => {
                let goes_on = name.ends_with(['#', '@']) || end.ends_with(['#', '@']);
                name.chars().count() + end.len() + usize::from(goes_on)
            }
            Line::Equation(name, _) => name.chars().count() + 1,
            Line::Divider => 0,
        });
        let width = widths.max().unwrap_or(0).clamp(13, names.widest);
        let rule = "-".repeat(width + 1 + body);
        let mut out = vec![rule.clone()];
        for (i, title) in titles.iter().enumerate() {
            let depvar = self.text("depvar");
            let one = i + 1 == titles.len() && !self.is(&MEANS) && !depvar.contains(' ');
            let depvar = if one {
                names.short(depvar, width - 1)
            } else {
                String::new()
            };
            out.push(format!("{depvar:>0$} |{title}", width - 1));
        }
        out.extend(lines.into_iter().map(|line| match line {
            Line::Divider => format!("{}+{}", "-".repeat(width), "-".repeat(body)),
            Line::Equation(name, note) => {
                format!("{:<width$}|{note}", names.short(&name, width - 1))
            }
            Line::Row((name, end), numbers) => {
                format!("{name:>0$}{end}|{numbers}", width - end.len())
            }
        }));
        out.push(rule);
        out.extend(self.notes(body < 60, LINE.min(out[0].len() + 1)));
        out
    }

    fn notes(&self, narrow: bool, width: usize) -> Vec<String> {
        let mut notes = Vec::new();
        let stripes = &self.table.col_stripes;
        let first = |name: &str| stripes.iter().any(|s| s.0 == stripes[0].0 && s.1 == name);
        let mut ratios = RATIOS.iter();
        if self.eform.is_some() {
            let ratio = ratios.clone().find(|r| self.options.ratio == Some(r.0));
            // Commands that do not store how many equations they have get no note.
            let counted = ["k_eq", "k_aux"]
                .iter()
                .any(|name| scalar(self.e, name).is_some());
            let first_only =
                self.table.values[8 * stripes.len()..].contains(&MatrixCell::Finite(0.0));
            if counted && first_only {
                let to = ratio.map(|ratio| format!(" to {}", ratio.2));
                let to = to.unwrap_or_default();
                let text = "Note: Estimates are transformed only in the first equation";
                notes.push(format!("{text}{to}."));
            }
            let usual = ratios.any(|r| r.4.split(' ').any(|name| self.is(&[name])));
            let usual = usual && first("_cons");
            if let Some(ratio) = ratio.filter(|ratio| !ratio.3.is_empty() && usual) {
                notes.push(format!("Note: _cons estimates baseline {}.", ratio.3));
            }
        } else if self.options.ratio == Some("hr") && !narrow {
            let text = "Note: Option hr is ignored with the accelerated failure-time form.";
            notes.push(text.to_string());
        }
        if self.e.get_scalar("sigma_u_mi").is_some() {
            let text = "Note: sigma_u and sigma_e are combined in the original metric.";
            notes.push(text.to_string());
        }
        if scalar(self.e, "esampvary_mi") == Some(1.0) {
            let size = |name: &str| show(scalar(self.e, name).unwrap_or(f64::NAN), "%12.0gc");
            let [least, most] = ["N_min_mi", "N_max_mi"].map(size);
            let sizes = match least == most {
                true => "are constant but observations vary".to_string(),
                false => format!("vary between {} and {}", least.trim(), most.trim()),
            };
            let text = "Warning: estimation sample varies across imputations; results may be";
            notes.push(format!("{text} biased.  Sample sizes {sizes}."));
        }
        let known = |name: &str| {
            let counts = self.e.get_matrix(name).map(floats).unwrap_or_default();
            scalar(self.e, name).is_some() || counts.last().is_some_and(|x| x.is_finite())
        };
        let varies = |name: &str| known(&format!("{name}_mi")) && !known(name);
        // Some survey commands do not store `e(_N)`.
        let rows = match self.e.get_matrix("_N") {
            Some(_) => !known("_N"),
            None => narrow && (varies("N") || varies("N_sub")),
        };
        if rows {
            let text = "Note: Numbers of observations in e(_N) vary among imputations.";
            notes.push(text.to_string());
        }
        for (name, what) in COUNTS.iter().filter(|count| !count.1.is_empty()) {
            if varies(name) {
                notes.push(format!("Note: {what} varies among imputations."));
            }
        }
        let indent = |text: &str| if text.starts_with("Note") { 6 } else { 9 };
        let lines = notes
            .iter()
            .flat_map(|text| wrapped(text, width, indent(text)));
        lines.collect()
    }
}

/// Whether `b` has all parts of `a`, repeated ones as often.
fn within<T: PartialEq>(a: &[T], b: &[T]) -> bool {
    let count = |of: &[T], x: &T| of.iter().filter(|other| *other == x).count();
    a.iter().all(|x| count(a, x) <= count(b, x))
}

/// `text` in lines of at most `width` characters; all but the first are indented.
fn wrapped(text: &str, width: usize, indent: usize) -> Vec<String> {
    let mut lines = vec![String::new()];
    for word in text.split_inclusive(' ') {
        let line = lines.last_mut().expect("a first line");
        if line.len() + word.trim_end().len() > width {
            line.truncate(line.trim_end().len());
            lines.push(" ".repeat(indent) + word);
        } else if !(line.trim().is_empty() && word == " ") {
            line.push_str(word);
        }
    }
    lines
}
