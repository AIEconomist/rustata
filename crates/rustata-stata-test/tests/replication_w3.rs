//! End-to-end parity (and, opt-in, the release benchmark) of all ten locked
//! distinct-DOI replication workflows (5 W2 + 5 W3), reported to
//! `target/replication-report.{json,md}`.
//!
//! Offline (`cargo test --workspace`) this suite checks the fixed ten-workflow denominator, the
//! W3 execution-trace requirements and checker, and the ten-workflow report schema / Markdown on
//! tracked metadata and synthetic data only. With `RUSTATA_STATA_MODE=live RUSTATA_BUNDLES=1`
//! (and `RUSTATA_CORPUS_CACHE` pointing at the provisioned corpus cache) it runs every locked
//! workflow ONCE in the fresh release `rustata-cli` against its bwrap-confined stata-se reference
//! (served from the fail-closed stata-se reference capture cache, or captured live on a
//! miss), up to `RUSTATA_PARITY_JOBS` workflows at a time; verifies every declared output and
//! named estimate; requires each W3 run's execution trace to prove that the pinned disk `.ado`
//! packages (and, for the Mata slots, their Mata functions) executed; writes the report; and
//! fails closed on a missing / corrupt corpus cache, a stale release binary, or any skipped or
//! failed workflow, observable or trace. `RUSTATA_BENCH=1` adds the serial (`jobs = 1`) timed
//! release benchmark of both engines, failing closed on any missing, failed or timed-out
//! repetition. `RUSTATA_WORKFLOW_FILTER` runs a subset that never counts as a release result.

use std::fs;
use std::path::PathBuf;
use std::time::Instant;

use rustata_stata_test::bundles::{
    self, BundleManifest, CorpusCache, LockedWorkflow, ManifestAmendment, Stratum, W2_SLOTS,
    W3_MATA_RESERVED_MIN, W3_SLOTS,
};
use rustata_stata_test::report::{
    BENCH_REPS, BENCH_WARMUPS, BenchBinaries, BenchmarkPlan, BenchmarkProtocol, CacheStatus,
    ENGINE_THREADS_PER_CAPTURE, EngineTiming, GitEvidence, MAX_DETAIL_CHARS, ObservableCheck,
    REPLICATION_REPORT_STEM, REPORT_SCHEMA_VERSION, ReferenceCache, ReferenceCacheEvidence,
    ReferenceEngineEvidence, ReleaseBinaryEvidence, ReplicationReport, ReplicationRun,
    ReplicationSettings, ReportMode, ReportSummary, RequiredTrace, StataSeIdentity, TimingBasis,
    WorkflowCacheProvenance, WorkflowReport, WorkflowTiming, binary_evidence_for_profile,
    binary_path_for_profile, bounded_detail, git_evidence, mata_owner, median,
    parity_profile_from_env, parity_profile_from_vars, probe_specs, render_markdown,
    report_target_dir, run_replication, speedup, verify_trace, verify_workflow_trace,
    workflow_trace_requirements, write_report,
};
use rustata_stata_test::{
    ExecutionMode, ExecutionTraceEntry, LocalStataEngine, RustataEngine, TraceKind,
};

/// The full replication denominator: every locked W2 and W3 workflow.
const DENOMINATOR: usize = W2_SLOTS + W3_SLOTS;
/// The W3 slots whose workflow exercises Mata, with the owning `.ado` program.
const MATA_SLOTS: [(&str, &str); 2] = [("W3-1", "swindex"), ("W3-5", "randcmd")];

fn manifest() -> BundleManifest {
    bundles::load_locked_manifest().expect("tracked manifest.json")
}

fn workflow<'a>(manifest: &'a BundleManifest, slot: &str) -> &'a LockedWorkflow {
    manifest
        .workflows
        .iter()
        .find(|w| w.slot == slot)
        .unwrap_or_else(|| panic!("manifest has no workflow {slot}"))
}

fn live_bundles_enabled() -> bool {
    matches!(
        ExecutionMode::from_env().expect("valid RUSTATA_STATA_MODE"),
        ExecutionMode::Live
    ) && bundles::bundles_enabled()
}

// ---------------------------------------------------------------------------------------------
// Offline: the fixed ten-workflow denominator
// ---------------------------------------------------------------------------------------------

