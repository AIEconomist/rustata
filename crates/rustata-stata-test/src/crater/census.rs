//! Tier A: `.do`/`.ado`/`.mata`-only static parser, command/SSC frequency, and Stata footgun
//! census using Rustata's own [`rustata_kernel::stata_parser::StataParser`].

use std::collections::BTreeMap;
use std::path::Path;

use rustata_kernel::stata_parser::{
    DiagnosticSeverity, PrefixKind, RestrictionKind, SourceContext, StataParser,
};
use serde::{Deserialize, Serialize};

use super::DepositManifest;

/// Aggregate counts of static Stata reproducibility & correctness footguns.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct StaticFootgunCounts {
    /// Hardcoded absolute Windows (`C:\...`) or macOS/Linux (`/Users/...`, `/home/...`, Dropbox) paths.
    pub hardcoded_abs_path: usize,
    /// `if x > c` or `if x >= c` without a missing-value guard (`!mi`, `< .`, `!= .`, `inrange`).
    pub if_gt_missing_trap: usize,
    /// `sort`/`bysort` without `, stable` followed by an order-dependent construct (`_n`, `[1]`, `[_n-1]`).
    pub unstable_sort_before_order_dep: usize,
    /// ID variable generated without `double`/`long` (default 32-bit `float` precision loss > 2^24).
    pub default_float_id: usize,
    /// Stochastic command (`bootstrap`, `runiform`, `rnormal`, `sample`, `bsample`, `drawnorm`) with
    /// no prior `set seed` or `seed()` option in the script.
    pub unseeded_random_or_sort: usize,
    /// `capture` command without an immediately following `_rc` check.
    pub silent_capture: usize,
}

impl StaticFootgunCounts {
    pub fn add_assign(&mut self, other: &Self) {
        self.hardcoded_abs_path += other.hardcoded_abs_path;
        self.if_gt_missing_trap += other.if_gt_missing_trap;
        self.unstable_sort_before_order_dep += other.unstable_sort_before_order_dep;
        self.default_float_id += other.default_float_id;
        self.unseeded_random_or_sort += other.unseeded_random_or_sort;
        self.silent_capture += other.silent_capture;
    }
}

/// Per-journal / per-year breakdown bucket.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct JournalYearBucket {
    pub deposits: usize,
    pub scripts: usize,
    pub commands: usize,
    pub top_commands: BTreeMap<String, usize>,
    pub top_ssc: BTreeMap<String, usize>,
    pub footguns: StaticFootgunCounts,
}

/// Complete Tier A static census report.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TierACensusReport {
    pub schema_version: u32,
    pub deposits_scanned: usize,
    #[serde(default)]
    pub holdout_deposits_skipped: usize,
    pub scripts_parsed: usize,
    pub scripts_clean: usize,
    pub scripts_with_parse_errors: usize,
    pub clean_parse_rate: f64,
    pub total_commands: usize,
    pub total_diagnostics: usize,
    pub diagnostic_codes: BTreeMap<String, usize>,
    pub top_commands: Vec<(String, usize)>,
    pub top_ssc_packages: Vec<(String, usize)>,
    pub licenses: BTreeMap<String, usize>,
    pub footguns: StaticFootgunCounts,
    pub by_journal: BTreeMap<String, JournalYearBucket>,
    pub by_year: BTreeMap<String, JournalYearBucket>,
}

