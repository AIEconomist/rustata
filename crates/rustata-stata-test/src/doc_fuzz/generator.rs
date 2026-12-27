//! Seeded combinatorial test-case generator and standard adversarial stress matrix.
//!
//! Directly consumes [`CommandSpec`] metadata (`min_abbrev`, `syntax_flags`, `options`,
//! `stored_results`, `boundary_tags`) so existing suites, specs, and future command specs
//! plug in automatically.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

use serde::{Deserialize, Serialize};

use crate::doc_fuzz::fixtures::{FixtureId, stage_auxiliary_files_for_command};
use crate::doc_fuzz::oracle::OraclePlan;
use crate::doc_fuzz::rng::SeededRng;
use crate::doc_fuzz::spec::{ArgKind, CommandSpec, OptionSpec, SpecCatalog, SuiteSelector};

/// Default deterministic PRNG seed for reproducible Tier-2 fuzz runs.
pub const DEFAULT_SEED: u64 = 2026_1211;

/// Default cases packed into one batched `.do` execution.
pub const DEFAULT_BATCH_SIZE: usize = 32;

/// Standard adversarial stress axes covered systematically across suites.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StressAxis {
    Baseline,
    Rescale1eMinus8,
    Rescale1e8,
    WeightsXVce,
    TwoWayClusterOrder,
    PsdAdjustment,
    FactorVarOps,
    CrossListFactorVars,
    IfInAbsentLevels,
    ExtendedMissings,
    Collinearity,
    Separation,
    Leverage1,
    SmallN,
    Ties,
    ExactFit,
    RedundantAbsorb,
    PartialClusterSavefirst,
    UnicodeStrings,
    InvalidOptionReject,
    OptionAbbrev,
    PostestProbe,
    BoundaryTag,
}

impl fmt::Display for StressAxis {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let s = match self {
            Self::Baseline => "baseline",
            Self::Rescale1eMinus8 => "rescale_1e-8",
            Self::Rescale1e8 => "rescale_1e8",
            Self::WeightsXVce => "weights_x_vce",
            Self::TwoWayClusterOrder => "twoway_cluster_order",
            Self::PsdAdjustment => "psd_adjustment",
            Self::FactorVarOps => "factor_var_ops",
            Self::CrossListFactorVars => "cross_list_fv",
            Self::IfInAbsentLevels => "if_in_absent_levels",
            Self::ExtendedMissings => "extended_missings",
            Self::Collinearity => "collinearity",
            Self::Separation => "separation",
            Self::Leverage1 => "leverage_1",
            Self::SmallN => "small_n",
            Self::Ties => "ties",
            Self::ExactFit => "exact_fit",
            Self::RedundantAbsorb => "redundant_absorb",
            Self::PartialClusterSavefirst => "partial_cluster_savefirst",
            Self::UnicodeStrings => "unicode_strings",
            Self::InvalidOptionReject => "invalid_option_reject",
            Self::OptionAbbrev => "option_abbrev",
            Self::PostestProbe => "postest_probe",
            Self::BoundaryTag => "boundary_tag",
        };
        f.write_str(s)
    }
}

/// One generated Tier-2 differential fuzz case.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FuzzCase {
    pub case_id: String,
    pub command: String,
    pub suite_label: String,
    pub seed: u64,
    pub fixture: FixtureId,
    /// Setup statements executed after loading `fixture` and before `target_cmd`.
    pub setup_lines: Vec<String>,
    /// Target Stata command executed under `capture noisily <target_cmd>`.
    pub target_cmd: String,
    /// Optional follow-up statement executed as an attached checkpoint (e.g., `savefirst` restore
    /// or `_b`/`_se` probe).
    pub follow_up_lines: Vec<String>,
    /// Optional follow-up target command executed under `capture noisily`.
    pub follow_up_cmd: Option<String>,
    pub stress_axes: Vec<StressAxis>,
    pub oracle: OraclePlan,
    #[serde(skip)]
    pub auxiliary_files: BTreeMap<String, Vec<u8>>,
}

impl FuzzCase {
    /// Select the auxiliary files needed to reproduce this case standalone: files whose full name
    /// or stem (e.g., `__fz_pts` for `__fz_pts.shp` + `__fz_pts.dbf`) appears in the case script,
    /// falling back to all attached auxiliary files if none matched explicitly.
    pub(crate) fn repro_auxiliary_files(&self) -> Vec<(&str, &[u8])> {
        if self.auxiliary_files.is_empty() {
            return Vec::new();
        }
        let mut haystack = String::new();
        for line in &self.setup_lines {
            haystack.push_str(line);
            haystack.push('\n');
        }
        haystack.push_str(&self.target_cmd);
        haystack.push('\n');
        for line in &self.follow_up_lines {
            haystack.push_str(line);
            haystack.push('\n');
        }
        if let Some(fcmd) = &self.follow_up_cmd {
            haystack.push_str(fcmd);
        }
        let matched: Vec<(&str, &[u8])> = self
            .auxiliary_files
            .iter()
            .filter(|(rel, _)| {
                let stem = rel
                    .rsplit('/')
                    .next()
                    .unwrap_or(rel.as_str())
                    .split('.')
                    .next()
                    .unwrap_or(rel.as_str());
                haystack.contains(rel.as_str()) || (!stem.is_empty() && haystack.contains(stem))
            })
            .map(|(k, v)| (k.as_str(), v.as_slice()))
            .collect();
        if matched.is_empty() {
            self.auxiliary_files
                .iter()
                .map(|(k, v)| (k.as_str(), v.as_slice()))
                .collect()
        } else {
            matched
        }
    }

    /// Render a 100% self-contained `.do` reproduction script (inlining the fixture builder and
    /// any auxiliary CSV/TSV/shapefile bytes) so any failure can be immediately copy-paste re-run
    /// in an empty directory or promoted to Tier 1.
    #[must_use]
    pub fn self_contained_do(&self) -> String {
        let mut out = String::new();
        out.push_str(&format!(
            "* Repro: {} (suite={}, seed={}, command={})\n",
            self.case_id, self.suite_label, self.seed, self.command
        ));
        out.push_str("clear all\n");
        for (rel, bytes) in self.repro_auxiliary_files() {
            out.push_str(&format!(
                "* Auxiliary fixture: {rel} ({} bytes)\n",
                bytes.len()
            ));
            if let Some((parent, _)) = rel.rsplit_once('/') {
                let mut prefix = String::new();
                for seg in parent.split('/').filter(|s| !s.is_empty()) {
                    if !prefix.is_empty() {
                        prefix.push('/');
                    }
                    prefix.push_str(seg);
                    out.push_str(&format!("capture mkdir \"{prefix}\"\n"));
                }
            }
            out.push_str(&format!("capture erase \"{rel}\"\n"));
            out.push_str("mata:\n");
            out.push_str(&format!("__fz_fh = fopen(\"{rel}\", \"w\")\n"));
            for chunk in bytes.chunks(24) {
                let vals: Vec<String> = chunk.iter().map(u8::to_string).collect();
                if vals.len() == 1 {
                    out.push_str(&format!("fwrite(__fz_fh, char({}))\n", vals[0]));
                } else {
                    out.push_str(&format!("fwrite(__fz_fh, char(({})))\n", vals.join(",")));
                }
            }
            out.push_str("fclose(__fz_fh)\n");
            out.push_str("end\n");
        }
        if self.fixture != FixtureId::Empty {
            let body = self
                .fixture
                .builder_script()
                .strip_prefix("clear\n")
                .unwrap_or(self.fixture.builder_script());
            out.push_str(body);
            if !out.ends_with('\n') {
                out.push('\n');
            }
        }
        for line in &self.setup_lines {
            out.push_str(line);
            out.push('\n');
        }
        out.push_str(&format!("capture noisily {}\n", self.target_cmd));
        out.push_str("display \"rc=\" _rc\n");
        if let Some(fcmd) = &self.follow_up_cmd {
            for line in &self.follow_up_lines {
                out.push_str(line);
                out.push('\n');
            }
            out.push_str(&format!("capture noisily {fcmd}\n"));
            out.push_str("display \"followup_rc=\" _rc\n");
        }
        out
    }

    /// Render the segment script executed inside a batched run (loading pre-built fixture `.dta`).
    #[must_use]
    pub fn batch_primary_segment(&self) -> String {
        let mut s = String::new();
        s.push_str("capture ereturn clear\n");
        s.push_str("capture return clear\n");
        s.push_str("capture scalar drop _all\n");
        s.push_str("capture matrix drop _all\n");
        s.push_str("capture estimates clear\n");
        if let Some(dta) = self.fixture.stage_dta_name() {
            s.push_str(&format!("quietly use \"{dta}\", clear\n"));
        } else {
            s.push_str("clear\n");
        }
        for line in &self.setup_lines {
            let trimmed = line.trim_start();
            let low = trimmed.to_ascii_lowercase();
            let needs_capture = low.starts_with("quietly ")
                || low.starts_with("qui ")
                || low.starts_with("estimates ")
                || low.starts_with("tsset ")
                || low.starts_with("xtset ");
            if needs_capture && !low.starts_with("capture ") && !low.starts_with("cap ") {
                s.push_str("capture ");
            }
            s.push_str(line);
            s.push('\n');
        }
        s.push_str(&format!("capture noisily {}", self.target_cmd));
        s
    }

    /// Render the optional follow-up checkpoint segment (if any).
    #[must_use]
    pub fn batch_followup_segment(&self) -> Option<String> {
        let fcmd = self.follow_up_cmd.as_ref()?;
        let mut s = String::new();
        for line in &self.follow_up_lines {
            s.push_str(line);
            s.push('\n');
        }
        s.push_str(&format!("capture noisily {fcmd}"));
        Some(s)
    }
}

/// A batch of [`FuzzCase`]s packed into a single engine invocation.
#[derive(Debug, Clone)]
pub struct FuzzBatch {
    pub batch_index: usize,
    pub cases: Vec<FuzzCase>,
    pub fixtures: Vec<FixtureId>,
    pub union_oracle: OraclePlan,
    pub auxiliary_files: BTreeMap<String, Vec<u8>>,
}

impl FuzzBatch {
    /// Pack a slice of cases into deterministic batches of at most `batch_size` cases.
    #[must_use]
    pub fn pack(cases: Vec<FuzzCase>, batch_size: usize) -> Vec<Self> {
        let size = batch_size.max(1);
        let mut batches = Vec::new();
        for (batch_index, chunk) in cases.chunks(size).enumerate() {
            let mut fixture_set = BTreeSet::new();
            let mut union_oracle = OraclePlan::default();
            let mut auxiliary_files = BTreeMap::new();
            for c in chunk {
                if c.fixture != FixtureId::Empty {
                    fixture_set.insert(c.fixture);
                }
                union_oracle.merge_from(&c.oracle);
                for (k, v) in &c.auxiliary_files {
                    auxiliary_files
                        .entry(k.clone())
                        .or_insert_with(|| v.clone());
                }
            }
            batches.push(Self {
                batch_index,
                cases: chunk.to_vec(),
                fixtures: fixture_set.into_iter().collect(),
                union_oracle,
                auxiliary_files,
            });
        }
        batches
    }
}

/// Deterministically generate `total_cases` fuzz cases for `selector` using `seed`.
pub fn generate_cases(
    catalog: &SpecCatalog,
    selector: &SuiteSelector,
    seed: u64,
    total_cases: usize,
) -> Result<Vec<FuzzCase>, crate::doc_fuzz::spec::SpecError> {
    let specs = catalog.select(selector)?;
    let suite_label = selector.label();
    if total_cases == 0 {
        return Ok(Vec::new());
    }

    let n_cmds = specs.len();
    let base_per_cmd = total_cases / n_cmds;
    let extra = total_cases % n_cmds;

    let mut all_cases = Vec::with_capacity(total_cases);
    let mut global_idx = 0usize;

    for (cmd_idx, spec) in specs.iter().enumerate() {
        let quota = base_per_cmd + usize::from(cmd_idx < extra);
        if quota == 0 {
            continue;
        }
        let mut rng = SeededRng::derive(seed, &format!("{suite_label}:{}", spec.safe_name));
        let mut cmd_cases = generate_for_command(spec, &suite_label, seed, quota, &mut rng);
        for case in &mut cmd_cases {
            global_idx += 1;
            case.case_id = format!(
                "{}_{:04}_{}",
                suite_label_slug(&suite_label),
                global_idx,
                case.case_id
            );
        }
        all_cases.extend(cmd_cases);
    }
    Ok(all_cases)
}

fn suite_label_slug(label: &str) -> String {
    label
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
        .collect()
}

/// Choose full command name or `min_abbrev` deterministically from the spec.
#[must_use]
fn cmd_token(rng: &mut SeededRng, spec: &CommandSpec) -> String {
    if spec.min_abbrev != spec.command && rng.gen_bool() {
        spec.min_abbrev.clone()
    } else {
        spec.command.clone()
    }
}

/// Look up option `opt_name` in `spec.options` and return either its full name or `min_abbrev`.
#[must_use]
fn opt_token(rng: &mut SeededRng, spec: &CommandSpec, opt_name: &str) -> String {
    if let Some(opt) = spec.find_option(opt_name) {
        if opt.min_abbrev != opt.name && rng.gen_bool() {
            return opt.min_abbrev.clone();
        }
        return opt.name.clone();
    }
    opt_name.to_string()
}

/// Format an option with argument using spec-driven abbreviation fuzzing.
#[must_use]
fn opt_with_arg(rng: &mut SeededRng, spec: &CommandSpec, opt_name: &str, arg: &str) -> String {
    format!("{}({arg})", opt_token(rng, spec, opt_name))
}

/// Choose a valid weight clause from `spec.syntax_flags.allowed_weights`.
#[must_use]
fn pick_allowed_weight(rng: &mut SeededRng, spec: &CommandSpec) -> Option<(String, String)> {
    let w = rng.choose(&spec.syntax_flags.allowed_weights)?;
    let clause = weight_clause(w);
    Some((w.clone(), clause))
}

/// Choose a weight kind explicitly NOT allowed by `spec.syntax_flags.allowed_weights`.
#[must_use]
fn pick_disallowed_weight(rng: &mut SeededRng, spec: &CommandSpec) -> Option<(String, String)> {
    let disallowed: Vec<&str> = ["fw", "aw", "pw", "iw"]
        .into_iter()
        .filter(|w| !spec.allows_weight(w))
        .collect();
    let w = *rng.choose(&disallowed)?;
    Some((w.to_string(), weight_clause(w)))
}

#[must_use]
fn weight_clause(w: &str) -> String {
    match w {
        "fw" => "[fw=fw]".to_string(),
        "aw" => "[aw=aw]".to_string(),
        "pw" => "[pw=pw]".to_string(),
        "iw" => "[iw=iw]".to_string(),
        _ => String::new(),
    }
}

#[allow(clippy::too_many_arguments)]
fn make_case(
    spec: &CommandSpec,
    suite_label: &str,
    seed: u64,
    slug: &str,
    fixture: FixtureId,
    setup_lines: Vec<String>,
    target_cmd: String,
    axes: Vec<StressAxis>,
) -> FuzzCase {
    let oracle = OraclePlan::from_spec(spec);
    let auxiliary_files = stage_auxiliary_files_for_command(&spec.safe_name);
    FuzzCase {
        case_id: format!("{}_{}", spec.safe_name, slug),
        command: spec.safe_name.clone(),
        suite_label: suite_label.to_string(),
        seed,
        fixture,
        setup_lines,
        target_cmd,
        follow_up_lines: Vec::new(),
        follow_up_cmd: None,
        stress_axes: axes,
        oracle,
        auxiliary_files,
    }
}

fn generate_for_command(
    spec: &CommandSpec,
    suite_label: &str,
    seed: u64,
    quota: usize,
    rng: &mut SeededRng,
) -> Vec<FuzzCase> {
    let mut pool = match spec.safe_name.as_str() {
        "ivreg2" => gen_ivreg2(spec, suite_label, seed, quota, rng),
        "ivreghdfe" => gen_ivreghdfe(spec, suite_label, seed, quota, rng),
        "regress" => gen_regress(spec, suite_label, seed, quota, rng),
        "areg" => gen_areg(spec, suite_label, seed, quota, rng),
        "reghdfe" => gen_reghdfe(spec, suite_label, seed, quota, rng),
        "margins" => gen_margins(spec, suite_label, seed, quota, rng),
        "predict" => gen_predict(spec, suite_label, seed, quota, rng),
        "testparm" => gen_testparm(spec, suite_label, seed, quota, rng),
        "suest" => gen_suest(spec, suite_label, seed, quota, rng),
        "stset" => gen_stset(spec, suite_label, seed, quota, rng),
        "stcox" => gen_stcox(spec, suite_label, seed, quota, rng),
        "logit" | "probit" => gen_binary_mle(spec, suite_label, seed, quota, rng),
        "poisson" => gen_poisson(spec, suite_label, seed, quota, rng),
        "ppmlhdfe" => gen_ppmlhdfe(spec, suite_label, seed, quota, rng),
        "mlogit" => gen_mlogit(spec, suite_label, seed, quota, rng),
        "ivregress" => gen_ivregress(spec, suite_label, seed, quota, rng),
        "newey" => gen_newey(spec, suite_label, seed, quota, rng),
        "merge" => gen_merge(spec, suite_label, seed, quota, rng),
        "reshape" => gen_reshape(spec, suite_label, seed, quota, rng),
        "import_delimited" => gen_import_delimited(spec, suite_label, seed, quota, rng),
        "collapse" => gen_collapse(spec, suite_label, seed, quota, rng),
        "use" => gen_use(spec, suite_label, seed, quota, rng),
        "egen" => gen_egen(spec, suite_label, seed, quota, rng),
        "by" => gen_by(spec, suite_label, seed, quota, rng),
        "lowess" => gen_lowess(spec, suite_label, seed, quota, rng),
        "lpoly" => gen_lpoly(spec, suite_label, seed, quota, rng),
        "kdensity" => gen_kdensity(spec, suite_label, seed, quota, rng),
        "twoway_lfit" | "twoway_lfitci" => gen_twoway_lfit(spec, suite_label, seed, quota, rng),
        "binscatter" => gen_binscatter(spec, suite_label, seed, quota, rng),
        "rolling" => gen_rolling(spec, suite_label, seed, quota, rng),
        "alpha" => gen_alpha(spec, suite_label, seed, quota, rng),
        "factor" => gen_factor(spec, suite_label, seed, quota, rng),
        "rotate" => gen_rotate(spec, suite_label, seed, quota, rng),
        "ml" => gen_ml(spec, suite_label, seed, quota, rng),
        "shell" => gen_shell(spec, suite_label, seed, quota, rng),
        "twoway_area" => gen_twoway_area(spec, suite_label, seed, quota, rng),
        "spshape2dta" => gen_spshape2dta(spec, suite_label, seed, quota, rng),
        _ => gen_generic_from_spec(spec, suite_label, seed, quota, rng),
    };
    pool.truncate(quota);
    pool
}

// =============================================================================
// Suite 1: IV (`ivreg2`, `ivreghdfe`) — covering every reviewed axis
// =============================================================================

