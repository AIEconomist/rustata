//! Release benchmark: `target/release/rustata-cli run <entry>` vs `stata-se -q -b do <entry>`.
//!
//! Both engines run the SAME bench entry script ([`bench_entry_script`]: `clear all`, then the
//! locked harness without its `@OBSERVE` marker, so no observation export runs) in a freshly
//! staged, bubblewrap-confined stage holding exactly the workflow's verified inputs (no
//! pre-shipped outputs). The reported time is the paper alone, from the start marker written
//! directly before its `do` line to the done marker written directly after it ([`super::clock`]):
//! engine start-up, Java and the harness lines are outside it. The whole engine process is timed
//! too, by a `sh` shim inside the sandbox, and recorded next to it. Every workflow gets
//! [`BENCH_WARMUPS`] untimed warm-up run(s) per engine, then [`BENCH_REPS`] timed repetitions per
//! engine, interleaved (stata-se, rustata, stata-se, ...) so drift affects both alike. A run only
//! counts when the engine exits 0, wrote the start marker, and freshly produces every declared
//! output, each of which must then pass the caller's semantic verification (the frozen semantic
//! reference): a timed binary is never trusted on non-empty outputs alone. A run without a done
//! marker is timed to the process exit, and only counts when the other engine's runs lack it too.
//!
//! The timed `rustata-cli run` enforces the SAME runtime executable-source admission as the
//! differential capture: the harness writes an execution policy (the stage root plus every
//! admitted staged source and the bench entry script, each pinned by SHA-256) and passes it via
//! the hidden `--execution-policy` flag, so an unpinned or out-of-stage `.do` / `.ado` is refused
//! during timing exactly as during parity.
//!
//! The release binary's freshness is established from source CONTENT: the binary embeds a
//! SHA-256 manifest of every file it is built from (`rustata-cli __build-fingerprint`), which must
//! equal the manifest recomputed from the live workspace bytes (modification times are never
//! trusted: a backdated edit is still stale).

use std::collections::BTreeMap;
use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use super::clock::{PaperEnd, PaperTime, TimingBasis, marker_statements, marker_time, paper_time};
use crate::DifferentialError;
use crate::driver::{ConfinedCommand, Sandbox, Stage, read_stage_output, run_confined, safe_fs};
use crate::schema::{DEFAULT_OBSERVATION_MARKER, DiffCase};

/// Bench entry script written into each stage.
pub const BENCH_ENTRY_DO: &str = "__rustata_bench.do";
/// Start marker the bench entry script writes directly before the workflow's `do` line.
pub const BENCH_START_FILE: &str = "__rustata_bench_start.txt";
/// Done marker the bench entry script writes directly after the workflow returns.
pub const BENCH_DONE_FILE: &str = "__rustata_bench_done.txt";
/// `<start_ns> <end_ns> <exit_code>` written by the timing shim.
pub const BENCH_TIMING_FILE: &str = "__rustata_bench_timing.txt";
/// Execution policy passed to the timed `rustata-cli run --execution-policy`.
pub const BENCH_POLICY_FILE: &str = "__rustata_bench_policy.json";
/// Schema tag / version of the execution policy (mirrors `rustata-cli run`).
pub const EXECUTION_POLICY_SCHEMA: &str = "rustata.execution_policy";
pub const EXECUTION_POLICY_VERSION: u32 = 1;
const BENCH_STDERR_FILE: &str = "__rustata_bench_stderr.txt";
/// Untimed warm-up runs per workflow per engine.
pub const BENCH_WARMUPS: usize = 1;
/// Timed repetitions per workflow per engine.
pub const BENCH_REPS: usize = 3;
/// Benchmark timeout as a multiple of the workflow's locked timeout. The locked timeout is the
/// budget one stata-se run had to meet to qualify; here a timeout only has to catch a hang. The
/// slowest workflow (W3-5) needs about 220 s of its 300 s on an idle host, so a loaded host would
/// otherwise fail the whole benchmark on a run that was merely slow.
pub const BENCH_TIMEOUT_FACTOR: u64 = 3;

/// Which engine a bench run times.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BenchEngine {
    StataSe,
    Rustata,
}

impl BenchEngine {
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::StataSe => "stata-se",
            Self::Rustata => "rustata",
        }
    }
}

/// The two binaries a benchmark compares.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BenchBinaries {
    pub stata_se: PathBuf,
    pub rustata_release: PathBuf,
}

/// Timings of one engine on one workflow. `warmup_ms`, `reps_ms` and `median_ms` are on the
/// [`WorkflowTiming::timing_basis`].
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct EngineTiming {
    pub engine: String,
    pub binary: String,
    /// Untimed warm-up durations (ms), kept for transparency.
    pub warmup_ms: Vec<f64>,
    /// Timed repetitions (ms).
    pub reps_ms: Vec<f64>,
    /// Whole engine process of each timed repetition (ms, measured inside the sandbox): start-up,
    /// Java, the harness lines and the paper.
    #[serde(default)]
    pub reps_process_ms: Vec<f64>,
    /// Host wall time of each timed repetition (ms, including sandbox setup and teardown).
    pub reps_wall_ms: Vec<f64>,
    pub median_ms: Option<f64>,
    /// Successful runs (warm-ups included) in which the paper ended the session itself, so that
    /// no done marker was written and the time runs to the process exit.
    #[serde(default)]
    pub early_exits: usize,
    pub failures: Vec<String>,
    pub timeouts: usize,
}