/// Known community / SSC commands mapped to their canonical package name.
#[must_use]
pub fn classify_ssc_command(cmd_lower: &str) -> Option<&'static str> {
    match cmd_lower {
        "reghdfe" => Some("reghdfe"),
        "ivreghdfe" => Some("ivreghdfe"),
        "ppmlhdfe" => Some("ppmlhdfe"),
        "ivreg2" | "xtivreg2" | "ranktest" => Some("ivreg2"),
        "esttab" | "eststo" | "estout" | "estpost" | "estadd" | "estclear" => Some("estout"),
        "outreg2" => Some("outreg2"),
        "outreg" | "frmttable" => Some("outreg"),
        "binscatter" => Some("binscatter"),
        "binscatter2" => Some("binscatter2"),
        "maptile" => Some("maptile"),
        "spmap" => Some("spmap"),
        "shp2dta" => Some("shp2dta"),
        "fastxtile" => Some("fastxtile"),
        "rdrobust" | "rdbwselect" | "rdplot" => Some("rdrobust"),
        "boottest" | "waldtest" | "scoretest" => Some("boottest"),
        "gtools" | "gcollapse" | "gegen" | "gisid" | "glevelsof" | "gquantiles" | "fasterxtile"
        | "gstats" | "greshape" | "gdistinct" | "gduplicates" | "gunique" | "gtoplevelsof"
        | "gcontract" | "gregress" | "givregress" | "gpoisson" => Some("gtools"),
        "ftools" | "fcollapse" | "fegen" | "fisid" | "flevelsof" | "fmerge" | "fsort" => {
            Some("ftools")
        }
        "coefplot" => Some("coefplot"),
        "regsave" => Some("regsave"),
        "winsor" | "winsor2" => Some("winsor2"),
        "cem" => Some("cem"),
        "psmatch2" | "pstest" => Some("psmatch2"),
        "did_multiplegt" | "did_multiplegt_dyn" => Some("did_multiplegt"),
        "csdid" | "drdid" => Some("csdid"),
        "did_imputation" => Some("did_imputation"),
        "eventdd" => Some("eventdd"),
        "eventstudyinteract" => Some("eventstudyinteract"),
        "bacondecomp" => Some("bacondecomp"),
        "synth" | "synth_runner" => Some("synth"),
        "sdid" => Some("sdid"),
        "ineqdeco" | "ineqdec0" => Some("ineqdeco"),
        "grstyle" | "palettes" | "colorpalette" => Some("grstyle"),
        "blindschemes" => Some("blindschemes"),
        "distinct" => Some("distinct"),
        "unique" => Some("unique"),
        "carryforward" => Some("carryforward"),
        "rangestat" | "rangerun" => Some("rangestat"),
        "asdoc" => Some("asdoc"),
        "tabout" => Some("tabout"),
        "sutex" | "latab" => Some("sutex"),
        "ivprobit" | "cmp" => Some("cmp"),
        "xtabond2" => Some("xtabond2"),
        "xtcsd" | "xtscc" => Some("xtscc"),
        "bartik_weight" | "btsls" | "ch_weak" => Some("bartik_weight"),
        "vam" => Some("vam"),
        "calipmatch" => Some("calipmatch"),
        "mergepoly" => Some("mergepoly"),
        "kountry" => Some("kountry"),
        "geodist" | "geonear" => Some("geodist"),
        "mdesc" => Some("mdesc"),
        "fre" => Some("fre"),
        "labmask" | "renvars" => Some("labutil"),
        "parallel" => Some("parallel"),
        "parmest" => Some("parmest"),
        "listtex" => Some("listtex"),
        "texsave" => Some("texsave"),
        "ebalance" => Some("ebalance"),
        "weakiv" => Some("weakiv"),
        "weakivtest" => Some("weakivtest"),
        "xtoverid" => Some("xtoverid"),
        "xtserial" => Some("xtserial"),
        "xttest2" => Some("xttest2"),
        "xttest3" => Some("xttest3"),
        "oaxaca" => Some("oaxaca"),
        "rif" | "rifhdreg" | "rifvar" => Some("rif"),
        "missings" => Some("missings"),
        "findname" => Some("findname"),
        "tuples" => Some("tuples"),
        "elabel" => Some("elabel"),
        "firthlogit" => Some("firthlogit"),
        "relogit" => Some("relogit"),
        "psacalc" => Some("psacalc"),
        "rwolf" => Some("rwolf"),
        "rwolf2" => Some("rwolf2"),
        "ritest" => Some("ritest"),
        "iebaltab" | "iedropone" | "ieboilstart" | "iesave" => Some("ietoolkit"),
        "balancetable" => Some("balancetable"),
        "xml_tab" => Some("xml_tab"),
        "panelview" => Some("panelview"),
        "fect" => Some("fect"),
        "metan" => Some("metan"),
        "metareg" => Some("metareg"),
        "vioplot" => Some("vioplot"),
        "heatplot" | "hexplot" => Some("heatplot"),
        "grc1leg2" => Some("grc1leg2"),
        "cibar" => Some("cibar"),
        "tabplot" => Some("tabplot"),
        "catplot" => Some("catplot"),
        "fsum" => Some("fsum"),
        "logout" => Some("logout"),
        "est2tex" => Some("est2tex"),
        "sumstats" => Some("sumstats"),
        "corrtex" => Some("corrtex"),
        "center" => Some("center"),
        "zscore" => Some("zscore"),
        "sencode" => Some("sencode"),
        "sxpose" => Some("sxpose"),
        "binsreg" => Some("binsreg"),
        "rddensity" => Some("rddensity"),
        "qreg2" => Some("qreg2"),
        "mixlogit" => Some("mixlogit"),
        "orth_out" => Some("orth_out"),
        _ => None,
    }
}