fn gen_ivreg2(
    spec: &CommandSpec,
    suite: &str,
    seed: u64,
    quota: usize,
    rng: &mut SeededRng,
) -> Vec<FuzzCase> {
    let mut out = Vec::with_capacity(quota);

    // 1. Weights x VCE full cross-product (fw/aw/pw/iw x unadj/robust/1-way/2-way/reversed/small/nocons).
    let weights: Vec<(&str, &str)> = vec![
        ("none", ""),
        ("fw", "[fw=fw]"),
        ("aw", "[aw=aw]"),
        ("pw", "[pw=pw]"),
        ("iw", "[iw=iw]"),
    ];
    let vces: Vec<(&str, &str, FixtureId)> = vec![
        ("unadj", "", FixtureId::PanelBase),
        ("rob", "robust", FixtureId::PanelBase),
        ("cl1", "cluster(firm)", FixtureId::PanelBase),
        ("cl2", "cluster(firm year)", FixtureId::PanelTwoWay),
        ("cl2rev", "cluster(year firm)", FixtureId::PanelTwoWay),
        ("small", "small", FixtureId::PanelBase),
        ("nocons_r", "nocons r", FixtureId::PanelBase),
    ];

    let mut matrix_cases = Vec::new();
    for &(wname, wclause) in &weights {
        if wname != "none" && !spec.allows_weight(wname) {
            continue;
        }
        for &(vname, vopt, fix) in &vces {
            let cmd_w = cmd_token(rng, spec);
            let opt_str = if vopt.is_empty() {
                String::new()
            } else {
                format!(", {vopt}")
            };
            let w_part = if wclause.is_empty() {
                String::new()
            } else {
                format!(" {wclause}")
            };
            let target = format!("{cmd_w} y x1 (x_endog = z1 z2){w_part}{opt_str}");
            let mut axes = vec![StressAxis::WeightsXVce, StressAxis::OptionAbbrev];
            if vname.starts_with("cl2") {
                axes.push(StressAxis::TwoWayClusterOrder);
            }
            matrix_cases.push(make_case(
                spec,
                suite,
                seed,
                &format!("wxv_{wname}_{vname}"),
                fix,
                Vec::new(),
                target,
                axes,
            ));
        }
    }

    // 2. Adversarial PSD (`psd0` / `psda`) + `1e-8` rescaling.
    for &(psd_opt, scale_tag, scale_expr) in &[
        ("psd0", "s1", ""),
        ("psda", "s1", ""),
        (
            "psd0",
            "s1em8",
            "replace y = y * 1e-8\nreplace x1 = x1 * 1e-8\nreplace x_endog = x_endog * 1e-8\nreplace z1 = z1 * 1e-8\nreplace z2 = z2 * 1e-8",
        ),
        (
            "psda",
            "s1em8",
            "replace y = y * 1e-8\nreplace x1 = x1 * 1e-8\nreplace x_endog = x_endog * 1e-8\nreplace z1 = z1 * 1e-8\nreplace z2 = z2 * 1e-8",
        ),
        (
            "",
            "s1em8_cl1",
            "replace y = y * 1e-8\nreplace x1 = x1 * 1e-8\nreplace x_endog = x_endog * 1e-8\nreplace z1 = z1 * 1e-8\nreplace z2 = z2 * 1e-8",
        ),
    ] {
        let setup: Vec<String> = if scale_expr.is_empty() {
            Vec::new()
        } else {
            scale_expr.lines().map(str::to_string).collect()
        };
        let cl = opt_with_arg(rng, spec, "cluster", "firm year");
        let opts = if psd_opt.is_empty() {
            format!("{cl} small")
        } else {
            format!("{cl} {psd_opt}")
        };
        let target = format!("ivreg2 y x1 x2 (x_endog = z1 z2), {opts}");
        let mut axes = vec![StressAxis::PsdAdjustment, StressAxis::TwoWayClusterOrder];
        if !scale_expr.is_empty() {
            axes.push(StressAxis::Rescale1eMinus8);
        }
        matrix_cases.push(make_case(
            spec,
            suite,
            seed,
            &format!("psd_{psd_opt}_{scale_tag}"),
            FixtureId::PanelPsdStress,
            setup,
            target,
            axes,
        ));
    }

    // 3. Single-list & cross-list factor variables, `o.`, `co.`, `b.`, `bn.`, `ib#.`, `i(numlist).`.
    let fv_specs: &[(&str, &str, Vec<StressAxis>)] = &[
        (
            "fv_single_i",
            "ivreg2 y x1 i.grp (x_endog = z1 z2), robust",
            vec![StressAxis::FactorVarOps],
        ),
        (
            "fv_omit_base",
            "ivreg2 y o.x2 ib2.grp bn.sector (x_endog = z1 z2), nocons",
            vec![StressAxis::FactorVarOps],
        ),
        (
            "fv_co_interact",
            "ivreg2 y co.x1 c.x1#i.grp b3.grp (x_endog = z1 z2), small",
            vec![StressAxis::FactorVarOps],
        ),
        (
            "fv_cross_list",
            "ivreg2 y i.grp (x_endog c.x1#i.grp = z1 z2 c.z1#i.grp), robust",
            vec![StressAxis::CrossListFactorVars, StressAxis::FactorVarOps],
        ),
        (
            "fv_numlist_step",
            "ivreg2 y i(1(2)5).grp x1 (x_endog = z1 z2)",
            vec![StressAxis::FactorVarOps],
        ),
        (
            "fv_numlist_desc",
            "ivreg2 y i(3-1).grp x1 (x_endog = z1 z2)",
            vec![StressAxis::FactorVarOps],
        ),
        (
            "fv_numlist_desc10",
            "ivreg2 y i(1-0).y_bin x1 (x_endog = z1 z2)",
            vec![StressAxis::FactorVarOps],
        ),
        (
            "fv_numlist_plus1",
            "ivreg2 y i(+1).grp x1 (x_endog = z1 z2)",
            vec![StressAxis::FactorVarOps],
        ),
        (
            "fv_numlist_oversized",
            "ivreg2 y i(0/9999).grp x1 (x_endog = z1 z2)",
            vec![StressAxis::FactorVarOps],
        ),
        (
            "fv_numlist_invalid",
            "ivreg2 y i(-1).grp x1 (x_endog = z1 z2)",
            vec![StressAxis::FactorVarOps, StressAxis::InvalidOptionReject],
        ),
        (
            "fv_if_absent_level",
            "ivreg2 y i.grp x1 (x_endog = z1 z2) if grp != 3, robust",
            vec![StressAxis::IfInAbsentLevels, StressAxis::FactorVarOps],
        ),
    ];
    for (slug, target, axes) in fv_specs {
        matrix_cases.push(make_case(
            spec,
            suite,
            seed,
            slug,
            FixtureId::PanelBase,
            Vec::new(),
            (*target).to_string(),
            axes.clone(),
        ));
    }

    // 4. `partial()` + `cluster()` + `savefirst` (with follow-up restored first-stage check!).
    for &(slug, target, restore_name) in &[
        (
            "partial_cl",
            "ivreg2 y x1 x2 (x_endog = z1 z2), partial(x1) cluster(firm)",
            None,
        ),
        (
            "partial_fv_cl",
            "ivreg2 y x1 i.grp (x_endog = z1 z2), partial(i.grp) cluster(firm) small",
            None,
        ),
        (
            "savefirst_partial",
            "ivreg2 y x1 x2 (x_endog = z1 z2), partial(x2) savefirst robust",
            Some("_ivreg2_x_endog"),
        ),
        (
            "savefirst_prefix_cl",
            "ivreg2 y x1 (x_endog = z1 z2), savefirst savefp(fs_) cluster(firm)",
            Some("fs_x_endog"),
        ),
    ] {
        let mut c = make_case(
            spec,
            suite,
            seed,
            slug,
            FixtureId::PanelBase,
            Vec::new(),
            target.to_string(),
            vec![
                StressAxis::PartialClusterSavefirst,
                StressAxis::OptionAbbrev,
            ],
        );
        if let Some(est_name) = restore_name {
            c.follow_up_cmd = Some(format!("estimates restore {est_name}"));
        }
        matrix_cases.push(c);
    }

    // 5. HAC / DKraay / LIML / GMM2S / orthog / endog / redundant / exact fit / collinearity /
    //    extended missings / small N / invalid option.
    matrix_cases.push(make_case(
        spec,
        suite,
        seed,
        "hac_bw2",
        FixtureId::TimeSeriesBase,
        vec![
            "tsset t".to_string(),
            "gen double z1 = sin(t * 0.5) + 0.2 * x1".to_string(),
            "gen double z2 = cos(t * 0.4) - 0.1 * x2".to_string(),
            "gen double xe = 0.6 * z1 + 0.5 * z2 + 0.15 * x1 + 0.1 * mod(t, 5)".to_string(),
            "replace y = 1.0 + 1.5 * xe - 0.4 * x1 + 0.2 * mod(t * 3, 7)".to_string(),
        ],
        "ivreg2 y x1 (xe = z1 z2), robust bw(2)".to_string(),
        vec![StressAxis::WeightsXVce],
    ));
    matrix_cases.push(make_case(
        spec,
        suite,
        seed,
        "liml_gmm_tests",
        FixtureId::PanelBase,
        Vec::new(),
        "ivreg2 y x1 (x_endog = z1 z2), gmm2s robust orthog(z2) endog(x_endog) redundant(z2)"
            .to_string(),
        vec![StressAxis::Baseline],
    ));
    matrix_cases.push(make_case(
        spec,
        suite,
        seed,
        "liml_small",
        FixtureId::PanelBase,
        Vec::new(),
        "ivreg2 y x1 (x_endog = z1 z2), liml small".to_string(),
        vec![StressAxis::Baseline],
    ));
    matrix_cases.push(make_case(
        spec,
        suite,
        seed,
        "collinear_inexog",
        FixtureId::PanelBase,
        vec!["gen double x_dup = 2.0 * x1 + 1.0".to_string()],
        "ivreg2 y x1 x_dup (x_endog = z1 z2), robust".to_string(),
        vec![StressAxis::Collinearity],
    ));
    matrix_cases.push(make_case(
        spec,
        suite,
        seed,
        "ext_missing",
        FixtureId::PanelBase,
        vec![
            "replace y = .a in 1/3".to_string(),
            "replace z1 = .b in 4/5".to_string(),
            "replace fw = .z in 6".to_string(),
        ],
        "ivreg2 y x1 (x_endog = z1 z2) [fw=fw], cluster(firm)".to_string(),
        vec![StressAxis::ExtendedMissings, StressAxis::WeightsXVce],
    ));
    matrix_cases.push(make_case(
        spec,
        suite,
        seed,
        "exact_fit",
        FixtureId::PanelBase,
        vec!["replace y = 2.0 + 1.5 * x_endog - 0.5 * x1".to_string()],
        "ivreg2 y x1 (x_endog = z1 z2)".to_string(),
        vec![StressAxis::ExactFit],
    ));
    for n in [2usize, 4, 8, 14] {
        matrix_cases.push(make_case(
            spec,
            suite,
            seed,
            &format!("small_n_{n}"),
            FixtureId::PanelBase,
            vec![format!("keep in 1/{n}")],
            "ivreg2 y x1 (x_endog = z1 z2), small".to_string(),
            vec![StressAxis::SmallN],
        ));
    }
    matrix_cases.push(make_case(
        spec,
        suite,
        seed,
        "invalid_opt",
        FixtureId::PanelBase,
        Vec::new(),
        "ivreg2 y x1 (x_endog = z1 z2), __bogus_opt".to_string(),
        vec![StressAxis::InvalidOptionReject],
    ));

    stratified_shuffle(rng, &mut matrix_cases);
    out.extend(matrix_cases.into_iter().take(quota));

    // Fill any remaining budget with seeded combinatorial draws.
    let mut seq = 0usize;
    while out.len() < quota {
        seq += 1;
        let fix = if rng.gen_bool() {
            FixtureId::PanelBase
        } else {
            FixtureId::PanelTwoWay
        };
        let mut setup = Vec::new();
        let mut axes = vec![StressAxis::WeightsXVce, StressAxis::OptionAbbrev];
        if rng.gen_ratio(1, 4) {
            setup.push("replace y = y * 1e-8".to_string());
            setup.push("replace x1 = x1 * 1e-8".to_string());
            setup.push("replace x_endog = x_endog * 1e-8".to_string());
            axes.push(StressAxis::Rescale1eMinus8);
        }
        let wclause = if rng.gen_ratio(2, 3) {
            pick_allowed_weight(rng, spec)
                .map(|(_, c)| format!(" {c}"))
                .unwrap_or_default()
        } else {
            String::new()
        };
        let mut opts = Vec::new();
        match rng.gen_range(5) {
            0 => {}
            1 => opts.push(opt_token(rng, spec, "robust")),
            2 => opts.push(opt_with_arg(rng, spec, "cluster", "firm")),
            3 if fix == FixtureId::PanelTwoWay => {
                let order = if rng.gen_bool() {
                    "firm year"
                } else {
                    "year firm"
                };
                opts.push(opt_with_arg(rng, spec, "cluster", order));
                axes.push(StressAxis::TwoWayClusterOrder);
            }
            _ => opts.push(opt_token(rng, spec, "gmm2s")),
        }
        if rng.gen_bool() {
            opts.push(opt_token(rng, spec, "small"));
        }
        if rng.gen_ratio(1, 3) {
            opts.push(opt_token(rng, spec, "noconstant"));
        }
        let exog = if rng.gen_ratio(1, 3) {
            axes.push(StressAxis::FactorVarOps);
            "x1 i.grp"
        } else {
            "x1 x2"
        };
        let if_part = if rng.gen_ratio(1, 4) {
            axes.push(StressAxis::IfInAbsentLevels);
            " if grp != 5"
        } else {
            ""
        };
        let opt_str = if opts.is_empty() {
            String::new()
        } else {
            format!(", {}", opts.join(" "))
        };
        let target = format!(
            "{} y {exog} (x_endog = z1 z2){if_part}{wclause}{opt_str}",
            cmd_token(rng, spec)
        );
        out.push(make_case(
            spec,
            suite,
            seed,
            &format!("comb_{seq}"),
            fix,
            setup,
            target,
            axes,
        ));
    }
    out
}

fn gen_ivreghdfe(
    spec: &CommandSpec,
    suite: &str,
    seed: u64,
    quota: usize,
    rng: &mut SeededRng,
) -> Vec<FuzzCase> {
    let mut out = Vec::with_capacity(quota);
    let mut matrix_cases = Vec::new();

    // 1. Weights x VCE x Absorb (1-way, 2-way, redundant multi-way, reversed 2-way cluster).
    let weights: &[(&str, &str)] = &[
        ("none", ""),
        ("fw", "[fw=fw]"),
        ("aw", "[aw=aw]"),
        ("pw", "[pw=pw]"),
    ];
    let configs: &[(&str, &str, &str, FixtureId)] = &[
        ("fe1_unadj", "firm", "", FixtureId::PanelBase),
        ("fe2_rob", "firm year", "r", FixtureId::PanelBase),
        ("fe2_cl1", "firm year", "cl(firm)", FixtureId::PanelBase),
        (
            "fe2_cl2",
            "firm year",
            "cluster(firm year)",
            FixtureId::PanelTwoWay,
        ),
        (
            "fe2_cl2rev",
            "firm year",
            "cluster(year firm)",
            FixtureId::PanelTwoWay,
        ),
        ("fe2_small", "firm year", "small", FixtureId::PanelBase),
    ];

    for &(wname, wclause) in weights {
        for &(cname, abs, vopt, fix) in configs {
            let a_tok = opt_with_arg(rng, spec, "absorb", abs);
            let w_part = if wclause.is_empty() {
                String::new()
            } else {
                format!(" {wclause}")
            };
            let opts = if vopt.is_empty() {
                a_tok
            } else {
                format!("{a_tok} {vopt}")
            };
            let target = format!("ivreghdfe y x1 (x_endog = z1 z2){w_part}, {opts}");
            let mut axes = vec![StressAxis::WeightsXVce, StressAxis::OptionAbbrev];
            if cname.contains("cl2") {
                axes.push(StressAxis::TwoWayClusterOrder);
            }
            matrix_cases.push(make_case(
                spec,
                suite,
                seed,
                &format!("wxv_{wname}_{cname}"),
                fix,
                Vec::new(),
                target,
                axes,
            ));
        }
    }

    // 2. Redundant multi-way absorb + absorbed inexog & exexog + singletons.
    matrix_cases.push(make_case(
        spec,
        suite,
        seed,
        "redundant_absorb_inexog_exexog",
        FixtureId::PanelBase,
        vec![
            "set obs 62".to_string(),
            "replace firm = 99 in 61".to_string(),
            "replace year = 1 in 61".to_string(),
            "replace sector = 1 in 61".to_string(),
            "replace firm_copy = 99 in 61".to_string(),
            "replace year_copy = 1 in 61".to_string(),
            "replace x1 = 1.0 in 61".to_string(),
            "replace z1 = 2.0 in 61".to_string(),
            "replace z2 = 3.0 in 61".to_string(),
            "replace x_endog = 4.0 in 61".to_string(),
            "replace y = 5.0 in 61".to_string(),
            "replace firm = 1 in 62".to_string(),
            "replace year = 99 in 62".to_string(),
            "replace sector = 2 in 62".to_string(),
            "replace firm_copy = 1 in 62".to_string(),
            "replace year_copy = 99 in 62".to_string(),
            "replace x1 = 1.5 in 62".to_string(),
            "replace z1 = 2.5 in 62".to_string(),
            "replace z2 = 3.5 in 62".to_string(),
            "replace x_endog = 4.5 in 62".to_string(),
            "replace y = 6.0 in 62".to_string(),
        ],
        "ivreghdfe y x1 firm_copy (x_endog = z1 z2 year_copy), absorb(firm year sector) robust"
            .to_string(),
        vec![StressAxis::RedundantAbsorb, StressAxis::Collinearity],
    ));

    matrix_cases.push(make_case(
        spec,
        suite,
        seed,
        "redundant_absorb_nested_cluster",
        FixtureId::PanelBase,
        Vec::new(),
        "ivreghdfe y x1 firm_copy (x_endog = z1 z2), absorb(firm sector year) cluster(firm)"
            .to_string(),
        vec![StressAxis::RedundantAbsorb],
    ));

    // 3. `psd0`/`psda` + `1e-8` rescaling on ivreghdfe.
    for &(psd, rescale) in &[
        ("psd0", false),
        ("psda", false),
        ("psd0", true),
        ("psda", true),
    ] {
        let setup = if rescale {
            vec![
                "replace y = y * 1e-8".to_string(),
                "replace x1 = x1 * 1e-8".to_string(),
                "replace x_endog = x_endog * 1e-8".to_string(),
                "replace z1 = z1 * 1e-8".to_string(),
                "replace z2 = z2 * 1e-8".to_string(),
            ]
        } else {
            Vec::new()
        };
        let mut axes = vec![StressAxis::PsdAdjustment, StressAxis::TwoWayClusterOrder];
        if rescale {
            axes.push(StressAxis::Rescale1eMinus8);
        }
        matrix_cases.push(make_case(
            spec,
            suite,
            seed,
            &format!("psd_{psd}_{}", if rescale { "1em8" } else { "1" }),
            FixtureId::PanelPsdStress,
            setup,
            format!("ivreghdfe y x1 (x_endog = z1 z2), a(firm) cl(firm year) {psd}"),
            axes,
        ));
    }

    // 4. `partial()` + `cluster()` + `savefirst` on ivreghdfe.
    let mut sf = make_case(
        spec,
        suite,
        seed,
        "partial_savefirst_cl",
        FixtureId::PanelBase,
        Vec::new(),
        "ivreghdfe y x1 x2 (x_endog = z1 z2), a(firm) partial(x2) savefirst cluster(firm)"
            .to_string(),
        vec![StressAxis::PartialClusterSavefirst],
    );
    sf.follow_up_cmd = Some("estimates restore _ivreg2_x_endog".to_string());
    matrix_cases.push(sf);

    matrix_cases.push(make_case(
        spec,
        suite,
        seed,
        "keepsingletons_fe_vce",
        FixtureId::PanelBase,
        vec![
            "set obs 62".to_string(),
            "replace firm = 99 in 61".to_string(),
            "replace year = 1 in 61".to_string(),
            "replace sector = 1 in 61".to_string(),
            "replace x1 = 1.0 in 61".to_string(),
            "replace z1 = 2.0 in 61".to_string(),
            "replace z2 = 3.0 in 61".to_string(),
            "replace x_endog = 4.0 in 61".to_string(),
            "replace y = 5.0 in 61".to_string(),
            "replace firm = 1 in 62".to_string(),
            "replace year = 99 in 62".to_string(),
            "replace sector = 2 in 62".to_string(),
            "replace x1 = 1.5 in 62".to_string(),
            "replace z1 = 2.5 in 62".to_string(),
            "replace z2 = 3.5 in 62".to_string(),
            "replace x_endog = 4.5 in 62".to_string(),
            "replace y = 6.0 in 62".to_string(),
        ],
        format!(
            "ivreghdfe y x1 (x_endog = z1 z2), absorb(firm year) cluster(firm) {}",
            opt_token(rng, spec, "keepsingletons")
        ),
        vec![StressAxis::RedundantAbsorb, StressAxis::OptionAbbrev],
    ));

    // 5. Factor vars, `i(numlist).`, extended missings, small N, invalid option.
    matrix_cases.push(make_case(
        spec,
        suite,
        seed,
        "fv_cross_list",
        FixtureId::PanelBase,
        Vec::new(),
        "ivreghdfe y i.grp x1 (x_endog = z1 z2 i(1(2)5).grp), absorb(firm year) robust".to_string(),
        vec![StressAxis::FactorVarOps, StressAxis::CrossListFactorVars],
    ));
    matrix_cases.push(make_case(
        spec,
        suite,
        seed,
        "ext_missing",
        FixtureId::PanelBase,
        vec![
            "replace y = .a in 2/4".to_string(),
            "replace firm = .b in 5".to_string(),
        ],
        "ivreghdfe y x1 (x_endog = z1 z2), absorb(firm year) robust".to_string(),
        vec![StressAxis::ExtendedMissings],
    ));
    matrix_cases.push(make_case(
        spec,
        suite,
        seed,
        "small_n_8",
        FixtureId::PanelBase,
        vec!["keep in 1/8".to_string()],
        "ivreghdfe y x1 (x_endog = z1 z2), absorb(firm) small".to_string(),
        vec![StressAxis::SmallN],
    ));
    matrix_cases.push(make_case(
        spec,
        suite,
        seed,
        "invalid_opt",
        FixtureId::PanelBase,
        Vec::new(),
        "ivreghdfe y x1 (x_endog = z1 z2), absorb(firm) __bogus_opt".to_string(),
        vec![StressAxis::InvalidOptionReject],
    ));

    stratified_shuffle(rng, &mut matrix_cases);
    out.extend(matrix_cases.into_iter().take(quota));

    let mut seq = 0usize;
    while out.len() < quota {
        seq += 1;
        let abs = *rng
            .choose(&["firm", "firm year", "firm#sector year"])
            .unwrap_or(&"firm");
        let wclause = if rng.gen_bool() {
            pick_allowed_weight(rng, spec)
                .map(|(_, c)| format!(" {c}"))
                .unwrap_or_default()
        } else {
            String::new()
        };
        let vce = match rng.gen_range(4) {
            0 => String::new(),
            1 => format!(" {}", opt_token(rng, spec, "robust")),
            2 => format!(" {}", opt_with_arg(rng, spec, "cluster", "firm")),
            _ => format!(" {}", opt_token(rng, spec, "small")),
        };
        let ks = if rng.gen_ratio(1, 3) {
            format!(" {}", opt_token(rng, spec, "keepsingletons"))
        } else {
            String::new()
        };
        let target = format!(
            "ivreghdfe y x1 (x_endog = z1 z2){wclause}, {}{vce}{ks}",
            opt_with_arg(rng, spec, "absorb", abs)
        );
        out.push(make_case(
            spec,
            suite,
            seed,
            &format!("comb_{seq}"),
            FixtureId::PanelBase,
            Vec::new(),
            target,
            vec![StressAxis::WeightsXVce, StressAxis::OptionAbbrev],
        ));
    }
    out
}