#[test]
fn replication_denominator_is_ten_locked_distinct_doi_workflows() {
    let manifest = manifest();
    assert_eq!(DENOMINATOR, 10);
    // Manifest order is qualification order; the slots themselves are fixed.
    let mut slots: Vec<&str> = manifest.workflows.iter().map(|w| w.slot.as_str()).collect();
    slots.sort_unstable();
    assert_eq!(
        slots,
        [
            "W2-1", "W2-2", "W2-3", "W2-4", "W2-5", "W3-1", "W3-2", "W3-3", "W3-4", "W3-5"
        ]
    );
    let mut dois: Vec<&str> = manifest.workflows.iter().map(|w| w.doi.as_str()).collect();
    dois.sort_unstable();
    dois.dedup();
    assert_eq!(dois.len(), DENOMINATOR, "distinct DOIs");
    let w2 = manifest
        .workflows
        .iter()
        .filter(|w| w.stratum == Stratum::W2)
        .count();
    let w3: Vec<&LockedWorkflow> = manifest
        .workflows
        .iter()
        .filter(|w| w.stratum == Stratum::W3)
        .collect();
    assert_eq!((w2, w3.len()), (W2_SLOTS, W3_SLOTS));
    let mata: Vec<&str> = w3
        .iter()
        .filter(|w| w.mata_slot && !w.expected_mata_functions.is_empty())
        .map(|w| w.slot.as_str())
        .collect();
    assert!(mata.len() >= W3_MATA_RESERVED_MIN, "Mata W3 slots {mata:?}");
    assert_eq!(mata, MATA_SLOTS.map(|(s, _)| s));
    for w in &manifest.workflows {
        assert!(
            w.qualification_outcome.starts_with("qualified"),
            "{}",
            w.slot
        );
        assert!(!w.expected_outputs.is_empty(), "{}: outputs", w.slot);
        assert!(!w.expected_estimates.is_empty(), "{}: estimates", w.slot);
        assert_eq!(
            w.harness_do_script_sha256.len(),
            64,
            "{}: pinned harness",
            w.slot
        );
        for e in &w.expected_estimates {
            assert!(
                w.input_files
                    .iter()
                    .any(|i| i.relative_staging_path == e.source_relative_staging_path),
                "{} {}: source is a staged input",
                w.slot,
                e.estimate.name
            );
        }
    }
    for w in &w3 {
        assert!(!w.expected_disk_ados.is_empty(), "{}: disk ados", w.slot);
    }
}

// ---------------------------------------------------------------------------------------------
// Offline: W3 execution-trace requirements and checker
// ---------------------------------------------------------------------------------------------

#[test]
fn w3_trace_requirements_follow_the_manifest() {
    let manifest = manifest();
    for w in manifest
        .workflows
        .iter()
        .filter(|w| w.stratum == Stratum::W2)
    {
        assert!(
            workflow_trace_requirements(w).unwrap().is_empty(),
            "{}",
            w.slot
        );
        assert_eq!(mata_owner(w).unwrap(), None, "{}", w.slot);
    }
    for w in manifest
        .workflows
        .iter()
        .filter(|w| w.stratum == Stratum::W3)
    {
        let required = workflow_trace_requirements(w).unwrap();
        let disk: Vec<&RequiredTrace> = required.iter().filter(|r| r.kind == "disk_ado").collect();
        assert_eq!(disk.len(), w.expected_disk_ados.len(), "{}", w.slot);
        for (req, ado) in disk.iter().zip(&w.expected_disk_ados) {
            assert_eq!(
                (
                    req.name.as_str(),
                    req.sha256.as_str(),
                    req.path_suffix.as_deref()
                ),
                (
                    ado.program.as_str(),
                    ado.sha256.as_str(),
                    Some(ado.relative_path.as_str())
                ),
                "{}",
                w.slot
            );
        }
        let mata: Vec<&RequiredTrace> = required.iter().filter(|r| r.kind == "mata_fn").collect();
        match MATA_SLOTS.iter().find(|(slot, _)| *slot == w.slot) {
            Some((_, owner)) => {
                let pin = w
                    .expected_disk_ados
                    .iter()
                    .find(|a| a.program == *owner)
                    .expect("Mata owner is pinned");
                assert_eq!(
                    mata_owner(w).unwrap(),
                    Some((owner.to_string(), pin.sha256.clone())),
                    "{}",
                    w.slot
                );
                let names: Vec<&str> = mata.iter().map(|r| r.name.as_str()).collect();
                let expected: Vec<&str> = w
                    .expected_mata_functions
                    .iter()
                    .map(String::as_str)
                    .collect();
                assert_eq!(names, expected, "{}", w.slot);
                assert!(mata.iter().all(|r| r.sha256 == pin.sha256), "{}", w.slot);
            }
            None => {
                assert!(mata.is_empty(), "{}", w.slot);
                assert_eq!(mata_owner(w).unwrap(), None, "{}", w.slot);
            }
        }
    }
}

fn satisfying_trace(required: &[RequiredTrace]) -> Vec<ExecutionTraceEntry> {
    required
        .iter()
        .map(|r| ExecutionTraceEntry {
            kind: if r.kind == "disk_ado" {
                TraceKind::DiskAdo
            } else {
                TraceKind::MataFn
            },
            name: r.name.clone(),
            source_path: r
                .path_suffix
                .as_ref()
                .map(|p| PathBuf::from("/stage/root").join(p)),
            source_sha256: r.sha256.clone(),
        })
        .collect()
}

