//! CLI entrypoint for `rustata-mata-fuzz`: deterministic 100% bit-identical (`to_bits()`)
//! Mata equivalence fuzzer across `(engine × kernels)`, cross-binary vs `$BASELINE_CLI`, and
//! optional live `stata-se` sampling.

use std::env;
use std::fs;
use std::path::PathBuf;
use std::process;

use rustata_mata::MataEngineMode;
use rustata_stata_test::mata_fuzz::{
    DEFAULT_MATA_FUZZ_SEED, GeneratorOptions, generate_mata_cases,
    run_cross_binary_matrix_verified, run_in_process_burst, run_in_process_matrix,
    run_live_stata_sample, verify_expected_counters,
};
use rustata_stata_test::provisioned_cli_binary;
use serde::Serialize;

#[derive(Serialize)]
struct FullCliReport {
    in_process_population: &'static str,
    cross_binary_population: Option<&'static str>,
    live_sample_population: Option<&'static str>,
    in_process: rustata_stata_test::mata_fuzz::MataFuzzReport,
    cross_binary: Option<rustata_stata_test::mata_fuzz::CrossBinaryReport>,
    live_sample: Option<rustata_stata_test::mata_fuzz::CrossBinaryReport>,
}

fn main() {
    match run_cli() {
        Ok(code) => process::exit(code),
        Err(msg) => {
            eprintln!("rustata-mata-fuzz error: {msg}");
            process::exit(2);
        }
    }
}

fn parse_engines(raw: &str) -> Result<Vec<MataEngineMode>, String> {
    let mut out = Vec::new();
    for part in raw.split(',').filter(|s| !s.trim().is_empty()) {
        out.push(
            MataEngineMode::parse(part)
                .ok_or_else(|| format!("unknown engine {part:?} (expected ast, bytecode)"))?,
        );
    }
    if out.is_empty() {
        return Err("at least one engine must be specified".to_string());
    }
    Ok(out)
}

fn print_usage() {
    println!(
        "Usage: rustata-mata-fuzz [OPTIONS]\n\
         \n\
         Options:\n\
           --seed <u64>           PRNG seed (default 0x{DEFAULT_MATA_FUZZ_SEED:x})\n\
           --cases <n>            Number of deterministic Mata cases (default 500)\n\
           --duration-secs <f64>  Time-boxed in-process burst mode (runs >= --cases until elapsed)\n\
           --engines <csv>        Engines to compare (default ast,bytecode)\n\
           --baseline <path>         Reference rustata-cli binary for cross-binary bit-identity\n\
           --baseline-sha256 <hex>   Required lowercase SHA-256 of --baseline (fail-closed)\n\
           --candidate <path>        Candidate rustata-cli binary (default: provisioned CLI)\n\
           --batch-size <n>       Cases packed per confined __diff-capture batch (default 25)\n\
           --live-sample <n>      Optional live stata-se verification of first N compatible cases\n\
           --include-cross-oom    Include cross(J(0,65536,0), J(0,65536,0)) OOM probe (T01+)\n\
           --report-json <path>   Write JSON report to path\n\
           -h, --help             Print this help"
    );
}