// =============================================================================
// Suite 2: OLS (`regress`, `areg`, `reghdfe`, `margins`, `predict`, `testparm`, `suest`)
// =============================================================================

fn gen_regress(
    spec: &CommandSpec,
    suite: &str,
    seed: u64,
    quota: usize,
    rng: &mut SeededRng,
) -> Vec<FuzzCase> {
    let mut cases = Vec::new();

    // Weights x VCEs (unadjusted, robust, hc2, hc3, cluster).
    let vces = [
        ("unadj", ""),
        ("rob", "vce(robust)"),
        ("hc2", "vce(hc2)"),
        ("hc3", "vce(hc3)"),
        ("cl", "vce(cluster firm)"),
    ];
    for w in ["", "fw", "aw", "pw", "iw"] {
        for &(vn, vo) in &vces {
            let w_part = if w.is_empty() {
                String::new()
            } else {
                format!(" {}", weight_clause(w))
            };
            let opt_part = if vo.is_empty() {
                String::new()
            } else {
                format!(", {vo}")
            };
            let mut c = make_case(
                spec,
                suite,
                seed,
                &format!("wxv_{}_{vn}", if w.is_empty() { "none" } else { w }),
                FixtureId::PanelBase,
                Vec::new(),
                format!("{} y x1 x2{w_part}{opt_part}", cmd_token(rng, spec)),
                vec![StressAxis::WeightsXVce],
            );
            if vn == "unadj" && w.is_empty() {
                c.oracle.add_user_scalar_probe("__fz_b1");
                c.oracle.add_user_scalar_probe("__fz_se1");
                c.follow_up_lines = vec!["capture scalar __fz_b1 = _b[x1]".to_string()];
                c.follow_up_cmd = Some("scalar __fz_se1 = _se[x1]".to_string());
                c.stress_axes.push(StressAxis::PostestProbe);
            }
            cases.push(c);
        }
    }

    // Rescaling 1e-8 (strict) and 1e8 (explicitly flagged known Stata OLS 1e8 cancellation).
    cases.push(make_case(
        spec,
        suite,
        seed,
        "rescale_1em8",
        FixtureId::PanelBase,
        vec![
            "replace y = y * 1e-8".to_string(),
            "replace x1 = x1 * 1e-8".to_string(),
            "replace x2 = x2 * 1e-8".to_string(),
        ],
        "regress y x1 x2, vce(robust)".to_string(),
        vec![StressAxis::Rescale1eMinus8],
    ));
    let mut c_1e8 = make_case(
        spec,
        suite,
        seed,
        "rescale_1e8",
        FixtureId::PanelBase,
        vec![
            "replace y = y * 1e8".to_string(),
            "replace x1 = x1 * 1e8".to_string(),
            "replace x2 = x2 * 1e8".to_string(),
        ],
        "regress y x1 x2".to_string(),
        vec![StressAxis::Rescale1e8],
    );
    c_1e8.oracle.known_stata_ols_1e8_cancellation = true;
    cases.push(c_1e8);

    // Leverage-1 (`h_ii == 1`) with hc2/hc3/robust.
    for vce in ["hc2", "hc3", "robust"] {
        cases.push(make_case(
            spec,
            suite,
            seed,
            &format!("lev1_{vce}"),
            FixtureId::PanelBase,
            vec!["gen byte lev1 = (_n == 1)".to_string()],
            format!("regress y x1 x2 lev1, vce({vce})"),
            vec![StressAxis::Leverage1],
        ));
    }

    // Factor vars (`o.`, `co.`, `b.`, `bn.`, `ib#.`, `i(numlist).`, `if` absent levels).
    for (slug, target) in [
        ("fv_ops", "regress y o.x2 ib2.grp c.x1##i.sector"),
        ("fv_bn_nocons", "regress y bn.grp x1, nocons"),
        ("fv_numlist_step", "regress y i(1(2)5).grp x1"),
        ("fv_numlist_desc", "regress y i(1-0).y_bin x1"),
        ("fv_numlist_plus1", "regress y i(+1).grp x1"),
        ("fv_numlist_over", "regress y i(0/9999).grp x1"),
        ("fv_if_absent", "regress y i.grp x1 if grp != 2"),
    ] {
        cases.push(make_case(
            spec,
            suite,
            seed,
            slug,
            FixtureId::PanelBase,
            Vec::new(),
            target.to_string(),
            vec![StressAxis::FactorVarOps, StressAxis::IfInAbsentLevels],
        ));
    }

    // Collinearity, exact fit, extended missings, small N (1,2,3,4,8,14), option abbrevs, invalid opt.
    cases.push(make_case(
        spec,
        suite,
        seed,
        "collinear",
        FixtureId::PanelBase,
        vec![
            "gen double x_col = 3 * x1 - 2 * x2 + 5".to_string(),
            "gen double x_const = 7".to_string(),
        ],
        "regress y x1 x2 x_col x_const".to_string(),
        vec![StressAxis::Collinearity],
    ));
    cases.push(make_case(
        spec,
        suite,
        seed,
        "exact_fit",
        FixtureId::PanelBase,
        vec!["replace y = 2.0 + 3.0 * x1 - 1.5 * x2".to_string()],
        "regress y x1 x2".to_string(),
        vec![StressAxis::ExactFit],
    ));
    cases.push(make_case(
        spec,
        suite,
        seed,
        "ext_missing",
        FixtureId::PanelBase,
        vec![
            "replace y = .a in 1/2".to_string(),
            "replace x1 = .m in 3/4".to_string(),
            "replace x2 = .z in 5".to_string(),
        ],
        format!(
            "regress y x1 x2, {} {}",
            opt_token(rng, spec, "beta"),
            opt_token(rng, spec, "mse1")
        ),
        vec![StressAxis::ExtendedMissings, StressAxis::OptionAbbrev],
    ));
    for n in [1usize, 2, 3, 4, 8, 14] {
        cases.push(make_case(
            spec,
            suite,
            seed,
            &format!("small_n_{n}"),
            FixtureId::PanelBase,
            vec![format!("keep in 1/{n}")],
            "regress y x1 x2".to_string(),
            vec![StressAxis::SmallN],
        ));
    }
    cases.push(make_case(
        spec,
        suite,
        seed,
        "invalid_opt",
        FixtureId::PanelBase,
        Vec::new(),
        "regress y x1 x2, __bogus_opt".to_string(),
        vec![StressAxis::InvalidOptionReject],
    ));

    stratified_shuffle(rng, &mut cases);
    fill_from_pool_or_comb(cases, quota, |seq| {
        let w = if rng.gen_bool() {
            pick_allowed_weight(rng, spec)
                .map(|(_, c)| format!(" {c}"))
                .unwrap_or_default()
        } else {
            String::new()
        };
        let mut opts = Vec::new();
        if rng.gen_bool() {
            opts.push(opt_token(rng, spec, "noconstant"));
        }
        if rng.gen_bool() {
            opts.push("vce(robust)".to_string());
        }
        let opt_s = if opts.is_empty() {
            String::new()
        } else {
            format!(", {}", opts.join(" "))
        };
        make_case(
            spec,
            suite,
            seed,
            &format!("comb_{seq}"),
            FixtureId::PanelBase,
            Vec::new(),
            format!("{} y x1 x2{w}{opt_s}", cmd_token(rng, spec)),
            vec![StressAxis::WeightsXVce, StressAxis::OptionAbbrev],
        )
    })
}

fn gen_areg(
    spec: &CommandSpec,
    suite: &str,
    seed: u64,
    quota: usize,
    rng: &mut SeededRng,
) -> Vec<FuzzCase> {
    let mut cases = Vec::new();
    for w in ["", "fw", "aw", "pw", "iw"] {
        for &(vn, vo) in &[
            ("unadj", ""),
            ("rob", "vce(robust)"),
            ("cl_nest", "vce(cluster firm)"),
            ("cl_non", "vce(cluster sector)"),
        ] {
            let wp = if w.is_empty() {
                String::new()
            } else {
                format!(" {}", weight_clause(w))
            };
            let a_tok = opt_with_arg(rng, spec, "absorb", "firm");
            let opts = if vo.is_empty() {
                a_tok
            } else {
                format!("{a_tok} {vo}")
            };
            cases.push(make_case(
                spec,
                suite,
                seed,
                &format!("wxv_{}_{vn}", if w.is_empty() { "none" } else { w }),
                FixtureId::PanelBase,
                Vec::new(),
                format!("areg y x1 x2{wp}, {opts}"),
                vec![StressAxis::WeightsXVce, StressAxis::OptionAbbrev],
            ));
        }
    }
    cases.push(make_case(
        spec,
        suite,
        seed,
        "rescale_1em8",
        FixtureId::PanelBase,
        vec![
            "replace y = y * 1e-8".to_string(),
            "replace x1 = x1 * 1e-8".to_string(),
        ],
        "areg y x1 x2, a(firm) vce(robust)".to_string(),
        vec![StressAxis::Rescale1eMinus8],
    ));
    let mut c1e8 = make_case(
        spec,
        suite,
        seed,
        "rescale_1e8",
        FixtureId::PanelBase,
        vec![
            "replace y = y * 1e8".to_string(),
            "replace x1 = x1 * 1e8".to_string(),
        ],
        "areg y x1 x2, a(firm)".to_string(),
        vec![StressAxis::Rescale1e8],
    );
    c1e8.oracle.known_stata_ols_1e8_cancellation = true;
    cases.push(c1e8);
    cases.push(make_case(
        spec,
        suite,
        seed,
        "absorbed_collinear",
        FixtureId::PanelBase,
        Vec::new(),
        "areg y x1 firm_copy i.grp, a(firm)".to_string(),
        vec![StressAxis::Collinearity, StressAxis::FactorVarOps],
    ));
    cases.push(make_case(
        spec,
        suite,
        seed,
        "missing_absorb_err",
        FixtureId::PanelBase,
        Vec::new(),
        "areg y x1 x2".to_string(),
        vec![StressAxis::InvalidOptionReject],
    ));
    stratified_shuffle(rng, &mut cases);
    fill_from_pool_or_comb(cases, quota, |seq| {
        make_case(
            spec,
            suite,
            seed,
            &format!("comb_{seq}"),
            FixtureId::PanelBase,
            Vec::new(),
            format!(
                "areg y x1 x2 if grp != {}, {}",
                (seq % 5) + 1,
                opt_with_arg(rng, spec, "absorb", "firm")
            ),
            vec![StressAxis::IfInAbsentLevels],
        )
    })
}

fn gen_reghdfe(
    spec: &CommandSpec,
    suite: &str,
    seed: u64,
    quota: usize,
    rng: &mut SeededRng,
) -> Vec<FuzzCase> {
    let mut cases = Vec::new();
    for w in ["", "fw", "aw", "pw"] {
        for &(slug, abs, vce, fix) in &[
            ("1way_unadj", "firm", "", FixtureId::PanelBase),
            ("2way_rob", "firm year", "vce(robust)", FixtureId::PanelBase),
            (
                "2way_cl1",
                "firm year",
                "vce(cluster firm)",
                FixtureId::PanelBase,
            ),
            (
                "2way_cl2",
                "firm year",
                "vce(cluster firm year)",
                FixtureId::PanelTwoWay,
            ),
            (
                "2way_cl2rev",
                "firm year",
                "vce(cluster year firm)",
                FixtureId::PanelTwoWay,
            ),
        ] {
            let wp = if w.is_empty() {
                String::new()
            } else {
                format!(" {}", weight_clause(w))
            };
            let a_tok = opt_with_arg(rng, spec, "absorb", abs);
            let opts = if vce.is_empty() {
                a_tok
            } else {
                format!("{a_tok} {vce}")
            };
            let mut axes = vec![StressAxis::WeightsXVce, StressAxis::OptionAbbrev];
            if slug.contains("cl2") {
                axes.push(StressAxis::TwoWayClusterOrder);
            }
            cases.push(make_case(
                spec,
                suite,
                seed,
                &format!("wxv_{}_{slug}", if w.is_empty() { "none" } else { w }),
                fix,
                Vec::new(),
                format!("reghdfe y x1 x2{wp}, {opts}"),
                axes,
            ));
        }
    }
    cases.push(make_case(
        spec,
        suite,
        seed,
        "redundant_fe_collinear",
        FixtureId::PanelBase,
        Vec::new(),
        "reghdfe y x1 firm_copy i.grp, absorb(firm sector year firm#sector)".to_string(),
        vec![StressAxis::RedundantAbsorb, StressAxis::Collinearity],
    ));
    cases.push(make_case(
        spec,
        suite,
        seed,
        "varying_slopes",
        FixtureId::PanelBase,
        Vec::new(),
        "reghdfe y x1 x2, absorb(firm##c.t year) vce(robust)".to_string(),
        vec![StressAxis::RedundantAbsorb],
    ));
    cases.push(make_case(
        spec,
        suite,
        seed,
        "rescale_1em8",
        FixtureId::PanelBase,
        vec![
            "replace y = y * 1e-8".to_string(),
            "replace x1 = x1 * 1e-8".to_string(),
            "replace x2 = x2 * 1e-8".to_string(),
        ],
        "reghdfe y x1 x2, a(firm year) vce(cluster firm)".to_string(),
        vec![StressAxis::Rescale1eMinus8],
    ));
    let mut c1e8 = make_case(
        spec,
        suite,
        seed,
        "rescale_1e8",
        FixtureId::PanelBase,
        vec![
            "replace y = y * 1e8".to_string(),
            "replace x1 = x1 * 1e8".to_string(),
        ],
        "reghdfe y x1 x2, a(firm year)".to_string(),
        vec![StressAxis::Rescale1e8],
    );
    c1e8.oracle.known_stata_ols_1e8_cancellation = true;
    cases.push(c1e8);
    cases.push(make_case(
        spec,
        suite,
        seed,
        "exact_fit",
        FixtureId::PanelBase,
        vec!["replace y = 1.5 * x1 - 0.5 * x2 + 2.0 * firm".to_string()],
        "reghdfe y x1 x2, a(firm)".to_string(),
        vec![StressAxis::ExactFit],
    ));
    cases.push(make_case(
        spec,
        suite,
        seed,
        "small_n_8",
        FixtureId::PanelBase,
        vec!["keep in 1/8".to_string()],
        "reghdfe y x1, a(firm)".to_string(),
        vec![StressAxis::SmallN],
    ));
    cases.push(make_case(
        spec,
        suite,
        seed,
        "invalid_opt",
        FixtureId::PanelBase,
        Vec::new(),
        "reghdfe y x1, a(firm) __bogus_opt".to_string(),
        vec![StressAxis::InvalidOptionReject],
    ));

    stratified_shuffle(rng, &mut cases);
    fill_from_pool_or_comb(cases, quota, |seq| {
        make_case(
            spec,
            suite,
            seed,
            &format!("comb_{seq}"),
            FixtureId::PanelBase,
            Vec::new(),
            format!(
                "reghdfe y x1 x2, {} {}",
                opt_with_arg(rng, spec, "absorb", "firm year"),
                if rng.gen_bool() {
                    opt_token(rng, spec, "noconstant")
                } else {
                    "vce(robust)".to_string()
                }
            ),
            vec![StressAxis::OptionAbbrev],
        )
    })
}