#[test]
fn w3_trace_checker_fails_closed() {
    let manifest = manifest();
    for (slot, owner) in MATA_SLOTS {
        let w = workflow(&manifest, slot);
        let required = workflow_trace_requirements(w).unwrap();
        let good = satisfying_trace(&required);
        verify_trace(&good, &required).expect("a complete trace passes");
        assert!(verify_workflow_trace(w, &good).passed, "{slot}");

        // A missing DiskAdo entry.
        let missing_ado: Vec<_> = good
            .iter()
            .filter(|e| !(e.kind == TraceKind::DiskAdo && e.name == owner))
            .cloned()
            .collect();
        let err = verify_trace(&missing_ado, &required).unwrap_err();
        assert!(
            err.contains(&format!("disk_ado {owner} is absent")),
            "{err}"
        );
        assert!(!verify_workflow_trace(w, &missing_ado).passed);

        // A DiskAdo entry with the wrong SHA-256 (also when a correct one is present).
        let mut wrong_sha = good.clone();
        wrong_sha.push(ExecutionTraceEntry {
            source_sha256: "0".repeat(64),
            ..good
                .iter()
                .find(|e| e.kind == TraceKind::DiskAdo && e.name == owner)
                .unwrap()
                .clone()
        });
        let err = verify_trace(&wrong_sha, &required).unwrap_err();
        assert!(
            err.contains(&format!("disk_ado {owner} carries SHA-256")),
            "{err}"
        );

        // A DiskAdo entry loaded from another path.
        let moved: Vec<_> = good
            .iter()
            .cloned()
            .map(|mut e| {
                if e.kind == TraceKind::DiskAdo && e.name == owner {
                    e.source_path = Some(PathBuf::from("/elsewhere/other.ado"));
                }
                e
            })
            .collect();
        let err = verify_trace(&moved, &required).unwrap_err();
        assert!(err.contains("not the staged"), "{err}");

        // A missing Mata function.
        let name = &w.expected_mata_functions[0];
        let missing_fn: Vec<_> = good
            .iter()
            .filter(|e| !(e.kind == TraceKind::MataFn && &e.name == name))
            .cloned()
            .collect();
        let err = verify_trace(&missing_fn, &required).unwrap_err();
        assert!(err.contains(&format!("mata_fn {name} is absent")), "{err}");

        // A Mata function attributed to another source.
        let foreign: Vec<_> = good
            .iter()
            .cloned()
            .map(|mut e| {
                if e.kind == TraceKind::MataFn && &e.name == name {
                    e.source_sha256 = "f".repeat(64);
                }
                e
            })
            .collect();
        let err = verify_trace(&foreign, &required).unwrap_err();
        assert!(
            err.contains(&format!("mata_fn {name} carries SHA-256")),
            "{err}"
        );

        // An empty trace (e.g. the package was shadowed by a native implementation).
        assert!(!verify_workflow_trace(w, &[]).passed);
    }
    // A non-Mata W3 slot needs its disk ados only.
    let w = workflow(&manifest, "W3-3");
    let required = workflow_trace_requirements(w).unwrap();
    assert!(required.iter().all(|r| r.kind == "disk_ado"));
    assert!(verify_workflow_trace(w, &satisfying_trace(&required)).passed);
}

#[test]
fn w3_mata_owner_fails_closed_on_ambiguous_metadata() {
    let manifest = manifest();
    let mut w = workflow(&manifest, "W3-5").clone();
    // A second Mata-declaring package makes the owner ambiguous.
    for p in &mut w.stata_dependency_packages {
        p.contains_mata = Some(true);
    }
    assert!(mata_owner(&w).is_err());
    assert!(!verify_workflow_trace(&w, &[]).passed);
    // An owner whose disk-ado pin is missing.
    let mut w = workflow(&manifest, "W3-1").clone();
    w.expected_disk_ados.clear();
    assert!(mata_owner(&w).is_err());
    assert!(workflow_trace_requirements(&w).is_err());
}

// ---------------------------------------------------------------------------------------------
// Offline: the ten-workflow report
// ---------------------------------------------------------------------------------------------

fn timing(stata: [f64; 3], rustata: [f64; 3]) -> WorkflowTiming {
    let engine = |name: &str, reps: [f64; 3]| EngineTiming {
        engine: name.to_string(),
        binary: format!("/bin/{name}"),
        warmup_ms: vec![reps[0]],
        reps_ms: reps.to_vec(),
        reps_process_ms: reps.iter().map(|r| r + 15.0).collect(),
        reps_wall_ms: reps.iter().map(|r| r + 20.0).collect(),
        early_exits: 0,
        median_ms: median(&reps),
        failures: Vec::new(),
        timeouts: 0,
    };
    let s = engine("stata-se", stata);
    let r = engine("rustata", rustata);
    WorkflowTiming {
        warmups: 1,
        reps: 3,
        timeout_secs: 120,
        timing_basis: TimingBasis::PaperOnly,
        speedup: speedup(s.median_ms.unwrap(), r.median_ms.unwrap()),
        stata_se: s,
        rustata: r,
    }
}

