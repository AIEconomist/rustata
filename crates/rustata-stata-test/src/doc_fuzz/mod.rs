//! Clean-room docs-grounded Tier-2 seeded combinatorial fuzz harness and speed-pass /
//! multi-thread equivalence oracle.

pub mod fixtures;
pub mod generator;
pub mod oracle;
pub mod report;
pub mod rng;
pub mod runner;
pub mod spec;

use std::path::PathBuf;
use std::time::Instant;

use thiserror::Error;

pub use fixtures::FixtureId;
pub use generator::{
    DEFAULT_BATCH_SIZE, DEFAULT_SEED, FuzzBatch, FuzzCase, StressAxis, generate_cases,
};
pub use oracle::{
    CaseObservation, CaseOutcome, ColumnOracle, CompareOptions, DEFAULT_EQUIV_ATOL,
    DEFAULT_EQUIV_RTOL, DEFAULT_LIVE_ATOL, DEFAULT_LIVE_RTOL, DatasetOracleSummary, OracleCell,
    OracleDiff, OraclePlan, compare_case_observations, compute_failure_signature,
    compute_missing_tag_digest, floats_close,
};
pub use report::{CommandSummary, FailureCluster, FuzzReport};
pub use rng::SeededRng;
pub use runner::{
    DEFAULT_BATCH_TIMEOUT_SECS, EngineSpec, RunnerError, execute_batch, execute_batches_paired,
};
pub use spec::{
    ArgKind, CommandSpec, ENV_DOC_SPECS_DIR, MAX_ALLOWED_SPACES, OptionSpec, ResultClass,
    SpecCatalog, SpecError, SpecSource, StoredResultsSpec, SubcommandSpec, Suite, SuiteSelector,
    SyntaxFlags, parse_and_validate_spec, validate_json_zero_prose,
};

/// Execution mode for the Tier-2 fuzz harness.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FuzzMode {
    /// Candidate `rustata-cli` vs live Stata 19.5 (`stata-se`).
    Live,
    /// Baseline `rustata-cli` vs candidate `rustata-cli` (speed-pass equivalence gate).
    Diff,
    /// Candidate `rustata-cli` single-thread (`RAYON_NUM_THREADS=1`) vs multi-thread (`N`).
    Mt,
}

impl FuzzMode {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Live => "live",
            Self::Diff => "diff",
            Self::Mt => "mt",
        }
    }

    pub fn parse(raw: &str) -> Result<Self, FuzzError> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "live" => Ok(Self::Live),
            "diff" => Ok(Self::Diff),
            "mt" => Ok(Self::Mt),
            other => Err(FuzzError::InvalidArg(format!(
                "unknown --mode {other:?} (expected live, diff, or mt)"
            ))),
        }
    }
}

/// Complete configuration for running a Tier-2 fuzz session.
#[derive(Debug, Clone)]
pub struct FuzzConfig {
    pub mode: FuzzMode,
    pub selector: SuiteSelector,
    pub seed: u64,
    pub cases: usize,
    pub batch_size: usize,
    pub jobs: usize,
    pub threads: usize,
    pub rtol: f64,
    pub atol: f64,
    pub ignore_unimplemented: bool,
    pub strict_macros: bool,
    pub timeout_secs: u64,
    pub candidate_bin: PathBuf,
    pub baseline_bin: Option<PathBuf>,
    pub stata_bin: Option<PathBuf>,
    pub specs_dir: Option<PathBuf>,
    pub ssc_dir: Option<PathBuf>,
    pub report_json: Option<PathBuf>,
    pub max_clusters_printed: usize,
}

#[derive(Debug, Error)]
pub enum FuzzError {
    #[error("invalid argument: {0}")]
    InvalidArg(String),