fn run_cli() -> Result<i32, String> {
    let args: Vec<String> = env::args().skip(1).collect();
    if args.iter().any(|a| a == "-h" || a == "--help") {
        print_usage();
        return Ok(0);
    }

    let mut seed = DEFAULT_MATA_FUZZ_SEED;
    let mut cases = 500usize;
    let mut duration_secs: Option<f64> = None;
    let mut engines = vec![MataEngineMode::Ast, MataEngineMode::Bytecode];
    let mut baseline: Option<PathBuf> = None;
    let mut baseline_sha256: Option<String> = None;
    let mut candidate: Option<PathBuf> = None;
    let mut batch_size = 25usize;
    let mut live_sample = 0usize;
    let mut include_cross_oom = false;
    let mut report_json: Option<PathBuf> = None;

    let mut i = 0usize;
    while i < args.len() {
        let flag = args[i].as_str();
        let next_val = |idx: &mut usize, name: &str| -> Result<String, String> {
            *idx += 1;
            args.get(*idx)
                .cloned()
                .ok_or_else(|| format!("missing value for {name}"))
        };
        match flag {
            "--seed" => {
                let raw = next_val(&mut i, "--seed")?;
                seed = if let Some(hex) = raw.strip_prefix("0x").or_else(|| raw.strip_prefix("0X"))
                {
                    u64::from_str_radix(hex, 16)
                } else {
                    raw.parse::<u64>()
                }
                .map_err(|e| format!("invalid --seed {raw:?}: {e}"))?;
            }
            "--cases" => {
                let raw = next_val(&mut i, "--cases")?;
                cases = raw
                    .parse::<usize>()
                    .map_err(|e| format!("invalid --cases {raw:?}: {e}"))?;
            }
            "--duration-secs" => {
                let raw = next_val(&mut i, "--duration-secs")?;
                duration_secs = Some(
                    raw.parse::<f64>()
                        .map_err(|e| format!("invalid --duration-secs {raw:?}: {e}"))?,
                );
            }
            "--engines" => {
                engines = parse_engines(&next_val(&mut i, "--engines")?)?;
            }
            "--baseline" => {
                baseline = Some(PathBuf::from(next_val(&mut i, "--baseline")?));
            }
            "--baseline-sha256" => {
                baseline_sha256 = Some(next_val(&mut i, "--baseline-sha256")?);
            }
            "--candidate" => {
                candidate = Some(PathBuf::from(next_val(&mut i, "--candidate")?));
            }
            "--batch-size" => {
                let raw = next_val(&mut i, "--batch-size")?;
                batch_size = raw
                    .parse::<usize>()
                    .map_err(|e| format!("invalid --batch-size {raw:?}: {e}"))?;
            }
            "--live-sample" => {
                let raw = next_val(&mut i, "--live-sample")?;
                live_sample = raw
                    .parse::<usize>()
                    .map_err(|e| format!("invalid --live-sample {raw:?}: {e}"))?;
            }
            "--include-cross-oom" => {
                include_cross_oom = true;
            }
            "--report-json" => {
                report_json = Some(PathBuf::from(next_val(&mut i, "--report-json")?));
            }
            other => return Err(format!("unknown argument {other:?} (try --help)")),
        }
        i += 1;
    }

    if cases == 0 {
        return Err("--cases must be >= 1".to_string());
    }
    if baseline.is_some()
        && baseline_sha256
            .as_deref()
            .is_none_or(|s| s.trim().is_empty())
    {
        return Err("--baseline requires --baseline-sha256 <hex> (fail-closed)".to_string());
    }

    let opts = GeneratorOptions { include_cross_oom };
    let generated = generate_mata_cases(seed, cases, opts);
    let in_process_population = if duration_secs.is_some() {
        "reseeded_64_case_burst"
    } else {
        "fixed_seed_cases"
    };
    let in_proc = match duration_secs {
        Some(secs) => run_in_process_burst(seed, cases, secs, opts, &engines),
        None => run_in_process_matrix(seed, &generated, &engines),
    };
    println!("InProcessPopulation: {in_process_population}");
    print!("{in_proc}");

    let counter_err = verify_expected_counters(&in_proc, &engines).err();

    let mut cross_rep = None;
    if let Some(base_path) = baseline {
        let base_sha = baseline_sha256
            .as_deref()
            .expect("validated non-empty above");
        let cand_path = match candidate.clone() {
            Some(p) => p,
            None => provisioned_cli_binary().map_err(|e| e.to_string())?,
        };
        let rep = run_cross_binary_matrix_verified(
            &generated, &base_path, &cand_path, base_sha, &engines, batch_size,
        )?;
        println!(
            "CrossBinary(vs {}, population=fixed_seed_cases): {}/{} passed, {} failures",
            base_path.display(),
            rep.passed_cases,
            rep.total_cases,
            rep.failures.len()
        );
        for fail in rep.failures.iter().take(10) {
            println!(
                "  FAIL {} ({} vs {}): {}",
                fail.case_id, fail.left_label, fail.right_label, fail.reason
            );
        }
        cross_rep = Some(rep);
    }

    let mut live_rep = None;
    if live_sample > 0 {
        let cand_path = match candidate {
            Some(p) => p,
            None => provisioned_cli_binary().map_err(|e| e.to_string())?,
        };
        let rep = run_live_stata_sample(&generated, live_sample, &cand_path, batch_size)?;
        println!(
            "LiveStataSample(population=fixed_seed_cases): {}/{} passed, {} failures",
            rep.passed_cases,
            rep.total_cases,
            rep.failures.len()
        );
        for fail in rep.failures.iter().take(10) {
            println!("  FAIL {}: {}", fail.case_id, fail.reason);
        }
        live_rep = Some(rep);
    }

    let all_ok = in_proc.is_ok()
        && counter_err.is_none()
        && cross_rep.as_ref().is_none_or(|r| r.failures.is_empty())
        && live_rep.as_ref().is_none_or(|r| r.failures.is_empty());

    if let Some(path) = report_json {
        let payload = FullCliReport {
            in_process_population,
            cross_binary_population: cross_rep.as_ref().map(|_| "fixed_seed_cases"),
            live_sample_population: live_rep.as_ref().map(|_| "fixed_seed_cases"),
            in_process: in_proc,
            cross_binary: cross_rep,
            live_sample: live_rep,
        };
        let bytes = serde_json::to_vec_pretty(&payload).map_err(|e| e.to_string())?;
        fs::write(&path, bytes).map_err(|e| format!("write {}: {e}", path.display()))?;
    }

    if let Some(err) = counter_err {
        eprintln!("ERROR: {err}");
        return Ok(1);
    }

    Ok(if all_ok { 0 } else { 1 })
}