fn synthetic_workflow(slot: &str, k: usize) -> WorkflowReport {
    let mut observables = vec![ObservableCheck {
        kind: "estimate".to_string(),
        name: "est|1".to_string(),
        passed: true,
        detail: "e(b) 1x2".to_string(),
    }];
    if slot.starts_with("W3") {
        observables.push(ObservableCheck {
            kind: "trace".to_string(),
            name: "expected_disk_ados + expected_mata_functions".to_string(),
            passed: true,
            detail: "1 disk ado(s), 0 Mata function(s)".to_string(),
        });
    }
    let n = observables.len();
    WorkflowReport {
        slot: slot.to_string(),
        workflow_id: format!("wf{k}"),
        doi: format!("doi:10.1/{k}"),
        title: format!("Workflow {k}"),
        entrypoint: "main.do".to_string(),
        parity_passed: true,
        observables,
        observables_verified: n,
        observables_total: n,
        declared_outputs: 0,
        declared_estimates: 1,
        expected_estimate_probes: 1,
        failures: Vec::new(),
        timing: Some(timing(
            [1000.0 * k as f64, 900.0 * k as f64, 1100.0 * k as f64],
            [100.0 * k as f64, 90.0 * k as f64, 110.0 * k as f64],
        )),
        reference_cache: Some(WorkflowCacheProvenance {
            status: CacheStatus::Hit,
            key_prefix: Some(format!("{k:016x}")),
            captures_cached: 2,
            captures_live: 0,
            captures_uncacheable: 0,
            captures_failed: 0,
            detail: "entry with 2 capture(s)".to_string(),
        }),
    }
}

fn synthetic_cache_evidence() -> ReferenceCacheEvidence {
    ReferenceCache::at("/home/u/.cache/rustata-stata-ref-cache", false).evidence(&Ok(
        StataSeIdentity {
            path: "/usr/local/stata19/stata-se".to_string(),
            canonical_path: "/usr/local/stata19/stata-se".to_string(),
            byte_length: 1,
            modified_unix_secs: 1,
            modified_subsec_nanos: 0,
            sha256: "e".repeat(64),
            version: "stata_version=19.5; born_date=1 Jan 2026; edition=SE".to_string(),
        },
    ))
}

fn synthetic_report() -> ReplicationReport {
    let slots = [
        "W2-1", "W2-2", "W2-3", "W2-4", "W2-5", "W3-1", "W3-2", "W3-3", "W3-4", "W3-5",
    ];
    let workflows = slots
        .iter()
        .enumerate()
        .map(|(i, slot)| synthetic_workflow(slot, i + 1))
        .collect();
    let mut report = ReplicationReport {
        schema: "rustata.replication_report".to_string(),
        schema_version: REPORT_SCHEMA_VERSION,
        scope: "W2+W3".to_string(),
        generated_at_utc: "2026-12-09T00:00:00Z".to_string(),
        mode: ReportMode::Benchmark,
        benchmarks_enabled: true,
        benchmarks_complete: false,
        filtered: false,
        workflow_filter: None,
        parity_jobs: 4,
        benchmark_jobs: Some(1),
        engine_threads_per_capture: ENGINE_THREADS_PER_CAPTURE,
        git: GitEvidence {
            sha: "0".repeat(40),
            clean: true,
            dirty_entries: Vec::new(),
        },
        release_binary: ReleaseBinaryEvidence {
            path: "/t/release/rustata-cli".to_string(),
            sha256: "a".repeat(64),
            byte_length: 4,
            fresh: true,
            profile: "release".to_string(),
            embedded_source_sha256: "b".repeat(64),
            workspace_source_sha256: "b".repeat(64),
            dep_info_path: "/t/release/rustata-cli.d".to_string(),
            inputs_checked: 68,
            stale_inputs: Vec::new(),
        },
        parity_binary: "/t/release/rustata-cli".to_string(),
        release_binary_sha256_after_run: "a".repeat(64),
        reference_engine: ReferenceEngineEvidence {
            engine: "stata-se".to_string(),
            binary: "/usr/local/stata19/stata-se".to_string(),
        },
        reference_cache: synthetic_cache_evidence(),
        benchmark_protocol: Some(BenchmarkProtocol::standard(BENCH_WARMUPS, BENCH_REPS)),
        denominator: DENOMINATOR,
        manifest_amendments: vec![ManifestAmendment {
            ticket: "AIE-102".to_string(),
            date: "2026-12-09".to_string(),
            workflow_id: "wf9".to_string(),
            field: "expected_outputs[out.dta].row_order_invariant".to_string(),
            before: serde_json::Value::Bool(false),
            after: serde_json::Value::Bool(true),
            reason: "written after an unstable sort | tie order".to_string(),
        }],
        workflows,
        summary: ReportSummary::default(),
    };
    report.summarize();
    report
}

