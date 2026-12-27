//! CLI entrypoint for `rustata-doc-fuzz`: clean-room docs-grounded Tier-2 seeded combinatorial
//! fuzz harness and speed-pass / multi-thread equivalence oracle.

use std::env;
use std::path::PathBuf;
use std::process;
use std::thread;

use rustata_stata_test::doc_fuzz::{
    DEFAULT_BATCH_SIZE, DEFAULT_BATCH_TIMEOUT_SECS, DEFAULT_EQUIV_ATOL, DEFAULT_EQUIV_RTOL,
    DEFAULT_LIVE_ATOL, DEFAULT_LIVE_RTOL, DEFAULT_SEED, FuzzConfig, FuzzMode, SpecCatalog, Suite,
    SuiteSelector, run_fuzz,
};
use rustata_stata_test::rustata_adapter::RustataEngine;

fn main() {
    match run_cli() {
        Ok(exit_code) => process::exit(exit_code),
        Err(msg) => {
            eprintln!("rustata-doc-fuzz error: {msg}");
            process::exit(2);
        }
    }
}

fn run_cli() -> Result<i32, String> {
    let args: Vec<String> = env::args().skip(1).collect();
    if args.iter().any(|a| a == "-h" || a == "--help") {
        print_usage();
        return Ok(0);
    }

    let mut mode = FuzzMode::Live;
    let mut suite_raw = "iv".to_string();
    let mut seed: u64 = DEFAULT_SEED;
    let mut cases: usize = 100;
    let mut batch_size: usize = DEFAULT_BATCH_SIZE;
    let mut jobs: Option<usize> = None;
    let mut threads: usize = 4;
    let mut rtol: Option<f64> = None;
    let mut atol: Option<f64> = None;
    let mut ignore_unimplemented = false;
    let mut strict_macros = false;
    let mut timeout_secs: u64 = DEFAULT_BATCH_TIMEOUT_SECS;
    let mut candidate_bin: Option<PathBuf> = None;
    let mut baseline_bin: Option<PathBuf> = None;
    let mut stata_bin: Option<PathBuf> = None;
    let mut specs_dir: Option<PathBuf> = None;
    let mut ssc_dir: Option<PathBuf> = None;
    let mut report_json: Option<PathBuf> = None;
    let mut max_clusters: usize = 25;
    let mut list_specs = false;

    let mut i = 0usize;
    while i < args.len() {
        let arg = args[i].as_str();
        let next_val = |idx: &mut usize, flag: &str| -> Result<String, String> {
            *idx += 1;
            args.get(*idx)
                .cloned()
                .ok_or_else(|| format!("missing value for {flag}"))
        };
        match arg {
            "--mode" => {
                let v = next_val(&mut i, "--mode")?;
                mode = FuzzMode::parse(&v).map_err(|e| e.to_string())?;
            }
            "--suite" => {
                suite_raw = next_val(&mut i, "--suite")?;
            }
            "--seed" => {
                let v = next_val(&mut i, "--seed")?;
                seed = v
                    .parse::<u64>()
                    .map_err(|e| format!("invalid --seed {v:?}: {e}"))?;
            }
            "--cases" => {
                let v = next_val(&mut i, "--cases")?;
                cases = v
                    .parse::<usize>()
                    .map_err(|e| format!("invalid --cases {v:?}: {e}"))?;
            }
            "--batch-size" => {
                let v = next_val(&mut i, "--batch-size")?;
                batch_size = v
                    .parse::<usize>()
                    .map_err(|e| format!("invalid --batch-size {v:?}: {e}"))?;
            }
            "--jobs" => {
                let v = next_val(&mut i, "--jobs")?;
                jobs = Some(
                    v.parse::<usize>()
                        .map_err(|e| format!("invalid --jobs {v:?}: {e}"))?,
                );
            }
            "--threads" => {
                let v = next_val(&mut i, "--threads")?;
                threads = v
                    .parse::<usize>()
                    .map_err(|e| format!("invalid --threads {v:?}: {e}"))?;
            }
            "--rtol" => {
                let v = next_val(&mut i, "--rtol")?;
                rtol = Some(
                    v.parse::<f64>()
                        .map_err(|e| format!("invalid --rtol {v:?}: {e}"))?,
                );
            }
            "--atol" => {
                let v = next_val(&mut i, "--atol")?;
                atol = Some(
                    v.parse::<f64>()
                        .map_err(|e| format!("invalid --atol {v:?}: {e}"))?,
                );
            }
            "--ignore-unimplemented" => {
                ignore_unimplemented = true;
            }
            "--strict-macros" => {
                strict_macros = true;
            }
            "--timeout-secs" => {
                let v = next_val(&mut i, "--timeout-secs")?;
                timeout_secs = v
                    .parse::<u64>()
                    .map_err(|e| format!("invalid --timeout-secs {v:?}: {e}"))?;
            }
            "--candidate" => {
                candidate_bin = Some(PathBuf::from(next_val(&mut i, "--candidate")?));
            }
            "--baseline" => {
                baseline_bin = Some(PathBuf::from(next_val(&mut i, "--baseline")?));
            }
            "--stata-bin" => {
                stata_bin = Some(PathBuf::from(next_val(&mut i, "--stata-bin")?));
            }
            "--specs-dir" => {
                specs_dir = Some(PathBuf::from(next_val(&mut i, "--specs-dir")?));
            }
            "--ssc-dir" => {
                ssc_dir = Some(PathBuf::from(next_val(&mut i, "--ssc-dir")?));
            }
            "--report-json" => {
                report_json = Some(PathBuf::from(next_val(&mut i, "--report-json")?));
            }
            "--max-clusters" => {
                let v = next_val(&mut i, "--max-clusters")?;
                max_clusters = v
                    .parse::<usize>()
                    .map_err(|e| format!("invalid --max-clusters {v:?}: {e}"))?;
            }
            "--list-specs" => {
                list_specs = true;
            }
            other => {
                return Err(format!(
                    "unknown argument {other:?} (pass --help for usage)"
                ));
            }
        }
        i += 1;
    }

    if list_specs {
        let base_dir = specs_dir.or_else(SpecCatalog::default_base_specs_dir);
        let ssc_dir = ssc_dir.or_else(SpecCatalog::default_ssc_specs_dir);
        let cat = SpecCatalog::load(base_dir.as_deref(), ssc_dir.as_deref(), false)
            .map_err(|e| e.to_string())?;
        println!(
            "Loaded {} clean-room command specs (base_dir={:?}):",
            cat.len(),
            cat.base_dir()
        );
        for s in Suite::CONCRETE {
            println!(
                "  suite {:<10}: {}",
                s.as_str(),
                s.command_safe_names().join(", ")
            );
        }
        println!("\nAll loaded specs:");
        for (name, spec) in cat.iter() {
            println!(
                "  {:<20} cmd={:<18} min={:<14} opts={:<3} class={:?}",
                name,
                spec.command,
                spec.min_abbrev,
                spec.options.len(),
                spec.stored_results.result_class
            );
        }
        return Ok(0);
    }

    let selector = SuiteSelector::parse(&suite_raw).map_err(|e| e.to_string())?;
    let candidate = match candidate_bin {
        Some(p) => p,
        None => RustataEngine::new()
            .cli_binary()
            .map_err(|e| e.to_string())?,
    };

    let (default_rtol, default_atol) = match mode {
        FuzzMode::Live => (DEFAULT_LIVE_RTOL, DEFAULT_LIVE_ATOL),
        FuzzMode::Diff | FuzzMode::Mt => (DEFAULT_EQUIV_RTOL, DEFAULT_EQUIV_ATOL),
    };
    let default_jobs = match mode {
        FuzzMode::Mt => 1,
        FuzzMode::Live | FuzzMode::Diff => thread::available_parallelism()
            .map(|n| n.get().min(4))
            .unwrap_or(2),
    };

    let config = FuzzConfig {
        mode,
        selector,
        seed,
        cases,
        batch_size,
        jobs: jobs.unwrap_or(default_jobs),
        threads,
        rtol: rtol.unwrap_or(default_rtol),
        atol: atol.unwrap_or(default_atol),
        ignore_unimplemented,
        strict_macros,
        timeout_secs,
        candidate_bin: candidate,
        baseline_bin,
        stata_bin,
        specs_dir,
        ssc_dir,
        report_json,
        max_clusters_printed: max_clusters,
    };

    let report = run_fuzz(&config).map_err(|e| e.to_string())?;
    print!("{}", report.render_terminal(config.max_clusters_printed));
    if let Some(p) = &config.report_json {
        println!("\nWrote JSON report to {}", p.display());
    }
    Ok(if report.is_pass() { 0 } else { 1 })
}