/// Normalize common built-in Stata command abbreviations so census frequencies are accurate.
#[must_use]
pub fn canonicalize_command(raw: &str) -> String {
    let lower = raw.trim().to_ascii_lowercase();
    match lower.as_str() {
        "g" | "ge" | "gen" | "gene" | "gener" | "genera" | "generat" => "generate".into(),
        "reg" | "regr" | "regre" | "regres" => "regress".into(),
        "su" | "sum" | "summ" | "summa" | "summar" | "summari" | "summariz" => "summarize".into(),
        "ta" | "tab" | "tabu" | "tabul" | "tabula" | "tabulat" => "tabulate".into(),
        "di" | "dis" | "disp" | "displ" | "displa" => "display".into(),
        "d" | "de" | "des" | "desc" | "descr" | "descri" | "describ" => "describe".into(),
        "l" | "li" | "lis" => "list".into(),
        "so" | "sor" => "sort".into(),
        "bys" | "byso" | "bysor" => "bysort".into(),
        "mer" | "merg" => "merge".into(),
        "ren" | "rena" | "renam" => "rename".into(),
        "loc" | "loca" => "local".into(),
        "gl" | "glo" | "glob" | "globa" => "global".into(),
        "sca" | "scal" | "scala" => "scalar".into(),
        "mat" | "matr" | "matri" => "matrix".into(),
        "sa" | "sav" => "save".into(),
        "la" | "lab" | "labe" => "label".into(),
        "gr" | "gra" | "grap" => "graph".into(),
        "tw" | "two" | "twow" | "twowa" => "twoway".into(),
        "cou" | "coun" => "count".into(),
        "as" | "ass" | "asse" | "asser" => "assert".into(),
        "cap" | "capt" | "captu" | "captur" => "capture".into(),
        "qui" | "quie" | "quiet" | "quietl" => "quietly".into(),
        "noi" | "nois" | "noisi" | "noisil" => "noisily".into(),
        "forv" | "forva" | "forval" | "forvalu" | "forvalue" => "forvalues".into(),
        "fore" | "forea" | "foreac" => "foreach".into(),
        "prog" | "progr" | "progra" => "program".into(),
        "cor" | "corr" | "corre" | "correl" | "correla" | "correlat" => "correlate".into(),
        "ins" | "insh" | "inshe" | "inshee" => "insheet".into(),
        "out" | "outs" | "outsh" | "outshe" | "outshee" => "outsheet".into(),
        "est" | "esti" | "estim" | "estima" | "estimat" | "estimate" => "estimates".into(),
        "pred" | "predi" | "predic" => "predict".into(),
        "form" | "forma" => "format".into(),
        "destr" | "destri" | "destrin" => "destring".into(),
        "tostr" | "tostri" | "tostrin" => "tostring".into(),
        "col" | "coll" | "colla" | "collap" | "collaps" => "collapse".into(),
        "resh" | "resha" | "reshap" => "reshape".into(),
        "app" | "appe" | "appen" => "append".into(),
        "pres" | "prese" | "preser" | "preserv" => "preserve".into(),
        "rest" | "resto" | "restor" => "restore".into(),
        "logi" => "logit".into(),
        "prob" | "probi" => "probit".into(),
        "pois" | "poiss" | "poisso" => "poisson".into(),
        "fac" | "fact" | "facto" => "factor".into(),
        "bs" | "bstrap" => "bootstrap".into(),
        "sh" | "she" | "shel" => "shell".into(),
        _ => lower,
    }
}