#[test]
fn ten_workflow_report_summary_rendering_and_round_trip() {
    let report = synthetic_report();
    let s = &report.summary;
    assert!(s.all_passed, "{:?}", report.problems());
    assert_eq!(
        (
            s.denominator,
            s.workflows_reported,
            s.parity_passed,
            s.missing_workflows
        ),
        (10, 10, 10, 0)
    );
    assert_eq!((s.traces_verified, s.traces_required), (5, 5));
    assert_eq!(s.benchmarks_completed, 10);
    assert!(report.benchmarks_complete);
    assert_eq!(s.reference_cache_hits, 10);
    assert_eq!((s.benchmark_failures, s.benchmark_timeouts), (0, 0));
    assert_eq!(s.median_speedup, Some(10.0));
    assert!((s.geometric_mean_speedup.unwrap() - 10.0).abs() < 1e-9);
    assert_eq!(s.stata_se_total_median_ms, Some(55000.0));
    assert_eq!(s.rustata_total_median_ms, Some(5500.0));
    assert_eq!(s.aggregate_speedup, Some(10.0));
    assert_eq!(s.timing_basis, Some(TimingBasis::PaperOnly));
    // stata-se medians of 1 s to 10 s: nine papers under 10 s, one at 10 s.
    let lengths: Vec<(usize, f64)> = s
        .speedup_by_paper_length
        .iter()
        .map(|b| (b.papers, b.stata_total_ms))
        .collect();
    assert_eq!(lengths, [(0, 0.0), (9, 45_000.0), (1, 10_000.0), (0, 0.0)]);

    let md = render_markdown(&report);
    assert!(
        md.contains(
            "- Speedup, paper only time (stata-se ÷ rustata): median 10.00×, geometric mean 10.00×"
        ),
        "{md}"
    );
    assert!(
        md.contains(
            "- Total time (sum of medians): stata-se 55000.0 ms, rustata 5500.0 ms (10.00×)"
        ),
        "{md}"
    );
    assert!(
        md.contains("| 1 s to under 10 s | 9 | 45.00 | 4.50 | 10.00× | 10.00× |"),
        "{md}"
    );
    assert!(
        md.contains("- stata-se (paper only time): warm-up 1000.0 ms; reps 1000.0, 900.0, 1100.0 ms; median 1000.0 ms; whole-process reps 1015.0, 915.0, 1115.0 ms;"),
        "{md}"
    );
    assert!(md.contains("- Denominator: 10"), "{md}");
    assert!(md.contains("- Mode: **benchmark**"), "{md}");
    assert!(md.contains("**PASS** — parity 10/10 workflows"), "{md}");
    assert!(md.contains("10/10 benchmarks complete"), "{md}");
    assert!(
        md.contains("- W3 execution-trace proof: 5/5 workflows"),
        "{md}"
    );
    assert!(md.contains("| Slot | Workflow | Parity | Observables verified | Trace |"));
    assert!(
        md.contains("| W2-3 | wf3 | PASS | 1/1 | n/a | 3000.0 | 300.0 | 10.00× |"),
        "{md}"
    );
    assert!(
        md.contains("| W3-2 | wf7 | PASS | 2/2 | ok | 7000.0 | 700.0 | 10.00× |"),
        "{md}"
    );
    assert!(md.contains("- Execution trace: ok — 1 disk ado(s), 0 Mata function(s)"));
    assert!(md.contains("- Benchmark failures: 0, timeouts: 0"));
    assert!(md.contains("## Manifest amendments"), "{md}");
    assert!(
        md.contains(
            "| AIE-102 | 2026-12-09 | W3-4 | wf9 | `expected_outputs[out.dta].row_order_invariant` | false | true | written after an unstable sort \\| tie order |"
        ),
        "{md}"
    );

    let dir = tempfile::tempdir().unwrap();
    let (json_path, md_path) = write_report(&report, dir.path(), REPLICATION_REPORT_STEM).unwrap();
    assert!(json_path.ends_with("replication-report.json"));
    assert!(md_path.ends_with("replication-report.md"));
    let back: ReplicationReport =
        serde_json::from_str(&fs::read_to_string(json_path).unwrap()).unwrap();
    assert_eq!(back, report);
}