    #[error("spec error: {0}")]
    Spec(#[from] SpecError),

    #[error("runner error: {0}")]
    Runner(#[from] RunnerError),

    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
}

/// Run a full Tier-2 fuzz session and return its clustered [`FuzzReport`].
pub fn run_fuzz(config: &FuzzConfig) -> Result<FuzzReport, FuzzError> {
    if !config.candidate_bin.is_file() {
        return Err(FuzzError::InvalidArg(format!(
            "candidate binary not found at {}",
            config.candidate_bin.display()
        )));
    }
    let candidate_bin = std::fs::canonicalize(&config.candidate_bin)?;
    let baseline_bin = match &config.baseline_bin {
        Some(p) => {
            if !p.is_file() {
                return Err(FuzzError::InvalidArg(format!(
                    "baseline binary not found at {}",
                    p.display()
                )));
            }
            Some(std::fs::canonicalize(p)?)
        }
        None => None,
    };
    let stata_bin = match &config.stata_bin {
        Some(p) => {
            if !p.is_file() {
                return Err(FuzzError::InvalidArg(format!(
                    "Stata binary not found at {}",
                    p.display()
                )));
            }
            Some(std::fs::canonicalize(p)?)
        }
        None => None,
    };

    let base_dir = config
        .specs_dir
        .clone()
        .or_else(SpecCatalog::default_base_specs_dir);
    let ssc_dir = config
        .ssc_dir
        .clone()
        .or_else(SpecCatalog::default_ssc_specs_dir);
    let catalog = SpecCatalog::load(base_dir.as_deref(), ssc_dir.as_deref(), false)?;
    if catalog.base_dir().is_none() {
        eprintln!(
            "note: no folder with command descriptions found, so only the {} of this repository \
             are used (set {ENV_DOC_SPECS_DIR})",
            catalog.len()
        );
    }

    let mut cases = generate_cases(&catalog, &config.selector, config.seed, config.cases)?;
    if config.mode == FuzzMode::Mt && !cases.is_empty() {
        let mt_cases = build_mt_threshold_cases(&config.selector, config.seed);
        let replace_n = mt_cases.len().min(cases.len());
        let start = cases.len() - replace_n;
        cases.truncate(start);
        cases.extend(mt_cases.into_iter().take(replace_n));
    }
    let batches = FuzzBatch::pack(cases, config.batch_size);

    let (reference_engine, candidate_engine, compare_opts) = match config.mode {
        FuzzMode::Live => {
            let stata = EngineSpec::resolve_live_stata(stata_bin.as_deref())?;
            let cand = EngineSpec::Rustata {
                binary: candidate_bin.clone(),
                rayon_threads: Some(1),
                label: "rustata-cli".to_string(),
            };
            let opts = CompareOptions {
                rtol: config.rtol,
                atol: config.atol,
                ignore_unimplemented: config.ignore_unimplemented,
                strict_macros: config.strict_macros,
                is_live_mode: true,
                allow_ascii_encoding_equiv: false,
            };
            (stata, cand, opts)
        }
        FuzzMode::Diff => {
            let base_bin = baseline_bin.ok_or_else(|| {
                FuzzError::InvalidArg("--mode diff requires --baseline <rustata-cli-A>".to_string())
            })?;
            let base = EngineSpec::Rustata {
                binary: base_bin,
                rayon_threads: Some(1),
                label: "rustata-baseline".to_string(),
            };
            let cand = EngineSpec::Rustata {
                binary: candidate_bin.clone(),
                rayon_threads: Some(1),
                label: "rustata-candidate".to_string(),
            };
            let opts = CompareOptions {
                rtol: config.rtol,
                atol: config.atol,
                ignore_unimplemented: config.ignore_unimplemented,
                strict_macros: true,
                is_live_mode: false,
                allow_ascii_encoding_equiv: false,
            };
            (base, cand, opts)
        }
        FuzzMode::Mt => {
            if config.threads < 2 {
                return Err(FuzzError::InvalidArg(
                    "--mode mt requires --threads >= 2".to_string(),
                ));
            }
            let st = EngineSpec::Rustata {
                binary: candidate_bin.clone(),
                rayon_threads: Some(1),
                label: "rustata-1t".to_string(),
            };
            let mt = EngineSpec::Rustata {
                binary: candidate_bin,
                rayon_threads: Some(config.threads),
                label: format!("rustata-{}t", config.threads),
            };
            let opts = CompareOptions {
                rtol: config.rtol,
                atol: config.atol,
                ignore_unimplemented: config.ignore_unimplemented,
                strict_macros: true,
                is_live_mode: false,
                allow_ascii_encoding_equiv: false,
            };
            (st, mt, opts)
        }
    };

    let started = Instant::now();
    let paired = execute_batches_paired(
        &batches,
        &reference_engine,
        &candidate_engine,
        config.jobs,
        config.timeout_secs,
    )?;
    let elapsed = started.elapsed().as_secs_f64();

    let mut evaluated = Vec::with_capacity(config.cases);
    for (batch, (ref_obs, cand_obs)) in batches.iter().zip(paired.into_iter()) {
        for ((case, ro), co) in batch
            .cases
            .iter()
            .zip(ref_obs.into_iter())
            .zip(cand_obs.into_iter())
        {
            let mut case_opts = compare_opts;
            case_opts.allow_ascii_encoding_equiv = compare_opts.is_live_mode
                && !compare_opts.strict_macros
                && case_is_ascii_autodetect_import(case);
            let outcome = compare_case_observations(&ro, &co, &case.oracle, &case_opts);
            evaluated.push((case.clone(), outcome));
        }
    }

    let report = FuzzReport::build(
        config.mode.as_str().to_string(),
        config.selector.label(),
        config.seed,
        reference_engine.label().to_string(),
        candidate_engine.label().to_string(),
        compare_opts.rtol,
        compare_opts.atol,
        compare_opts.ignore_unimplemented,
        compare_opts.strict_macros,
        config.batch_size,
        batches.len(),
        config.jobs,
        elapsed,
        &evaluated,
    );

    if let Some(json_path) = &config.report_json {
        report.write_json(json_path)?;
    }
    Ok(report)
}

/// Build threshold-crossing multi-thread equivalence cases (`--mode mt`) so the MT fuzz gate
/// actively exercises every parallel kernel (`faer` wide QR, tall-skinny TSQR, multi-chunk
/// `fixreg-core`, parallel `sort`/`bysort`, `collapse`, `egen`, and `merge`).
fn build_mt_threshold_cases(selector: &SuiteSelector, seed: u64) -> Vec<FuzzCase> {
    use std::collections::{BTreeMap, BTreeSet};

    let want_cmd = |cmd: &str| match selector {
        SuiteSelector::Suite(Suite::All) => true,
        SuiteSelector::Suite(Suite::Iv) => cmd == "ivreghdfe",
        SuiteSelector::Suite(Suite::Ols) => cmd == "regress" || cmd == "reghdfe",
        SuiteSelector::Suite(Suite::Data) => matches!(cmd, "by" | "collapse" | "egen" | "merge"),
        SuiteSelector::Command(name) => name.eq_ignore_ascii_case(cmd),
        _ => false,
    };

    let est_oracle = |extra_scalars: &[&str]| {
        let mut scalar_keys: BTreeSet<String> = [
            "e(N)", "e(df_m)", "e(df_r)", "e(F)", "e(r2)", "e(rmse)", "e(rss)", "e(rank)",
        ]
        .into_iter()
        .map(String::from)
        .collect();
        for s in extra_scalars {
            scalar_keys.insert((*s).to_string());
        }
        OraclePlan {
            scalar_keys,
            matrix_keys: ["e(b)", "e(V)"].into_iter().map(String::from).collect(),
            ..OraclePlan::default()
        }
    };
    let scalar_oracle = |keys: &[&str]| OraclePlan {
        scalar_keys: keys.iter().map(|s| (*s).to_string()).collect(),
        ..OraclePlan::default()
    };

    let mut out = Vec::new();
    let suite_label = selector.label();

    if want_cmd("regress") {
        // 1. Wide QR path (`n=1000, k=16`, `n*k^2 = 256_000 >= PARALLEL_FAER_QR_FLOPS`).
        out.push(FuzzCase {
            case_id: "mt_thresh_regress_wide_qr_1000x16".to_string(),
            command: "regress".to_string(),
            suite_label: suite_label.clone(),
            seed,
            fixture: FixtureId::PanelBase,
            setup_lines: vec![
                "clear".to_string(),
                "set seed 42".to_string(),
                "set obs 1000".to_string(),
                "forvalues j = 1/16 {\n    gen double x`j' = rnormal()\n}".to_string(),
                "gen double y = 1.5 + x1 - 0.5*x2 + 0.25*x16 + rnormal()".to_string(),
            ],
            target_cmd: "regress y x1-x16".to_string(),
            follow_up_lines: vec!["test x2 x3".to_string()],
            follow_up_cmd: Some("test x2 x3".to_string()),
            stress_axes: vec![StressAxis::Baseline],
            oracle: est_oracle(&["r(F)", "r(p)"]),
            auxiliary_files: BTreeMap::new(),
        });
        // 2. Wide QR `noconstant vce(robust)` path (`n=3000, k=16`).
        out.push(FuzzCase {
            case_id: "mt_thresh_regress_wide_qr_nocons_robust".to_string(),
            command: "regress".to_string(),
            suite_label: suite_label.clone(),
            seed,
            fixture: FixtureId::PanelBase,
            setup_lines: vec![
                "clear".to_string(),
                "set obs 3000".to_string(),
                "gen double x1 = sin(_n)/100000".to_string(),
                "forvalues j = 2/16 {\n    gen double x`j' = sin(`j' * _n * 0.013) + cos(_n * `j' * 0.007)\n}".to_string(),
                "gen double y = 0.2*x2 - 0.1*x3 + cos(2*_n)".to_string(),
            ],
            target_cmd: "regress y x1-x16, noconstant vce(robust)".to_string(),
            follow_up_lines: Vec::new(),
            follow_up_cmd: None,
            stress_axes: vec![StressAxis::WeightsXVce],
            oracle: est_oracle(&[]),
            auxiliary_files: BTreeMap::new(),
        });
        // 3. Tall-skinny TSQR path (`n=35000 >= PARALLEL_OLS_ROW_THRESHOLD`, `k=4`).
        out.push(FuzzCase {
            case_id: "mt_thresh_regress_tsqr_35k".to_string(),
            command: "regress".to_string(),
            suite_label: suite_label.clone(),
            seed,
            fixture: FixtureId::PanelBase,
            setup_lines: vec![
                "clear".to_string(),
                "set obs 35000".to_string(),
                "gen double x1 = sin(_n * 0.01)".to_string(),
                "gen double x2 = cos(_n * 0.017)".to_string(),
                "gen double x3 = mod(_n, 97) / 10.0".to_string(),
                "gen double x4 = 2.0*x1 - 3.0*x2".to_string(),
                "gen double w = 1.0 + mod(_n, 4)".to_string(),
                "gen double y = 2.0 + 1.5*x1 - 0.8*x2 + 0.3*x3 + sin(_n)".to_string(),
            ],
            target_cmd: "regress y x1 x2 x3 x4 [aw=w], vce(robust)".to_string(),
            follow_up_lines: Vec::new(),
            follow_up_cmd: None,
            stress_axes: vec![StressAxis::Collinearity, StressAxis::WeightsXVce],
            oracle: est_oracle(&[]),
            auxiliary_files: BTreeMap::new(),
        });
    }

    if want_cmd("ivreghdfe") {
        // Multi-chunk `fixreg-core` IV path (`n=35000 > 2 * CHUNK`).
        out.push(FuzzCase {
            case_id: "mt_thresh_ivreghdfe_35k_2fe".to_string(),
            command: "ivreghdfe".to_string(),
            suite_label: suite_label.clone(),
            seed,
            fixture: FixtureId::PanelBase,
            setup_lines: vec![
                "clear".to_string(),
                "set obs 35000".to_string(),
                "gen long fe1 = mod(_n * 7919, 200) + 1".to_string(),
                "gen long fe2 = mod(_n * 3571, 80) + 1".to_string(),
                "gen double z1 = sin(_n * 0.01) + 0.15*cos(fe1)".to_string(),
                "gen double w1 = cos(_n * 0.02) - 0.1*sin(fe2)".to_string(),
                "gen double x1 = 0.8*z1 + 0.3*w1 + 0.4*sin(_n * 0.05)".to_string(),
                "gen double y = 1.5*x1 - 0.5*w1 + 0.04*fe1 - 0.02*fe2 + sin(_n * 0.05) + 0.2*cos(_n)".to_string(),
            ],
            target_cmd: "ivreghdfe y w1 (x1 = z1), absorb(fe1 fe2) cluster(fe1)".to_string(),
            follow_up_lines: Vec::new(),
            follow_up_cmd: None,
            stress_axes: vec![StressAxis::Baseline],
            oracle: est_oracle(&["e(N_clust)"]),
            auxiliary_files: BTreeMap::new(),
        });
    }

    if want_cmd("reghdfe") {
        // 4. Multi-chunk `fixreg-core` path (`n=35000 > 2 * CHUNK`).
        out.push(FuzzCase {
            case_id: "mt_thresh_reghdfe_35k_2fe".to_string(),
            command: "reghdfe".to_string(),
            suite_label: suite_label.clone(),
            seed,
            fixture: FixtureId::PanelBase,
            setup_lines: vec![
                "clear".to_string(),
                "set obs 35000".to_string(),
                "gen long fe1 = mod(_n * 7919, 200) + 1".to_string(),
                "gen long fe2 = mod(_n * 3571, 80) + 1".to_string(),
                "gen double x1 = sin(_n * 0.01) + 0.2*sin(fe1)".to_string(),
                "gen double x2 = cos(_n * 0.02) - 0.1*cos(fe2)".to_string(),
                "gen double y = 1.2*x1 - 0.7*x2 + 0.05*fe1 - 0.02*fe2 + sin(_n)".to_string(),
            ],
            target_cmd: "reghdfe y x1 x2, absorb(fe1 fe2) vce(cluster fe1)".to_string(),
            follow_up_lines: Vec::new(),
            follow_up_cmd: None,
            stress_axes: vec![StressAxis::Baseline],
            oracle: est_oracle(&["e(N_clust)"]),
            auxiliary_files: BTreeMap::new(),
        });
    }

    if want_cmd("by") {
        // 5. Parallel `sort` / `bysort` (`n=35000 >= PARALLEL_SORT_THRESHOLD`).
        out.push(FuzzCase {
            case_id: "mt_thresh_bysort_35k".to_string(),
            command: "by".to_string(),
            suite_label: suite_label.clone(),
            seed,
            fixture: FixtureId::DataBase,
            setup_lines: vec![
                "clear".to_string(),
                "set obs 35000".to_string(),
                "gen long orig = _n".to_string(),
                "gen long k1 = mod(_n * 7919 + 13, 500)".to_string(),
                "gen double k2 = mod(_n * 3571, 97) / 10.0".to_string(),
                "sort k1 k2, stable".to_string(),
            ],
            target_cmd: "bysort k1 (orig): gen long ridx = _n".to_string(),
            follow_up_lines: vec![
                "quietly summarize orig".to_string(),
                "scalar chk1 = orig[1] + orig[17500] + orig[35000]".to_string(),
                "scalar chk2 = ridx[1] + ridx[17500] + ridx[35000]".to_string(),
            ],
            follow_up_cmd: Some("summarize ridx".to_string()),
            stress_axes: vec![StressAxis::Ties],
            oracle: scalar_oracle(&["r(N)", "r(mean)", "r(sd)", "scalar(chk1)", "scalar(chk2)"]),
            auxiliary_files: BTreeMap::new(),
        });
    }

    if want_cmd("collapse") {
        // 6. Parallel `collapse` (`n=35000 >= PARALLEL_COLLAPSE_THRESHOLD`).
        out.push(FuzzCase {
            case_id: "mt_thresh_collapse_35k".to_string(),
            command: "collapse".to_string(),
            suite_label: suite_label.clone(),
            seed,
            fixture: FixtureId::DataBase,
            setup_lines: vec![
                "clear".to_string(),
                "set obs 35000".to_string(),
                "gen long g = mod(_n * 3571, 200) + 1".to_string(),
                "gen double x = mod(_n * 97, 1000) / 10.0 - 50.0".to_string(),
                "gen double y = sin(_n * 0.01)".to_string(),
            ],
            target_cmd: "collapse (mean) mx=x (sum) sx=x (sd) sdx=x (median) medx=x (min) mnx=x (max) mxx=x (percent) px=x (first) fy=y (last) ly=y, by(g)".to_string(),
            follow_up_lines: vec![
                "scalar c_n = _N".to_string(),
                "scalar c_mx1 = mx[1]".to_string(),
                "scalar c_sx100 = sx[100]".to_string(),
                "scalar c_px200 = px[200]".to_string(),
            ],
            follow_up_cmd: Some("summarize mx".to_string()),
            stress_axes: vec![StressAxis::Baseline],
            oracle: scalar_oracle(&[
                "r(N)",
                "r(mean)",
                "r(sd)",
                "scalar(c_n)",
                "scalar(c_mx1)",
                "scalar(c_sx100)",
                "scalar(c_px200)",
            ]),
            auxiliary_files: BTreeMap::new(),
        });
    }

    if want_cmd("egen") {
        // 7. Parallel `egen` (`n=35000 >= PARALLEL_EGEN_THRESHOLD`, including catastrophic
        //    cancellation `1e16, -1e16, 1` and grouped `mean`/`sd`).
        out.push(FuzzCase {
            case_id: "mt_thresh_egen_35k_cancel".to_string(),
            command: "egen".to_string(),
            suite_label: suite_label.clone(),
            seed,
            fixture: FixtureId::DataBase,
            setup_lines: vec![
                "clear".to_string(),
                "set obs 35000".to_string(),
                "gen long g = mod(_n * 3571, 100) + 1".to_string(),
                "gen double z = 0".to_string(),
                "replace z = 1e16 in 1".to_string(),
                "replace z = -1e16 in 16385".to_string(),
                "replace z = 1 in 16386".to_string(),
                "egen double t_all = total(z)".to_string(),
                "gen double x = mod(_n * 73, 500) / 10.0".to_string(),
            ],
            target_cmd: "egen double gm = mean(x), by(g)".to_string(),
            follow_up_lines: vec![
                "scalar t1 = t_all[1]".to_string(),
                "scalar gm1 = gm[1]".to_string(),
                "scalar gm_mid = gm[17500]".to_string(),
            ],
            follow_up_cmd: Some("summarize gm".to_string()),
            stress_axes: vec![StressAxis::Baseline],
            oracle: scalar_oracle(&[
                "r(N)",
                "r(mean)",
                "r(sd)",
                "scalar(t1)",
                "scalar(gm1)",
                "scalar(gm_mid)",
            ]),
            auxiliary_files: BTreeMap::new(),
        });
    }

    if want_cmd("merge") {
        // 8. Parallel `merge m:1` (`35000 * 6 >= PARALLEL_MERGE_CELL_THRESHOLD`).
        out.push(FuzzCase {
            case_id: "mt_thresh_merge_35k".to_string(),
            command: "merge".to_string(),
            suite_label,
            seed,
            fixture: FixtureId::DataBase,
            setup_lines: vec![
                "clear".to_string(),
                "set obs 5000".to_string(),
                "gen long k = _n".to_string(),
                "gen double u1 = sin(_n)".to_string(),
                "gen double u2 = cos(_n)".to_string(),
                "save \"__mt_lookup.dta\", replace".to_string(),
                "clear".to_string(),
                "set obs 35000".to_string(),
                "gen long id = _n".to_string(),
                "gen long k = mod(_n * 7919, 5500) + 1".to_string(),
                "gen double v1 = _n * 0.5".to_string(),
                "gen double v2 = mod(_n, 17)".to_string(),
                "gen double v3 = mod(_n, 31)".to_string(),
            ],
            target_cmd: "merge m:1 k using \"__mt_lookup.dta\"".to_string(),
            follow_up_lines: vec![
                "sort id".to_string(),
                "scalar m_n = _N".to_string(),
                "scalar m_u1 = u1[1]".to_string(),
            ],
            follow_up_cmd: Some("summarize _merge".to_string()),
            stress_axes: vec![StressAxis::Baseline],
            oracle: scalar_oracle(&["r(N)", "r(mean)", "scalar(m_n)", "scalar(m_u1)"]),
            auxiliary_files: BTreeMap::new(),
        });
    }

    out
}

/// True iff `case` runs `import delimited` without an explicit `encoding(...)` option over
/// proven pure-ASCII auxiliary fixture bytes (where Stata's ICU `ucsdet` guesses arbitrary
/// ASCII supersets such as `ISO-8859-9` / `ISO-8859-1`).
fn case_is_ascii_autodetect_import(case: &FuzzCase) -> bool {
    if case.command != "import_delimited" {
        return false;
    }
    let lower_cmd = case.target_cmd.to_ascii_lowercase();
    if let Some((_, opts)) = lower_cmd.split_once(',') {
        // Any `enc*(` option requests an explicit encoding, so `r(encoding)` must match strictly.
        for tok in opts.split(|c: char| c.is_whitespace() || c == '(' || c == ')') {
            if tok.len() >= 3 && "encoding".starts_with(tok) {
                return false;
            }
        }
    }
    if !case.setup_lines.iter().all(|l| l.is_ascii()) || !case.target_cmd.is_ascii() {
        return false;
    }
    let files = case.repro_auxiliary_files();
    !files.is_empty() && files.iter().all(|(_, bytes)| bytes.is_ascii())
}