/// Release benchmark of one workflow.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct WorkflowTiming {
    pub warmups: usize,
    pub reps: usize,
    pub timeout_secs: u64,
    /// What the timings cover (reports written before the start marker existed name no basis and
    /// timed the whole process).
    #[serde(default)]
    pub timing_basis: TimingBasis,
    pub stata_se: EngineTiming,
    pub rustata: EngineTiming,
    /// `stata-se median / rustata median` (`> 1` means rustata is faster).
    pub speedup: Option<f64>,
}

impl WorkflowTiming {
    /// Every warm-up and timed repetition of both engines succeeded.
    #[must_use]
    pub fn complete(&self) -> bool {
        [&self.stata_se, &self.rustata].iter().all(|t| {
            t.failures.is_empty()
                && t.timeouts == 0
                && t.reps_ms.len() == self.reps
                && t.reps_process_ms.len() == self.reps
                && t.warmup_ms.len() == self.warmups
                && t.median_ms.is_some()
        }) && self.timing_basis == TimingBasis::PaperOnly
            && self.early_exits_agree()
            && self.speedup.is_some()
    }

    /// Every run of both engines wrote a done marker, or none did. stata-se exits with status 0
    /// after an error in batch mode, so a missing done marker alone does not say whether the paper
    /// ended the session or stopped on an error. Rustata reports an error in its exit status: the
    /// paper ended the session exactly when Rustata's successful runs lack the marker too. It then
    /// does so in every run; a marker missing in some runs only is a failure.
    fn early_exits_agree(&self) -> bool {
        self.stata_se.early_exits == self.rustata.early_exits
            && [0, self.warmups + self.reps].contains(&self.stata_se.early_exits)
    }
}

/// Median of `values` (`None` when empty).
#[must_use]
pub fn median(values: &[f64]) -> Option<f64> {
    if values.is_empty() || values.iter().any(|v| !v.is_finite()) {
        return None;
    }
    let mut sorted = values.to_vec();
    sorted.sort_by(f64::total_cmp);
    let mid = sorted.len() / 2;
    Some(if sorted.len() % 2 == 1 {
        sorted[mid]
    } else {
        f64::midpoint(sorted[mid - 1], sorted[mid])
    })
}

/// `reference_ms / candidate_ms` (`None` unless both are positive and finite).
#[must_use]
pub fn speedup(reference_ms: f64, candidate_ms: f64) -> Option<f64> {
    (reference_ms.is_finite()
        && candidate_ms.is_finite()
        && reference_ms > 0.0
        && candidate_ms > 0.0)
        .then(|| reference_ms / candidate_ms)
}

/// Geometric mean of positive finite `values` (`None` when empty or any value is invalid).
#[must_use]
pub fn geometric_mean(values: &[f64]) -> Option<f64> {
    if values.is_empty() || values.iter().any(|v| !v.is_finite() || *v <= 0.0) {
        return None;
    }
    Some((values.iter().map(|v| v.ln()).sum::<f64>() / values.len() as f64).exp())
}

/// The bench entry script for a locked harness: `clear all` (so Java is running before the clock
/// starts), then the harness minus its single trailing `@OBSERVE` marker, with a start marker
/// written directly before the workflow's `do` line and a done marker directly after it. Both go
/// to the stage root (captured in a harness local before the workflow runs, so a workflow `cd`
/// cannot move them).
pub fn bench_entry_script(harness_do_script: &str) -> Result<String, DifferentialError> {
    let lines: Vec<&str> = harness_do_script.lines().collect();
    let markers: Vec<usize> = lines
        .iter()
        .enumerate()
        .filter(|(_, l)| l.trim() == DEFAULT_OBSERVATION_MARKER)
        .map(|(i, _)| i)
        .collect();
    let last_code = lines.iter().rposition(|l| !l.trim().is_empty());
    if markers.len() != 1 || last_code != markers.first().copied() {
        return Err(DifferentialError::InvalidCase(format!(
            "harness script must end with exactly one {DEFAULT_OBSERVATION_MARKER:?} marker (found {})",
            markers.len()
        )));
    }
    let body = &lines[..markers[0]];
    let paper = body
        .iter()
        .rposition(|l| !l.trim().is_empty())
        .filter(|&i| body[i].starts_with("do "))
        .ok_or_else(|| {
            DifferentialError::InvalidCase(format!(
                "harness script must run the workflow's `do` line directly before its {DEFAULT_OBSERVATION_MARKER:?} marker"
            ))
        })?;
    let mut script = String::with_capacity(harness_do_script.len() + 512);
    script.push_str("clear all\nlocal __rsb_root `\"`c(pwd)'\"'\n");
    for line in &body[..paper] {
        script.push_str(line);
        script.push('\n');
    }
    let marker = |file: &str, word: &str| {
        marker_statements("__rsb_fh", &format!("`__rsb_root'/{file}"), word)
    };
    script.push_str(&marker(BENCH_START_FILE, "start"));
    script.push_str(body[paper]);
    script.push('\n');
    script.push_str(&marker(BENCH_DONE_FILE, "done"));
    Ok(script)
}