#[test]
fn ten_workflow_report_fails_closed() {
    // A missing W3 trace proof fails the workflow (finish() recomputes parity).
    let mut report = synthetic_report();
    let w = &mut report.workflows[7];
    w.observables.retain(|c| c.kind != "trace");
    w.failures
        .push("no passing execution-trace proof for a W3 workflow".to_string());
    w.parity_passed = false;
    report.summarize();
    assert!(!report.summary.all_passed);
    assert_eq!(report.summary.traces_verified, 4);
    assert!(
        render_markdown(&report).contains("| W3-3 | wf8 | FAIL | 1/2 | MISSING |")
            || render_markdown(&report).contains("| W3-3 | wf8 | FAIL |")
    );

    // A failed trace observable.
    let mut report = synthetic_report();
    let w = &mut report.workflows[9];
    w.observables[1].passed = false;
    w.parity_passed = false;
    w.failures
        .push("trace: mata_fn uniform is absent".to_string());
    report.summarize();
    assert!(!report.summary.all_passed);
    assert_eq!(report.summary.traces_verified, 4);

    // A skipped workflow (9 of 10 reported).
    let mut report = synthetic_report();
    report.workflows.pop();
    report.summarize();
    assert!(!report.summary.all_passed);
    assert_eq!(report.summary.missing_workflows, 1);
    assert!(
        report
            .problems()
            .iter()
            .any(|p| p.contains("9 workflows reported for a denominator of 10"))
    );

    // A stale release binary.
    let mut report = synthetic_report();
    report.release_binary.fresh = false;
    report.summarize();
    assert!(!report.summary.all_passed);

    // A benchmark timed on a dirty tree (the report must time a committed SHA).
    let mut report = synthetic_report();
    report.git.clean = false;
    report.git.dirty_entries = vec![" M crates/rustata-kernel/src/lib.rs".to_string()];
    report.summarize();
    assert!(!report.summary.all_passed);
    assert!(report.problems().iter().any(|p| p.contains("dirty tree")));

    // An incomplete benchmark.
    let mut report = synthetic_report();
    report.workflows[5]
        .timing
        .as_mut()
        .unwrap()
        .rustata
        .reps_ms
        .pop();
    report.summarize();
    assert!(!report.summary.all_passed, "{:?}", report.problems());

    // A run without a done marker in only one engine: that engine may have stopped on an error.
    let mut report = synthetic_report();
    let t = report.workflows[5].timing.as_mut().unwrap();
    t.stata_se.early_exits = 4;
    report.summarize();
    assert!(!report.summary.all_passed);
    assert_eq!(report.summary.benchmarks_completed, 9);
    // In both, the paper ended the session itself.
    let t = report.workflows[5].timing.as_mut().unwrap();
    t.rustata.early_exits = 4;
    report.summarize();
    assert!(report.summary.all_passed, "{:?}", report.problems());
}

/// A report that timed whole processes (schema v6 and older, or a tampered basis) is never a
/// passing benchmark and contributes to no speedup.
#[test]
fn whole_process_timings_are_never_a_release_benchmark() {
    let mut json = serde_json::to_value(synthetic_report()).unwrap();
    for w in json["workflows"].as_array_mut().unwrap() {
        let t = w["timing"].as_object_mut().unwrap();
        assert!(t.remove("timing_basis").is_some());
        for engine in ["stata_se", "rustata"] {
            let e = t[engine].as_object_mut().unwrap();
            assert!(e.remove("reps_process_ms").is_some());
            assert!(e.remove("early_exits").is_some());
        }
    }
    let mut old: ReplicationReport = serde_json::from_value(json).unwrap();
    old.summarize();
    assert!(!old.summary.all_passed && !old.benchmarks_complete);
    assert_eq!(old.summary.benchmarks_completed, 0);
    assert_eq!(old.summary.median_speedup, None);
    assert!(old.summary.speedup_by_paper_length.is_empty());
    assert!(
        old.problems()
            .iter()
            .any(|p| p.contains("timed the whole process")),
        "{:?}",
        old.problems()
    );
}

fn passing(kind: &str, name: &str) -> ObservableCheck {
    ObservableCheck {
        kind: kind.to_string(),
        name: name.to_string(),
        passed: true,
        detail: "ok".to_string(),
    }
}