fn gen_margins(
    spec: &CommandSpec,
    suite: &str,
    seed: u64,
    quota: usize,
    rng: &mut SeededRng,
) -> Vec<FuzzCase> {
    let templates: &[(&str, &str, &str)] = &[
        ("ols_grp", "quietly regress y c.x1##i.grp x2", "margins grp"),
        (
            "ols_dydx_all",
            "quietly regress y c.x1##i.grp x2",
            "margins, dydx(*)",
        ),
        (
            "ols_at",
            "quietly regress y c.x1##i.grp x2",
            "margins grp, at(x1=(0 1 2))",
        ),
        (
            "ols_post",
            "quietly regress y c.x1##i.grp x2",
            "margins grp, post",
        ),
        (
            "logit_dydx",
            "quietly logit y_bin c.x1 i.grp x2",
            "margins, dydx(x1 grp)",
        ),
        (
            "if_absent",
            "quietly regress y i.grp x1 if grp != 4",
            "margins grp",
        ),
        (
            "invalid_opt",
            "quietly regress y x1 x2",
            "margins, __bogus_opt",
        ),
    ];
    let mut cases: Vec<FuzzCase> = templates
        .iter()
        .map(|(slug, pre, target)| {
            make_case(
                spec,
                suite,
                seed,
                slug,
                FixtureId::PanelBase,
                vec![(*pre).to_string()],
                (*target).to_string(),
                vec![StressAxis::PostestProbe, StressAxis::FactorVarOps],
            )
        })
        .collect();
    stratified_shuffle(rng, &mut cases);
    fill_from_pool_or_comb(cases, quota, |seq| {
        make_case(
            spec,
            suite,
            seed,
            &format!("comb_{seq}"),
            FixtureId::PanelBase,
            vec!["quietly regress y c.x1##i.grp x2".to_string()],
            format!("margins, dydx(x1) at(x2=({}))", (seq % 3) as i32 - 1),
            vec![StressAxis::PostestProbe],
        )
    })
}

fn gen_predict(
    spec: &CommandSpec,
    suite: &str,
    seed: u64,
    quota: usize,
    rng: &mut SeededRng,
) -> Vec<FuzzCase> {
    let templates: &[(&str, &str, &str, &[&str])] = &[
        (
            "ols_xb",
            "quietly regress y x1 x2",
            "predict double p_out, xb",
            &[],
        ),
        (
            "ols_resid",
            "quietly regress y x1 x2",
            "predict double p_out, residuals",
            &[],
        ),
        (
            "ols_stdp",
            "quietly regress y x1 x2",
            "predict double p_out, stdp",
            &[],
        ),
        (
            "ols_hat",
            "quietly regress y x1 x2",
            "predict double p_out, hat",
            &[],
        ),
        (
            "areg_d",
            "quietly areg y x1 x2, absorb(firm)",
            "predict double p_out, d",
            &[],
        ),
        (
            "areg_xbd",
            "quietly areg y x1 x2, absorb(firm)",
            "predict double p_out, xbd",
            &[],
        ),
        (
            "reghdfe_no_resid_err",
            "quietly reghdfe y x1 x2, absorb(firm year)",
            "predict double p_out, d",
            &["reghdfe", "ftools"],
        ),
        (
            "reghdfe_with_resid",
            "quietly reghdfe y x1 x2, absorb(firm year) resid",
            "predict double p_out, xbd",
            &["reghdfe", "ftools"],
        ),
        (
            "logit_pr",
            "quietly logit y_bin x1 x2",
            "predict double p_out, pr",
            &[],
        ),
        (
            "poisson_n",
            "quietly poisson y_pois x1 x2",
            "predict double p_out, n",
            &[],
        ),
    ];
    let mut cases: Vec<FuzzCase> = templates
        .iter()
        .map(|(slug, pre, target, addons)| {
            let mut c = make_case(
                spec,
                suite,
                seed,
                slug,
                FixtureId::PanelBase,
                vec![(*pre).to_string()],
                (*target).to_string(),
                vec![StressAxis::PostestProbe],
            );
            c.oracle.check_dataset = true;
            c.oracle.dataset_vars = vec!["p_out".to_string()];
            for a in *addons {
                c.oracle.required_addons.insert((*a).to_string());
            }
            c
        })
        .collect();
    stratified_shuffle(rng, &mut cases);
    fill_from_pool_or_comb(cases, quota, |seq| {
        let mut c = make_case(
            spec,
            suite,
            seed,
            &format!("comb_{seq}"),
            FixtureId::PanelBase,
            vec!["quietly regress y i.grp x1 x2".to_string()],
            "predict double p_out, xb".to_string(),
            vec![StressAxis::PostestProbe],
        );
        c.oracle.check_dataset = true;
        c.oracle.dataset_vars = vec!["p_out".to_string()];
        c
    })
}

fn gen_testparm(
    spec: &CommandSpec,
    suite: &str,
    seed: u64,
    quota: usize,
    rng: &mut SeededRng,
) -> Vec<FuzzCase> {
    let templates: &[(&str, &str, &str)] = &[
        ("ols_fv", "quietly regress y i.grp x1 x2", "testparm i.grp"),
        (
            "ols_equal",
            "quietly regress y i.grp x1 x2",
            "testparm i.grp, equal",
        ),
        (
            "ols_rob",
            "quietly regress y i.grp x1 x2, vce(robust)",
            "testparm x1 x2",
        ),
        (
            "logit_fv",
            "quietly logit y_bin i.grp x1 x2",
            "testparm i.grp",
        ),
        (
            "invalid_var",
            "quietly regress y x1 x2",
            "testparm nonexistent_var",
        ),
    ];
    let mut cases: Vec<FuzzCase> = templates
        .iter()
        .map(|(slug, pre, target)| {
            make_case(
                spec,
                suite,
                seed,
                slug,
                FixtureId::PanelBase,
                vec![(*pre).to_string()],
                (*target).to_string(),
                vec![StressAxis::PostestProbe, StressAxis::FactorVarOps],
            )
        })
        .collect();
    stratified_shuffle(rng, &mut cases);
    fill_from_pool_or_comb(cases, quota, |seq| {
        make_case(
            spec,
            suite,
            seed,
            &format!("comb_{seq}"),
            FixtureId::PanelBase,
            vec!["quietly regress y i.grp x1 x2, vce(cluster firm)".to_string()],
            "testparm i.grp".to_string(),
            vec![StressAxis::PostestProbe],
        )
    })
}

fn gen_suest(
    spec: &CommandSpec,
    suite: &str,
    seed: u64,
    quota: usize,
    rng: &mut SeededRng,
) -> Vec<FuzzCase> {
    let mut cases = vec![
        make_case(
            spec,
            suite,
            seed,
            "ols_two_models",
            FixtureId::PanelBase,
            vec![
                "quietly regress y x1 x2 if grp <= 3".to_string(),
                "estimates store __fz_m1".to_string(),
                "quietly regress y x1 x2 if grp >= 3".to_string(),
                "estimates store __fz_m2".to_string(),
            ],
            "suest __fz_m1 __fz_m2".to_string(),
            vec![StressAxis::PostestProbe],
        ),
        make_case(
            spec,
            suite,
            seed,
            "ols_cluster",
            FixtureId::PanelBase,
            vec![
                "quietly regress y x1 x2".to_string(),
                "estimates store __fz_m1".to_string(),
                "quietly regress y x1 i.grp".to_string(),
                "estimates store __fz_m2".to_string(),
            ],
            "suest __fz_m1 __fz_m2, vce(cluster firm)".to_string(),
            vec![StressAxis::WeightsXVce, StressAxis::PostestProbe],
        ),
        make_case(
            spec,
            suite,
            seed,
            "missing_cluster_id",
            FixtureId::PanelBase,
            vec![
                "replace firm = .a in 1/4".to_string(),
                "quietly regress y x1 x2".to_string(),
                "estimates store __fz_m1".to_string(),
            ],
            "suest __fz_m1, vce(cluster firm)".to_string(),
            vec![StressAxis::ExtendedMissings, StressAxis::PostestProbe],
        ),
        make_case(
            spec,
            suite,
            seed,
            "logit_two_models",
            FixtureId::PanelBase,
            vec![
                "quietly logit y_bin x1".to_string(),
                "estimates store __fz_m1".to_string(),
                "quietly logit y_bin x1 x2".to_string(),
                "estimates store __fz_m2".to_string(),
            ],
            "suest __fz_m1 __fz_m2".to_string(),
            vec![StressAxis::PostestProbe],
        ),
        make_case(
            spec,
            suite,
            seed,
            "invalid_est_name",
            FixtureId::PanelBase,
            Vec::new(),
            "suest __fz_missing_est".to_string(),
            vec![StressAxis::InvalidOptionReject],
        ),
    ];
    stratified_shuffle(rng, &mut cases);
    fill_from_pool_or_comb(cases, quota, |seq| {
        make_case(
            spec,
            suite,
            seed,
            &format!("comb_{seq}"),
            FixtureId::PanelBase,
            vec![
                "quietly regress y x1".to_string(),
                "estimates store __fz_m1".to_string(),
                "quietly regress y x2".to_string(),
                "estimates store __fz_m2".to_string(),
            ],
            "suest __fz_m1 __fz_m2, vce(cluster sector)".to_string(),
            vec![StressAxis::PostestProbe],
        )
    })
}

// =============================================================================
// Suite 3: Survival (`stset`, `stcox`)
// =============================================================================

fn gen_stset(
    spec: &CommandSpec,
    suite: &str,
    seed: u64,
    quota: usize,
    rng: &mut SeededRng,
) -> Vec<FuzzCase> {
    let mut cases = Vec::new();
    let templates: &[(&str, Vec<&str>, &str, Vec<StressAxis>)] = &[
        (
            "basic",
            vec![],
            "stset t, failure(died)",
            vec![StressAxis::Baseline],
        ),
        (
            "id_multirec",
            vec![],
            "stset t, id(patient) f(died)",
            vec![StressAxis::OptionAbbrev, StressAxis::Ties],
        ),
        (
            "enter_exit_origin",
            vec![],
            "stset t, id(patient) f(died) en(time t_ent) ex(time 6) o(time t_orig) sc(2)",
            vec![StressAxis::OptionAbbrev],
        ),
        (
            "time0",
            vec![],
            "stset t, time0(t0) failure(died)",
            vec![StressAxis::Baseline],
        ),
        (
            "fw",
            vec![],
            "stset t [fw=fw], failure(died)",
            vec![StressAxis::WeightsXVce],
        ),
        (
            "pw",
            vec![],
            "stset t [pw=pw], id(patient) failure(died)",
            vec![StressAxis::WeightsXVce],
        ),
        (
            "iw",
            vec![],
            "stset t [iw=iw], failure(died)",
            vec![StressAxis::WeightsXVce],
        ),
        (
            "aw_reject",
            vec![],
            "stset t [aw=pw], failure(died)",
            vec![StressAxis::WeightsXVce, StressAxis::InvalidOptionReject],
        ),
        (
            "missing_ids",
            vec!["replace patient = .a in 1/2", "replace t = .b in 5"],
            "stset t, id(patient) failure(died)",
            vec![StressAxis::ExtendedMissings],
        ),
        (
            "clear",
            vec!["quietly stset t, failure(died)"],
            "stset, clear",
            vec![StressAxis::Baseline],
        ),
    ];
    for (slug, setup, target, axes) in templates {
        let mut c = make_case(
            spec,
            suite,
            seed,
            slug,
            FixtureId::SurvivalBase,
            setup.iter().map(|s| (*s).to_string()).collect(),
            (*target).to_string(),
            axes.clone(),
        );
        c.oracle.check_dataset = true;
        c.oracle.dataset_vars = vec![
            "_st".to_string(),
            "_d".to_string(),
            "_t".to_string(),
            "_t0".to_string(),
        ];
        cases.push(c);
    }
    stratified_shuffle(rng, &mut cases);
    fill_from_pool_or_comb(cases, quota, |seq| {
        let mut c = make_case(
            spec,
            suite,
            seed,
            &format!("comb_{seq}"),
            FixtureId::SurvivalBase,
            Vec::new(),
            format!(
                "stset t, id(patient) {} {}",
                opt_with_arg(rng, spec, "failure", "died"),
                opt_with_arg(rng, spec, "exit", &format!("time {}", 4 + (seq % 4)))
            ),
            vec![StressAxis::OptionAbbrev],
        );
        c.oracle.check_dataset = true;
        c.oracle.dataset_vars = vec![
            "_st".to_string(),
            "_d".to_string(),
            "_t".to_string(),
            "_t0".to_string(),
        ];
        c
    })
}

fn gen_stcox(
    spec: &CommandSpec,
    suite: &str,
    seed: u64,
    quota: usize,
    rng: &mut SeededRng,
) -> Vec<FuzzCase> {
    let mut cases = Vec::new();
    let templates: &[(&str, Vec<&str>, &str, Vec<StressAxis>)] = &[
        (
            "breslow_ties",
            vec!["quietly stset t, id(patient) failure(died)"],
            "stcox x1 x2, bre",
            vec![StressAxis::Ties, StressAxis::OptionAbbrev],
        ),
        (
            "efron_ties",
            vec!["quietly stset t, id(patient) failure(died)"],
            "stcox x1 x2, efr",
            vec![StressAxis::Ties, StressAxis::OptionAbbrev],
        ),
        (
            "strata_1way",
            vec!["quietly stset t, id(patient) failure(died)"],
            "stcox x1 x2, strata(s1) efron",
            vec![StressAxis::Ties],
        ),
        (
            "strata_2way",
            vec!["quietly stset t, id(patient) failure(died)"],
            "stcox x1 x2, strata(s1 s2) breslow",
            vec![StressAxis::Ties],
        ),
        (
            "offset_nohr",
            vec!["quietly stset t, id(patient) failure(died)"],
            "stcox x1 x2, off(off_v) nohr",
            vec![StressAxis::OptionAbbrev],
        ),
        (
            "vce_robust",
            vec!["quietly stset t, id(patient) failure(died)"],
            "stcox x1 x2, vce(robust)",
            vec![StressAxis::WeightsXVce],
        ),
        (
            "vce_cluster",
            vec!["quietly stset t, id(patient) failure(died)"],
            "stcox x1 x2, vce(cluster cl)",
            vec![StressAxis::WeightsXVce],
        ),
        (
            "pw_stset",
            vec!["quietly stset t [pw=pw], id(patient) failure(died)"],
            "stcox x1 x2",
            vec![StressAxis::WeightsXVce],
        ),
        (
            "fw_stset",
            vec!["quietly stset t [fw=fw], failure(died)"],
            "stcox x1 x2",
            vec![StressAxis::WeightsXVce],
        ),
        (
            "fv_ops",
            vec!["quietly stset t, id(patient) failure(died)"],
            "stcox x1 ib2.grp o.x2",
            vec![StressAxis::FactorVarOps],
        ),
        (
            "rescale_1em8",
            vec![
                "replace x1 = x1 * 1e-8",
                "replace x2 = x2 * 1e-8",
                "quietly stset t, id(patient) failure(died)",
            ],
            "stcox x1 x2, efron",
            vec![StressAxis::Rescale1eMinus8],
        ),
        (
            "small_n_8",
            vec!["keep in 1/8", "quietly stset t, failure(died)"],
            "stcox x1",
            vec![StressAxis::SmallN],
        ),
        (
            "invalid_opt",
            vec!["quietly stset t, failure(died)"],
            "stcox x1, __bogus_opt",
            vec![StressAxis::InvalidOptionReject],
        ),
    ];
    for (slug, setup, target, axes) in templates {
        cases.push(make_case(
            spec,
            suite,
            seed,
            slug,
            FixtureId::SurvivalBase,
            setup.iter().map(|s| (*s).to_string()).collect(),
            (*target).to_string(),
            axes.clone(),
        ));
    }
    stratified_shuffle(rng, &mut cases);
    fill_from_pool_or_comb(cases, quota, |seq| {
        let ties = if rng.gen_bool() {
            opt_token(rng, spec, "breslow")
        } else {
            opt_token(rng, spec, "efron")
        };
        let vce = match rng.gen_range(3) {
            0 => String::new(),
            1 => " vce(robust)".to_string(),
            _ => " vce(cluster cl)".to_string(),
        };
        make_case(
            spec,
            suite,
            seed,
            &format!("comb_{seq}"),
            FixtureId::SurvivalBase,
            vec!["quietly stset t, id(patient) failure(died)".to_string()],
            format!("stcox x1 x2, {ties}{vce}"),
            vec![StressAxis::Ties, StressAxis::OptionAbbrev],
        )
    })
}

// =============================================================================
// Suite 4: MLE (`logit`, `probit`, `poisson`, `ppmlhdfe`, `mlogit`, `ivregress`, `newey`)
// =============================================================================

fn gen_binary_mle(
    spec: &CommandSpec,
    suite: &str,
    seed: u64,
    quota: usize,
    rng: &mut SeededRng,
) -> Vec<FuzzCase> {
    let cmd = &spec.command;
    let mut cases = Vec::new();
    for w in ["", "fw", "pw", "iw"] {
        for &(vn, vo) in &[
            ("oim", ""),
            ("rob", "vce(robust)"),
            ("cl", "vce(cluster firm)"),
        ] {
            let wp = if w.is_empty() {
                String::new()
            } else {
                format!(" {}", weight_clause(w))
            };
            let op = if vo.is_empty() {
                String::new()
            } else {
                format!(", {vo}")
            };
            cases.push(make_case(
                spec,
                suite,
                seed,
                &format!("wxv_{}_{vn}", if w.is_empty() { "none" } else { w }),
                FixtureId::PanelBase,
                Vec::new(),
                format!("{cmd} y_bin x1 x2{wp}{op}"),
                vec![StressAxis::WeightsXVce],
            ));
        }
    }
    // Disallowed aweight rejection (`rc=101`).
    if let Some((_, aw)) = pick_disallowed_weight(rng, spec) {
        cases.push(make_case(
            spec,
            suite,
            seed,
            "reject_disallowed_weight",
            FixtureId::PanelBase,
            Vec::new(),
            format!("{cmd} y_bin x1 x2 {aw}"),
            vec![StressAxis::WeightsXVce, StressAxis::InvalidOptionReject],
        ));
    }
    cases.push(make_case(
        spec,
        suite,
        seed,
        "offset_nocons",
        FixtureId::PanelBase,
        Vec::new(),
        format!(
            "{cmd} y_bin x1 x2, {} {}",
            opt_with_arg(rng, spec, "offset", "off_v"),
            opt_token(rng, spec, "noconstant")
        ),
        vec![StressAxis::OptionAbbrev],
    ));
    cases.push(make_case(
        spec,
        suite,
        seed,
        "separation",
        FixtureId::PanelBase,
        vec![
            "gen byte sep_x = (_n <= 4)".to_string(),
            "replace y_bin = 1 if sep_x == 1".to_string(),
        ],
        format!("{cmd} y_bin x1 x2 sep_x"),
        vec![StressAxis::Separation],
    ));
    cases.push(make_case(
        spec,
        suite,
        seed,
        "rescale_1em8",
        FixtureId::PanelBase,
        vec![
            "replace x1 = x1 * 1e-8".to_string(),
            "replace x2 = x2 * 1e-8".to_string(),
        ],
        format!("{cmd} y_bin x1 x2, vce(robust)"),
        vec![StressAxis::Rescale1eMinus8],
    ));
    cases.push(make_case(
        spec,
        suite,
        seed,
        "fv_ops",
        FixtureId::PanelBase,
        Vec::new(),
        format!("{cmd} y_bin x1 ib2.grp o.x2"),
        vec![StressAxis::FactorVarOps],
    ));
    cases.push(make_case(
        spec,
        suite,
        seed,
        "small_n_8",
        FixtureId::PanelBase,
        vec!["keep in 1/8".to_string()],
        format!("{cmd} y_bin x1"),
        vec![StressAxis::SmallN],
    ));
    cases.push(make_case(
        spec,
        suite,
        seed,
        "invalid_opt",
        FixtureId::PanelBase,
        Vec::new(),
        format!("{cmd} y_bin x1, __bogus_opt"),
        vec![StressAxis::InvalidOptionReject],
    ));
    stratified_shuffle(rng, &mut cases);
    fill_from_pool_or_comb(cases, quota, |seq| {
        make_case(
            spec,
            suite,
            seed,
            &format!("comb_{seq}"),
            FixtureId::PanelBase,
            Vec::new(),
            format!("{cmd} y_bin x1 x2 if grp != {}, vce(robust)", (seq % 5) + 1),
            vec![StressAxis::IfInAbsentLevels],
        )
    })
}