/// The `sh` timing shim: runs `"$@"` and records start / end nanoseconds and its exit code.
fn timing_shim() -> String {
    format!(
        "t0=$(date +%s%N); \"$@\"; rc=$?; t1=$(date +%s%N); printf '%s %s %s\\n' \"$t0\" \"$t1\" \"$rc\" > {BENCH_TIMING_FILE}; exit \"$rc\""
    )
}

/// One successful bench run.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BenchSample {
    /// The paper alone: start marker to done marker.
    pub paper: PaperTime,
    /// Engine process duration (ms) measured inside the sandbox.
    pub process_ms: f64,
    /// Host wall time (ms) including sandbox setup / teardown.
    pub wall_ms: f64,
}

/// A failed bench run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BenchFailure {
    pub message: String,
    pub timed_out: bool,
}

fn bench_fail(message: impl Into<String>) -> BenchFailure {
    BenchFailure {
        message: message.into(),
        timed_out: false,
    }
}

/// The last few non-empty lines of a Rustata stderr capture, for failure messages.
fn stderr_tail(bytes: &[u8]) -> String {
    let text = String::from_utf8_lossy(bytes);
    let lines: Vec<&str> = text.lines().filter(|l| !l.trim().is_empty()).collect();
    let tail = lines[lines.len().saturating_sub(4)..].join(" | ");
    tail.chars().take(600).collect()
}

/// What the timing shim recorded about the engine process.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TimingRecord {
    pub process_ms: f64,
    pub exited_at: SystemTime,
    pub exit_code: i32,
}

/// Parse the timing shim record.
pub fn parse_timing_record(text: &str) -> Result<TimingRecord, String> {
    let fields: Vec<&str> = text.split_whitespace().collect();
    let [t0, t1, rc] = fields.as_slice() else {
        return Err(format!("malformed timing record {text:?}"));
    };
    let t0: u64 = t0.parse().map_err(|_| format!("bad start time {t0:?}"))?;
    let t1: u64 = t1.parse().map_err(|_| format!("bad end time {t1:?}"))?;
    let rc: i32 = rc.parse().map_err(|_| format!("bad exit code {rc:?}"))?;
    if t1 < t0 {
        return Err(format!("end time {t1} precedes start time {t0}"));
    }
    Ok(TimingRecord {
        process_ms: (t1 - t0) as f64 / 1e6,
        exited_at: UNIX_EPOCH + Duration::from_nanos(t1),
        exit_code: rc,
    })
}

/// The execution policy of a timed `rustata-cli run`: the stage root plus every admitted staged
/// source (exactly the differential capture's admission: staged `.do` inputs and SHA-256-pinned
/// sources) and the bench entry script, each with the SHA-256 of its staged bytes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BenchExecutionPolicy {
    pub schema: String,
    pub version: u32,
    pub root: PathBuf,
    pub admitted_sources: BTreeMap<String, String>,
}

impl BenchExecutionPolicy {
    /// Policy for `stage` (inputs already staged) running the bench entry `script`.
    #[must_use]
    pub fn for_stage(case: &DiffCase, stage: &Stage, script: &str) -> Self {
        let mut admitted_sources: BTreeMap<String, String> = stage
            .staged_inputs()
            .iter()
            .filter(|(rel, _)| crate::clean_room::is_admitted_source(case, rel))
            .map(|(rel, sha)| (rel.clone(), sha.clone()))
            .collect();
        admitted_sources.insert(
            BENCH_ENTRY_DO.to_string(),
            crate::sha256_hex(script.as_bytes()),
        );
        Self {
            schema: EXECUTION_POLICY_SCHEMA.to_string(),
            version: EXECUTION_POLICY_VERSION,
            root: stage.path().to_path_buf(),
            admitted_sources,
        }
    }
}

/// Semantic verification of the declared outputs a bench run freshly produced (path -> bytes);
/// `Err` rejects the run.
pub type OutputVerifier<'a> =
    dyn Fn(BenchEngine, &BTreeMap<String, Vec<u8>>) -> Result<(), String> + Sync + 'a;

/// Accept any non-empty declared output (tests only; the report verifies semantically).
pub fn accept_outputs() -> &'static OutputVerifier<'static> {
    &|_, _| Ok(())
}