/// Output of analyzing a single `.do`/`.ado`/`.mata` source text.
#[derive(Debug, Clone, Default)]
pub struct ScriptCensus {
    pub clean_parse: bool,
    pub command_count: usize,
    pub diagnostic_count: usize,
    pub diagnostic_codes: BTreeMap<String, usize>,
    pub command_counts: BTreeMap<String, usize>,
    pub ssc_counts: BTreeMap<String, usize>,
    pub footguns: StaticFootgunCounts,
}

fn has_hardcoded_abs_path(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    lower.contains("c:\\")
        || lower.contains("d:\\")
        || lower.contains("c:/users/")
        || lower.contains("d:/users/")
        || lower.contains("/users/")
        || lower.contains("/home/")
        || lower.contains("/volumes/")
        || lower.contains("dropbox\\")
        || lower.contains("dropbox/")
}

fn is_if_gt_missing_trap(expr: &str) -> bool {
    // Look for `>` or `>=` outside quotes (excluding `->` or `>=.`) without a missing guard.
    let lower = expr.to_ascii_lowercase();
    if lower.contains("mi(")
        || lower.contains("missing(")
        || lower.contains("inrange(")
        || lower.contains("<.")
        || lower.contains("< .")
        || lower.contains("!=.")
        || lower.contains("!= .")
        || lower.contains("~=") && (lower.contains("~=.") || lower.contains("~= ."))
    {
        return false;
    }
    let bytes = expr.as_bytes();
    let mut in_q = false;
    for i in 0..bytes.len() {
        if bytes[i] == b'"' {
            in_q = !in_q;
            continue;
        }
        if !in_q && bytes[i] == b'>' {
            let prev = i.checked_sub(1).map(|p| bytes[p]);
            let next = bytes.get(i + 1).copied();
            if prev == Some(b'-') {
                continue;
            }
            // Ignore explicit missing checks like `x >= .` or `x > .`.
            let after = expr[i + 1..].trim_start_matches('=').trim_start();
            if after.starts_with('.') {
                continue;
            }
            if next == Some(b'=') || next.is_some() {
                return true;
            }
        }
    }
    false
}

fn is_default_float_id_gen(raw_cmd: &str) -> bool {
    let trimmed = raw_cmd.trim();
    let mut parts = trimmed.split_whitespace();
    let Some(first) = parts.next() else {
        return false;
    };
    let canonical = canonicalize_command(first);
    if canonical != "generate" {
        return false;
    }
    let Some(second) = parts.next() else {
        return false;
    };
    let s_low = second.to_ascii_lowercase();
    if matches!(s_low.as_str(), "byte" | "int" | "long" | "float" | "double")
        || s_low.starts_with("str")
    {
        return false;
    }
    let var = s_low.split('=').next().unwrap_or("");
    var == "id"
        || var.ends_with("_id")
        || var.ends_with("id")
            && (var.contains("fips")
                || var.contains("tract")
                || var.contains("hh")
                || var.contains("person")
                || var.contains("firm")
                || var.contains("indiv"))
}

