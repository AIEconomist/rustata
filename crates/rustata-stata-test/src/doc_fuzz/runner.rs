//! Fast batched `.do` harness executing 25–50 cases per engine process under OS confinement.
//!
//! Supports all three execution modes:
//! - `live`: `stata-se` 19.5 (batched Mata JSONL oracle) vs `rustata-cli` (`__diff-capture`)
//! - `diff`: `rustata-cli` baseline vs `rustata-cli` candidate (`--rtol 1e-12 --atol 1e-12`)
//! - `mt`: `rustata-cli` single-thread (`RAYON_NUM_THREADS=1`) vs multi-thread (`RAYON_NUM_THREADS=N`)

use std::collections::BTreeMap;
use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};
use std::thread;

use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::DifferentialError;
use crate::doc_fuzz::generator::FuzzBatch;
use crate::doc_fuzz::oracle::{
    CaseObservation, ColumnOracle, DatasetOracleSummary, OracleCell, OraclePlan,
};
use crate::driver::{
    ConfinedCommand, LocalStataEngine, Sandbox, Stage, read_stage_output, run_confined, safe_fs,
};
use crate::schema::{CapturedObservation, DiffCase, MissingTag, ScalarValue, StripedMatrix};

const DIFF_CAPTURE_PROTOCOL_VERSION: u32 = 2;
const FILE_RUSTATA_REQ: &str = "__fz_diffcap_req.json";
const FILE_RUSTATA_RESP: &str = "__fz_diffcap_resp.json";
const FILE_RUSTATA_STDOUT: &str = "__fz_cli_stdout.txt";
const FILE_RUSTATA_STDERR: &str = "__fz_cli_stderr.txt";

const FILE_STATA_BATCH_DO: &str = "__fz_batch.do";
const FILE_STATA_BATCH_LOG: &str = "__fz_batch.log";
const FILE_STATA_STDERR: &str = "__fz_stata_stderr.txt";
const FILE_STATA_JSONL: &str = "__fz_out.jsonl";
const FILE_STATA_DONE: &str = "__fz_done.txt";

/// Default per-batch timeout in seconds.
pub const DEFAULT_BATCH_TIMEOUT_SECS: u64 = 180;

#[derive(Debug, Error)]
pub enum RunnerError {
    #[error("differential driver error: {0}")]
    Differential(#[from] DifferentialError),

    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),

    #[error("JSON error: {0}")]
    Json(#[from] serde_json::Error),

    #[error("engine {engine} batch {batch_index} failed: {message}")]
    BatchFailed {
        engine: String,
        batch_index: usize,
        message: String,
    },
}

/// Configuration for running one side (baseline or candidate) of a fuzz comparison.
#[derive(Debug, Clone)]
pub enum EngineSpec {
    /// Live local Stata (`stata-se -q -b`) via batched Mata JSONL exporter.
    Stata { binary: PathBuf },
    /// `rustata-cli` via batched `__diff-capture`, optionally pinning `RAYON_NUM_THREADS`.
    Rustata {
        binary: PathBuf,
        rayon_threads: Option<usize>,
        label: String,
    },
}

impl EngineSpec {
    #[must_use]
    pub fn label(&self) -> &str {
        match self {
            Self::Stata { .. } => "stata-se",
            Self::Rustata { label, .. } => label,
        }
    }