fn print_usage() {
    println!(
        r#"rustata-doc-fuzz — Clean-room docs-grounded Tier-2 seeded combinatorial fuzz harness

USAGE:
  rustata-doc-fuzz [OPTIONS]

MODES:
  --mode live   Compare --candidate <rustata-cli> vs live stata-se 19.5 (default; rtol=1e-6, atol=1e-8)
  --mode diff   Compare --baseline <rustata-cli-A> vs --candidate <rustata-cli-B> (rtol=1e-12, atol=1e-12)
  --mode mt     Compare --candidate <rustata-cli> at RUSTATA_THREADS=1 vs RUSTATA_THREADS=<N> (rtol=1e-12, atol=1e-12)

OPTIONS:
  --suite <SPEC>            iv | ols | survival | mle | data | smooth | wave3 | all | cmd:<name> (default: iv)
  --seed <U64>              Deterministic PRNG seed (default: 20261211)
  --cases <N>               Total fuzz cases to generate (default: 100)
  --batch-size <N>          Cases packed per engine process (default: 32)
  --jobs <N>                Parallel batch workers (default: min(cores, 4) for live/diff, 1 for mt)
  --threads <N>             RUSTATA_THREADS / RAYON_NUM_THREADS for --mode mt candidate (default: 4)
  --candidate <PATH>        Path to candidate rustata-cli binary (default: RUSTATA_CLI_BIN or cargo build)
  --baseline <PATH>         Path to baseline rustata-cli binary (required for --mode diff)
  --stata-bin <PATH>        Override local stata-se binary path for --mode live
  --specs-dir <DIR>         Override base Stata 19 specs dir (default: RUSTATA_DOC_SPECS_DIR or ~/.cache/rustata-doc-specs/v1/commands)
  --ssc-dir <DIR>           Override checked-in SSC specs dir
  --rtol <F64>              Relative tolerance override
  --atol <F64>              Absolute tolerance override
  --ignore-unimplemented    Skip rc=199 in candidate (default: fail on ANY unexpected rc mismatch)
  --strict-macros           Compare cosmetic/display macros in --mode live too
  --timeout-secs <U64>      Per-batch timeout in seconds (default: 180)
  --report-json <PATH>      Write full structured clustered JSON report
  --max-clusters <N>        Max failure clusters printed to stdout (default: 25)
  --list-specs              List all loaded specs and suites, then exit
  -h, --help                Show this help"#
    );
}