/// Analyze a single Stata script using Rustata's own `StataParser` + static footgun detectors.
#[must_use]
pub fn analyze_script(name: &str, content: &str) -> ScriptCensus {
    let parser = StataParser;
    let parsed = parser.parse(
        SourceContext {
            source_path: None,
            source_name: name.to_string(),
        },
        content,
    );

    let mut out = ScriptCensus::default();
    let mut has_error = false;
    for d in &parsed.diagnostics {
        out.diagnostic_count += 1;
        *out.diagnostic_codes.entry(d.code.clone()).or_insert(0) += 1;
        if d.severity == DiagnosticSeverity::Error {
            has_error = true;
        }
    }
    out.clean_parse = !has_error;
    out.command_count = parsed.commands.len();

    let mut seen_seed = false;
    let mut pending_unstable_sort = false;
    let mut pending_capture = false;

    for cmd in &parsed.commands {
        let raw = &cmd.raw_text;
        let raw_low = raw.to_ascii_lowercase();
        let canonical = canonicalize_command(&cmd.command_id);

        if !canonical.is_empty() && !matches!(canonical.as_str(), "{" | "}" | "end" | "#delimit") {
            *out.command_counts.entry(canonical.clone()).or_insert(0) += 1;
            if let Some(pkg) = classify_ssc_command(&canonical) {
                *out.ssc_counts.entry(pkg.to_string()).or_insert(0) += 1;
            }
        }

        // Check `ssc install <pkg>` declarations as well.
        if canonical == "ssc"
            && let Some(idx) = raw_low.find("install")
            && let Some(pkg) = raw_low[idx + "install".len()..].split_whitespace().next()
        {
            let clean = pkg.trim_matches(|c: char| !c.is_ascii_alphanumeric() && c != '_');
            if !clean.is_empty() {
                *out.ssc_counts.entry(clean.to_string()).or_insert(0) += 1;
            }
        }

        // Footgun 1: hardcoded absolute paths.
        if has_hardcoded_abs_path(raw) {
            out.footguns.hardcoded_abs_path += 1;
        }

        // Footgun 2: `if x > c` missing-value trap.
        for r in &cmd.restrictions {
            if r.kind == RestrictionKind::If && is_if_gt_missing_trap(&r.expression_text) {
                out.footguns.if_gt_missing_trap += 1;
            }
        }

        // Footgun 3: unstable `sort`/`bysort` preceding order-dependent `_n` / `[1]` / `[_n-1]`.
        if canonical == "sort" || canonical == "bysort" {
            let is_stable = cmd
                .options
                .iter()
                .any(|o| o.option_id.eq_ignore_ascii_case("stable"))
                || raw_low.contains(", stable")
                || raw_low.contains(",stable");
            if !is_stable {
                if raw_low.contains("_n") || raw_low.contains("[1]") {
                    out.footguns.unstable_sort_before_order_dep += 1;
                    pending_unstable_sort = false;
                } else {
                    pending_unstable_sort = true;
                }
            } else {
                pending_unstable_sort = false;
            }
        } else if pending_unstable_sort {
            if raw_low.contains("_n") || raw_low.contains("[1]") || raw_low.contains("[_n") {
                out.footguns.unstable_sort_before_order_dep += 1;
            }
            pending_unstable_sort = false;
        }

        // Footgun 4: default `float` ID generation.
        if is_default_float_id_gen(raw) {
            out.footguns.default_float_id += 1;
        }

        // Footgun 5: unseeded stochastic operation (`bootstrap`, `runiform`, `rnormal`, `sample`, `bsample`, `drawnorm`).
        if canonical == "set" && (raw_low.contains("seed") || raw_low.contains("sortseed")) {
            seen_seed = true;
        } else {
            let has_inline_seed = cmd
                .options
                .iter()
                .any(|o| o.option_id.eq_ignore_ascii_case("seed"))
                || raw_low.contains("seed(");
            let is_stochastic = matches!(
                canonical.as_str(),
                "bootstrap" | "bsample" | "sample" | "drawnorm"
            ) || raw_low.contains("runiform(")
                || raw_low.contains("rnormal(")
                || raw_low.contains("uniform(");
            if is_stochastic && !seen_seed && !has_inline_seed {
                out.footguns.unseeded_random_or_sort += 1;
            }
        }

        // Footgun 6: silent `capture` without checking `_rc`.
        if pending_capture {
            if !raw_low.contains("_rc") {
                out.footguns.silent_capture += 1;
            }
            pending_capture = false;
        }
        let has_capture_prefix =
            cmd.prefixes.iter().any(|p| p.kind == PrefixKind::Capture) || canonical == "capture";
        if has_capture_prefix {
            pending_capture = true;
        }
    }
    if pending_capture {
        out.footguns.silent_capture += 1;
    }

    out
}