/// Run `engine` once on a freshly staged copy of `case` with the bench entry `script`.
pub fn run_bench_once(
    engine: BenchEngine,
    case: &DiffCase,
    script: &str,
    binaries: &BenchBinaries,
    timeout_secs: u64,
    verify_outputs: &OutputVerifier<'_>,
) -> Result<BenchSample, BenchFailure> {
    let label = engine.label();
    let staging = |err: DifferentialError| bench_fail(format!("staging failed: {err}"));
    let sandbox = Sandbox::resolve(label, true).map_err(staging)?;
    let mut stage = Stage::new().map_err(staging)?;
    stage.stage_inputs(case).map_err(staging)?;
    if engine == BenchEngine::StataSe {
        stage.stage_case_reference_ssc(case).map_err(staging)?;
    }
    safe_fs::write_beneath(stage.path(), BENCH_ENTRY_DO, script.as_bytes(), 0o444)
        .map_err(|err| bench_fail(format!("cannot stage {BENCH_ENTRY_DO}: {err}")))?;
    let stage_dir = stage.path().as_os_str().to_os_string();
    let policy_path = stage.path().join(BENCH_POLICY_FILE).into_os_string();
    let (program, engine_args, envs): (&Path, Vec<OsString>, Vec<(OsString, OsString)>) =
        match engine {
            BenchEngine::StataSe => (
                &binaries.stata_se,
                ["-q", "-b", "do", BENCH_ENTRY_DO]
                    .into_iter()
                    .map(OsString::from)
                    .collect(),
                vec![
                    (
                        OsString::from("STATATMP"),
                        stage.statatmp().into_os_string(),
                    ),
                    (OsString::from("TMPDIR"), stage.statatmp().into_os_string()),
                ],
            ),
            BenchEngine::Rustata => {
                let policy = BenchExecutionPolicy::for_stage(case, &stage, script);
                let json = serde_json::to_vec(&policy).map_err(|err| {
                    bench_fail(format!("cannot encode the execution policy: {err}"))
                })?;
                safe_fs::write_beneath(stage.path(), BENCH_POLICY_FILE, &json, 0o444).map_err(
                    |err| bench_fail(format!("cannot stage {BENCH_POLICY_FILE}: {err}")),
                )?;
                (
                    &binaries.rustata_release,
                    vec![
                        OsString::from("run"),
                        OsString::from("--threads"),
                        OsString::from("1"),
                        OsString::from("--execution-policy"),
                        policy_path,
                        OsString::from("--working-directory"),
                        stage_dir,
                        OsString::from(BENCH_ENTRY_DO),
                    ],
                    vec![
                        (
                            OsString::from("RUSTATA_STATE_ROOT"),
                            stage.state_root().into_os_string(),
                        ),
                        (OsString::from("TMPDIR"), stage.statatmp().into_os_string()),
                        (OsString::from("RUSTATA_THREADS"), OsString::from("1")),
                        (OsString::from("RAYON_NUM_THREADS"), OsString::from("1")),
                    ],
                )
            }
        };
    let mut args: Vec<OsString> = vec![
        OsString::from("-c"),
        OsString::from(timing_shim()),
        OsString::from("rustata-bench"),
        program.as_os_str().to_os_string(),
    ];
    args.extend(engine_args);
    let command = ConfinedCommand {
        program: PathBuf::from("/bin/sh"),
        args,
        envs,
        stdout: None,
        stderr: stage.path().join(BENCH_STDERR_FILE),
    };
    let started = Instant::now();
    let status = run_confined(&sandbox, &stage, &command, timeout_secs, label);
    let wall = started.elapsed();
    if let Err(err) = status {
        let message = err.to_string();
        return Err(BenchFailure {
            timed_out: message.contains("timed out"),
            message,
        });
    }
    let record = read_stage_output(stage.path(), BENCH_TIMING_FILE)
        .map_err(|err| bench_fail(format!("unsafe timing record: {err}")))?
        .ok_or_else(|| bench_fail("the timing shim wrote no record"))?;
    let TimingRecord {
        process_ms,
        exited_at,
        exit_code: rc,
    } = parse_timing_record(&String::from_utf8_lossy(&record)).map_err(bench_fail)?;
    if rc != 0 {
        // Only Rustata's own diagnostics are surfaced; Stata batch output is never read.
        let diagnostic = match engine {
            BenchEngine::Rustata => read_stage_output(stage.path(), BENCH_STDERR_FILE)
                .ok()
                .flatten()
                .map(|bytes| stderr_tail(&bytes))
                .filter(|tail| !tail.is_empty())
                .map(|tail| format!(": {tail}"))
                .unwrap_or_default(),
            BenchEngine::StataSe => String::new(),
        };
        return Err(bench_fail(format!(
            "{label} exited with status {rc}{diagnostic}"
        )));
    }
    let marker = |name: &str| marker_time(stage.path(), name).map_err(bench_fail);
    let paper = paper_time(
        marker(BENCH_START_FILE)?,
        marker(BENCH_DONE_FILE)?,
        exited_at,
        wall,
    )
    .map_err(|reason| bench_fail(format!("{label} was not timed: {reason}")))?;
    let mut outputs: BTreeMap<String, Vec<u8>> = BTreeMap::new();
    for output in &case.capture_output_files {
        match read_stage_output(stage.path(), output) {
            Ok(Some(bytes)) if !bytes.is_empty() => {
                outputs.insert(output.clone(), bytes);
            }
            _ => {
                return Err(bench_fail(format!(
                    "{label} did not freshly produce declared output {output}"
                )));
            }
        }
    }
    verify_outputs(engine, &outputs).map_err(|reason| {
        bench_fail(format!(
            "{label} outputs fail semantic verification: {reason}"
        ))
    })?;
    Ok(BenchSample {
        paper,
        process_ms,
        wall_ms: wall.as_secs_f64() * 1e3,
    })
}