    pub fn resolve_live_stata(explicit: Option<&Path>) -> Result<Self, RunnerError> {
        let binary = match explicit {
            Some(p) => {
                if !p.is_file() {
                    return Err(RunnerError::BatchFailed {
                        engine: "stata-se".to_string(),
                        batch_index: 0,
                        message: format!("Stata binary not found at {}", p.display()),
                    });
                }
                p.to_path_buf()
            }
            None => LocalStataEngine::resolve_binary()?,
        };
        Ok(Self::Stata { binary })
    }
}

/// Paired `(reference_observations, candidate_observations)` returned for one [`FuzzBatch`].
pub type PairedBatchObs = (Vec<CaseObservation>, Vec<CaseObservation>);

/// Execute all batches against both `reference` and `candidate` engines (with up to `jobs` parallel
/// batch workers). Returns paired `(reference_observations, candidate_observations)` aligned 1:1
/// with `batches`.
pub fn execute_batches_paired(
    batches: &[FuzzBatch],
    reference: &EngineSpec,
    candidate: &EngineSpec,
    jobs: usize,
    timeout_secs: u64,
) -> Result<Vec<PairedBatchObs>, RunnerError> {
    if batches.is_empty() {
        return Ok(Vec::new());
    }
    let workers = jobs.max(1).min(batches.len());
    if workers == 1 {
        let mut out = Vec::with_capacity(batches.len());
        for batch in batches {
            let ref_obs = execute_batch(batch, reference, timeout_secs)?;
            let cand_obs = execute_batch(batch, candidate, timeout_secs)?;
            out.push((ref_obs, cand_obs));
        }
        return Ok(out);
    }

    // Parallel worker pool over batches using std::thread::scope (zero external crate deps).
    let next_idx = std::sync::atomic::AtomicUsize::new(0);
    let results_mutex: std::sync::Mutex<Vec<Option<Result<PairedBatchObs, RunnerError>>>> =
        std::sync::Mutex::new((0..batches.len()).map(|_| None).collect());

    thread::scope(|scope| {
        for _ in 0..workers {
            scope.spawn(|| {
                loop {
                    let i = next_idx.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                    if i >= batches.len() {
                        break;
                    }
                    let batch = &batches[i];
                    let res = execute_batch(batch, reference, timeout_secs).and_then(|r| {
                        let c = execute_batch(batch, candidate, timeout_secs)?;
                        Ok((r, c))
                    });
                    let mut guard = results_mutex.lock().expect("results mutex poisoned");
                    guard[i] = Some(res);
                }
            });
        }
    });

    let slots = results_mutex.into_inner().expect("results mutex poisoned");
    let mut out = Vec::with_capacity(batches.len());
    for (idx, slot) in slots.into_iter().enumerate() {
        let res = slot.ok_or_else(|| RunnerError::BatchFailed {
            engine: "pool".to_string(),
            batch_index: idx,
            message: "worker did not produce batch result".to_string(),
        })??;
        out.push(res);
    }
    Ok(out)
}

/// Execute one [`FuzzBatch`] on a single engine and return one [`CaseObservation`] per case.
pub fn execute_batch(
    batch: &FuzzBatch,
    engine: &EngineSpec,
    timeout_secs: u64,
) -> Result<Vec<CaseObservation>, RunnerError> {
    match engine {
        EngineSpec::Rustata {
            binary,
            rayon_threads,
            label,
        } => execute_batch_rustata(batch, binary, *rayon_threads, label, timeout_secs),
        EngineSpec::Stata { binary } => execute_batch_stata(batch, binary, timeout_secs),
    }
}

// =============================================================================
// Rustata CLI batched `__diff-capture` runner
// =============================================================================

#[derive(Debug, Serialize)]
struct FuzzWireRequest<'a> {
    protocol_version: u32,
    case_id: String,
    working_directory: &'a Path,
    segments: Vec<FuzzWireSegment>,
    capture: FuzzWireCaptureSpec,
    restricted: bool,
    admitted_sources: BTreeMap<String, String>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    allow_shell: bool,
}

#[derive(Debug, Serialize)]
struct FuzzWireSegment {
    source: String,
    checkpoint: bool,
    capture_terminal: bool,
    starts_in_semicolon_delimit: bool,
}

#[derive(Debug, Serialize)]
struct FuzzWireCaptureSpec {
    required_scalars: Vec<String>,
    required_matrices: Vec<String>,
    require_sample: bool,
    compare_dataset: bool,
    capture_output_files: Vec<String>,
}

#[derive(Debug, Deserialize)]
struct FuzzWireResponse {
    protocol_version: u32,
    checkpoints: Vec<CapturedObservation>,
    state_error: Option<String>,
}