fn gen_poisson(
    spec: &CommandSpec,
    suite: &str,
    seed: u64,
    quota: usize,
    rng: &mut SeededRng,
) -> Vec<FuzzCase> {
    let mut cases = Vec::new();
    for w in ["", "fw", "pw", "iw"] {
        for &(vn, vo) in &[
            ("oim", ""),
            ("rob", "vce(robust)"),
            ("cl", "vce(cluster firm)"),
        ] {
            let wp = if w.is_empty() {
                String::new()
            } else {
                format!(" {}", weight_clause(w))
            };
            let op = if vo.is_empty() {
                String::new()
            } else {
                format!(", {vo}")
            };
            cases.push(make_case(
                spec,
                suite,
                seed,
                &format!("wxv_{}_{vn}", if w.is_empty() { "none" } else { w }),
                FixtureId::PanelBase,
                Vec::new(),
                format!("poisson y_pois x1 x2{wp}{op}"),
                vec![StressAxis::WeightsXVce],
            ));
        }
    }
    cases.push(make_case(
        spec,
        suite,
        seed,
        "exposure_abbrev",
        FixtureId::PanelBase,
        Vec::new(),
        format!(
            "poisson y_pois x1 x2, {}",
            opt_with_arg(rng, spec, "exposure", "expo")
        ),
        vec![StressAxis::OptionAbbrev],
    ));
    cases.push(make_case(
        spec,
        suite,
        seed,
        "offset_nocons",
        FixtureId::PanelBase,
        Vec::new(),
        format!(
            "poisson y_pois x1 x2, {} {}",
            opt_with_arg(rng, spec, "offset", "off_v"),
            opt_token(rng, spec, "noconstant")
        ),
        vec![StressAxis::OptionAbbrev],
    ));
    cases.push(make_case(
        spec,
        suite,
        seed,
        "rescale_1em8",
        FixtureId::PanelBase,
        vec![
            "replace x1 = x1 * 1e-8".to_string(),
            "replace x2 = x2 * 1e-8".to_string(),
        ],
        "poisson y_pois x1 x2, vce(robust)".to_string(),
        vec![StressAxis::Rescale1eMinus8],
    ));
    cases.push(make_case(
        spec,
        suite,
        seed,
        "fv_ops",
        FixtureId::PanelBase,
        Vec::new(),
        "poisson y_pois x1 i.grp o.x2".to_string(),
        vec![StressAxis::FactorVarOps],
    ));
    cases.push(make_case(
        spec,
        suite,
        seed,
        "invalid_opt",
        FixtureId::PanelBase,
        Vec::new(),
        "poisson y_pois x1, __bogus_opt".to_string(),
        vec![StressAxis::InvalidOptionReject],
    ));
    stratified_shuffle(rng, &mut cases);
    fill_from_pool_or_comb(cases, quota, |seq| {
        make_case(
            spec,
            suite,
            seed,
            &format!("comb_{seq}"),
            FixtureId::PanelBase,
            Vec::new(),
            format!(
                "poisson y_pois x1 x2 if grp != {}, vce(robust)",
                (seq % 5) + 1
            ),
            vec![StressAxis::IfInAbsentLevels],
        )
    })
}

fn gen_ppmlhdfe(
    spec: &CommandSpec,
    suite: &str,
    seed: u64,
    quota: usize,
    rng: &mut SeededRng,
) -> Vec<FuzzCase> {
    let mut cases = Vec::new();
    for w in ["", "fw", "pw"] {
        for &(slug, opts, fix) in &[
            ("fe1", "absorb(firm)", FixtureId::PanelBase),
            ("fe2_rob", "a(firm year) vce(robust)", FixtureId::PanelBase),
            (
                "fe2_cl1",
                "a(firm year) vce(cluster firm)",
                FixtureId::PanelBase,
            ),
            (
                "fe2_cl2",
                "a(firm year) vce(cluster firm year)",
                FixtureId::PanelTwoWay,
            ),
            (
                "fe2_cl2rev",
                "a(firm year) vce(cluster year firm)",
                FixtureId::PanelTwoWay,
            ),
            ("noabs", "", FixtureId::PanelBase),
        ] {
            let wp = if w.is_empty() {
                String::new()
            } else {
                format!(" {}", weight_clause(w))
            };
            let op = if opts.is_empty() {
                String::new()
            } else {
                format!(", {opts}")
            };
            let mut axes = vec![StressAxis::WeightsXVce, StressAxis::OptionAbbrev];
            if slug.contains("cl2") {
                axes.push(StressAxis::TwoWayClusterOrder);
            }
            cases.push(make_case(
                spec,
                suite,
                seed,
                &format!("wxv_{}_{slug}", if w.is_empty() { "none" } else { w }),
                fix,
                Vec::new(),
                format!("ppmlhdfe y_pois x1 x2{wp}{op}"),
                axes,
            ));
        }
    }
    // Disallowed aweight (`rc=101`).
    cases.push(make_case(
        spec,
        suite,
        seed,
        "reject_aw_rc101",
        FixtureId::PanelBase,
        Vec::new(),
        "ppmlhdfe y_pois x1 x2 [aw=aw], absorb(firm)".to_string(),
        vec![StressAxis::WeightsXVce, StressAxis::InvalidOptionReject],
    ));
    // ReLU separation.
    cases.push(make_case(
        spec,
        suite,
        seed,
        "relu_separation",
        FixtureId::PanelBase,
        vec![
            "gen byte sep_x = (_n == 1 | _n == 2)".to_string(),
            "replace y_pois = 0 if sep_x == 1".to_string(),
        ],
        "ppmlhdfe y_pois x1 x2 sep_x, absorb(firm year)".to_string(),
        vec![StressAxis::Separation],
    ));
    cases.push(make_case(
        spec,
        suite,
        seed,
        "rescale_1em8",
        FixtureId::PanelBase,
        vec![
            "replace x1 = x1 * 1e-8".to_string(),
            "replace x2 = x2 * 1e-8".to_string(),
        ],
        "ppmlhdfe y_pois x1 x2, a(firm year) vce(robust)".to_string(),
        vec![StressAxis::Rescale1eMinus8],
    ));
    cases.push(make_case(
        spec,
        suite,
        seed,
        "d_option_fv",
        FixtureId::PanelBase,
        Vec::new(),
        "ppmlhdfe y_pois x1 x2 i.sector, absorb(firm year) d(fe_sum)".to_string(),
        vec![StressAxis::FactorVarOps],
    ));
    stratified_shuffle(rng, &mut cases);
    fill_from_pool_or_comb(cases, quota, |seq| {
        make_case(
            spec,
            suite,
            seed,
            &format!("comb_{seq}"),
            FixtureId::PanelBase,
            Vec::new(),
            format!(
                "ppmlhdfe y_pois x1 x2, {} vce(robust)",
                opt_with_arg(rng, spec, "absorb", "firm year")
            ),
            vec![StressAxis::OptionAbbrev],
        )
    })
}

fn gen_mlogit(
    spec: &CommandSpec,
    suite: &str,
    seed: u64,
    quota: usize,
    rng: &mut SeededRng,
) -> Vec<FuzzCase> {
    let mut cases = Vec::new();
    for base in [1, 2, 3] {
        let b_opt = opt_with_arg(rng, spec, "baseoutcome", &base.to_string());
        cases.push(make_case(
            spec,
            suite,
            seed,
            &format!("base_{base}"),
            FixtureId::PanelBase,
            Vec::new(),
            format!("mlogit y_cat x1 x2, {b_opt}"),
            vec![StressAxis::OptionAbbrev],
        ));
    }
    for w in ["fw", "pw", "iw"] {
        cases.push(make_case(
            spec,
            suite,
            seed,
            &format!("w_{w}"),
            FixtureId::PanelBase,
            Vec::new(),
            format!("mlogit y_cat x1 x2 {}", weight_clause(w)),
            vec![StressAxis::WeightsXVce],
        ));
    }
    cases.push(make_case(
        spec,
        suite,
        seed,
        "vce_cluster_nocons",
        FixtureId::PanelBase,
        Vec::new(),
        format!(
            "mlogit y_cat x1 x2, vce(cluster firm) {}",
            opt_token(rng, spec, "noconstant")
        ),
        vec![StressAxis::WeightsXVce, StressAxis::OptionAbbrev],
    ));
    cases.push(make_case(
        spec,
        suite,
        seed,
        "rescale_1em8",
        FixtureId::PanelBase,
        vec![
            "replace x1 = x1 * 1e-8".to_string(),
            "replace x2 = x2 * 1e-8".to_string(),
        ],
        "mlogit y_cat x1 x2, vce(robust)".to_string(),
        vec![StressAxis::Rescale1eMinus8],
    ));
    cases.push(make_case(
        spec,
        suite,
        seed,
        "fv_if_absent",
        FixtureId::PanelBase,
        Vec::new(),
        "mlogit y_cat x1 i.grp if grp != 5".to_string(),
        vec![StressAxis::FactorVarOps, StressAxis::IfInAbsentLevels],
    ));
    cases.push(make_case(
        spec,
        suite,
        seed,
        "invalid_opt",
        FixtureId::PanelBase,
        Vec::new(),
        "mlogit y_cat x1, __bogus_opt".to_string(),
        vec![StressAxis::InvalidOptionReject],
    ));
    stratified_shuffle(rng, &mut cases);
    fill_from_pool_or_comb(cases, quota, |seq| {
        make_case(
            spec,
            suite,
            seed,
            &format!("comb_{seq}"),
            FixtureId::PanelBase,
            Vec::new(),
            format!(
                "mlogit y_cat x1 x2, {} vce(robust)",
                opt_with_arg(rng, spec, "baseoutcome", &((seq % 3) + 1).to_string())
            ),
            vec![StressAxis::OptionAbbrev],
        )
    })
}

fn gen_ivregress(
    spec: &CommandSpec,
    suite: &str,
    seed: u64,
    quota: usize,
    rng: &mut SeededRng,
) -> Vec<FuzzCase> {
    let mut cases = Vec::new();
    for est in ["2sls", "liml", "gmm"] {
        for &(vn, vo) in &[
            ("unadj", ""),
            ("rob", "vce(robust)"),
            ("cl", "vce(cluster firm)"),
            ("small", "small"),
        ] {
            let op = if vo.is_empty() {
                String::new()
            } else {
                format!(", {vo}")
            };
            cases.push(make_case(
                spec,
                suite,
                seed,
                &format!("{est}_{vn}"),
                FixtureId::PanelBase,
                Vec::new(),
                format!("ivregress {est} y x1 (x_endog = z1 z2){op}"),
                vec![StressAxis::WeightsXVce],
            ));
        }
    }
    for w in ["fw", "aw", "pw", "iw"] {
        cases.push(make_case(
            spec,
            suite,
            seed,
            &format!("2sls_{w}"),
            FixtureId::PanelBase,
            Vec::new(),
            format!("ivregress 2sls y x1 (x_endog = z1 z2) {}", weight_clause(w)),
            vec![StressAxis::WeightsXVce],
        ));
    }
    cases.push(make_case(
        spec,
        suite,
        seed,
        "rescale_1em8",
        FixtureId::PanelBase,
        vec![
            "replace y = y * 1e-8".to_string(),
            "replace x1 = x1 * 1e-8".to_string(),
            "replace x_endog = x_endog * 1e-8".to_string(),
            "replace z1 = z1 * 1e-8".to_string(),
            "replace z2 = z2 * 1e-8".to_string(),
        ],
        "ivregress 2sls y x1 (x_endog = z1 z2), vce(robust)".to_string(),
        vec![StressAxis::Rescale1eMinus8],
    ));
    cases.push(make_case(
        spec,
        suite,
        seed,
        "fv_nocons",
        FixtureId::PanelBase,
        Vec::new(),
        format!(
            "ivregress 2sls y x1 ib2.grp (x_endog = z1 z2), {}",
            opt_token(rng, spec, "noconstant")
        ),
        vec![StressAxis::FactorVarOps, StressAxis::OptionAbbrev],
    ));
    stratified_shuffle(rng, &mut cases);
    fill_from_pool_or_comb(cases, quota, |seq| {
        let est = *rng.choose(&["2sls", "liml", "gmm"]).unwrap_or(&"2sls");
        make_case(
            spec,
            suite,
            seed,
            &format!("comb_{seq}"),
            FixtureId::PanelBase,
            Vec::new(),
            format!("ivregress {est} y x1 (x_endog = z1 z2), small"),
            vec![StressAxis::WeightsXVce],
        )
    })
}

fn gen_newey(
    spec: &CommandSpec,
    suite: &str,
    seed: u64,
    quota: usize,
    rng: &mut SeededRng,
) -> Vec<FuzzCase> {
    let mut cases = Vec::new();
    for lag in [0, 1, 2, 3] {
        cases.push(make_case(
            spec,
            suite,
            seed,
            &format!("ts_lag{lag}"),
            FixtureId::TimeSeriesBase,
            vec!["quietly tsset t".to_string()],
            format!("newey y x1 x2, lag({lag})"),
            vec![StressAxis::Baseline],
        ));
    }
    cases.push(make_case(
        spec,
        suite,
        seed,
        "panel_lag2_aw",
        FixtureId::TimeSeriesBase,
        vec!["quietly xtset panel pt".to_string()],
        "newey y x1 x2 [aw=aw], lag(2) force".to_string(),
        vec![StressAxis::WeightsXVce],
    ));
    cases.push(make_case(
        spec,
        suite,
        seed,
        "gaps_force",
        FixtureId::TimeSeriesBase,
        vec!["drop in 10/11".to_string(), "quietly tsset t".to_string()],
        format!(
            "newey y x1 x2, lag(2) force {}",
            opt_token(rng, spec, "noconstant")
        ),
        vec![StressAxis::OptionAbbrev],
    ));
    cases.push(make_case(
        spec,
        suite,
        seed,
        "rescale_1em8",
        FixtureId::TimeSeriesBase,
        vec![
            "replace y = y * 1e-8".to_string(),
            "replace x1 = x1 * 1e-8".to_string(),
            "quietly tsset t".to_string(),
        ],
        "newey y x1 x2, lag(2)".to_string(),
        vec![StressAxis::Rescale1eMinus8],
    ));
    cases.push(make_case(
        spec,
        suite,
        seed,
        "invalid_lag",
        FixtureId::TimeSeriesBase,
        vec!["quietly tsset t".to_string()],
        "newey y x1 x2, lag(-1)".to_string(),
        vec![StressAxis::InvalidOptionReject],
    ));
    stratified_shuffle(rng, &mut cases);
    fill_from_pool_or_comb(cases, quota, |seq| {
        make_case(
            spec,
            suite,
            seed,
            &format!("comb_{seq}"),
            FixtureId::TimeSeriesBase,
            vec!["quietly tsset t".to_string()],
            format!("newey y x1 x2, lag({})", seq % 4),
            vec![StressAxis::Baseline],
        )
    })
}

// =============================================================================
// Suite 5: Data (`merge`, `reshape`, `import_delimited`, `collapse`, `use`, `egen`, `by`)
// =============================================================================

fn gen_merge(
    spec: &CommandSpec,
    suite: &str,
    seed: u64,
    quota: usize,
    rng: &mut SeededRng,
) -> Vec<FuzzCase> {
    let mut cases = Vec::new();
    let using_1to1 = vec![
        "preserve".to_string(),
        "clear".to_string(),
        "set obs 24".to_string(),
        "gen int id = _n * 2 - 1".to_string(),
        "gen double u_val = _n * 1.5".to_string(),
        "replace u_val = .a in 2".to_string(),
        "replace u_val = .z in 5".to_string(),
        "gen str16 u_txt = cond(mod(_n, 2) == 0, \"café\", \"東京\")".to_string(),
        "gen double x1 = 999.0".to_string(),
        "quietly save \"__fz_m_u1.dta\", replace".to_string(),
        "restore".to_string(),
    ];
    let using_mto1 = vec![
        "preserve".to_string(),
        "clear".to_string(),
        "set obs 4".to_string(),
        "gen byte grp = _n".to_string(),
        "gen double g_val = _n * 10.25".to_string(),
        "replace g_val = .b in 3".to_string(),
        "gen str12 g_lbl = cond(_n == 1, \"naïve\", \"Ωmega\")".to_string(),
        "quietly save \"__fz_m_ug.dta\", replace".to_string(),
        "restore".to_string(),
        "sort grp id".to_string(),
    ];

    let specs: &[(&str, &Vec<String>, &str, Vec<StressAxis>)] = &[
        (
            "1to1_default",
            &using_1to1,
            "merge 1:1 id using \"__fz_m_u1.dta\"",
            vec![StressAxis::ExtendedMissings, StressAxis::UnicodeStrings],
        ),
        (
            "1to1_update_replace",
            &using_1to1,
            "mer 1:1 id using \"__fz_m_u1.dta\", update replace nogen",
            vec![StressAxis::OptionAbbrev, StressAxis::ExtendedMissings],
        ),
        (
            "1to1_keepus_keep",
            &using_1to1,
            "merge 1:1 id using \"__fz_m_u1.dta\", keepus(u_val u_txt) keep(match master) gen(m_flag)",
            vec![StressAxis::OptionAbbrev, StressAxis::UnicodeStrings],
        ),
        (
            "mto1_grp",
            &using_mto1,
            "merge m:1 grp using \"__fz_m_ug.dta\", sorted assert(match)",
            vec![StressAxis::UnicodeStrings, StressAxis::ExtendedMissings],
        ),
        (
            "assert_fail_rc9",
            &using_1to1,
            "merge 1:1 id using \"__fz_m_u1.dta\", assert(match)",
            vec![StressAxis::InvalidOptionReject],
        ),
    ];
    for (slug, setup, target, axes) in specs {
        let mut c = make_case(
            spec,
            suite,
            seed,
            slug,
            FixtureId::DataBase,
            (*setup).clone(),
            (*target).to_string(),
            axes.clone(),
        );
        c.oracle.check_dataset = true;
        cases.push(c);
    }

    // 1:m merge (pre-sorted by grp id so tie order is deterministic in Stata and Rustata).
    let mut c_1m = make_case(
        spec,
        suite,
        seed,
        "1tom_grp",
        FixtureId::DataBase,
        vec![
            "sort grp id".to_string(),
            "quietly save \"__fz_m_child.dta\", replace".to_string(),
            "clear".to_string(),
            "set obs 4".to_string(),
            "gen byte grp = _n".to_string(),
            "gen double parent_v = _n * 5.0".to_string(),
        ],
        "merge 1:m grp using \"__fz_m_child.dta\", sorted nogen".to_string(),
        vec![StressAxis::ExtendedMissings],
    );
    c_1m.oracle.check_dataset = true;
    cases.push(c_1m);

    stratified_shuffle(rng, &mut cases);
    fill_from_pool_or_comb(cases, quota, |seq| {
        let mut c = make_case(
            spec,
            suite,
            seed,
            &format!("comb_{seq}"),
            FixtureId::DataBase,
            using_mto1.clone(),
            format!(
                "{} m:1 grp using \"__fz_m_ug.dta\", {}",
                cmd_token(rng, spec),
                opt_token(rng, spec, "nogenerate")
            ),
            vec![StressAxis::OptionAbbrev],
        );
        c.oracle.check_dataset = true;
        c
    })
}