#[test]
fn declared_loop_estimates_count_every_expanded_probe() {
    let manifest = manifest();
    // W3-5 declares depvar-list loops: each declaration expands to one probe per iteration, so
    // the parity tally must count probes, not declarations (and still fail closed on a gap).
    let w = workflow(&manifest, "W3-5");
    let probes: Vec<String> = w
        .expected_estimates
        .iter()
        .flat_map(|e| probe_specs(e).expect("locked estimate parses"))
        .map(|spec| spec.name)
        .collect();
    let mut report = WorkflowReport::new(w);
    assert_eq!(report.declared_estimates, w.expected_estimates.len());
    assert_eq!(report.expected_estimate_probes, probes.len());
    assert!(
        probes.len() > report.declared_estimates,
        "W3-5 declares depvar-list loop estimates ({} probes for {} declarations)",
        probes.len(),
        report.declared_estimates
    );
    for output in &w.expected_outputs {
        report
            .observables
            .push(passing("output", &output.relative_staging_path));
    }
    report.observables.push(passing(
        "trace",
        "expected_disk_ados + expected_mata_functions",
    ));
    for name in &probes {
        report.observables.push(passing("estimate", name));
    }

    let mut full = report.clone();
    full.finish();
    assert!(full.parity_passed, "{:?}", full.failures);

    // One loop iteration left unchecked fails the workflow.
    let mut short = report.clone();
    let dropped = short.observables.pop().expect("an estimate probe");
    assert_eq!(dropped.kind, "estimate");
    short.finish();
    assert!(!short.parity_passed);
    assert!(
        short.failures.iter().any(|f| f.contains(&format!(
            "{} of {} estimate probes",
            probes.len() - 1,
            probes.len()
        ))),
        "{:?}",
        short.failures
    );

    // A run that never reached its estimates fails closed too.
    let mut none = WorkflowReport::new(w);
    none.observables.push(passing(
        "trace",
        "expected_disk_ados + expected_mata_functions",
    ));
    none.finish();
    assert!(!none.parity_passed);
}

#[test]
fn report_details_are_bounded_but_keep_their_head() {
    let short = "parity failed (3 mismatches)".to_string();
    assert_eq!(bounded_detail(short.clone()), short);
    let long = format!(
        "parity failed for case \"x\" (581621 mismatches): {}",
        "- row drift é ".repeat(50_000)
    );
    let cut = bounded_detail(long.clone());
    assert!(cut.starts_with("parity failed for case \"x\" (581621 mismatches): "));
    assert!(cut.chars().count() < MAX_DETAIL_CHARS + 80, "{}", cut.len());
    assert!(cut.ends_with(&format!(
        "[{} of {} characters truncated]",
        long.chars().count() - MAX_DETAIL_CHARS,
        long.chars().count()
    )));
}

// ---------------------------------------------------------------------------------------------
// Live: the full ten-workflow replication report
// ---------------------------------------------------------------------------------------------