fn execute_batch_rustata(
    batch: &FuzzBatch,
    binary: &Path,
    rayon_threads: Option<usize>,
    label: &str,
    timeout_secs: u64,
) -> Result<Vec<CaseObservation>, RunnerError> {
    let fail = |message: String| RunnerError::BatchFailed {
        engine: label.to_string(),
        batch_index: batch.batch_index,
        message,
    };

    let sandbox = Sandbox::resolve_for_mode(label)?;
    let stage = Stage::new()?;
    for (rel, bytes) in &batch.auxiliary_files {
        safe_fs::write_beneath(stage.path(), rel, bytes, 0o444)?;
    }

    let mut segments = Vec::new();
    if !batch.fixtures.is_empty() {
        segments.push(FuzzWireSegment {
            source: render_fixture_setup_script(&batch.fixtures),
            checkpoint: false,
            capture_terminal: false,
            starts_in_semicolon_delimit: false,
        });
    }

    // Track (case_idx, is_followup) for every checkpoint segment.
    let mut checkpoint_map: Vec<(usize, bool)> = Vec::new();
    for (case_idx, case) in batch.cases.iter().enumerate() {
        segments.push(FuzzWireSegment {
            source: case.batch_primary_segment(),
            checkpoint: true,
            capture_terminal: true,
            starts_in_semicolon_delimit: false,
        });
        checkpoint_map.push((case_idx, false));
        if let Some(fu) = case.batch_followup_segment() {
            segments.push(FuzzWireSegment {
                source: fu,
                checkpoint: true,
                capture_terminal: true,
                starts_in_semicolon_delimit: false,
            });
            checkpoint_map.push((case_idx, true));
        }
    }

    let request = FuzzWireRequest {
        protocol_version: DIFF_CAPTURE_PROTOCOL_VERSION,
        case_id: format!("fuzz_batch_{}", batch.batch_index),
        working_directory: stage.path(),
        segments,
        capture: FuzzWireCaptureSpec {
            required_scalars: batch.union_oracle.scalar_keys.iter().cloned().collect(),
            required_matrices: batch.union_oracle.matrix_keys.iter().cloned().collect(),
            require_sample: batch.union_oracle.check_e_sample,
            compare_dataset: batch.union_oracle.check_dataset,
            capture_output_files: Vec::new(),
        },
        restricted: true,
        admitted_sources: BTreeMap::new(),
        allow_shell: batch.cases.iter().any(|c| c.command == "shell"),
    };

    let req_path = stage.path().join(FILE_RUSTATA_REQ);
    let resp_path = stage.path().join(FILE_RUSTATA_RESP);
    safe_fs::write_beneath(
        stage.path(),
        FILE_RUSTATA_REQ,
        &serde_json::to_vec(&request)?,
        0o444,
    )?;

    let effective_threads = rayon_threads.unwrap_or(1).max(1);
    let threads_str = effective_threads.to_string();
    let envs = vec![
        (
            OsString::from("RUSTATA_STATE_ROOT"),
            stage.state_root().into_os_string(),
        ),
        (OsString::from("TMPDIR"), stage.statatmp().into_os_string()),
        (
            OsString::from("RUSTATA_THREADS"),
            OsString::from(&threads_str),
        ),
        (
            OsString::from("RAYON_NUM_THREADS"),
            OsString::from(&threads_str),
        ),
    ];

    let command = ConfinedCommand {
        program: binary.to_path_buf(),
        args: vec![
            OsString::from("__diff-capture"),
            OsString::from("--request"),
            req_path.into_os_string(),
            OsString::from("--response"),
            resp_path.into_os_string(),
        ],
        envs,
        stdout: Some(stage.path().join(FILE_RUSTATA_STDOUT)),
        stderr: stage.path().join(FILE_RUSTATA_STDERR),
    };

    let status = run_confined(&sandbox, &stage, &command, timeout_secs, label)?;
    let stderr_tail = read_stage_output(stage.path(), FILE_RUSTATA_STDERR)
        .ok()
        .flatten()
        .map(|b| {
            let s = String::from_utf8_lossy(&b).into_owned();
            let lines: Vec<&str> = s.lines().collect();
            crate::driver::bounded_diagnostic(&lines).unwrap_or_default()
        })
        .unwrap_or_default();

    let raw = match read_stage_output(stage.path(), FILE_RUSTATA_RESP) {
        Ok(Some(bytes)) => String::from_utf8(bytes)
            .map_err(|e| fail(format!("non-UTF-8 __diff-capture response: {e}")))?,
        Ok(None) => {
            return Err(fail(format!(
                "rustata-cli exited with {status} without response; stderr: {stderr_tail}"
            )));
        }
        Err(e) => return Err(fail(format!("cannot read __diff-capture response: {e}"))),
    };

    let resp: FuzzWireResponse = serde_json::from_str(&raw)?;
    if let Some(err) = resp.state_error {
        return Err(fail(format!("state persistence error: {err}")));
    }
    if !status.success() {
        return Err(fail(format!(
            "rustata-cli exited with {status}; stderr: {stderr_tail}"
        )));
    }
    if resp.protocol_version != DIFF_CAPTURE_PROTOCOL_VERSION
        || resp.checkpoints.len() != checkpoint_map.len()
    {
        return Err(fail(format!(
            "checkpoint count mismatch: got {} expected {}",
            resp.checkpoints.len(),
            checkpoint_map.len()
        )));
    }

    let mut observations: Vec<Option<CaseObservation>> = vec![None; batch.cases.len()];
    for (ckpt, &(case_idx, is_followup)) in resp.checkpoints.iter().zip(&checkpoint_map) {
        let case = &batch.cases[case_idx];
        let mapped = CaseObservation::from_captured(ckpt, &case.oracle);
        if is_followup {
            if let Some(parent) = observations[case_idx].as_mut() {
                parent.follow_up = Some(Box::new(mapped));
            }
        } else {
            observations[case_idx] = Some(mapped);
        }
    }

    observations
        .into_iter()
        .enumerate()
        .map(|(i, opt)| {
            opt.ok_or_else(|| fail(format!("missing primary observation for case index {i}")))
        })
        .collect()
}