/// Benchmark one staged workflow: warm-ups, then interleaved timed repetitions.
pub fn bench_workflow(
    case: &DiffCase,
    harness_do_script: &str,
    binaries: &BenchBinaries,
    warmups: usize,
    reps: usize,
    verify_outputs: &OutputVerifier<'_>,
) -> WorkflowTiming {
    let mut timing = WorkflowTiming {
        warmups,
        reps,
        timeout_secs: case.timeout_secs.saturating_mul(BENCH_TIMEOUT_FACTOR),
        timing_basis: TimingBasis::PaperOnly,
        stata_se: EngineTiming {
            engine: BenchEngine::StataSe.label().to_string(),
            binary: binaries.stata_se.display().to_string(),
            ..EngineTiming::default()
        },
        rustata: EngineTiming {
            engine: BenchEngine::Rustata.label().to_string(),
            binary: binaries.rustata_release.display().to_string(),
            ..EngineTiming::default()
        },
        speedup: None,
    };
    let script = match bench_entry_script(harness_do_script) {
        Ok(script) => script,
        Err(err) => {
            for t in [&mut timing.stata_se, &mut timing.rustata] {
                t.failures.push(format!("bench entry script: {err}"));
            }
            return timing;
        }
    };
    let engines = [BenchEngine::StataSe, BenchEngine::Rustata];
    let timeout_secs = timing.timeout_secs;
    let record = |timing: &mut WorkflowTiming, engine: BenchEngine, phase: &str| {
        let slot = match engine {
            BenchEngine::StataSe => &mut timing.stata_se,
            BenchEngine::Rustata => &mut timing.rustata,
        };
        match run_bench_once(
            engine,
            case,
            &script,
            binaries,
            timeout_secs,
            verify_outputs,
        ) {
            Ok(sample) => {
                if sample.paper.end == PaperEnd::ProcessExit {
                    slot.early_exits += 1;
                }
                if phase == "warmup" {
                    slot.warmup_ms.push(sample.paper.ms);
                } else {
                    slot.reps_ms.push(sample.paper.ms);
                    slot.reps_process_ms.push(sample.process_ms);
                    slot.reps_wall_ms.push(sample.wall_ms);
                }
            }
            Err(failure) => {
                if failure.timed_out {
                    slot.timeouts += 1;
                }
                slot.failures.push(format!("{phase}: {}", failure.message));
            }
        }
    };
    for _ in 0..warmups {
        for engine in engines {
            record(&mut timing, engine, "warmup");
        }
    }
    for rep in 0..reps {
        for engine in engines {
            record(&mut timing, engine, &format!("rep {}", rep + 1));
        }
    }
    timing.finish();
    timing
}

impl WorkflowTiming {
    /// Medians and speedup from the recorded repetitions. A done marker missing in only one engine
    /// or in only some runs is a failure of the engine that lacks more ([`Self::early_exits_agree`]).
    fn finish(&mut self) {
        let failed = !(self.stata_se.failures.is_empty() && self.rustata.failures.is_empty());
        if !failed && !self.early_exits_agree() {
            let (stata, rustata) = (self.stata_se.early_exits, self.rustata.early_exits);
            let slot = if stata >= rustata {
                &mut self.stata_se
            } else {
                &mut self.rustata
            };
            slot.failures.push(format!(
                "did not run the workflow to completion: no done marker in {stata} stata-se run(s) and {rustata} rustata run(s)"
            ));
        }
        self.stata_se.median_ms = median(&self.stata_se.reps_ms);
        self.rustata.median_ms = median(&self.rustata.reps_ms);
        self.speedup = match (self.stata_se.median_ms, self.rustata.median_ms) {
            (Some(s), Some(r)) if self.complete_reps() && self.early_exits_agree() => speedup(s, r),
            _ => None,
        };
    }

    fn complete_reps(&self) -> bool {
        self.stata_se.reps_ms.len() == self.reps && self.rustata.reps_ms.len() == self.reps
    }
}

// ---------------------------------------------------------------------------------------------
// Release binary freshness (source CONTENT, never modification times)
// ---------------------------------------------------------------------------------------------