fn gen_reshape(
    spec: &CommandSpec,
    suite: &str,
    seed: u64,
    quota: usize,
    rng: &mut SeededRng,
) -> Vec<FuzzCase> {
    let mut cases = Vec::new();
    let long_setup = vec![
        "set obs 12".to_string(),
        "gen int id = ceil(_n / 3)".to_string(),
        "gen byte yr = mod(_n - 1, 3) + 1".to_string(),
        "gen double val = id * 10 + yr * 0.5".to_string(),
        "replace val = .a in 2".to_string(),
        "replace val = .z in 8".to_string(),
        "gen str12 lbl = cond(yr == 1, \"café\", cond(yr == 2, \"東京\", \"Ωmega\"))".to_string(),
    ];
    let mut c_wide = make_case(
        spec,
        suite,
        seed,
        "wide_num_j",
        FixtureId::Empty,
        long_setup.clone(),
        "reshape wide val lbl, i(id) j(yr)".to_string(),
        vec![StressAxis::ExtendedMissings, StressAxis::UnicodeStrings],
    );
    c_wide.oracle.check_dataset = true;
    cases.push(c_wide);

    let mut c_wide_str = make_case(
        spec,
        suite,
        seed,
        "wide_str_j",
        FixtureId::Empty,
        vec![
            "set obs 8".to_string(),
            "gen int id = ceil(_n / 2)".to_string(),
            "gen str4 tag = cond(mod(_n, 2) == 1, \"a\", \"b\")".to_string(),
            "gen double v = _n * 2.5".to_string(),
            "replace v = .b in 3".to_string(),
        ],
        "reshape wide v, i(id) j(tag) string".to_string(),
        vec![StressAxis::ExtendedMissings],
    );
    c_wide_str.oracle.check_dataset = true;
    cases.push(c_wide_str);

    let mut c_long = make_case(
        spec,
        suite,
        seed,
        "long_num_j",
        FixtureId::Empty,
        vec![
            "set obs 5".to_string(),
            "gen int id = _n".to_string(),
            "gen double y1 = _n * 1.0".to_string(),
            "gen double y2 = _n * 2.0".to_string(),
            "replace y2 = .a in 2".to_string(),
            "gen str10 s1 = \"café\"".to_string(),
            "gen str10 s2 = \"naïve\"".to_string(),
        ],
        "reshape long y s, i(id) j(period)".to_string(),
        vec![StressAxis::ExtendedMissings, StressAxis::UnicodeStrings],
    );
    c_long.oracle.check_dataset = true;
    cases.push(c_long);

    let mut c_small = make_case(
        spec,
        suite,
        seed,
        "small_n_2",
        FixtureId::Empty,
        vec![
            "set obs 2".to_string(),
            "gen int id = 1".to_string(),
            "gen byte j = _n".to_string(),
            "gen double v = _n * 3.0".to_string(),
        ],
        "reshape wide v, i(id) j(j)".to_string(),
        vec![StressAxis::SmallN],
    );
    c_small.oracle.check_dataset = true;
    cases.push(c_small);

    cases.push(make_case(
        spec,
        suite,
        seed,
        "invalid_dup_ij",
        FixtureId::Empty,
        vec![
            "set obs 4".to_string(),
            "gen int id = 1".to_string(),
            "gen byte j = 1".to_string(),
            "gen double v = _n".to_string(),
        ],
        "reshape wide v, i(id) j(j)".to_string(),
        vec![StressAxis::InvalidOptionReject],
    ));

    stratified_shuffle(rng, &mut cases);
    fill_from_pool_or_comb(cases, quota, |seq| {
        let mut c = make_case(
            spec,
            suite,
            seed,
            &format!("comb_{seq}"),
            FixtureId::Empty,
            long_setup.clone(),
            "reshape wide val, i(id) j(yr)".to_string(),
            vec![StressAxis::ExtendedMissings],
        );
        c.oracle.check_dataset = true;
        c
    })
}

fn gen_import_delimited(
    spec: &CommandSpec,
    suite: &str,
    seed: u64,
    quota: usize,
    rng: &mut SeededRng,
) -> Vec<FuzzCase> {
    let templates: &[(&str, &str, Vec<StressAxis>)] = &[
        (
            "comma_utf8",
            "import delimited using \"__fz_in_comma.csv\", clear varnames(1) encoding(utf8)",
            vec![StressAxis::UnicodeStrings],
        ),
        (
            "abbrev_delim",
            "import delim using \"__fz_in_semi.csv\", clear delim(\";\") varnames(1)",
            vec![StressAxis::OptionAbbrev],
        ),
        (
            "tab_nonames",
            "import delimited using \"__fz_in_tab.tsv\", clear varnames(nonames)",
            vec![StressAxis::Baseline],
        ),
        (
            "rowrange_colrange",
            "import delimited using \"__fz_in_comma.csv\", clear rowrange(2:5) colrange(1:3) varnames(1)",
            vec![StressAxis::Baseline],
        ),
        (
            "stringcols",
            "import delimited using \"__fz_in_comma.csv\", clear stringcols(2) varnames(1)",
            vec![StressAxis::Baseline],
        ),
        (
            "case_upper",
            "import delimited using \"__fz_in_comma.csv\", clear case(upper) varnames(1)",
            vec![StressAxis::OptionAbbrev],
        ),
        (
            "missing_file_err",
            "import delimited using \"__fz_does_not_exist.csv\", clear",
            vec![StressAxis::InvalidOptionReject],
        ),
    ];
    let mut cases: Vec<FuzzCase> = templates
        .iter()
        .map(|(slug, target, axes)| {
            let mut c = make_case(
                spec,
                suite,
                seed,
                slug,
                FixtureId::Empty,
                Vec::new(),
                (*target).to_string(),
                axes.clone(),
            );
            c.oracle.check_dataset = true;
            c
        })
        .collect();
    stratified_shuffle(rng, &mut cases);
    fill_from_pool_or_comb(cases, quota, |seq| {
        let mut c = make_case(
            spec,
            suite,
            seed,
            &format!("comb_{seq}"),
            FixtureId::Empty,
            Vec::new(),
            format!(
                "{} using \"__fz_in_comma.csv\", clear varnames(1)",
                cmd_token(rng, spec)
            ),
            vec![StressAxis::OptionAbbrev],
        );
        c.oracle.check_dataset = true;
        c
    })
}

fn gen_collapse(
    spec: &CommandSpec,
    suite: &str,
    seed: u64,
    quota: usize,
    rng: &mut SeededRng,
) -> Vec<FuzzCase> {
    let mut cases = Vec::new();
    let templates: &[(&str, &str, Vec<StressAxis>)] = &[
        (
            "mean_sum_sd_by_grp",
            "collapse (mean) m_x1=x1 (sum) s_y=y (sd) sd_x2=x2 (count) n_x1=x1, by(grp)",
            vec![StressAxis::ExtendedMissings],
        ),
        (
            "min_max_med_iqr",
            "collapse (min) mn=x1 (max) mx=x1 (median) md=x2 (p25) q1=y (p75) q3=y (iqr) iq=y, by(grp)",
            vec![StressAxis::ExtendedMissings, StressAxis::Ties],
        ),
        (
            "unicode_by_cw",
            "collapse (mean) x1 x2 (first) f_y=y (last) l_y=y, by(label_u) cw",
            vec![StressAxis::UnicodeStrings, StressAxis::ExtendedMissings],
        ),
        (
            "fw",
            "collapse (mean) x1 (sum) y [fw=fw], by(grp)",
            vec![StressAxis::WeightsXVce],
        ),
        (
            "aw",
            "collapse (mean) x1 (sd) s_x2=x2 [aw=aw], by(grp)",
            vec![StressAxis::WeightsXVce],
        ),
        (
            "pw",
            "collapse (mean) x1 (sum) y [pw=pw], by(grp)",
            vec![StressAxis::WeightsXVce],
        ),
        (
            "iw",
            "collapse (mean) x1 (sum) y [iw=iw], by(grp)",
            vec![StressAxis::WeightsXVce],
        ),
        (
            "no_by",
            "collapse (mean) x1 y (count) n_x1=x1",
            vec![StressAxis::ExtendedMissings],
        ),
    ];
    for (slug, target, axes) in templates {
        let mut c = make_case(
            spec,
            suite,
            seed,
            slug,
            FixtureId::DataBase,
            Vec::new(),
            (*target).to_string(),
            axes.clone(),
        );
        c.oracle.check_dataset = true;
        cases.push(c);
    }
    stratified_shuffle(rng, &mut cases);
    fill_from_pool_or_comb(cases, quota, |seq| {
        let w = pick_allowed_weight(rng, spec)
            .map(|(_, c)| format!(" {c}"))
            .unwrap_or_default();
        let mut c = make_case(
            spec,
            suite,
            seed,
            &format!("comb_{seq}"),
            FixtureId::DataBase,
            Vec::new(),
            format!("collapse (mean) x1 x2{w}, by(grp)"),
            vec![StressAxis::WeightsXVce],
        );
        c.oracle.check_dataset = true;
        c
    })
}

fn gen_use(
    spec: &CommandSpec,
    suite: &str,
    seed: u64,
    quota: usize,
    rng: &mut SeededRng,
) -> Vec<FuzzCase> {
    let setup = vec!["quietly save \"__fz_use_src.dta\", replace".to_string()];
    let templates: &[(&str, &str, Vec<StressAxis>)] = &[
        (
            "varlist_if_extmiss",
            "use id x1 x2 label_u if x1 < .a using \"__fz_use_src.dta\", clear",
            vec![StressAxis::ExtendedMissings, StressAxis::UnicodeStrings],
        ),
        (
            "in_range",
            "use id y label_u in 1/10 using \"__fz_use_src.dta\", clear",
            vec![StressAxis::Baseline],
        ),
        (
            "in_neg_range",
            "use id x1 y in -5/l using \"__fz_use_src.dta\", clear",
            vec![StressAxis::SmallN],
        ),
        (
            "if_empty",
            "use id x1 if grp == 99 using \"__fz_use_src.dta\", clear",
            vec![StressAxis::SmallN],
        ),
        (
            "if_unicode",
            "use id grp x1 label_u if label_u == \"café\" using \"__fz_use_src.dta\", clear",
            vec![StressAxis::UnicodeStrings],
        ),
        (
            "missing_file_err",
            "use \"__fz_nonexistent.dta\", clear",
            vec![StressAxis::InvalidOptionReject],
        ),
    ];
    let mut cases: Vec<FuzzCase> = templates
        .iter()
        .map(|(slug, target, axes)| {
            let mut c = make_case(
                spec,
                suite,
                seed,
                slug,
                FixtureId::DataBase,
                setup.clone(),
                (*target).to_string(),
                axes.clone(),
            );
            c.oracle.check_dataset = true;
            c
        })
        .collect();
    stratified_shuffle(rng, &mut cases);
    fill_from_pool_or_comb(cases, quota, |seq| {
        let mut c = make_case(
            spec,
            suite,
            seed,
            &format!("comb_{seq}"),
            FixtureId::DataBase,
            setup.clone(),
            format!(
                "use id grp x1 y if grp == {} using \"__fz_use_src.dta\", clear",
                (seq % 4) + 1
            ),
            vec![StressAxis::IfInAbsentLevels],
        );
        c.oracle.check_dataset = true;
        c
    })
}

fn gen_egen(
    spec: &CommandSpec,
    suite: &str,
    seed: u64,
    quota: usize,
    rng: &mut SeededRng,
) -> Vec<FuzzCase> {
    let templates: &[(&str, &str, Vec<StressAxis>)] = &[
        (
            "by_total_missing",
            "bysort grp (id): egen double e_out = total(x1), missing",
            vec![StressAxis::ExtendedMissings],
        ),
        (
            "by_mean",
            "bysort grp (id): egen double e_out = mean(x1)",
            vec![StressAxis::ExtendedMissings],
        ),
        (
            "by_sd",
            "bysort grp (id): egen double e_out = sd(x2)",
            vec![StressAxis::ExtendedMissings],
        ),
        (
            "rank_ties",
            "egen double e_out = rank(grp)",
            vec![StressAxis::Ties],
        ),
        (
            "group_missing_unicode",
            "egen long e_out = group(label_u sub), missing",
            vec![StressAxis::UnicodeStrings, StressAxis::ExtendedMissings],
        ),
        (
            "tag",
            "egen byte e_out = tag(grp sub)",
            vec![StressAxis::Ties],
        ),
        (
            "rowtotal_rowmean",
            "egen double e_out = rowmean(x1 x2 y)",
            vec![StressAxis::ExtendedMissings],
        ),
        (
            "rowmiss",
            "egen byte e_out = rowmiss(x1 x2 y)",
            vec![StressAxis::ExtendedMissings],
        ),
        (
            "rownonmiss",
            "egen byte e_out = rownonmiss(x1 x2 y)",
            vec![StressAxis::ExtendedMissings],
        ),
        (
            "std",
            "egen double e_out = std(y)",
            vec![StressAxis::ExtendedMissings],
        ),
        (
            "pc",
            "egen double e_out = pc(y)",
            vec![StressAxis::ExtendedMissings],
        ),
        (
            "invalid_fn",
            "egen double e_out = __bogus_fn(x1)",
            vec![StressAxis::InvalidOptionReject],
        ),
    ];
    let mut cases: Vec<FuzzCase> = templates
        .iter()
        .map(|(slug, target, axes)| {
            let mut c = make_case(
                spec,
                suite,
                seed,
                slug,
                FixtureId::DataBase,
                Vec::new(),
                (*target).to_string(),
                axes.clone(),
            );
            c.oracle.check_dataset = true;
            c.oracle.dataset_vars = vec!["id".to_string(), "e_out".to_string()];
            c
        })
        .collect();
    stratified_shuffle(rng, &mut cases);
    fill_from_pool_or_comb(cases, quota, |seq| {
        let fns = ["mean", "total", "min", "max", "count"];
        let f = fns[seq % fns.len()];
        let mut c = make_case(
            spec,
            suite,
            seed,
            &format!("comb_{seq}"),
            FixtureId::DataBase,
            Vec::new(),
            format!("bysort grp (id): egen double e_out = {f}(x1)"),
            vec![StressAxis::ExtendedMissings],
        );
        c.oracle.check_dataset = true;
        c.oracle.dataset_vars = vec!["id".to_string(), "e_out".to_string()];
        c
    })
}

fn gen_by(
    spec: &CommandSpec,
    suite: &str,
    seed: u64,
    quota: usize,
    rng: &mut SeededRng,
) -> Vec<FuzzCase> {
    let templates: &[(&str, Vec<&str>, &str, Vec<StressAxis>)] = &[
        (
            "bysort_n_N",
            vec![],
            "bysort grp (id): gen double b_out = _n / _N",
            vec![StressAxis::Ties],
        ),
        (
            "by_sort_cum",
            vec![],
            "by grp (id), sort: gen double b_out = sum(x1)",
            vec![StressAxis::ExtendedMissings],
        ),
        (
            "ext_missing_key_order",
            vec![
                "replace grp = . in 1",
                "replace grp = .a in 2",
                "replace grp = .z in 3",
            ],
            "bysort grp (id): gen int b_out = _N * 100 + _n",
            vec![StressAxis::ExtendedMissings],
        ),
        (
            "unicode_group",
            vec![],
            "bysort label_u (id): gen int b_out = _n",
            vec![StressAxis::UnicodeStrings],
        ),
        (
            "unsorted_err",
            vec![],
            "by grp: gen int b_out = _n",
            vec![StressAxis::InvalidOptionReject],
        ),
    ];
    let mut cases: Vec<FuzzCase> = templates
        .iter()
        .map(|(slug, setup, target, axes)| {
            let mut c = make_case(
                spec,
                suite,
                seed,
                slug,
                FixtureId::DataBase,
                setup.iter().map(|s| (*s).to_string()).collect(),
                (*target).to_string(),
                axes.clone(),
            );
            c.oracle.check_dataset = true;
            c.oracle.dataset_vars = vec!["id".to_string(), "grp".to_string(), "b_out".to_string()];
            c
        })
        .collect();
    stratified_shuffle(rng, &mut cases);
    fill_from_pool_or_comb(cases, quota, |seq| {
        let mut c = make_case(
            spec,
            suite,
            seed,
            &format!("comb_{seq}"),
            FixtureId::DataBase,
            Vec::new(),
            "bysort grp sub (id): gen double b_out = _n".to_string(),
            vec![StressAxis::Ties],
        );
        c.oracle.check_dataset = true;
        c.oracle.dataset_vars = vec!["id".to_string(), "b_out".to_string()];
        c
    })
}

// =============================================================================
// Suite 6: Smooth (`lowess`, `lpoly`, `kdensity`, `twoway_lfit`, `twoway_lfitci`, `binscatter`)
// =============================================================================

fn gen_lowess(
    spec: &CommandSpec,
    suite: &str,
    seed: u64,
    quota: usize,
    rng: &mut SeededRng,
) -> Vec<FuzzCase> {
    let templates: &[(&str, Vec<&str>, &str, Vec<StressAxis>)] = &[
        (
            "default_ties",
            vec![],
            "lowess y x, nog gen(sm_y)",
            vec![StressAxis::Ties, StressAxis::OptionAbbrev],
        ),
        (
            "bw04_mean_now",
            vec![],
            "lowess y x, bw(0.4) m now nog gen(sm_y)",
            vec![StressAxis::OptionAbbrev],
        ),
        (
            "adjust",
            vec![],
            "lowess y x, bw(0.6) a nog gen(sm_y)",
            vec![StressAxis::OptionAbbrev],
        ),
        (
            "logit",
            vec!["gen byte yb = (y > 4.0)"],
            "lowess yb x, lo nog gen(sm_y)",
            vec![StressAxis::OptionAbbrev],
        ),
        (
            "ext_missing",
            vec!["replace y = .a in 2/4", "replace x = .b in 6"],
            "lowess y x, nograph generate(sm_y)",
            vec![StressAxis::ExtendedMissings],
        ),
        (
            "small_n_4",
            vec!["keep in 1/4"],
            "lowess y x, nograph generate(sm_y)",
            vec![StressAxis::SmallN],
        ),
        (
            "invalid_bw",
            vec![],
            "lowess y x, bw(-1) nograph",
            vec![StressAxis::InvalidOptionReject],
        ),
    ];
    let mut cases: Vec<FuzzCase> = templates
        .iter()
        .map(|(slug, setup, target, axes)| {
            let mut c = make_case(
                spec,
                suite,
                seed,
                slug,
                FixtureId::SmoothBase,
                setup.iter().map(|s| (*s).to_string()).collect(),
                (*target).to_string(),
                axes.clone(),
            );
            c.oracle.check_dataset = true;
            c.oracle.dataset_vars = vec!["id".to_string(), "sm_y".to_string()];
            c
        })
        .collect();
    stratified_shuffle(rng, &mut cases);
    fill_from_pool_or_comb(cases, quota, |seq| {
        let bw = ["0.3", "0.5", "0.8"][seq % 3];
        let mut c = make_case(
            spec,
            suite,
            seed,
            &format!("comb_{seq}"),
            FixtureId::SmoothBase,
            Vec::new(),
            format!(
                "lowess y x, {} {} {}",
                opt_with_arg(rng, spec, "bwidth", bw),
                opt_token(rng, spec, "nograph"),
                opt_with_arg(rng, spec, "generate", "sm_y")
            ),
            vec![StressAxis::OptionAbbrev],
        );
        c.oracle.check_dataset = true;
        c.oracle.dataset_vars = vec!["id".to_string(), "sm_y".to_string()];
        c
    })
}