// =============================================================================
// Live Stata 19.5 batched Mata JSONL runner
// =============================================================================

#[derive(Debug, Deserialize)]
struct StataJsonlRecord {
    idx: usize,
    observed_rc: i32,
    scalars: BTreeMap<String, ScalarValue>,
    matrices: BTreeMap<String, StripedMatrix>,
    sample: Option<Vec<bool>>,
    dataset: Option<StataWireDataset>,
}

#[derive(Debug, Deserialize)]
struct StataWireDataset {
    n_obs: usize,
    columns: Vec<StataWireColumn>,
}

#[derive(Debug, Deserialize)]
struct StataWireColumn {
    name: String,
    is_string: bool,
    cells: Vec<StataWireCell>,
}

#[derive(Debug, Deserialize)]
#[serde(tag = "kind", content = "value", rename_all = "snake_case")]
enum StataWireCell {
    Finite(f64),
    Missing(MissingTag),
    Str(String),
}

fn execute_batch_stata(
    batch: &FuzzBatch,
    binary: &Path,
    timeout_secs: u64,
) -> Result<Vec<CaseObservation>, RunnerError> {
    let fail = |message: String| RunnerError::BatchFailed {
        engine: "stata-se".to_string(),
        batch_index: batch.batch_index,
        message,
    };

    let sandbox = Sandbox::resolve("local-stata", true)?;
    let mut stage = Stage::new()?;
    for (rel, bytes) in &batch.auxiliary_files {
        safe_fs::write_beneath(stage.path(), rel, bytes, 0o444)?;
    }
    if !batch.union_oracle.required_addons.is_empty() {
        let addon_case = DiffCase::new("fuzz_ssc_stage", "* @OBSERVE\n")
            .require_addons(batch.union_oracle.required_addons.iter().cloned());
        stage.stage_case_reference_ssc(&addon_case)?;
    }

    let (batch_script, checkpoint_map) = render_stata_batch_script(stage.path(), batch);
    fs::write(stage.path().join(FILE_STATA_BATCH_DO), batch_script)?;

    let command = ConfinedCommand {
        program: binary.to_path_buf(),
        args: vec![
            OsString::from("-q"),
            OsString::from("-b"),
            OsString::from("do"),
            OsString::from(FILE_STATA_BATCH_DO),
        ],
        envs: vec![
            (
                OsString::from("STATATMP"),
                stage.statatmp().into_os_string(),
            ),
            (OsString::from("TMPDIR"), stage.statatmp().into_os_string()),
        ],
        stdout: None,
        stderr: stage.path().join(FILE_STATA_STDERR),
    };

    let status = run_confined(&sandbox, &stage, &command, timeout_secs, "local-stata")?;
    let done_present = read_stage_output(stage.path(), FILE_STATA_DONE)
        .ok()
        .flatten()
        .is_some();
    if !status.success() || !done_present {
        let log_lines = read_stage_output(stage.path(), FILE_STATA_BATCH_LOG)
            .ok()
            .flatten()
            .map(|b| String::from_utf8_lossy(&b).lines().count())
            .unwrap_or(0);
        return Err(fail(format!(
            "stata-se batch did not complete cleanly (status={status}, done_marker={done_present}, log_lines={log_lines})"
        )));
    }

    let jsonl_bytes = read_stage_output(stage.path(), FILE_STATA_JSONL)
        .map_err(|e| fail(format!("cannot read {FILE_STATA_JSONL}: {e}")))?
        .ok_or_else(|| fail(format!("missing {FILE_STATA_JSONL}")))?;
    let jsonl_text = String::from_utf8(jsonl_bytes)
        .map_err(|e| fail(format!("non-UTF-8 {FILE_STATA_JSONL}: {e}")))?;

    let mut records: BTreeMap<usize, StataJsonlRecord> = BTreeMap::new();
    for (line_no, line) in jsonl_text.lines().enumerate() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let rec: StataJsonlRecord = serde_json::from_str(trimmed).map_err(|e| {
            fail(format!(
                "malformed JSONL record on line {}: {e}",
                line_no + 1
            ))
        })?;
        records.insert(rec.idx, rec);
    }

    if records.len() != checkpoint_map.len() {
        return Err(fail(format!(
            "JSONL record count mismatch: got {} expected {}",
            records.len(),
            checkpoint_map.len()
        )));
    }

    let mut observations: Vec<Option<CaseObservation>> = vec![None; batch.cases.len()];
    for (ckpt_idx, &(case_idx, is_followup)) in checkpoint_map.iter().enumerate() {
        let rec = records
            .remove(&ckpt_idx)
            .ok_or_else(|| fail(format!("missing JSONL checkpoint {ckpt_idx}")))?;
        let case = &batch.cases[case_idx];
        let obs = stata_record_to_observation(rec, &case.oracle);
        if is_followup {
            if let Some(parent) = observations[case_idx].as_mut() {
                parent.follow_up = Some(Box::new(obs));
            }
        } else {
            observations[case_idx] = Some(obs);
        }
    }

    observations
        .into_iter()
        .enumerate()
        .map(|(i, opt)| {
            opt.ok_or_else(|| fail(format!("missing primary observation for case index {i}")))
        })
        .collect()
}