#[test]
fn replication_w3_parity_trace_and_release_benchmark() {
    if !live_bundles_enabled() {
        eprintln!(
            "skipping: set RUSTATA_STATA_MODE=live RUSTATA_BUNDLES=1 (and RUSTATA_CORPUS_CACHE) to run the ten-workflow replication report"
        );
        return;
    }
    let started = Instant::now();
    let settings =
        ReplicationSettings::from_env().expect("valid replication run settings (fail closed)");
    let reference_cache =
        ReferenceCache::from_env().expect("valid stata-se reference cache settings (fail closed)");
    let cache = CorpusCache::default_location();
    cache
        .require_present()
        .expect("live replication requires a provisioned corpus cache (fail closed)");
    let frozen = bundles::load_frozen().expect("candidates_frozen.json");
    let manifest = manifest();
    assert_eq!(manifest.workflows.len(), DENOMINATOR);
    let stata = LocalStataEngine::from_env().expect("live mode requires stata-se (fail closed)");
    // The identity keys every cached reference capture; without it the cache is not used.
    let stata_identity = StataSeIdentity::probe(&stata).map_err(|err| err.to_string());
    if let Err(err) = &stata_identity {
        eprintln!("stata-se identity unavailable, reference cache disabled for this run: {err}");
    }

    let root = bundles::workspace_root();
    let target = report_target_dir();
    let profile =
        parity_profile_from_env(settings.mode).expect("valid RUSTATA_PARITY_PROFILE (fail closed)");
    let binary = binary_path_for_profile(&target, &profile);
    let release = binary_evidence_for_profile(&binary, &root, &profile)
        .expect("release/parity rustata-cli (fail closed)");
    let build_cmd = if profile == "release" {
        "cargo build --release --locked -p rustata-cli".to_string()
    } else {
        format!("cargo build --profile {profile} --locked -p rustata-cli")
    };
    assert!(
        release.fresh,
        "binary {} is stale for the tested tree (run `{build_cmd}`): {:?}",
        release.path, release.stale_inputs
    );
    // Parity runs the SAME verified release binary the benchmark times; the W3 pinned sources
    // are enforced by the execution policy of both the parity capture and the timed runs.
    let rustata = RustataEngine::with_cli_binary(&binary);
    assert_eq!(rustata.cli_binary().unwrap(), binary);
    let git = git_evidence(&root).expect("git evidence");

    let benchmark = (settings.mode == ReportMode::Benchmark).then(|| BenchmarkPlan {
        binaries: BenchBinaries {
            stata_se: stata.binary().to_path_buf(),
            rustata_release: binary.clone(),
        },
        warmups: BENCH_WARMUPS,
        reps: BENCH_REPS,
    });
    let run = ReplicationRun {
        scope: "W2+W3",
        slot_prefixes: &["W2", "W3"],
        denominator: DENOMINATOR,
        frozen: &frozen,
        manifest: &manifest,
        cache: &cache,
        reference: &stata,
        candidate: &rustata,
        reference_evidence: ReferenceEngineEvidence {
            engine: "stata-se".to_string(),
            binary: stata.binary().display().to_string(),
        },
        reference_cache: &reference_cache,
        stata_identity,
        release_binary: release,
        release_binary_path: binary,
        git,
        settings,
        benchmark,
    };
    let report = run_replication(&run).expect("replication run settings (fail closed)");
    let (json_path, md_path) =
        write_report(&report, &target, REPLICATION_REPORT_STEM).expect("write the report");
    eprintln!("{}", render_markdown(&report));
    eprintln!("wrote {} and {}", json_path.display(), md_path.display());
    eprintln!(
        "[replication] {} mode wall-clock {:.1}s ({} job(s); stata-se reference cache: {} hit, {} miss, {} refreshed, {} disabled)",
        report.mode.label(),
        started.elapsed().as_secs_f64(),
        report.parity_jobs,
        report.summary.reference_cache_hits,
        report.summary.reference_cache_misses,
        report.summary.reference_cache_refreshed,
        report.summary.reference_cache_disabled
    );
    if report.filtered {
        // A filtered subset must pass on its own, but it is never a release result.
        let problems = report.selection_problems();
        assert!(
            problems.is_empty(),
            "filtered replication subset failed:\n{}",
            problems.join("\n")
        );
        assert!(report.summary.selected_workflows_passed);
        assert!(
            !report.summary.all_passed && !report.benchmarks_complete,
            "a filtered run never claims a full-denominator release PASS"
        );
        eprintln!(
            "FILTERED subset ({:?}) passed; NOT a full-denominator release result",
            report.workflow_filter.as_ref().map(|f| &f.selected_slots)
        );
        return;
    }
    let problems = report.problems();
    assert!(
        problems.is_empty(),
        "replication report failed:\n{}",
        problems.join("\n")
    );
    assert!(report.summary.all_passed);
    // Every recorded manifest amendment of the denominator is carried into the report.
    assert_eq!(report.manifest_amendments, manifest.manifest_amendments);
    if !manifest.manifest_amendments.is_empty() {
        assert!(render_markdown(&report).contains("## Manifest amendments"));
    }
    assert_eq!(report.summary.parity_passed, DENOMINATOR);
    assert_eq!(report.summary.traces_verified, W3_SLOTS);
    match report.mode {
        ReportMode::Benchmark => {
            assert!(report.benchmarks_enabled && report.benchmarks_complete);
            assert!(report.parity_jobs >= 1);
            assert_eq!(
                report.benchmark_jobs,
                Some(1),
                "benchmark timing phase is strictly serial"
            );
            assert_eq!(report.summary.benchmarks_completed, DENOMINATOR);
            assert_eq!(report.summary.timing_basis, Some(TimingBasis::PaperOnly));
            assert_eq!(
                (
                    report.summary.benchmark_failures,
                    report.summary.benchmark_timeouts
                ),
                (0, 0)
            );
        }
        ReportMode::Parity => {
            assert!(!report.benchmarks_enabled && !report.benchmarks_complete);
            assert!(report.benchmark_protocol.is_none());
            assert!(report.workflows.iter().all(|w| w.timing.is_none()));
        }
    }
}

#[test]
fn parity_profile_selection_fails_closed_for_benchmarks_and_unknown_profiles() {
    let none = |_: &str| None;
    let parity = |_: &str| Some("release-parity".to_string());
    let release = |_: &str| Some("release".to_string());
    let bogus = |_: &str| Some("debug".to_string());

    assert_eq!(
        parity_profile_from_vars(none, ReportMode::Parity).unwrap(),
        "release"
    );
    assert_eq!(
        parity_profile_from_vars(none, ReportMode::Benchmark).unwrap(),
        "release"
    );
    assert_eq!(
        parity_profile_from_vars(parity, ReportMode::Parity).unwrap(),
        "release-parity"
    );
    assert_eq!(
        parity_profile_from_vars(release, ReportMode::Benchmark).unwrap(),
        "release"
    );
    assert!(parity_profile_from_vars(parity, ReportMode::Benchmark).is_err());
    assert!(parity_profile_from_vars(bogus, ReportMode::Parity).is_err());
    assert_eq!(
        binary_path_for_profile(std::path::Path::new("/t"), "release-parity"),
        PathBuf::from("/t/release-parity/rustata-cli")
    );
}