/// Workspace-relative directories whose every file `crates/rustata-cli/build.rs` fingerprints
/// (mirrored here; any divergence makes the manifests differ and fails closed).
pub const FINGERPRINT_SOURCE_DIRS: [&str; 6] = [
    "crates/rustata-cli/src",
    "crates/rustata-kernel/src",
    "crates/rustata-mata/src",
    "crates/rustata-protocol/src",
    "crates/rustata-wasm/vendor/fixreg-core/src",
    "crates/rustata-wasm/vendor/private-gemm-x86/src",
];
/// Workspace-relative individual files `crates/rustata-cli/build.rs` fingerprints.
pub const FINGERPRINT_SOURCE_FILES: [&str; 11] = [
    "Cargo.toml",
    "Cargo.lock",
    "rust-toolchain.toml",
    "crates/rustata-cli/Cargo.toml",
    "crates/rustata-cli/build.rs",
    "crates/rustata-kernel/Cargo.toml",
    "crates/rustata-mata/Cargo.toml",
    "crates/rustata-protocol/Cargo.toml",
    "crates/rustata-wasm/vendor/fixreg-core/Cargo.toml",
    "crates/rustata-wasm/vendor/private-gemm-x86/Cargo.toml",
    "crates/rustata-wasm/vendor/private-gemm-x86/build.rs",
];
/// Schema tag printed by `rustata-cli __build-fingerprint`.
pub const BUILD_FINGERPRINT_SCHEMA: &str = "rustata.build_fingerprint";
/// Hidden `rustata-cli` subcommand printing the embedded fingerprint.
pub const BUILD_FINGERPRINT_SUBCOMMAND: &str = "__build-fingerprint";

/// One fingerprinted source file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FingerprintFile {
    /// Workspace-relative `/`-separated path.
    pub path: String,
    /// Lowercase hex SHA-256 of the file bytes.
    pub sha256: String,
}

/// The source-content fingerprint a `rustata-cli` binary embeds.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BuildFingerprint {
    pub schema: String,
    /// SHA-256 of the `<sha256>  <path>\n` manifest of [`Self::files`].
    pub source_sha256: String,
    /// Cargo profile (`release` / `debug`).
    pub profile: String,
    pub opt_level: String,
    pub files: Vec<FingerprintFile>,
}

/// SHA-256 of the `<sha256>  <path>\n` manifest of `files` (in the given order).
#[must_use]
pub fn manifest_digest(files: &[FingerprintFile]) -> String {
    let mut manifest = String::new();
    for file in files {
        manifest.push_str(&file.sha256);
        manifest.push_str("  ");
        manifest.push_str(&file.path);
        manifest.push('\n');
    }
    crate::sha256_hex(manifest.as_bytes())
}

fn collect_fingerprint_files(
    workspace_root: &Path,
    dir: &Path,
    out: &mut Vec<String>,
) -> Result<(), DifferentialError> {
    let mut entries: Vec<PathBuf> = fs::read_dir(dir)?
        .map(|entry| entry.map(|e| e.path()))
        .collect::<Result<_, _>>()?;
    entries.sort();
    for path in entries {
        if fs::symlink_metadata(&path)?.is_dir() {
            collect_fingerprint_files(workspace_root, &path, out)?;
        } else {
            let rel = path
                .strip_prefix(workspace_root)
                .map_err(|_| {
                    DifferentialError::InvalidCase(format!(
                        "{} is outside the workspace",
                        path.display()
                    ))
                })?
                .components()
                .map(|c| c.as_os_str().to_string_lossy().into_owned())
                .collect::<Vec<_>>()
                .join("/");
            out.push(rel);
        }
    }
    Ok(())
}

/// The source manifest of the LIVE workspace (same file set and order as `build.rs`), hashed
/// from the current file bytes.
pub fn workspace_source_manifest(
    workspace_root: &Path,
) -> Result<Vec<FingerprintFile>, DifferentialError> {
    let mut paths: Vec<String> = FINGERPRINT_SOURCE_FILES
        .iter()
        .map(ToString::to_string)
        .collect();
    for dir in FINGERPRINT_SOURCE_DIRS {
        collect_fingerprint_files(workspace_root, &workspace_root.join(dir), &mut paths)?;
    }
    paths.sort();
    paths.dedup();
    paths
        .into_iter()
        .map(|path| {
            let bytes = fs::read(workspace_root.join(&path)).map_err(|err| {
                DifferentialError::InvalidCase(format!("cannot read {path}: {err}"))
            })?;
            Ok(FingerprintFile {
                sha256: crate::sha256_hex(&bytes),
                path,
            })
        })
        .collect()
}