fn stata_record_to_observation(rec: StataJsonlRecord, plan: &OraclePlan) -> CaseObservation {
    let dataset = rec.dataset.map(|ds| {
        let columns = ds
            .columns
            .into_iter()
            .filter(|c| !c.name.starts_with("__fz_"))
            .map(|c| {
                let cells = c
                    .cells
                    .into_iter()
                    .map(|cell| match cell {
                        StataWireCell::Finite(v) => OracleCell::Finite(v),
                        StataWireCell::Missing(m) => OracleCell::Missing(m),
                        StataWireCell::Str(s) => OracleCell::Str(s),
                    })
                    .collect();
                ColumnOracle::new(c.name, c.is_string, cells)
            })
            .collect();
        DatasetOracleSummary {
            n_obs: ds.n_obs,
            columns,
        }
    });

    let full = CaseObservation {
        observed_rc: rec.observed_rc,
        completed: true,
        scalars: rec.scalars,
        matrices: rec.matrices,
        sample: rec.sample,
        dataset,
        follow_up: None,
    };
    full.scoped_to_plan(plan)
}

fn render_fixture_setup_script(fixtures: &[crate::doc_fuzz::fixtures::FixtureId]) -> String {
    let mut s = String::new();
    for fix in fixtures {
        if let Some(dta) = fix.stage_dta_name() {
            s.push_str(fix.builder_script());
            if !s.ends_with('\n') {
                s.push('\n');
            }
            s.push_str(&format!("quietly save \"{dta}\", replace\n"));
        }
    }
    s.push_str("clear\n");
    s
}

fn mata_str(s: &str) -> String {
    let mut out = String::from("\"");
    for ch in s.chars() {
        match ch {
            '"' => out.push_str("\" + char(34) + \""),
            '\\' => out.push_str("\" + char(92) + \""),
            _ => out.push(ch),
        }
    }
    out.push('"');
    out
}

fn stata_path(p: &Path) -> String {
    p.to_string_lossy().replace('\\', "/")
}

/// Render ONE batched `.do` script for `stata-se` with a single Mata JSONL exporter defined once.
pub(crate) fn render_stata_batch_script(
    workdir: &Path,
    batch: &FuzzBatch,
) -> (String, Vec<(usize, bool)>) {
    let out_jsonl = stata_path(&workdir.join(FILE_STATA_JSONL));
    let done_txt = stata_path(&workdir.join(FILE_STATA_DONE));

    let mut s = String::new();
    s.push_str("set more off\n");
    s.push_str("set linesize 255\n");
    s.push_str("mata:\n");
    s.push_str(MATA_JSONL_EXPORTER_HEADER);

    // Emit union scalar key list ONCE into `__fz_skeys()`.
    s.push_str("string rowvector __fz_skeys()\n{\n    string rowvector k\n    k = J(1, 0, \"\")\n");
    for key in &batch.union_oracle.scalar_keys {
        s.push_str(&format!("    k = k, {}\n", mata_str(key)));
    }
    s.push_str("    return(k)\n}\n\n");

    // Emit union matrix key list ONCE into `__fz_mkeys()`.
    s.push_str("string rowvector __fz_mkeys()\n{\n    string rowvector k\n    k = J(1, 0, \"\")\n");
    for key in &batch.union_oracle.matrix_keys {
        s.push_str(&format!("    k = k, {}\n", mata_str(key)));
    }
    s.push_str("    return(k)\n}\n\n");
    s.push_str(MATA_JSONL_EXPORTER_BODY);
    s.push_str("end\n\n");

    // Truncate output JSONL file before cases run.
    s.push_str(&format!(
        "quietly mata: __fz_reset_file({})\n",
        mata_str(&out_jsonl)
    ));

    // Materialize shared fixtures ONCE for the entire batch.
    if !batch.fixtures.is_empty() {
        s.push_str(&render_fixture_setup_script(&batch.fixtures));
    }

    let mut checkpoint_map: Vec<(usize, bool)> = Vec::new();
    let mut ckpt_idx = 0usize;

    for (case_idx, case) in batch.cases.iter().enumerate() {
        s.push_str(&format!(
            "\n* === CASE {} ({}) ===\n",
            case_idx, case.case_id
        ));
        s.push_str(&case.batch_primary_segment());
        s.push('\n');
        s.push_str("local __fz_rc = _rc\n");
        let want_sample = i32::from(case.oracle.check_e_sample);
        let want_dataset = i32::from(case.oracle.check_dataset);
        s.push_str(&format!(
            "quietly mata: __fz_emit({ckpt_idx}, strtoreal(st_local(\"__fz_rc\")), {want_sample}, {want_dataset}, {})\n",
            mata_str(&out_jsonl)
        ));
        checkpoint_map.push((case_idx, false));
        ckpt_idx += 1;

        if let Some(fu) = case.batch_followup_segment() {
            s.push_str(&fu);
            s.push('\n');
            s.push_str("local __fz_rc = _rc\n");
            s.push_str(&format!(
                "quietly mata: __fz_emit({ckpt_idx}, strtoreal(st_local(\"__fz_rc\")), {want_sample}, 0, {})\n",
                mata_str(&out_jsonl)
            ));
            checkpoint_map.push((case_idx, true));
            ckpt_idx += 1;
        }
    }

    // Write terminal done marker LAST.
    s.push_str(&format!(
        "\nquietly mata: __fz_write_done({})\n",
        mata_str(&done_txt)
    ));
    (s, checkpoint_map)
}