fn gen_lpoly(
    spec: &CommandSpec,
    suite: &str,
    seed: u64,
    quota: usize,
    rng: &mut SeededRng,
) -> Vec<FuzzCase> {
    let kernels = [
        "epanechnikov",
        "epan2",
        "biweight",
        "cosine",
        "gaussian",
        "parzen",
        "rectangle",
        "triangle",
    ];
    let mut cases = Vec::new();
    for (i, k) in kernels.iter().enumerate() {
        let deg = i % 3;
        let mut c = make_case(
            spec,
            suite,
            seed,
            &format!("kern_{k}_d{deg}"),
            FixtureId::SmoothBase,
            Vec::new(),
            format!(
                "lpoly y x, {} {} {} n(15) {} {}",
                opt_with_arg(rng, spec, "kernel", k),
                opt_with_arg(rng, spec, "degree", &deg.to_string()),
                opt_with_arg(rng, spec, "bwidth", "1.5"),
                opt_token(rng, spec, "nograph"),
                opt_with_arg(rng, spec, "generate", "lp_x lp_y")
            ),
            vec![StressAxis::Ties, StressAxis::OptionAbbrev],
        );
        c.oracle.check_dataset = true;
        c.oracle.dataset_vars = vec!["lp_x".to_string(), "lp_y".to_string()];
        cases.push(c);
    }
    for w in ["fw", "aw"] {
        let mut c = make_case(
            spec,
            suite,
            seed,
            &format!("w_{w}_se_pw"),
            FixtureId::SmoothBase,
            Vec::new(),
            format!(
                "lpoly y x {}, deg(1) bw(1.5) pw(2.0) n(12) nogr gen(lp_x lp_y) se(lp_se)",
                weight_clause(w)
            ),
            vec![StressAxis::WeightsXVce, StressAxis::OptionAbbrev],
        );
        c.oracle.check_dataset = true;
        c.oracle.dataset_vars = vec!["lp_x".to_string(), "lp_y".to_string(), "lp_se".to_string()];
        cases.push(c);
    }
    cases.push(make_case(
        spec,
        suite,
        seed,
        "invalid_kernel",
        FixtureId::SmoothBase,
        Vec::new(),
        "lpoly y x, k(__bogus_k) nogr".to_string(),
        vec![StressAxis::InvalidOptionReject],
    ));
    stratified_shuffle(rng, &mut cases);
    fill_from_pool_or_comb(cases, quota, |seq| {
        let k = kernels[seq % kernels.len()];
        let mut c = make_case(
            spec,
            suite,
            seed,
            &format!("comb_{seq}"),
            FixtureId::SmoothBase,
            Vec::new(),
            format!("lpoly y x, k({k}) deg(1) bw(2.0) n(10) nogr gen(lp_x lp_y)"),
            vec![StressAxis::OptionAbbrev],
        );
        c.oracle.check_dataset = true;
        c.oracle.dataset_vars = vec!["lp_x".to_string(), "lp_y".to_string()];
        c
    })
}

fn gen_kdensity(
    spec: &CommandSpec,
    suite: &str,
    seed: u64,
    quota: usize,
    rng: &mut SeededRng,
) -> Vec<FuzzCase> {
    let kernels = [
        "epanechnikov",
        "epan2",
        "biweight",
        "cosine",
        "gaussian",
        "parzen",
        "rectangle",
        "triangle",
    ];
    let mut cases = Vec::new();
    for k in kernels {
        let mut c = make_case(
            spec,
            suite,
            seed,
            &format!("kern_{k}"),
            FixtureId::SmoothBase,
            Vec::new(),
            format!(
                "kdensity x, {} {} n(20) {} {}",
                opt_with_arg(rng, spec, "kernel", k),
                opt_with_arg(rng, spec, "bwidth", "1.0"),
                opt_token(rng, spec, "nograph"),
                opt_with_arg(rng, spec, "generate", "kd_x kd_d")
            ),
            vec![StressAxis::Ties, StressAxis::OptionAbbrev],
        );
        c.oracle.check_dataset = true;
        c.oracle.dataset_vars = vec!["kd_x".to_string(), "kd_d".to_string()];
        cases.push(c);
    }
    for w in ["fw", "aw", "iw"] {
        let mut c = make_case(
            spec,
            suite,
            seed,
            &format!("w_{w}"),
            FixtureId::SmoothBase,
            Vec::new(),
            format!("kdensity x {}, n(15) nogr g(kd_x kd_d)", weight_clause(w)),
            vec![StressAxis::WeightsXVce, StressAxis::OptionAbbrev],
        );
        c.oracle.check_dataset = true;
        c.oracle.dataset_vars = vec!["kd_x".to_string(), "kd_d".to_string()];
        cases.push(c);
    }
    cases.push(make_case(
        spec,
        suite,
        seed,
        "invalid_opt",
        FixtureId::SmoothBase,
        Vec::new(),
        "kdensity x, __bogus_opt nogr".to_string(),
        vec![StressAxis::InvalidOptionReject],
    ));
    stratified_shuffle(rng, &mut cases);
    fill_from_pool_or_comb(cases, quota, |seq| {
        let k = kernels[seq % kernels.len()];
        let mut c = make_case(
            spec,
            suite,
            seed,
            &format!("comb_{seq}"),
            FixtureId::SmoothBase,
            Vec::new(),
            format!("kdensity x, k({k}) n(16) nogr g(kd_x kd_d)"),
            vec![StressAxis::OptionAbbrev],
        );
        c.oracle.check_dataset = true;
        c.oracle.dataset_vars = vec!["kd_x".to_string(), "kd_d".to_string()];
        c
    })
}

fn gen_twoway_lfit(
    spec: &CommandSpec,
    suite: &str,
    seed: u64,
    quota: usize,
    rng: &mut SeededRng,
) -> Vec<FuzzCase> {
    let is_ci = spec.safe_name == "twoway_lfitci";
    let mut cases = Vec::new();
    for w in ["", "fw", "aw", "pw"] {
        let wp = if w.is_empty() {
            String::new()
        } else {
            format!(" {}", weight_clause(w))
        };
        let extra = if is_ci { " level(90)" } else { "" };
        cases.push(make_case(
            spec,
            suite,
            seed,
            &format!("w_{}", if w.is_empty() { "none" } else { w }),
            FixtureId::SmoothBase,
            Vec::new(),
            format!(
                "{} y x{wp}, {} n(20){extra} name(__fz_g, replace)",
                cmd_token(rng, spec),
                opt_with_arg(rng, spec, "range", "0 10")
            ),
            vec![StressAxis::WeightsXVce, StressAxis::OptionAbbrev],
        ));
    }
    cases.push(make_case(
        spec,
        suite,
        seed,
        "estopts_nocons",
        FixtureId::SmoothBase,
        Vec::new(),
        format!(
            "{} y x, {} atobs name(__fz_g, replace)",
            cmd_token(rng, spec),
            opt_with_arg(rng, spec, "estopts", "nocons")
        ),
        vec![StressAxis::OptionAbbrev],
    ));
    if is_ci {
        for stat in ["stdp", "stdf", "stdr"] {
            cases.push(make_case(
                spec,
                suite,
                seed,
                stat,
                FixtureId::SmoothBase,
                Vec::new(),
                format!("tw lfitci y x, {stat} name(__fz_g, replace)"),
                vec![StressAxis::Baseline],
            ));
        }
    }
    stratified_shuffle(rng, &mut cases);
    fill_from_pool_or_comb(cases, quota, |seq| {
        make_case(
            spec,
            suite,
            seed,
            &format!("comb_{seq}"),
            FixtureId::SmoothBase,
            Vec::new(),
            format!(
                "{} y x if grp != {}, name(__fz_g, replace)",
                cmd_token(rng, spec),
                (seq % 3) + 1
            ),
            vec![StressAxis::IfInAbsentLevels],
        )
    })
}

fn gen_binscatter(
    spec: &CommandSpec,
    suite: &str,
    seed: u64,
    quota: usize,
    rng: &mut SeededRng,
) -> Vec<FuzzCase> {
    let templates: &[(&str, &str, Vec<StressAxis>)] = &[
        (
            "default_nq10",
            "binscatter y x, nq(10) name(__fz_g, replace)",
            vec![StressAxis::Ties, StressAxis::OptionAbbrev],
        ),
        (
            "controls_absorb",
            "binscatter y x, cont(c1 c2) ab(firm) nq(8) name(__fz_g, replace)",
            vec![StressAxis::OptionAbbrev],
        ),
        (
            "by_grp_connect",
            "binscatter y x, by(grp) line(connect) nq(6) name(__fz_g, replace)",
            vec![StressAxis::OptionAbbrev],
        ),
        (
            "discrete_none",
            "binscatter y grp, disc line(none) noaddmean name(__fz_g, replace)",
            vec![StressAxis::Ties, StressAxis::OptionAbbrev],
        ),
        (
            "invalid_nq0",
            "binscatter y x, nq(0)",
            vec![StressAxis::InvalidOptionReject],
        ),
        (
            "invalid_linetype",
            "binscatter y x, linetype(__bad)",
            vec![StressAxis::InvalidOptionReject],
        ),
    ];
    let mut cases: Vec<FuzzCase> = templates
        .iter()
        .map(|(slug, target, axes)| {
            make_case(
                spec,
                suite,
                seed,
                slug,
                FixtureId::SmoothBase,
                Vec::new(),
                (*target).to_string(),
                axes.clone(),
            )
        })
        .collect();
    stratified_shuffle(rng, &mut cases);
    fill_from_pool_or_comb(cases, quota, |seq| {
        let lt = ["lfit", "connect", "none"][seq % 3];
        make_case(
            spec,
            suite,
            seed,
            &format!("comb_{seq}"),
            FixtureId::SmoothBase,
            Vec::new(),
            format!(
                "binscatter y x, {} {} name(__fz_g, replace)",
                opt_with_arg(rng, spec, "nquantiles", &(5 + (seq % 10)).to_string()),
                opt_with_arg(rng, spec, "linetype", lt)
            ),
            vec![StressAxis::OptionAbbrev],
        )
    })
}

// =============================================================================
// Suite 7: `rolling`, `alpha`, `factor`, `rotate`, `ml`, `shell`, `twoway_area`, `spshape2dta`
// =============================================================================

fn gen_rolling(
    spec: &CommandSpec,
    suite: &str,
    seed: u64,
    quota: usize,
    rng: &mut SeededRng,
) -> Vec<FuzzCase> {
    let templates: &[(&str, Vec<&str>, &str, Vec<StressAxis>)] = &[
        (
            "window5_clear",
            vec!["quietly tsset t"],
            "rolling _b, w(5) clear nodots: regress y x1",
            vec![StressAxis::BoundaryTag, StressAxis::OptionAbbrev],
        ),
        (
            "recursive_step2",
            vec!["quietly tsset t"],
            "rolling _b, window(6) r step(2) clear dots(0): regress y x1",
            vec![StressAxis::BoundaryTag, StressAxis::OptionAbbrev],
        ),
        (
            "rrecursive",
            vec!["quietly tsset t"],
            "rolling _b, w(6) rr clear nodots: regress y x1",
            vec![StressAxis::BoundaryTag, StressAxis::OptionAbbrev],
        ),
        (
            "panel_keep_reject",
            vec!["quietly xtset panel pt"],
            "rolling _b, w(5) k(x1) reject(e(N) < 4) clear nodots: regress y x1",
            vec![StressAxis::BoundaryTag, StressAxis::OptionAbbrev],
        ),
        (
            "saving_abbrev",
            vec!["quietly tsset t"],
            "rolling _b, w(5) sa(\"__fz_roll.dta\", replace) nodots: regress y x1",
            vec![StressAxis::BoundaryTag, StressAxis::OptionAbbrev],
        ),
        (
            "start_end_keep_start",
            vec!["quietly tsset t"],
            "rolling _b _se, w(5) st(3) e(16) k(x1, start) clear nodots: regress y x1",
            vec![StressAxis::BoundaryTag, StressAxis::OptionAbbrev],
        ),
        (
            "rolling_newey",
            vec!["quietly tsset t"],
            "rolling _b _se, window(8) stepsize(2) clear nodots: newey y x1, lag(1)",
            vec![StressAxis::BoundaryTag, StressAxis::OptionAbbrev],
        ),
        (
            "panel_newey_recursive",
            vec!["quietly xtset panel pt"],
            "rolling _b, w(6) r clear nodots: newey y x1, lag(1)",
            vec![StressAxis::BoundaryTag, StressAxis::InvalidOptionReject],
        ),
        (
            "panel_newey_recursive_force",
            vec!["quietly xtset panel pt"],
            "rolling _b, w(6) r clear nodots: newey y x1, lag(1) force",
            vec![StressAxis::BoundaryTag, StressAxis::OptionAbbrev],
        ),
        (
            "custom_expr_summarize",
            vec!["quietly tsset t"],
            "rolling m=r(mean) r(sd), w(5) clear nodots: summarize y",
            vec![StressAxis::BoundaryTag, StressAxis::OptionAbbrev],
        ),
        (
            "missing_window_err",
            vec!["quietly tsset t"],
            "rolling _b, clear: regress y x1",
            vec![StressAxis::BoundaryTag, StressAxis::InvalidOptionReject],
        ),
    ];
    let mut cases: Vec<FuzzCase> = templates
        .iter()
        .map(|(slug, setup, target, axes)| {
            let mut c = make_case(
                spec,
                suite,
                seed,
                slug,
                FixtureId::TimeSeriesBase,
                setup.iter().map(|s| (*s).to_string()).collect(),
                (*target).to_string(),
                axes.clone(),
            );
            c.oracle.check_dataset = true;
            c
        })
        .collect();
    stratified_shuffle(rng, &mut cases);
    fill_from_pool_or_comb(cases, quota, |seq| {
        let mut c = make_case(
            spec,
            suite,
            seed,
            &format!("comb_{seq}"),
            FixtureId::TimeSeriesBase,
            vec!["quietly tsset t".to_string()],
            format!(
                "rolling _b, {} {} clear nodots: regress y x1",
                opt_with_arg(rng, spec, "window", &(4 + (seq % 5)).to_string()),
                opt_with_arg(rng, spec, "stepsize", &(1 + (seq % 3)).to_string())
            ),
            vec![StressAxis::BoundaryTag, StressAxis::OptionAbbrev],
        );
        c.oracle.check_dataset = true;
        c
    })
}

fn gen_alpha(
    spec: &CommandSpec,
    suite: &str,
    seed: u64,
    quota: usize,
    rng: &mut SeededRng,
) -> Vec<FuzzCase> {
    type AlphaTemplate<'a> = (&'a str, Vec<&'a str>, &'a str, bool, Vec<StressAxis>);
    let templates: &[AlphaTemplate<'_>] = &[
        (
            "default_autorev",
            vec![],
            "alpha v1 v2 v3 v4 v5",
            false,
            vec![StressAxis::BoundaryTag],
        ),
        (
            "asis_std_item",
            vec![],
            "alpha v1 v2 v3 v4 v5, a s i d",
            false,
            vec![StressAxis::BoundaryTag, StressAxis::OptionAbbrev],
        ),
        (
            "casewise_gen_min",
            vec!["replace v1 = .a in 1/3", "replace v2 = .b in 4/5"],
            "alpha v1 v2 v3 v4 v5, c g(a_sc) r(v3)",
            true,
            vec![
                StressAxis::BoundaryTag,
                StressAxis::ExtendedMissings,
                StressAxis::OptionAbbrev,
            ],
        ),
        (
            "pairwise_min2_gen",
            vec!["replace v1 = . in 1/3", "replace v2 = . in 1/2"],
            "alpha v1 v2 v3 v4 v5, m(2) g(a_sc)",
            true,
            vec![StressAxis::BoundaryTag, StressAxis::ExtendedMissings],
        ),
        (
            "item_2vars_err",
            vec![],
            "alpha v1 v2, item",
            false,
            vec![StressAxis::BoundaryTag, StressAxis::InvalidOptionReject],
        ),
    ];
    let mut cases: Vec<FuzzCase> = templates
        .iter()
        .map(|(slug, setup, target, check_ds, axes)| {
            let mut c = make_case(
                spec,
                suite,
                seed,
                slug,
                FixtureId::MultivariateBase,
                setup.iter().map(|s| (*s).to_string()).collect(),
                (*target).to_string(),
                axes.clone(),
            );
            if *check_ds {
                c.oracle.check_dataset = true;
                c.oracle.dataset_vars = vec!["id".to_string(), "a_sc".to_string()];
            }
            c
        })
        .collect();
    stratified_shuffle(rng, &mut cases);
    fill_from_pool_or_comb(cases, quota, |seq| {
        make_case(
            spec,
            suite,
            seed,
            &format!("comb_{seq}"),
            FixtureId::MultivariateBase,
            Vec::new(),
            format!(
                "alpha v1 v2 v3 v4 v5, {} {}",
                opt_token(rng, spec, "std"),
                opt_token(rng, spec, "item")
            ),
            vec![StressAxis::OptionAbbrev],
        )
    })
}

fn gen_factor(
    spec: &CommandSpec,
    suite: &str,
    seed: u64,
    quota: usize,
    rng: &mut SeededRng,
) -> Vec<FuzzCase> {
    let mut cases = Vec::new();
    for &(slug, opts) in &[
        ("pf_default", "pf"),
        ("pcf_fa2", "pcf fa(2)"),
        ("ipf_mine", "ip mine(0.5)"),
        ("ml_fa2", "ml fa(2) tol(1e-10) ltol(1e-10) nrtol(1e-10)"),
        ("altdiv", "pf altdiv"),
    ] {
        cases.push(make_case(
            spec,
            suite,
            seed,
            slug,
            FixtureId::MultivariateBase,
            Vec::new(),
            format!("{} v1 v2 v3 v4 v5, {opts}", cmd_token(rng, spec)),
            vec![StressAxis::BoundaryTag, StressAxis::OptionAbbrev],
        ));
    }
    for w in ["fw", "aw"] {
        cases.push(make_case(
            spec,
            suite,
            seed,
            &format!("w_{w}"),
            FixtureId::MultivariateBase,
            Vec::new(),
            format!("factor v1 v2 v3 v4 v5 {}, pcf", weight_clause(w)),
            vec![StressAxis::WeightsXVce],
        ));
    }
    stratified_shuffle(rng, &mut cases);
    fill_from_pool_or_comb(cases, quota, |seq| {
        let method = ["pf", "pcf", "ipf"][seq % 3];
        make_case(
            spec,
            suite,
            seed,
            &format!("comb_{seq}"),
            FixtureId::MultivariateBase,
            Vec::new(),
            format!(
                "{} v1 v2 v3 v4 v5, {method} {}",
                cmd_token(rng, spec),
                opt_with_arg(rng, spec, "factors", "2")
            ),
            vec![StressAxis::OptionAbbrev],
        )
    })
}

fn gen_rotate(
    spec: &CommandSpec,
    suite: &str,
    seed: u64,
    quota: usize,
    rng: &mut SeededRng,
) -> Vec<FuzzCase> {
    let pre = vec!["quietly factor v1 v2 v3 v4 v5, pcf factors(2)".to_string()];
    let templates: &[(&str, &str)] = &[
        ("varimax_default", "rot, v"),
        ("varimax_kaiser", "rotate, varimax norm"),
        ("promax_default", "rot, p"),
        ("promax_4", "rotate, promax(4)"),
        ("oblimin_default", "rotate, oblimi"),
        ("quartimax", "rotate, quartima"),
        ("equamax", "rotate, equa"),
        ("cf_half", "rotate, cf(0.5) obliq"),
        ("clear", "rotate, clear"),
    ];
    let mut cases: Vec<FuzzCase> = templates
        .iter()
        .map(|(slug, target)| {
            make_case(
                spec,
                suite,
                seed,
                slug,
                FixtureId::MultivariateBase,
                pre.clone(),
                (*target).to_string(),
                vec![StressAxis::BoundaryTag, StressAxis::OptionAbbrev],
            )
        })
        .collect();
    stratified_shuffle(rng, &mut cases);
    fill_from_pool_or_comb(cases, quota, |seq| {
        make_case(
            spec,
            suite,
            seed,
            &format!("comb_{seq}"),
            FixtureId::MultivariateBase,
            pre.clone(),
            format!(
                "{}, {}",
                cmd_token(rng, spec),
                opt_token(rng, spec, "varimax")
            ),
            vec![StressAxis::OptionAbbrev],
        )
    })
}