/// Every way the binary's embedded fingerprint differs from the live workspace manifest (empty
/// when the binary was built from exactly the current source bytes).
#[must_use]
pub fn fingerprint_drift(embedded: &BuildFingerprint, live: &[FingerprintFile]) -> Vec<String> {
    let mut drift = Vec::new();
    if embedded.schema != BUILD_FINGERPRINT_SCHEMA {
        drift.push(format!(
            "unexpected build fingerprint schema {:?}",
            embedded.schema
        ));
    }
    if manifest_digest(&embedded.files) != embedded.source_sha256 {
        drift.push("the embedded source manifest does not hash to its embedded digest".to_string());
    }
    let built: BTreeMap<&str, &str> = embedded
        .files
        .iter()
        .map(|f| (f.path.as_str(), f.sha256.as_str()))
        .collect();
    let current: BTreeMap<&str, &str> = live
        .iter()
        .map(|f| (f.path.as_str(), f.sha256.as_str()))
        .collect();
    for (path, sha) in &current {
        match built.get(path) {
            Some(built_sha) if built_sha == sha => {}
            Some(built_sha) => drift.push(format!(
                "{path} (content changed since the build: {built_sha} -> {sha})"
            )),
            None => drift.push(format!("{path} (added since the build)")),
        }
    }
    for path in built.keys() {
        if !current.contains_key(path) {
            drift.push(format!("{path} (removed since the build)"));
        }
    }
    let live_digest = manifest_digest(live);
    if drift.is_empty() && live_digest != embedded.source_sha256 {
        drift.push(format!(
            "workspace source digest {live_digest} != embedded {}",
            embedded.source_sha256
        ));
    }
    drift
}

/// Run `<binary> __build-fingerprint` and parse its embedded fingerprint (fail closed).
pub fn read_build_fingerprint(binary: &Path) -> Result<BuildFingerprint, DifferentialError> {
    let fail = |message: String| DifferentialError::EngineFailure {
        engine: "rustata-release".to_string(),
        message,
    };
    let out = Command::new(binary)
        .arg(BUILD_FINGERPRINT_SUBCOMMAND)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .output()
        .map_err(|err| fail(format!("cannot run {}: {err}", binary.display())))?;
    if !out.status.success() {
        return Err(fail(format!(
            "{} {BUILD_FINGERPRINT_SUBCOMMAND} exited with {} (a binary without an embedded source fingerprint is never fresh)",
            binary.display(),
            out.status
        )));
    }
    serde_json::from_slice(&out.stdout).map_err(|err| {
        fail(format!(
            "{} printed a malformed build fingerprint: {err}",
            binary.display()
        ))
    })
}

/// Identity and freshness of the release `rustata-cli` binary under test.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReleaseBinaryEvidence {
    pub path: String,
    pub sha256: String,
    pub byte_length: u64,
    /// The binary's embedded source manifest equals the live workspace manifest (file CONTENT,
    /// never modification times), it was built with the `release` profile, and every dep-info
    /// input is covered by the fingerprint.
    pub fresh: bool,
    /// Cargo profile embedded in the binary.
    pub profile: String,
    /// Source digest embedded in the binary at build time.
    pub embedded_source_sha256: String,
    /// Source digest recomputed from the live workspace bytes.
    pub workspace_source_sha256: String,
    pub dep_info_path: String,
    /// Fingerprinted source files compared by content.
    pub inputs_checked: usize,
    pub stale_inputs: Vec<String>,
}

/// `<target_dir>/<profile>/rustata-cli`.
#[must_use]
pub fn binary_path_for_profile(target_dir: &Path, profile: &str) -> PathBuf {
    target_dir.join(profile).join("rustata-cli")
}

/// `<target_dir>/release/rustata-cli`.
#[must_use]
pub fn release_binary_path(target_dir: &Path) -> PathBuf {
    binary_path_for_profile(target_dir, "release")
}

/// Split a make-style dep-info line into its unescaped whitespace-separated tokens.
fn dep_info_tokens(line: &str) -> Vec<String> {
    let mut tokens = Vec::new();
    let mut current = String::new();
    let mut chars = line.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\\' => match chars.peek() {
                Some(' ' | '\\' | '#' | ':') => current.push(chars.next().expect("peeked")),
                _ => current.push(c),
            },
            c if c.is_whitespace() => {
                if !current.is_empty() {
                    tokens.push(std::mem::take(&mut current));
                }
            }
            _ => current.push(c),
        }
    }
    if !current.is_empty() {
        tokens.push(current);
    }
    tokens
}

/// The inputs cargo's dep-info `text` lists for `target`.
pub fn parse_dep_info(text: &str, target: &Path) -> Result<Vec<PathBuf>, String> {
    let target = target.to_string_lossy();
    for line in text.lines() {
        let tokens = dep_info_tokens(line);
        let Some((first, deps)) = tokens.split_first() else {
            continue;
        };
        if first.strip_suffix(':') == Some(target.as_ref()) {
            if deps.is_empty() {
                return Err(format!("dep-info lists no inputs for {target}"));
            }
            return Ok(deps.iter().map(PathBuf::from).collect());
        }
    }
    Err(format!("dep-info has no rule for {target}"))
}

/// Check that the release binary exists, reports an embedded source fingerprint equal to the
/// live `workspace_root` manifest (content-based: a backdated edit is still stale), was built
/// with the `release` profile, and that every source input cargo's dep-info lists for it is
/// covered by that fingerprint. Returns the evidence (`fresh == false` with every stale input
/// listed otherwise). A missing binary, dep-info file or fingerprint is an error (fail closed).
pub fn release_binary_evidence(
    binary: &Path,
    workspace_root: &Path,
) -> Result<ReleaseBinaryEvidence, DifferentialError> {
    binary_evidence_for_profile(binary, workspace_root, "release")
}