const MATA_JSONL_EXPORTER_HEADER: &str = r#"
string scalar __fz_jstr(string scalar s)
{
    real rowvector bytes
    real scalar i, n, b
    string scalar out
    bytes = ascii(s)
    n = cols(bytes)
    out = char(34)
    for (i = 1; i <= n; i++) {
        b = bytes[i]
        if (b == 34) out = out + char(92) + char(34)
        else if (b == 92) out = out + char(92) + char(92)
        else if (b == 8) out = out + char(92) + "b"
        else if (b == 12) out = out + char(92) + "f"
        else if (b == 10) out = out + char(92) + "n"
        else if (b == 13) out = out + char(92) + "r"
        else if (b == 9) out = out + char(92) + "t"
        else if (b < 32) out = out + sprintf("%su%04x", char(92), b)
        else out = out + char(b)
    }
    return(out + char(34))
}

string scalar __fz_mtag(real scalar v)
{
    if (v == .) return(".")
    if (v == .a) return(".a")
    if (v == .b) return(".b")
    if (v == .c) return(".c")
    if (v == .d) return(".d")
    if (v == .e) return(".e")
    if (v == .f) return(".f")
    if (v == .g) return(".g")
    if (v == .h) return(".h")
    if (v == .i) return(".i")
    if (v == .j) return(".j")
    if (v == .k) return(".k")
    if (v == .l) return(".l")
    if (v == .m) return(".m")
    if (v == .n) return(".n")
    if (v == .o) return(".o")
    if (v == .p) return(".p")
    if (v == .q) return(".q")
    if (v == .r) return(".r")
    if (v == .s) return(".s")
    if (v == .t) return(".t")
    if (v == .u) return(".u")
    if (v == .v) return(".v")
    if (v == .w) return(".w")
    if (v == .x) return(".x")
    if (v == .y) return(".y")
    if (v == .z) return(".z")
    return(".")
}

string scalar __fz_jnum(real scalar v)
{
    string scalar txt
    txt = strtrim(sprintf("%24.17g", v))
    if (substr(txt, 1, 1) == ".") txt = "0" + txt
    else if (substr(txt, 1, 2) == "-.") txt = "-0." + substr(txt, 3, .)
    return(txt)
}

string scalar __fz_jncell(real scalar v)
{
    string scalar q
    q = char(34)
    if (missing(v)) {
        return("{" + q + "kind" + q + ":" + q + "missing" + q + "," + q + "value" + q + ":" + __fz_jstr(__fz_mtag(v)) + "}")
    }
    return("{" + q + "kind" + q + ":" + q + "finite" + q + "," + q + "value" + q + ":" + __fz_jnum(v) + "}")
}

string scalar __fz_jscalar_num(real scalar v)
{
    string scalar q
    q = char(34)
    if (missing(v)) {
        return("{" + q + "kind" + q + ":" + q + "missing" + q + "," + q + "value" + q + ":" + __fz_jstr(__fz_mtag(v)) + "}")
    }
    return("{" + q + "kind" + q + ":" + q + "float" + q + "," + q + "value" + q + ":" + __fz_jnum(v) + "}")
}

string scalar __fz_jscalar_str(string scalar s)
{
    string scalar q
    q = char(34)
    return("{" + q + "kind" + q + ":" + q + "string" + q + "," + q + "value" + q + ":" + __fz_jstr(s) + "}")
}