fn gen_ml(
    spec: &CommandSpec,
    suite: &str,
    seed: u64,
    quota: usize,
    rng: &mut SeededRng,
) -> Vec<FuzzCase> {
    let define_ols_lf = vec![
        "capture program drop __fz_ml_ols".to_string(),
        "program define __fz_ml_ols".to_string(),
        "    version 16".to_string(),
        "    args lnf xb lns".to_string(),
        "    quietly replace `lnf' = lnnormalden($ML_y1, `xb', exp(`lns'))".to_string(),
        "end".to_string(),
    ];
    let define_probit_d0 = vec![
        "capture program drop __fz_ml_p0".to_string(),
        "program define __fz_ml_p0".to_string(),
        "    version 16".to_string(),
        "    args todo b lnf".to_string(),
        "    tempvar xb".to_string(),
        "    mleval `xb' = `b', eq(1)".to_string(),
        "    mlsum `lnf' = cond($ML_y1 == 1, lnnormal(`xb'), lnnormal(-`xb'))".to_string(),
        "end".to_string(),
    ];
    let define_probit_d1 = vec![
        "capture program drop __fz_ml_p1".to_string(),
        "program define __fz_ml_p1".to_string(),
        "    version 16".to_string(),
        "    args todo b lnf g".to_string(),
        "    tempvar xb lj d1".to_string(),
        "    mleval `xb' = `b', eq(1)".to_string(),
        "    quietly gen double `lj' = cond($ML_y1 == 1, normal(`xb'), normal(-`xb'))".to_string(),
        "    mlsum `lnf' = ln(`lj')".to_string(),
        "    if (`todo' == 0 | `lnf' >= .) exit".to_string(),
        "    quietly gen double `d1' = cond($ML_y1 == 1, normalden(`xb')/`lj', -normalden(`xb')/`lj')".to_string(),
        "    mlvecsum `lnf' `g' = `d1', eq(1)".to_string(),
        "end".to_string(),
    ];
    let define_probit_d2 = vec![
        "capture program drop __fz_ml_p2".to_string(),
        "program define __fz_ml_p2".to_string(),
        "    version 16".to_string(),
        "    args todo b lnf g H".to_string(),
        "    tempvar xb lj d1 d2".to_string(),
        "    mleval `xb' = `b', eq(1)".to_string(),
        "    quietly gen double `lj' = cond($ML_y1 == 1, normal(`xb'), normal(-`xb'))".to_string(),
        "    mlsum `lnf' = ln(`lj')".to_string(),
        "    if (`todo' == 0 | `lnf' >= .) exit".to_string(),
        "    quietly gen double `d1' = cond($ML_y1 == 1, normalden(`xb')/`lj', -normalden(`xb')/`lj')".to_string(),
        "    mlvecsum `lnf' `g' = `d1', eq(1)".to_string(),
        "    if (`todo' == 1 | `lnf' >= .) exit".to_string(),
        "    quietly gen double `d2' = -`d1' * (`d1' + `xb')".to_string(),
        "    mlmatsum `lnf' `H' = `d2', eq(1,1)".to_string(),
        "end".to_string(),
    ];
    let mut define_ols_cns = define_ols_lf.clone();
    define_ols_cns.push("constraint drop _all".to_string());
    define_ols_cns.push("constraint 1 x1 = 0.5".to_string());

    let mut cases = vec![
        make_case(
            spec,
            suite,
            seed,
            "lf_maximize",
            FixtureId::PanelBase,
            define_ols_lf.clone(),
            "ml mod lf __fz_ml_ols (y = x1 x2) (), max".to_string(),
            vec![StressAxis::BoundaryTag, StressAxis::OptionAbbrev],
        ),
        make_case(
            spec,
            suite,
            seed,
            "lf_freeparm",
            FixtureId::PanelBase,
            define_ols_lf.clone(),
            "ml model lf __fz_ml_ols (y = x1 x2) /lnsigma, maximize".to_string(),
            vec![StressAxis::BoundaryTag],
        ),
        make_case(
            spec,
            suite,
            seed,
            "lf_robust_nocons",
            FixtureId::PanelBase,
            define_ols_lf.clone(),
            "ml model lf __fz_ml_ols (y = x1 x2, nocons) (), vce(robust) maximize".to_string(),
            vec![StressAxis::WeightsXVce, StressAxis::OptionAbbrev],
        ),
        make_case(
            spec,
            suite,
            seed,
            "lf_cluster",
            FixtureId::PanelBase,
            define_ols_lf.clone(),
            "ml model lf __fz_ml_ols (y = x1 x2) (), vce(cluster firm) maximize".to_string(),
            vec![StressAxis::WeightsXVce],
        ),
        make_case(
            spec,
            suite,
            seed,
            "lf_opg_bhhh",
            FixtureId::PanelBase,
            define_ols_lf.clone(),
            "ml model lf __fz_ml_ols (y = x1 x2) (), technique(bhhh) vce(opg) tol(1e-12) ltol(1e-12) nrtol(1e-13) maximize".to_string(),
            vec![StressAxis::WeightsXVce],
        ),
        make_case(
            spec,
            suite,
            seed,
            "lf_bfgs",
            FixtureId::PanelBase,
            define_ols_lf.clone(),
            "ml model lf __fz_ml_ols (y = x1 x2) (), technique(bfgs) tol(1e-10) ltol(1e-10) nrtol(1e-10) maximize".to_string(),
            vec![StressAxis::BoundaryTag],
        ),
        make_case(
            spec,
            suite,
            seed,
            "lf_dfp",
            FixtureId::PanelBase,
            define_ols_lf.clone(),
            "ml model lf __fz_ml_ols (y = x1 x2) (), technique(dfp) tol(1e-10) ltol(1e-10) nrtol(1e-10) maximize".to_string(),
            vec![StressAxis::BoundaryTag],
        ),
        make_case(
            spec,
            suite,
            seed,
            "lf_fweight",
            FixtureId::PanelBase,
            define_ols_lf.clone(),
            "ml model lf __fz_ml_ols (y = x1 x2) () [fw=fw], maximize".to_string(),
            vec![StressAxis::WeightsXVce],
        ),
        make_case(
            spec,
            suite,
            seed,
            "lf_pweight",
            FixtureId::PanelBase,
            define_ols_lf.clone(),
            "ml model lf __fz_ml_ols (y = x1 x2) () [pw=pw], maximize".to_string(),
            vec![StressAxis::WeightsXVce],
        ),
        make_case(
            spec,
            suite,
            seed,
            "lf_constraints",
            FixtureId::PanelBase,
            define_ols_cns,
            "ml model lf __fz_ml_ols (y = x1 x2) /lnsigma, constraints(1) maximize".to_string(),
            vec![StressAxis::BoundaryTag],
        ),
        make_case(
            spec,
            suite,
            seed,
            "d0_probit",
            FixtureId::PanelBase,
            define_probit_d0,
            "ml model d0 __fz_ml_p0 (y_bin = x1 x2), maximize".to_string(),
            vec![StressAxis::BoundaryTag],
        ),
        make_case(
            spec,
            suite,
            seed,
            "d1_probit",
            FixtureId::PanelBase,
            define_probit_d1,
            "ml model d1 __fz_ml_p1 (y_bin = x1 x2), maximize".to_string(),
            vec![StressAxis::BoundaryTag],
        ),
        make_case(
            spec,
            suite,
            seed,
            "d2_probit",
            FixtureId::PanelBase,
            define_probit_d2.clone(),
            "ml model d2 __fz_ml_p2 (y_bin = x1 x2), maximize".to_string(),
            vec![StressAxis::BoundaryTag],
        ),
        make_case(
            spec,
            suite,
            seed,
            "d2_probit_bfgs",
            FixtureId::PanelBase,
            define_probit_d2,
            "ml model d2 __fz_ml_p2 (y_bin = x1 x2), technique(bfgs) tol(1e-10) ltol(1e-10) nrtol(1e-10) maximize".to_string(),
            vec![StressAxis::BoundaryTag],
        ),
        make_case(
            spec,
            suite,
            seed,
            "ml_clear",
            FixtureId::PanelBase,
            Vec::new(),
            "ml clear".to_string(),
            vec![StressAxis::BoundaryTag],
        ),
    ];
    stratified_shuffle(rng, &mut cases);
    fill_from_pool_or_comb(cases, quota, |seq| {
        let specs = [
            "technique(nr)",
            "technique(bfgs) tol(1e-10) ltol(1e-10) nrtol(1e-10)",
            "technique(dfp) tol(1e-10) ltol(1e-10) nrtol(1e-10)",
            "technique(bhhh) tol(1e-12) ltol(1e-12) nrtol(1e-13)",
        ];
        let spec_opt = specs[seq % specs.len()];
        make_case(
            spec,
            suite,
            seed,
            &format!("comb_{seq}"),
            FixtureId::PanelBase,
            define_ols_lf.clone(),
            format!("ml model lf __fz_ml_ols (y = x1 x2) (), {spec_opt} maximize"),
            vec![StressAxis::BoundaryTag],
        )
    })
}

fn gen_shell(
    spec: &CommandSpec,
    suite: &str,
    seed: u64,
    quota: usize,
    rng: &mut SeededRng,
) -> Vec<FuzzCase> {
    let templates = [
        ("true_full", "shell true"),
        ("true_abbrev", "sh true"),
        ("true_bang", "! true"),
        ("echo_ok", "shell echo rustata_wave3_ok"),
    ];
    let mut cases: Vec<FuzzCase> = templates
        .iter()
        .map(|(slug, target)| {
            make_case(
                spec,
                suite,
                seed,
                slug,
                FixtureId::Empty,
                Vec::new(),
                (*target).to_string(),
                vec![StressAxis::BoundaryTag, StressAxis::OptionAbbrev],
            )
        })
        .collect();
    stratified_shuffle(rng, &mut cases);
    fill_from_pool_or_comb(cases, quota, |seq| {
        make_case(
            spec,
            suite,
            seed,
            &format!("comb_{seq}"),
            FixtureId::Empty,
            Vec::new(),
            format!("{} true", cmd_token(rng, spec)),
            vec![StressAxis::OptionAbbrev],
        )
    })
}

fn gen_twoway_area(
    spec: &CommandSpec,
    suite: &str,
    seed: u64,
    quota: usize,
    rng: &mut SeededRng,
) -> Vec<FuzzCase> {
    let templates: &[(&str, Vec<&str>, &str, Vec<StressAxis>)] = &[
        (
            "vertical_base0",
            vec![],
            "tw area y x, vert sort name(__fz_g, replace)",
            vec![StressAxis::BoundaryTag, StressAxis::OptionAbbrev],
        ),
        (
            "horizontal_base2",
            vec![],
            "twoway area y x, hor base(2) nodropb name(__fz_g, replace)",
            vec![StressAxis::BoundaryTag, StressAxis::OptionAbbrev],
        ),
        (
            "cmissing_n",
            vec!["replace y = . in 10/11"],
            "tw area y x, cmiss(n) sort name(__fz_g, replace)",
            vec![StressAxis::BoundaryTag, StressAxis::ExtendedMissings],
        ),
        (
            "cmissing_y",
            vec!["replace y = . in 10/11"],
            "tw area y x, cmiss(y) sort name(__fz_g, replace)",
            vec![StressAxis::BoundaryTag, StressAxis::ExtendedMissings],
        ),
    ];
    let mut cases: Vec<FuzzCase> = templates
        .iter()
        .map(|(slug, setup, target, axes)| {
            make_case(
                spec,
                suite,
                seed,
                slug,
                FixtureId::SmoothBase,
                setup.iter().map(|s| (*s).to_string()).collect(),
                (*target).to_string(),
                axes.clone(),
            )
        })
        .collect();
    stratified_shuffle(rng, &mut cases);
    fill_from_pool_or_comb(cases, quota, |seq| {
        make_case(
            spec,
            suite,
            seed,
            &format!("comb_{seq}"),
            FixtureId::SmoothBase,
            Vec::new(),
            format!(
                "{} y x, {} sort name(__fz_g, replace)",
                cmd_token(rng, spec),
                opt_with_arg(rng, spec, "base", &(seq % 3).to_string())
            ),
            vec![StressAxis::OptionAbbrev],
        )
    })
}

fn gen_spshape2dta(
    spec: &CommandSpec,
    suite: &str,
    seed: u64,
    quota: usize,
    rng: &mut SeededRng,
) -> Vec<FuzzCase> {
    type SpshapeTemplate<'a> = (&'a str, Vec<&'a str>, &'a str, bool, Vec<StressAxis>);
    let templates: &[SpshapeTemplate<'_>] = &[
        (
            "reject_clear_err",
            vec![],
            "spshape2dta __fz_pts, saving(__fz_sp_out) replace clear",
            false,
            vec![StressAxis::InvalidOptionReject],
        ),
        (
            "pts_saving_replace",
            vec![],
            "spshape2dta __fz_pts, saving(__fz_sp_out2) replace",
            false,
            vec![StressAxis::BoundaryTag],
        ),
        (
            "pts_attr_dataset",
            vec!["spshape2dta __fz_pts, saving(__fz_sp_pts) replace"],
            "use __fz_sp_pts, clear",
            true,
            vec![StressAxis::BoundaryTag],
        ),
        (
            "poly_attr_dataset",
            vec!["spshape2dta __fz_poly, saving(__fz_sp_poly) replace"],
            "use __fz_sp_poly, clear",
            true,
            vec![StressAxis::BoundaryTag],
        ),
        (
            "poly_shp_dataset",
            vec!["spshape2dta __fz_poly, saving(__fz_sp_poly2) replace"],
            "use _ID _X _Y shape_order using __fz_sp_poly2_shp, clear",
            true,
            vec![StressAxis::BoundaryTag],
        ),
        (
            "missing_file_err",
            vec![],
            "spshape2dta __fz_no_such_shape, replace",
            false,
            vec![StressAxis::InvalidOptionReject],
        ),
    ];
    let mut cases: Vec<FuzzCase> = templates
        .iter()
        .map(|(slug, setup, target, check_ds, axes)| {
            let mut c = make_case(
                spec,
                suite,
                seed,
                slug,
                FixtureId::Empty,
                setup.iter().map(|s| (*s).to_string()).collect(),
                (*target).to_string(),
                axes.clone(),
            );
            c.oracle.check_dataset = *check_ds;
            c
        })
        .collect();
    stratified_shuffle(rng, &mut cases);
    fill_from_pool_or_comb(cases, quota, |seq| {
        let stem = if seq % 2 == 0 {
            "__fz_pts"
        } else {
            "__fz_poly"
        };
        let mut c = make_case(
            spec,
            suite,
            seed,
            &format!("comb_{seq}"),
            FixtureId::Empty,
            vec![format!("spshape2dta {stem}, saving(__fz_sp_{seq}) replace")],
            format!("use __fz_sp_{seq}, clear"),
            vec![StressAxis::BoundaryTag],
        );
        c.oracle.check_dataset = true;
        c
    })
}

// =============================================================================
// Generic Spec-Driven Fallback Generator (works for ANY of the 83+ Step 1 specs!)
// =============================================================================

fn gen_generic_from_spec(
    spec: &CommandSpec,
    suite: &str,
    seed: u64,
    quota: usize,
    rng: &mut SeededRng,
) -> Vec<FuzzCase> {
    let mut cases = Vec::with_capacity(quota);
    for seq in 1..=quota {
        let cmd = cmd_token(rng, spec);
        let varlist = if spec.stored_results.result_class == crate::doc_fuzz::spec::ResultClass::E {
            "y x1 x2"
        } else {
            "x1 x2"
        };
        let w = if seq > 1 && rng.gen_bool() {
            pick_allowed_weight(rng, spec)
                .map(|(_, c)| format!(" {c}"))
                .unwrap_or_default()
        } else {
            String::new()
        };
        let if_part = if spec.syntax_flags.allows_if && rng.gen_ratio(1, 3) {
            " if grp != 5"
        } else {
            ""
        };
        let in_part = if spec.syntax_flags.allows_in && if_part.is_empty() && rng.gen_ratio(1, 4) {
            " in 1/30"
        } else {
            ""
        };
        let mut opts = Vec::new();
        let mut axes = vec![StressAxis::OptionAbbrev];
        if seq == quota && quota >= 3 {
            opts.push("__bogus_opt".to_string());
            axes.push(StressAxis::InvalidOptionReject);
        } else {
            // Sample 0..=2 flag options directly from spec.options.
            let flag_opts: Vec<&OptionSpec> = spec
                .options
                .iter()
                .filter(|o| o.arg_kind == ArgKind::Flag && !o.required)
                .collect();
            if let Some(opt) = rng.choose(&flag_opts) {
                let tok = if opt.min_abbrev != opt.name && rng.gen_bool() {
                    &opt.min_abbrev
                } else {
                    &opt.name
                };
                opts.push(tok.clone());
            }
        }
        let opt_s = if opts.is_empty() {
            String::new()
        } else {
            format!(", {}", opts.join(" "))
        };
        let target = format!("{cmd} {varlist}{if_part}{in_part}{w}{opt_s}");
        cases.push(make_case(
            spec,
            suite,
            seed,
            &format!("spec_{seq}"),
            FixtureId::PanelBase,
            Vec::new(),
            target,
            axes,
        ));
    }
    cases
}

/// Deterministically stratify and interleave `cases` by their primary stress axis so even small
/// `--cases` budgets cover every adversarial stress axis while varying order across seeds.
fn stratified_shuffle(rng: &mut SeededRng, cases: &mut Vec<FuzzCase>) {
    if cases.len() <= 2 {
        return;
    }
    // Keep case 0 as a clean anchor, bucket the rest by primary StressAxis (preferring rarer axes).
    let anchor = cases.remove(0);
    let mut freq: BTreeMap<StressAxis, usize> = BTreeMap::new();
    for c in cases.iter() {
        for &ax in &c.stress_axes {
            *freq.entry(ax).or_insert(0) += 1;
        }
    }
    let mut buckets: BTreeMap<StressAxis, Vec<FuzzCase>> = BTreeMap::new();
    for c in cases.drain(..) {
        let primary = c
            .stress_axes
            .iter()
            .copied()
            .min_by_key(|ax| (freq.get(ax).copied().unwrap_or(usize::MAX), *ax))
            .unwrap_or(StressAxis::Baseline);
        buckets.entry(primary).or_default().push(c);
    }
    let mut bucket_list: Vec<Vec<FuzzCase>> = buckets.into_values().collect();
    for b in &mut bucket_list {
        rng.shuffle(b);
    }
    rng.shuffle(&mut bucket_list);

    cases.push(anchor);
    while bucket_list.iter().any(|b| !b.is_empty()) {
        for b in &mut bucket_list {
            if let Some(item) = b.pop() {
                cases.push(item);
            }
        }
    }
}

fn fill_from_pool_or_comb<F>(
    mut cases: Vec<FuzzCase>,
    quota: usize,
    mut gen_next: F,
) -> Vec<FuzzCase>
where
    F: FnMut(usize) -> FuzzCase,
{
    cases.truncate(quota);
    let mut seq = 0usize;
    while cases.len() < quota {
        seq += 1;
        cases.push(gen_next(seq));
    }
    cases
}