/// Like [`release_binary_evidence`], requiring Cargo build profile `expected_profile` (e.g.
/// `"release"` or, in parity-only mode, `"release-parity"`).
pub fn binary_evidence_for_profile(
    binary: &Path,
    workspace_root: &Path,
    expected_profile: &str,
) -> Result<ReleaseBinaryEvidence, DifferentialError> {
    let fail = |message: String| DifferentialError::EngineFailure {
        engine: "rustata-release".to_string(),
        message,
    };
    let build_hint = if expected_profile == "release" {
        "cargo build --release --locked -p rustata-cli".to_string()
    } else {
        format!("cargo build --profile {expected_profile} --locked -p rustata-cli")
    };
    let bytes = fs::read(binary).map_err(|err| {
        fail(format!(
            "binary {} is missing ({err}); run `{build_hint}`",
            binary.display()
        ))
    })?;
    let embedded = read_build_fingerprint(binary)?;
    let live = workspace_source_manifest(workspace_root)?;
    let mut stale = fingerprint_drift(&embedded, &live);
    if embedded.profile != expected_profile {
        stale.push(format!(
            "the binary was built with the {:?} profile, not {expected_profile}",
            embedded.profile
        ));
    }
    let dep_info = binary.with_extension("d");
    let text = fs::read_to_string(&dep_info).map_err(|err| {
        fail(format!(
            "release dep-info {} is unreadable ({err})",
            dep_info.display()
        ))
    })?;
    let fingerprinted: std::collections::BTreeSet<&str> =
        live.iter().map(|f| f.path.as_str()).collect();
    let generated_root = binary.parent().unwrap_or(binary);
    for input in parse_dep_info(&text, binary).map_err(fail)? {
        if input.starts_with(generated_root) {
            // Build-script output (the embedded manifest itself), derived from the fingerprint.
            continue;
        }
        let covered = input.strip_prefix(workspace_root).ok().is_some_and(|rel| {
            let rel = rel
                .components()
                .map(|c| c.as_os_str().to_string_lossy().into_owned())
                .collect::<Vec<_>>()
                .join("/");
            // A file of the manifest, or a fingerprinted directory itself (the build script's
            // `rerun-if-changed` on a directory lands in the dep-info as the directory).
            fingerprinted.contains(rel.as_str()) || FINGERPRINT_SOURCE_DIRS.contains(&rel.as_str())
        });
        if !covered {
            stale.push(format!(
                "{} (a build input not covered by the source fingerprint)",
                input.display()
            ));
        }
    }
    Ok(ReleaseBinaryEvidence {
        path: binary.display().to_string(),
        sha256: crate::sha256_hex(&bytes),
        byte_length: bytes.len() as u64,
        fresh: stale.is_empty(),
        profile: embedded.profile,
        embedded_source_sha256: embedded.source_sha256,
        workspace_source_sha256: manifest_digest(&live),
        dep_info_path: dep_info.display().to_string(),
        inputs_checked: live.len(),
        stale_inputs: stale,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn timing(stata_early: usize, rustata_early: usize) -> WorkflowTiming {
        let engine = |scale: f64, early_exits| EngineTiming {
            warmup_ms: vec![scale],
            reps_ms: vec![3.0 * scale, scale, 2.0 * scale],
            reps_process_ms: vec![4.0 * scale; 3],
            reps_wall_ms: vec![5.0 * scale; 3],
            early_exits,
            ..EngineTiming::default()
        };
        let mut timing = WorkflowTiming {
            warmups: 1,
            reps: 3,
            timing_basis: TimingBasis::PaperOnly,
            stata_se: engine(100.0, stata_early),
            rustata: engine(10.0, rustata_early),
            ..WorkflowTiming::default()
        };
        timing.finish();
        timing
    }

    #[test]
    fn a_workflow_is_summarized_on_its_paper_only_repetitions() {
        // Both engines write their done markers, or the paper ends the session in both.
        for early in [0, 4] {
            let t = timing(early, early);
            assert_eq!(t.stata_se.median_ms, Some(200.0));
            assert_eq!(t.rustata.median_ms, Some(20.0));
            assert_eq!(t.speedup, Some(10.0));
            assert!(t.complete());
        }
        let mut whole_process = timing(0, 0);
        whole_process.timing_basis = TimingBasis::ProcessWall;
        assert!(!whole_process.complete());
    }

    #[test]
    fn a_done_marker_missing_in_one_engine_or_in_some_runs_is_a_failed_run() {
        for (stata, rustata) in [(4, 0), (1, 0), (0, 4), (4, 3), (1, 1), (3, 3), (99, 99)] {
            let t = timing(stata, rustata);
            assert_eq!(t.speedup, None);
            assert!(!t.complete());
            let (failed, other) = if stata >= rustata {
                (&t.stata_se, &t.rustata)
            } else {
                (&t.rustata, &t.stata_se)
            };
            assert!(other.failures.is_empty());
            assert!(
                failed.failures[0].contains("no done marker"),
                "{:?}",
                failed.failures
            );
        }
    }
}