string scalar __fz_jstripes(string matrix st)
{
    real scalar i, n
    string scalar out
    n = rows(st)
    out = "["
    for (i = 1; i <= n; i++) {
        if (i > 1) out = out + ","
        out = out + "[" + __fz_jstr(st[i, 1]) + "," + __fz_jstr(st[i, 2]) + "]"
    }
    return(out + "]")
}

string scalar __fz_jmatrix(string scalar fullname)
{
    real matrix m
    string matrix rs, cs
    real scalar r, c, nr, nc, first
    string scalar q, out
    q = char(34)
    m = st_matrix(fullname)
    rs = st_matrixrowstripe(fullname)
    cs = st_matrixcolstripe(fullname)
    nr = rows(m)
    nc = cols(m)
    out = "{" + q + "rows" + q + ":" + sprintf("%g", nr)
    out = out + "," + q + "cols" + q + ":" + sprintf("%g", nc)
    out = out + "," + q + "row_stripes" + q + ":" + __fz_jstripes(rs)
    out = out + "," + q + "col_stripes" + q + ":" + __fz_jstripes(cs)
    out = out + "," + q + "values" + q + ":["
    first = 1
    for (r = 1; r <= nr; r++) {
        for (c = 1; c <= nc; c++) {
            if (!first) out = out + ","
            first = 0
            out = out + __fz_jncell(m[r, c])
        }
    }
    return(out + "]}")
}

string scalar __fz_jdataset()
{
    real scalar nobs, nvars, v, i, first_col
    string scalar q, out, vname
    real colvector ncol
    string colvector scol
    q = char(34)
    nobs = st_nobs()
    nvars = st_nvar()
    out = "{" + q + "n_obs" + q + ":" + sprintf("%g", nobs) + "," + q + "columns" + q + ":["
    first_col = 1
    for (v = 1; v <= nvars; v++) {
        vname = st_varname(v)
        if (substr(vname, 1, 5) == "__fz_") continue
        if (!first_col) out = out + ","
        first_col = 0
        if (st_isstrvar(v)) {
            out = out + "{" + q + "name" + q + ":" + __fz_jstr(vname) + "," + q + "is_string" + q + ":true," + q + "cells" + q + ":["
            if (nobs > 0) {
                scol = st_sdata(., v)
                for (i = 1; i <= nobs; i++) {
                    if (i > 1) out = out + ","
                    out = out + "{" + q + "kind" + q + ":" + q + "str" + q + "," + q + "value" + q + ":" + __fz_jstr(scol[i]) + "}"
                }
            }
            out = out + "]}"
        } else {
            out = out + "{" + q + "name" + q + ":" + __fz_jstr(vname) + "," + q + "is_string" + q + ":false," + q + "cells" + q + ":["
            if (nobs > 0) {
                ncol = st_data(., v)
                for (i = 1; i <= nobs; i++) {
                    if (i > 1) out = out + ","
                    out = out + __fz_jncell(ncol[i])
                }
            }
            out = out + "]}"
        }
    }
    return(out + "]}")
}
"#;

const MATA_JSONL_EXPORTER_BODY: &str = r#"
void __fz_reset_file(string scalar path)
{
    real scalar fh
    fh = fopen(path, "w")
    fclose(fh)
}

void __fz_write_done(string scalar path)
{
    real scalar fh
    fh = fopen(path, "w")
    fwrite(fh, "OK" + char(10))
    fclose(fh)
}