fn sort_desc(map: &BTreeMap<String, usize>) -> Vec<(String, usize)> {
    let mut pairs: Vec<(String, usize)> = map.iter().map(|(k, &v)| (k.clone(), v)).collect();
    pairs.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    pairs
}

/// Run the Tier A static parser & footgun census across `tier_a_root`, skipping every deposit
/// whose DOI hashes into [`super::Split::HoldOut`] under `salt` (preserving only the aggregate
/// `holdout_deposits_skipped` count so Hold-Out scripts never influence command-coverage work).
pub fn run_tier_a_census_with_salt(
    tier_a_root: &Path,
    salt: &str,
) -> std::io::Result<TierACensusReport> {
    if salt.trim().is_empty() {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "tier-a census partition salt must be non-empty",
        ));
    }
    let mut deposits_scanned = 0usize;
    let mut holdout_deposits_skipped = 0usize;
    let mut scripts_parsed = 0usize;
    let mut scripts_clean = 0usize;
    let mut scripts_with_parse_errors = 0usize;
    let mut total_commands = 0usize;
    let mut total_diagnostics = 0usize;
    let mut diagnostic_codes: BTreeMap<String, usize> = BTreeMap::new();
    let mut command_counts: BTreeMap<String, usize> = BTreeMap::new();
    let mut ssc_counts: BTreeMap<String, usize> = BTreeMap::new();
    let mut licenses: BTreeMap<String, usize> = BTreeMap::new();
    let mut footguns = StaticFootgunCounts::default();
    let mut by_journal: BTreeMap<String, JournalYearBucket> = BTreeMap::new();
    let mut by_year: BTreeMap<String, JournalYearBucket> = BTreeMap::new();

    if tier_a_root.is_dir() {
        let mut entries: Vec<_> = std::fs::read_dir(tier_a_root)?
            .filter_map(Result::ok)
            .filter(|e| e.path().is_dir())
            .collect();
        entries.sort_by_key(|e| e.file_name());

        for entry in entries {
            let dep_dir = entry.path();
            let manifest_path = dep_dir.join("manifest.json");
            let manifest: DepositManifest = if manifest_path.is_file() {
                let raw = std::fs::read_to_string(&manifest_path)?;
                serde_json::from_str(&raw).unwrap_or_else(|_| DepositManifest {
                    doi: entry.file_name().to_string_lossy().into_owned(),
                    slug: entry.file_name().to_string_lossy().into_owned(),
                    source: super::ArchiveSource::LocalSeed,
                    title: String::new(),
                    journal: "Unknown".into(),
                    year: None,
                    license: super::LicenseKind::Unknown,
                    raw_license: None,
                    total_bytes_remote: 0,
                    downloaded_bytes: 0,
                    script_files: Vec::new(),
                    all_files: Vec::new(),
                })
            } else {
                continue;
            };

            if super::assign_split(&manifest.doi, salt) == super::Split::HoldOut {
                holdout_deposits_skipped += 1;
                continue;
            }

            deposits_scanned += 1;
            *licenses.entry(manifest.license.label()).or_insert(0) += 1;

            let journal_key = if manifest.journal.trim().is_empty() {
                "Unknown".to_string()
            } else {
                manifest.journal.clone()
            };
            let year_key = manifest
                .year
                .map(|y| y.to_string())
                .unwrap_or_else(|| "Unknown".to_string());

            by_journal.entry(journal_key.clone()).or_default().deposits += 1;
            by_year.entry(year_key.clone()).or_default().deposits += 1;

            let mut script_paths = Vec::new();
            collect_scripts_recursive(&dep_dir, &mut script_paths);
            script_paths.sort();

            for sp in script_paths {
                let Ok(bytes) = std::fs::read(&sp) else {
                    continue;
                };
                let text = String::from_utf8_lossy(&bytes);
                let rel = sp
                    .strip_prefix(&dep_dir)
                    .unwrap_or(&sp)
                    .to_string_lossy()
                    .into_owned();
                let sc = analyze_script(&rel, &text);
                scripts_parsed += 1;
                if sc.clean_parse {
                    scripts_clean += 1;
                } else {
                    scripts_with_parse_errors += 1;
                }
                total_commands += sc.command_count;
                total_diagnostics += sc.diagnostic_count;
                for (k, v) in &sc.diagnostic_codes {
                    *diagnostic_codes.entry(k.clone()).or_insert(0) += v;
                }
                for (k, v) in &sc.command_counts {
                    *command_counts.entry(k.clone()).or_insert(0) += v;
                    *by_journal
                        .entry(journal_key.clone())
                        .or_default()
                        .top_commands
                        .entry(k.clone())
                        .or_insert(0) += v;
                    *by_year
                        .entry(year_key.clone())
                        .or_default()
                        .top_commands
                        .entry(k.clone())
                        .or_insert(0) += v;
                }
                for (k, v) in &sc.ssc_counts {
                    *ssc_counts.entry(k.clone()).or_insert(0) += v;
                    *by_journal
                        .entry(journal_key.clone())
                        .or_default()
                        .top_ssc
                        .entry(k.clone())
                        .or_insert(0) += v;
                    *by_year
                        .entry(year_key.clone())
                        .or_default()
                        .top_ssc
                        .entry(k.clone())
                        .or_insert(0) += v;
                }
                footguns.add_assign(&sc.footguns);

                let jb = by_journal.entry(journal_key.clone()).or_default();
                jb.scripts += 1;
                jb.commands += sc.command_count;
                jb.footguns.add_assign(&sc.footguns);

                let yb = by_year.entry(year_key.clone()).or_default();
                yb.scripts += 1;
                yb.commands += sc.command_count;
                yb.footguns.add_assign(&sc.footguns);
            }
        }
    }

    let clean_parse_rate = if scripts_parsed > 0 {
        (scripts_clean as f64) / (scripts_parsed as f64)
    } else {
        1.0
    };

    Ok(TierACensusReport {
        schema_version: 1,
        deposits_scanned,
        holdout_deposits_skipped,
        scripts_parsed,
        scripts_clean,
        scripts_with_parse_errors,
        clean_parse_rate,
        total_commands,
        total_diagnostics,
        diagnostic_codes,
        top_commands: sort_desc(&command_counts),
        top_ssc_packages: sort_desc(&ssc_counts),
        licenses,
        footguns,
        by_journal,
        by_year,
    })
}

fn collect_scripts_recursive(dir: &Path, out: &mut Vec<std::path::PathBuf>) {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in rd.filter_map(Result::ok) {
        let Ok(ft) = entry.file_type() else {
            continue;
        };
        if ft.is_symlink() {
            continue;
        }
        let p = entry.path();
        if ft.is_dir() {
            if entry.file_name() == ".git" {
                continue;
            }
            collect_scripts_recursive(&p, out);
        } else if ft.is_file()
            && let Some(ext) = p.extension().and_then(|s| s.to_str())
            && matches!(ext.to_ascii_lowercase().as_str(), "do" | "ado" | "mata")
        {
            out.push(p);
        }
    }
}