void __fz_emit(real scalar idx, real scalar obs_rc, real scalar want_sample, real scalar want_dataset, string scalar out_path)
{
    string scalar q, scalars_json, mats_json, sample_json, ds_json, line, key, inner, tmpvar
    string rowvector skeys, mkeys
    string colvector e_nums, e_macs, e_mats, r_nums, r_macs, r_mats
    real scalar i, first_s, first_m, has_est, nobs, rc, fh
    real colvector samp
    q = char(34)

    e_nums = st_dir("e()", "numscalar", "*")
    e_macs = st_dir("e()", "macro", "*")
    e_mats = st_dir("e()", "matrix", "*")
    r_nums = st_dir("r()", "numscalar", "*")
    r_macs = st_dir("r()", "macro", "*")
    r_mats = st_dir("r()", "matrix", "*")

    skeys = __fz_skeys()
    scalars_json = "{"
    first_s = 1
    for (i = 1; i <= cols(skeys); i++) {
        key = skeys[i]
        if (substr(key, 1, 2) == "e(" & substr(key, strlen(key), 1) == ")") {
            inner = substr(key, 3, strlen(key) - 3)
            if (anyof(e_nums, inner)) {
                if (!first_s) scalars_json = scalars_json + ","
                first_s = 0
                scalars_json = scalars_json + __fz_jstr(key) + ":" + __fz_jscalar_num(st_numscalar(key))
            } else if (anyof(e_macs, inner)) {
                if (!first_s) scalars_json = scalars_json + ","
                first_s = 0
                scalars_json = scalars_json + __fz_jstr(key) + ":" + __fz_jscalar_str(st_global(key))
            }
        } else if (substr(key, 1, 2) == "r(" & substr(key, strlen(key), 1) == ")") {
            inner = substr(key, 3, strlen(key) - 3)
            if (anyof(r_nums, inner)) {
                if (!first_s) scalars_json = scalars_json + ","
                first_s = 0
                scalars_json = scalars_json + __fz_jstr(key) + ":" + __fz_jscalar_num(st_numscalar(key))
            } else if (anyof(r_macs, inner)) {
                if (!first_s) scalars_json = scalars_json + ","
                first_s = 0
                scalars_json = scalars_json + __fz_jstr(key) + ":" + __fz_jscalar_str(st_global(key))
            }
        } else if (substr(key, 1, 7) == "scalar(" & substr(key, strlen(key), 1) == ")") {
            inner = substr(key, 8, strlen(key) - 8)
            if (rows(st_numscalar(inner)) > 0) {
                if (!first_s) scalars_json = scalars_json + ","
                first_s = 0
                scalars_json = scalars_json + __fz_jstr(key) + ":" + __fz_jscalar_num(st_numscalar(inner))
            } else if (rows(st_strscalar(inner)) > 0) {
                if (!first_s) scalars_json = scalars_json + ","
                first_s = 0
                scalars_json = scalars_json + __fz_jstr(key) + ":" + __fz_jscalar_str(st_strscalar(inner))
            }
        }
    }
    scalars_json = scalars_json + "}"

    mkeys = __fz_mkeys()
    mats_json = "{"
    first_m = 1
    for (i = 1; i <= cols(mkeys); i++) {
        key = mkeys[i]
        if (substr(key, 1, 2) == "e(" & substr(key, strlen(key), 1) == ")") {
            inner = substr(key, 3, strlen(key) - 3)
            if (anyof(e_mats, inner)) {
                if (!first_m) mats_json = mats_json + ","
                first_m = 0
                mats_json = mats_json + __fz_jstr(key) + ":" + __fz_jmatrix(key)
            }
        } else if (substr(key, 1, 2) == "r(" & substr(key, strlen(key), 1) == ")") {
            inner = substr(key, 3, strlen(key) - 3)
            if (anyof(r_mats, inner)) {
                if (!first_m) mats_json = mats_json + ","
                first_m = 0
                mats_json = mats_json + __fz_jstr(key) + ":" + __fz_jmatrix(key)
            }
        } else if (rows(st_matrix(key)) > 0) {
            if (!first_m) mats_json = mats_json + ","
            first_m = 0
            mats_json = mats_json + __fz_jstr(key) + ":" + __fz_jmatrix(key)
        }
    }
    mats_json = mats_json + "}"

    if (want_dataset == 1 & obs_rc == 0) {
        ds_json = __fz_jdataset()
    } else {
        ds_json = "null"
    }

    if (want_sample == 1 & obs_rc == 0) {
        has_est = (rows(st_dir("e()", "matrix", "b")) > 0) | (st_global("e(cmd)") != "")
        if (has_est) {
            nobs = st_nobs()
            if (nobs == 0) {
                sample_json = "[]"
            } else {
                tmpvar = st_tempname()
                rc = _stata("quietly generate byte " + tmpvar + " = e(sample)")
                if (rc == 0) {
                    samp = st_data(., tmpvar)
                    (void) _stata("quietly drop " + tmpvar)
                    sample_json = "["
                    for (i = 1; i <= nobs; i++) {
                        if (i > 1) sample_json = sample_json + ","
                        sample_json = sample_json + (samp[i] == 1 ? "true" : "false")
                    }
                    sample_json = sample_json + "]"
                } else {
                    sample_json = "null"
                }
            }
        } else {
            sample_json = "null"
        }
    } else {
        sample_json = "null"
    }

    line = "{" + q + "idx" + q + ":" + sprintf("%g", idx)
    line = line + "," + q + "observed_rc" + q + ":" + sprintf("%g", obs_rc)
    line = line + "," + q + "scalars" + q + ":" + scalars_json
    line = line + "," + q + "matrices" + q + ":" + mats_json
    line = line + "," + q + "sample" + q + ":" + sample_json
    line = line + "," + q + "dataset" + q + ":" + ds_json + "}"

    fh = fopen(out_path, "a")
    fwrite(fh, line + char(10))
    fclose(fh)
}
"#;
