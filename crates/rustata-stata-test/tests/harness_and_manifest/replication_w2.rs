//! The manifest, probe, benchmark and report wiring of the replication workflows,
//! on tracked metadata and synthetic scripts. `replication_w3` runs the workflows themselves,
//! the five of W2 included.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use rustata_stata_test::bundles::{
    self, BundleManifest, ExpectedEstimate, LockedExpectedEstimate, StagedWorkflow, W2_SLOTS,
};
use rustata_stata_test::report::{
    BENCH_REPS, BENCH_WARMUPS, BenchBinaries, BenchEngine, BenchExecutionPolicy, BenchmarkProtocol,
    BuildFingerprint, ENGINE_THREADS_PER_CAPTURE, EngineTiming, GitEvidence, HitRange,
    ObservableCheck, PROBE_HIT_BLOCK_CAP, PROBE_HIT_BLOCK_ROWS, PROBE_SENTINEL_RC, PaperEnd,
    REPORT_SCHEMA_VERSION, ReferenceCache, ReferenceEngineEvidence, ReleaseBinaryEvidence,
    ReplicationReport, ReportMode, ReportSummary, ResultFamily, TimingBasis, W2_REPORT_STEM,
    WorkflowReport, WorkflowTiming, bench, bench_entry_script, build_probe_case, evaluate_probe,
    geometric_mean, hit_block_name, hook_statements, instrument_source, manifest_digest, median,
    parse_dep_info, probe_harness_script, probe_spec, probe_specs, release_binary_evidence,
    release_binary_path, render_markdown, run_bench_once, speedup, workspace_source_manifest,
    write_report,
};
use rustata_stata_test::{
    CapturedObservation, CapturedRun, DEFAULT_OBSERVATION_MARKER, DiffCase, DifferentialEngine,
    ExecutionMode, LocalStataEngine, MissingTag, NumericCell, RustataEngine, ScalarValue, Stage,
    StripedMatrix, probe_bwrap,
};

fn manifest() -> BundleManifest {
    bundles::load_locked_manifest().expect("tracked manifest.json")
}

fn w2_estimates(manifest: &BundleManifest) -> Vec<&LockedExpectedEstimate> {
    manifest
        .workflows
        .iter()
        .filter(|w| w.slot.starts_with("W2"))
        .flat_map(|w| &w.expected_estimates)
        .collect()
}

fn estimate<'a>(manifest: &'a BundleManifest, name: &str) -> &'a LockedExpectedEstimate {
    w2_estimates(manifest)
        .into_iter()
        .find(|e| e.estimate.name == name)
        .unwrap_or_else(|| panic!("declared estimate {name}"))
}

// ---------------------------------------------------------------------------------------------
// Offline wiring: manifest + declared-estimate probes
// ---------------------------------------------------------------------------------------------

#[test]
fn every_declared_w2_estimate_resolves_to_a_probe_spec() {
    let manifest = manifest();
    let all = w2_estimates(&manifest);
    assert_eq!(all.len(), 23);
    for locked in &all {
        let spec = probe_spec(locked).unwrap_or_else(|e| panic!("{}: {e}", locked.estimate.name));
        assert_eq!(spec.start_line, locked.source_line_start);
        assert!(spec.end_line >= spec.start_line);
        assert!(spec.ordinal >= 1);
        assert!(
            spec.expects_matrix() || spec.compares_dataset() || !spec.r_results().is_empty(),
            "{}: every probe checks something declared",
            spec.name
        );
    }

    let sim5 = probe_spec(estimate(&manifest, "i2_sim5_earn1000")).unwrap();
    assert_eq!(
        (sim5.ordinal, sim5.depvar_filter.as_deref()),
        (4, Some("earnings"))
    );
    assert_eq!(sim5.matrix_terms(), ["evicted", "_cons"]);

    let est2 = probe_spec(estimate(&manifest, "t2_est2_mean_nevertreated")).unwrap();
    assert_eq!(est2.restore.as_deref(), Some("est2"));
    assert_eq!(est2.depvar_filter, None);
    assert_eq!(est2.ordinal, 1);

    let active = probe_spec(estimate(&manifest, "t1_ipv_12mo_active")).unwrap();
    assert_eq!(
        (active.ordinal, active.depvar_filter.as_deref()),
        (2, Some("ipv_12mo"))
    );

    let margins = probe_spec(estimate(&manifest, "a26_c1_ols_literacy")).unwrap();
    assert_eq!((margins.start_line, margins.end_line), (41, 42));

    let forward = probe_spec(estimate(&manifest, "a37_c6_probit_forward_literacy1")).unwrap();
    assert_eq!(forward.depvar_filter.as_deref(), Some("f.literacy1_true"));

    let ft1 = probe_spec(estimate(&manifest, "a36_c1_rreg_t_spent_ft1")).unwrap();
    assert_eq!((ft1.ordinal, ft1.end_line), (1, 367));

    let means = probe_spec(estimate(&manifest, "abcode_weighted_means")).unwrap();
    assert_eq!(means.depvar_filter, None, "a varlist range never filters");
    assert_eq!(means.r_results(), ["mean"]);
    assert!(!means.expects_matrix());
    assert_eq!(means.family, ResultFamily::Returned);
    assert_eq!(
        means.all_hits,
        Some(HitRange {
            first: "data".to_string(),
            last: "NoPeop".to_string()
        }),
        "the declared data..NoPeop range is verified hit by hit, never reduced to hit 1"
    );

    let collapse = probe_spec(estimate(&manifest, "abcode_collapse")).unwrap();
    assert!(collapse.compares_dataset());
    assert_eq!(collapse.family, ResultFamily::Dataset);
    assert_eq!((collapse.start_line, collapse.end_line), (131, 133));

    let counts = probe_spec(estimate(&manifest, "t1_cohort_counts")).unwrap();
    assert_eq!(counts.family, ResultFamily::StatMatrices);
    assert_eq!(counts.stat_matrices().len(), 2);
    for name in [
        "i2_sim1_baseline",
        "t2_est1_mean_treated",
        "t1_ipv_often_full",
        "a26_c1_ols_literacy",
        "a28_c1_rreg_prob_interaction",
        "a34_c1_probit_basic_time",
    ] {
        let spec = probe_spec(estimate(&manifest, name)).unwrap();
        assert_eq!(spec.family, ResultFamily::Coefficients, "{name}");
        assert!(spec.all_hits.is_none(), "{name}");
        assert!(spec.stat_matrices().is_empty(), "{name}");
    }
    // Every W2 estimate except the declared loop is a single-hit probe.
    let loops: Vec<&str> = all
        .iter()
        .filter(|l| probe_spec(l).unwrap().all_hits.is_some())
        .map(|l| l.estimate.name.as_str())
        .collect();
    assert_eq!(loops, ["abcode_weighted_means"]);
}

fn synthetic_spec(start: usize, end: usize, depvar: Option<&str>) -> LockedExpectedEstimate {
    LockedExpectedEstimate {
        estimate: ExpectedEstimate {
            name: "synthetic".to_string(),
            command: "reg y x".to_string(),
            depvar: depvar.map(str::to_string),
            coefficient_stripe: vec!["x".to_string(), "_cons".to_string()],
            vce: None,
            sample: "all obs (eststo m1)".to_string(),
            source_line: if start == end {
                format!("main.do:{start} (loop iteration 2)")
            } else {
                format!("main.do:{start}-{end}")
            },
        },
        source_relative_staging_path: "main.do".to_string(),
        source_line_start: start,
        row_order_invariant: false,
    }
}

const SYNTHETIC: &str = r"clear
reg y x ///
    z if a
di 1
#delimit ;
foreach v in a b {;
  reg `v' x
     z, robust; // trailing comment
};
#d cr
estpost margins, dydx(x)
di 2
";

fn lines_of(bytes: &[u8]) -> Vec<String> {
    String::from_utf8(bytes.to_vec())
        .unwrap()
        .lines()
        .map(str::to_string)
        .collect()
}

#[test]
fn instrumentation_follows_cr_continuations() {
    let spec = probe_spec(&synthetic_spec(2, 2, Some("Y"))).unwrap();
    assert_eq!(spec.ordinal, 2);
    assert_eq!(spec.restore.as_deref(), Some("m1"));
    assert_eq!(spec.depvar_filter.as_deref(), Some("y"));
    let out = lines_of(&instrument_source(SYNTHETIC.as_bytes(), &spec).unwrap());
    assert_eq!(out[2], "    z if a");
    assert_eq!(out[3], "global RSXPROBE_DV `\"`e(depvar)'\"'");
    assert_eq!(
        out[4],
        "if `\"$RSXPROBE_HIT\"' == \"\" global RSXPROBE_HIT 0"
    );
    assert_eq!(out[5], "if lower(`\"$RSXPROBE_DV\"') == \"y\" {");
    assert!(out.iter().any(|l| l == "if $RSXPROBE_HIT == 2 {"));
    assert!(out.iter().any(|l| l == "estimates restore m1"));
    assert!(
        out.iter()
            .any(|l| l == &format!("exit {PROBE_SENTINEL_RC}"))
    );
    let r_capture = out
        .iter()
        .position(|l| l == "local __rsx_names : r(scalars)");
    let restore = out.iter().position(|l| l == "estimates restore m1");
    let e_capture = out
        .iter()
        .position(|l| l == "local __rsx_names : e(scalars)");
    assert!(
        r_capture < restore && restore < e_capture,
        "r() before restore before e()"
    );
    // Original lines are kept verbatim and in order.
    let original: Vec<&str> = SYNTHETIC.lines().collect();
    let kept: Vec<&str> = out
        .iter()
        .map(String::as_str)
        .filter(|l| original.contains(l))
        .collect();
    assert_eq!(kept, original);
}

#[test]
fn instrumentation_terminates_hook_statements_under_delimit_semicolon() {
    let spec = probe_spec(&synthetic_spec(7, 7, None)).unwrap();
    let out = lines_of(&instrument_source(SYNTHETIC.as_bytes(), &spec).unwrap());
    assert_eq!(out[7], "     z, robust; // trailing comment");
    assert_eq!(
        out[8],
        "if `\"$RSXPROBE_HIT\"' == \"\" global RSXPROBE_HIT 0;"
    );
    assert_eq!(out[9], "global RSXPROBE_HIT = $RSXPROBE_HIT + 1;");
    assert!(
        out.iter()
            .any(|l| l == "foreach __rsx_s of local __rsx_names {;")
    );
    assert!(
        out.iter()
            .any(|l| l == &format!("exit {PROBE_SENTINEL_RC};"))
    );
    assert!(!out.iter().any(|l| l.starts_with("global RSXPROBE_DV")));
    // After `#d cr` the mode is back to cr.
    let after = probe_spec(&synthetic_spec(11, 11, None)).unwrap();
    let out = lines_of(&instrument_source(SYNTHETIC.as_bytes(), &after).unwrap());
    assert_eq!(
        out[11],
        "if `\"$RSXPROBE_HIT\"' == \"\" global RSXPROBE_HIT 0"
    );
}

#[test]
fn instrumentation_spans_a_statement_range_and_keeps_crlf() {
    let crlf = SYNTHETIC.replace('\n', "\r\n");
    let spec = probe_spec(&synthetic_spec(2, 4, Some("y"))).unwrap();
    let out = instrument_source(crlf.as_bytes(), &spec).unwrap();
    let text = String::from_utf8(out).unwrap();
    assert!(!text.replace("\r\n", "").contains('\n'), "CRLF preserved");
    let lines: Vec<&str> = text.split("\r\n").collect();
    // Depvar captured after the estimation statement (lines 2-3) ...
    assert_eq!(lines[3], "global RSXPROBE_DV `\"`e(depvar)'\"'");
    assert_eq!(lines[4], "di 1");
    // ... and the hook after the end of the declared range (line 4).
    assert_eq!(
        lines[5],
        "if `\"$RSXPROBE_HIT\"' == \"\" global RSXPROBE_HIT 0"
    );
}

#[test]
fn instrumentation_fails_closed_when_it_cannot_place_the_hook() {
    let mid_line = "#delimit ;\nreg y x; di 1;\n";
    let spec = probe_spec(&synthetic_spec(2, 2, None)).unwrap();
    assert!(instrument_source(mid_line.as_bytes(), &spec).is_err());

    let commented = "/* start\nreg y x\n*/\n";
    assert!(instrument_source(commented.as_bytes(), &spec).is_err());

    let short = "reg y x\n";
    assert!(instrument_source(short.as_bytes(), &spec).is_err());

    let unterminated = "#delimit ;\nreg y x\n";
    assert!(instrument_source(unterminated.as_bytes(), &spec).is_err());

    // `;` inside strings and `//` comments never ends a `#delimit ;` statement.
    let quoted = "#delimit ;\ndi \"a;b\" // c;\n  ;\n";
    let out = lines_of(&instrument_source(quoted.as_bytes(), &spec).unwrap());
    assert_eq!(out[2], "  ;");
    assert!(out[3].ends_with("RSXPROBE_HIT 0;"));
}

#[test]
fn probe_specs_reject_inconsistent_metadata() {
    let mut bad = synthetic_spec(5, 5, None);
    bad.source_line_start = 6;
    assert!(probe_spec(&bad).is_err());
    let mut reversed = synthetic_spec(5, 5, None);
    reversed.estimate.source_line = "main.do:5-3".to_string();
    assert!(probe_spec(&reversed).is_err());
    let mut injected = synthetic_spec(5, 5, Some("y\" == \"y"));
    injected.estimate.depvar = Some("y\" == \"y".to_string());
    assert!(probe_spec(&injected).is_err());
}

#[test]
fn probe_harness_runs_the_entry_under_capture_noisily() {
    let harness = format!(
        "* harness\nglobal RUSTATA_STAGE_ROOT \"`c(pwd)'\"\ncd \"sub\"\ndo \"main.do\"\n{DEFAULT_OBSERVATION_MARKER}\n"
    );
    let probe = probe_harness_script(&harness).unwrap();
    assert!(probe.contains("\ncapture noisily do \"main.do\"\n"));
    assert!(probe.ends_with(&format!("{DEFAULT_OBSERVATION_MARKER}\n")));
    let twice = format!("do \"a.do\"\ndo \"b.do\"\n{DEFAULT_OBSERVATION_MARKER}\n");
    assert!(probe_harness_script(&twice).is_err());
}

// ---------------------------------------------------------------------------------------------
// Declared-estimate probes
// ---------------------------------------------------------------------------------------------

/// A synthetic staged workflow whose harness runs `path` (holding `source`).
fn synthetic_staged(path: &str, source: &str) -> StagedWorkflow {
    let harness = format!("* harness\ndo \"{path}\"\n{DEFAULT_OBSERVATION_MARKER}\n");
    let case = DiffCase::workflow("w2.synthetic", harness.clone())
        .with_input_file(path, source.as_bytes().to_vec());
    StagedWorkflow {
        case,
        harness_do_script: harness,
        inputs: Vec::new(),
        root_normalization: None,
        option2_wrapper: None,
    }
}

/// A script with `statements` starting at 1-based line `at` (filler comments around them).
fn script_with_statements_at(at: usize, statements: &[&str]) -> String {
    let mut lines: Vec<String> = (1..at).map(|i| format!("* line {i}")).collect();
    lines.extend(statements.iter().map(ToString::to_string));
    lines.push("* end".to_string());
    lines.join("\n") + "\n"
}

fn stripes(names: &[&str]) -> Vec<(String, String)> {
    names
        .iter()
        .map(|n| (String::new(), (*n).to_string()))
        .collect()
}

fn finite_row(names: &[&str], values: &[f64]) -> StripedMatrix {
    StripedMatrix::new(
        1,
        names.len(),
        stripes(&["y1"]),
        stripes(names),
        values.iter().map(|v| NumericCell::Finite(*v)).collect(),
    )
}

/// One engine's single-hit probe observation: the sentinel fired, `e(b)` over `b_columns`
/// (none when empty), a conformable `e(V)` when `with_v`, the given `e(sample)` and `e()`
/// scalars, and an empty `r()` inventory.
fn single_hit_observation(
    b_columns: &[&str],
    with_v: bool,
    sample: Option<Vec<bool>>,
    e_scalars: &[(&str, f64)],
) -> CapturedObservation {
    let mut obs = CapturedObservation::empty_completed(PROBE_SENTINEL_RC);
    let text = |s: &str| ScalarValue::String(s.to_string());
    obs.scalars
        .insert("scalar(__rsx_rnames)".to_string(), text(""));
    obs.scalars
        .insert("scalar(__rsx_rcount)".to_string(), ScalarValue::Float(0.0));
    let e_names: Vec<&str> = e_scalars.iter().map(|(n, _)| *n).collect();
    obs.scalars
        .insert("scalar(__rsx_enames)".to_string(), text(&e_names.join(" ")));
    obs.scalars.insert(
        "scalar(__rsx_ecount)".to_string(),
        ScalarValue::Float(e_names.len() as f64),
    );
    if !e_scalars.is_empty() {
        let values: Vec<f64> = e_scalars.iter().map(|(_, v)| *v).collect();
        obs.matrices
            .insert("__rsx_evals".to_string(), finite_row(&e_names, &values));
    }
    if !b_columns.is_empty() {
        let k = b_columns.len();
        let values: Vec<f64> = (0..k).map(|i| 0.25 * (i as f64 + 1.0)).collect();
        obs.matrices
            .insert("e(b)".to_string(), finite_row(b_columns, &values));
        if with_v {
            let v = StripedMatrix::new(
                k,
                k,
                stripes(b_columns),
                stripes(b_columns),
                (0..k * k)
                    .map(|i| NumericCell::Finite(if i % (k + 1) == 0 { 0.01 } else { 0.0 }))
                    .collect(),
            );
            obs.matrices.insert("e(V)".to_string(), v);
        }
    }
    obs.sample = sample;
    obs
}

/// Evaluate `spec` with the SAME observation from both engines (an attacker who controls both
/// sides never fails a pure parity check).
fn evaluate_identical(
    staged: &StagedWorkflow,
    locked: &LockedExpectedEstimate,
    obs: CapturedObservation,
) -> rustata_stata_test::report::ProbeOutcome {
    let spec = probe_spec(locked).unwrap();
    let case = build_probe_case(staged, &spec).unwrap();
    let run = CapturedRun::from_single(obs);
    evaluate_probe(&spec, &case, &run, &run)
}

fn has_failure(outcome: &rustata_stata_test::report::ProbeOutcome, needle: &str) -> bool {
    outcome.failures.iter().any(|f| f.contains(needle))
}

/// An attack on the locked `i2_sim1_baseline` probe. Both engines report the two
/// declared coefficient stripes but NO `e(V)`, NO `e(sample)` and an EMPTY `e()` scalar
/// inventory; the sentinel `_rc 7319` used to switch every required observable off.
#[test]
fn i2_sim1_baseline_without_v_sample_or_e_scalars_fails() {
    let manifest = manifest();
    let locked = estimate(&manifest, "i2_sim1_baseline");
    let spec = probe_spec(locked).unwrap();
    assert_eq!(spec.family, ResultFamily::Coefficients);
    let source = script_with_statements_at(
        locked.source_line_start,
        &["eststo sim1: reg earnings evicted", "esttab sim1"],
    );
    let staged = synthetic_staged(&locked.source_relative_staging_path, &source);
    let case = build_probe_case(&staged, &spec).unwrap();
    assert_eq!(case.expected_rc, PROBE_SENTINEL_RC);
    assert_eq!(case.observation_sentinel_rc, Some(PROBE_SENTINEL_RC));
    assert!(
        case.enforces_required_observables(),
        "the probe sentinel is an observation point, never an expected command error"
    );
    assert!(case.require_sample);
    for required in ["e(b)", "e(V)", "__rsx_evals"] {
        assert!(
            case.required_matrices.iter().any(|m| m == required),
            "{required}"
        );
    }

    let attack = single_hit_observation(&["evicted", "_cons"], false, None, &[]);
    let outcome = evaluate_identical(&staged, locked, attack);
    assert!(
        !outcome.passed(),
        "Astra's i2 attack must fail: {outcome:?}"
    );
    assert!(
        has_failure(&outcome, "e(V) was not captured"),
        "{outcome:?}"
    );
    assert!(
        has_failure(&outcome, "e(sample) was not captured"),
        "{outcome:?}"
    );
    assert!(
        has_failure(&outcome, "the e() scalar inventory is empty"),
        "{outcome:?}"
    );
    // The comparator itself enforces the required observables despite the sentinel rc.
    assert!(has_failure(&outcome, "parity:"), "{outcome:?}");

    // Each missing piece alone fails.
    let full_scalars = [("N", 301_000.0), ("df_r", 300_998.0), ("r2", 0.04)];
    let sample = Some(vec![true, true, false, true]);
    for (label, obs) in [
        (
            "no e(V)",
            single_hit_observation(&["evicted", "_cons"], false, sample.clone(), &full_scalars),
        ),
        (
            "no e(sample)",
            single_hit_observation(&["evicted", "_cons"], true, None, &full_scalars),
        ),
        (
            "empty e(sample)",
            single_hit_observation(&["evicted", "_cons"], true, Some(Vec::new()), &full_scalars),
        ),
        (
            "e(sample) marks nothing",
            single_hit_observation(
                &["evicted", "_cons"],
                true,
                Some(vec![false; 4]),
                &full_scalars,
            ),
        ),
        (
            "no e() scalars",
            single_hit_observation(&["evicted", "_cons"], true, sample.clone(), &[]),
        ),
        (
            "no e(b)",
            single_hit_observation(&[], false, sample.clone(), &full_scalars),
        ),
    ] {
        let outcome = evaluate_identical(&staged, locked, obs);
        assert!(!outcome.passed(), "{label} must fail: {outcome:?}");
    }

    // e(V) must be conformable with e(b) (same order, same stripes).
    let mut skewed =
        single_hit_observation(&["evicted", "_cons"], true, sample.clone(), &full_scalars);
    skewed
        .matrices
        .get_mut("e(V)")
        .unwrap()
        .row_stripes
        .reverse();
    let outcome = evaluate_identical(&staged, locked, skewed);
    assert!(
        has_failure(&outcome, "not conformable with e(b)"),
        "{outcome:?}"
    );

    // Positive control: the complete estimation result passes.
    let complete = single_hit_observation(&["evicted", "_cons"], true, sample, &full_scalars);
    let outcome = evaluate_identical(&staged, locked, complete);
    assert!(outcome.passed(), "{outcome:?}");
    assert!(outcome.detail.contains("e(V) 2x2"), "{}", outcome.detail);
    assert!(
        outcome.detail.contains("e(sample) 3/4 obs"),
        "{}",
        outcome.detail
    );
    assert!(
        outcome.detail.contains("3 e() scalars"),
        "{}",
        outcome.detail
    );
}

/// One engine missing `e(V)` / `e(sample)` fails parity even when the other has them.
#[test]
fn probe_parity_requires_v_and_sample_from_both_engines() {
    let manifest = manifest();
    let locked = estimate(&manifest, "i2_sim1_baseline");
    let spec = probe_spec(locked).unwrap();
    let source = script_with_statements_at(
        locked.source_line_start,
        &["eststo sim1: reg earnings evicted"],
    );
    let staged = synthetic_staged(&locked.source_relative_staging_path, &source);
    let case = build_probe_case(&staged, &spec).unwrap();
    let scalars = [("N", 4.0), ("r2", 0.5)];
    let sample = Some(vec![true, true, true, true]);
    let full = CapturedRun::from_single(single_hit_observation(
        &["evicted", "_cons"],
        true,
        sample.clone(),
        &scalars,
    ));
    for partial in [
        single_hit_observation(&["evicted", "_cons"], false, sample.clone(), &scalars),
        single_hit_observation(&["evicted", "_cons"], true, None, &scalars),
        single_hit_observation(&["evicted", "_cons"], true, sample.clone(), &[]),
    ] {
        let partial = CapturedRun::from_single(partial);
        assert!(!evaluate_probe(&spec, &case, &full, &partial).passed());
        assert!(!evaluate_probe(&spec, &case, &partial, &full).passed());
    }
    assert!(evaluate_probe(&spec, &case, &full, &full).passed());
}

/// An attack on `a34_c1_probit_basic_time`: a sole `9.basic_time` column used to
/// satisfy BOTH declared `2.basic_time` and `3.basic_time`.
#[test]
fn a34_probit_basic_time_requires_exact_distinct_factor_levels() {
    let manifest = manifest();
    let locked = estimate(&manifest, "a34_c1_probit_basic_time");
    let spec = probe_spec(locked).unwrap();
    assert_eq!(spec.family, ResultFamily::Coefficients);
    assert_eq!(spec.matrix_terms(), ["2.basic_time", "3.basic_time"]);
    let source = script_with_statements_at(
        locked.source_line_start,
        &[
            "probit inf_perc_point_ans i.basic_time `controls' if wave == 1",
            "estpost margins, dydx(basic_time)",
        ],
    );
    let staged = synthetic_staged(&locked.source_relative_staging_path, &source);
    let outcome_for = |columns: &[&str]| {
        evaluate_identical(
            &staged,
            locked,
            single_hit_observation(
                columns,
                true,
                Some(vec![true, false, true]),
                &[("N", 2.0), ("k", 3.0)],
            ),
        )
    };

    let attack = outcome_for(&["9.basic_time"]);
    assert!(!attack.passed(), "Astra's a34 attack must fail: {attack:?}");
    for term in ["2.basic_time", "3.basic_time"] {
        assert!(
            has_failure(
                &attack,
                &format!("declared stripe term \"{term}\" has no e(b) column")
            ),
            "{term}: {attack:?}"
        );
    }

    // One column can never satisfy two declared requirements.
    let one = outcome_for(&["2.basic_time"]);
    assert!(!one.passed());
    assert!(
        has_failure(&one, "\"3.basic_time\" has no e(b) column"),
        "{one:?}"
    );
    assert!(
        !has_failure(&one, "\"2.basic_time\" has no e(b) column"),
        "{one:?}"
    );

    // Base / omitted annotations are NOT the estimated level; `bn` (no base) is.
    for columns in [
        &["2b.basic_time", "3.basic_time"][..],
        &["2o.basic_time", "3.basic_time"][..],
        &["2.basic_time", "3o.basic_time"][..],
        &["basic_time"][..],
        &["c.basic_time", "3.basic_time"][..],
        &["2.basic_time#1.wave", "3.basic_time"][..],
        &["2.other", "3.basic_time"][..],
        &["12.basic_time", "3.basic_time"][..],
    ] {
        let outcome = outcome_for(columns);
        assert!(!outcome.passed(), "{columns:?} must fail: {outcome:?}");
    }
    for columns in [
        &["1b.basic_time", "2.basic_time", "3.basic_time"][..],
        &["2.basic_time", "3.basic_time"][..],
        &["2bn.basic_time", "3bn.basic_time"][..],
        &["3.basic_time", "2.basic_time", "_cons"][..],
    ] {
        let outcome = outcome_for(columns);
        assert!(outcome.passed(), "{columns:?} must pass: {outcome:?}");
    }
}

/// W3-1 (`e4guhx`) `t1_col1_english` regresses on collinear plain
/// imputation flags; BOTH engines keep them in `e(b)` as `o.<var>`. A declared bare plain
/// variable is satisfied by its own `o.<var>` column, while base levels and omitted FACTOR levels
/// stay rejected (W2-B P0 #3).
#[test]
fn w3_1_collinear_plain_regressors_match_their_omitted_columns() {
    let manifest = manifest();
    let locked = manifest
        .workflows
        .iter()
        .flat_map(|w| &w.expected_estimates)
        .find(|e| e.estimate.name == "t1_col1_english")
        .expect("declared W3-1 estimate t1_col1_english");
    let spec = probe_spec(locked).unwrap();
    assert_eq!(spec.family, ResultFamily::Coefficients);
    let source = script_with_statements_at(locked.source_line_start, &[&locked.estimate.command]);
    let staged = synthetic_staged(&locked.source_relative_staging_path, &source);
    let declared: Vec<&str> = spec.matrix_terms();
    let omitted = [
        "age_sq_imp_flag",
        "age_imp_flag",
        "educ_bach_lower_imp_flag",
        "years_experience_sq_imp_flag",
    ];
    let with = |rewrite: &dyn Fn(&str) -> String| -> Vec<String> {
        declared
            .iter()
            .map(|t| {
                if omitted.contains(t) {
                    rewrite(t)
                } else {
                    (*t).to_string()
                }
            })
            .collect()
    };
    let outcome_for = |columns: &[String]| {
        let columns: Vec<&str> = columns.iter().map(String::as_str).collect();
        evaluate_identical(
            &staged,
            locked,
            single_hit_observation(
                &columns,
                true,
                Some(vec![true, false, true]),
                &[("N", 2.0), ("r2", 0.3)],
            ),
        )
    };

    // The live stata-se 19.5 stripe (collinear flags kept as `o.<var>`) passes.
    let live = with(&|t| format!("o.{t}"));
    let outcome = outcome_for(&live);
    assert!(outcome.passed(), "{outcome:?}");

    // Base levels and omitted factor levels never stand in for a declared plain variable.
    for (label, rewrite) in [
        (
            "b.",
            &(|t: &str| format!("b.{t}")) as &dyn Fn(&str) -> String,
        ),
        ("0b.", &|t: &str| format!("0b.{t}")),
        ("1o.", &|t: &str| format!("1o.{t}")),
        ("o.1.", &|t: &str| format!("o.1.{t}")),
        ("co.", &|t: &str| format!("co.{t}")),
        ("o.L.", &|t: &str| format!("o.L.{t}")),
    ] {
        let outcome = outcome_for(&with(rewrite));
        assert!(!outcome.passed(), "{label} must fail: {outcome:?}");
        for term in omitted {
            assert!(
                has_failure(
                    &outcome,
                    &format!("declared stripe term \"{term}\" has no e(b) column")
                ),
                "{label} {term}: {outcome:?}"
            );
        }
    }

    // A dropped column (instead of `o.<var>`) still fails.
    let dropped: Vec<String> = declared
        .iter()
        .filter(|t| !omitted.contains(t))
        .map(ToString::to_string)
        .collect();
    assert!(!outcome_for(&dropped).passed());
}

/// A probe that posts estimation results cancels a `preserve` pending in the hook's
/// frame right before the sentinel `exit` (after every capture), so the unwind cannot restore
/// pre-estimation data (on which Stata zeroes `e(sample)`); other families leave it alone.
#[test]
fn estimation_probe_hooks_cancel_a_pending_preserve_before_the_sentinel() {
    let manifest = manifest();
    let mut seen = [false; 2];
    for locked in manifest
        .workflows
        .iter()
        .flat_map(|w| &w.expected_estimates)
    {
        for spec in probe_specs(locked).unwrap() {
            if spec.all_hits.is_some() {
                continue;
            }
            let hook = hook_statements(&spec, None).unwrap();
            let exit = hook
                .iter()
                .position(|l| l == &format!("exit {PROBE_SENTINEL_RC}"))
                .expect("sentinel exit");
            let cancels = hook.iter().filter(|l| *l == "capture restore, not").count();
            if spec.posts_estimation_results() {
                seen[0] = true;
                assert_eq!(cancels, 1, "{}", spec.name);
                assert_eq!(hook[exit - 1], "capture restore, not", "{}", spec.name);
            } else {
                seen[1] = true;
                assert_eq!(cancels, 0, "{}", spec.name);
            }
        }
    }
    assert_eq!(seen, [true, true], "both kinds of probe are declared");
}

/// The shape of W3-4 `2_table_1.do`: an estimation inside a do-file `preserve` ... `restore`
/// block is probed with its real, non-empty `e(sample)` on the data it was fitted on, in both
/// engines.
#[test]
fn live_probe_inside_a_preserve_block_observes_the_real_e_sample() {
    if !matches!(
        ExecutionMode::from_env().expect("valid RUSTATA_STATA_MODE"),
        ExecutionMode::Live
    ) {
        return;
    }
    let source = "clear\nset obs 40\ngen id = _n\ngen double x = mod(_n*7, 11)\n\
                  gen double y = 2 + 0.5*x + mod(_n*3, 5)\npreserve\nkeep if id > 10\n\
                  reg y x\nrestore\n";
    let mut locked = synthetic_spec(8, 8, None);
    locked.estimate.sample = "id > 10, inside preserve".to_string();
    locked.estimate.source_line = "main.do:8".to_string();
    let spec = probe_spec(&locked).unwrap();
    assert!(spec.restore.is_none() && spec.posts_estimation_results());
    let staged = synthetic_staged("main.do", source);
    let case = build_probe_case(&staged, &spec).unwrap();
    let reference = LocalStataEngine::from_env()
        .expect("live stata-se")
        .execute_run(&case)
        .expect("stata-se probe run");
    let candidate = RustataEngine::new()
        .execute_run(&case)
        .expect("rustata probe run");
    let outcome = evaluate_probe(&spec, &case, &reference, &candidate);
    assert!(outcome.passed(), "{outcome:?}");
    for run in [&reference, &candidate] {
        let sample = run
            .checkpoints
            .last()
            .and_then(|c| c.sample.clone())
            .expect("e(sample) captured");
        assert_eq!(sample, vec![true; 30], "the 30 kept observations");
    }
    assert!(
        outcome.detail.contains("e(sample) 30/30 obs"),
        "{outcome:?}"
    );
}

/// A W2-5 shaped loop (`foreach var of varlist a-c { sum `var' ... }` inside a group
/// loop) instruments EVERY hit: no sentinel abort, the declared range expanded at hit 1, and
/// each hit's range position + `r()` scalars appended to the block matrices.
fn synthetic_loop_estimate() -> (LockedExpectedEstimate, String) {
    let locked = LockedExpectedEstimate {
        estimate: ExpectedEstimate {
            name: "synthetic_loop_means".to_string(),
            command: "sum <var> if g==<group> [aweight=w], mean  (3 measures x each g)".to_string(),
            depvar: Some("a..c".to_string()),
            coefficient_stripe: vec!["r(mean)".to_string()],
            vce: None,
            sample: "all obs".to_string(),
            source_line: "main.do:4".to_string(),
        },
        source_relative_staging_path: "main.do".to_string(),
        source_line_start: 4,
        row_order_invariant: false,
    };
    let source = "use \"in.dta\", clear\n\
                  foreach g of numlist 1/2 {\n\
                  \x20 foreach var of varlist a-c {\n\
                  \x20   quietly sum `var' if g==`g' [aweight=w], mean\n\
                  \x20   replace m_`var' = r(mean) if g==`g'\n\
                  \x20 }\n\
                  }\n"
    .to_string();
    (locked, source)
}

#[test]
fn all_hit_loop_probe_instruments_every_iteration() {
    let (locked, source) = synthetic_loop_estimate();
    let spec = probe_spec(&locked).unwrap();
    assert_eq!(spec.family, ResultFamily::Returned);
    assert_eq!(
        spec.all_hits,
        Some(HitRange {
            first: "a".to_string(),
            last: "c".to_string()
        })
    );
    let out = lines_of(&instrument_source(source.as_bytes(), &spec).unwrap());
    let text = out.join("\n");
    assert_eq!(out[3], "    quietly sum `var' if g==`g' [aweight=w], mean");
    assert!(
        out[4].starts_with("if `\"$RSXPROBE_HIT\"' == \"\""),
        "{}",
        out[4]
    );
    assert!(
        !text.contains(&format!("exit {PROBE_SENTINEL_RC}")),
        "an all-hit probe never aborts at hit 1"
    );
    assert!(text.contains("foreach __rsx_v of varlist a-c {"));
    assert!(text.contains("local __rsx_p : list posof \"`var'\" in __rsx_rng"));
    assert!(text.contains(&format!(
        "local __rsx_b = ceil($RSXPROBE_HIT / {PROBE_HIT_BLOCK_ROWS})"
    )));
    assert!(text.contains("matrix __rsx_h`__rsx_b'[`__rsx_i', `__rsx_j'] = r(`__rsx_s')"));
    // The loop body after the statement still runs on the statement's own r() results.
    let replace = out
        .iter()
        .position(|l| l.trim_start().starts_with("replace m_"))
        .unwrap();
    assert!(replace > 4);

    let staged = synthetic_staged("main.do", &source);
    let case = build_probe_case(&staged, &spec).unwrap();
    assert_eq!(case.expected_rc, 0, "the all-hit run completes normally");
    assert_eq!(case.observation_sentinel_rc, None);
    assert_eq!(case.required_matrices, [hit_block_name(1)]);
    assert_eq!(case.optional_matrices.len(), PROBE_HIT_BLOCK_CAP - 1);
    for key in [
        "scalar(__rsx_hits)",
        "scalar(__rsx_range)",
        "scalar(__rsx_drift)",
        "scalar(__rsx_rnames)",
        "scalar(__rsx_rcount)",
    ] {
        assert!(case.required_scalars.iter().any(|s| s == key), "{key}");
    }

    // A loop statement that is not the declared command, or whose argument cannot identify a
    // measure, is refused.
    let wrong_command = source.replace("quietly sum `var'", "quietly mean `var'");
    assert!(instrument_source(wrong_command.as_bytes(), &spec).is_err());
    let expression = source.replace("quietly sum `var'", "quietly sum `var'*2");
    assert!(instrument_source(expression.as_bytes(), &spec).is_err());
    let plain = source.replace("quietly sum `var'", "quietly sum a");
    assert!(instrument_source(plain.as_bytes(), &spec).is_err());
    // The binding loop must be `foreach <macro> of varlist` spanning exactly the declared range.
    for header in [
        "foreach var of varlist a-b {",
        "foreach var of varlist b-c {",
        "foreach var in a b c {",
        "foreach var of local measures {",
        "foreach var of varlist a $more c {",
        "foreach other of varlist a-c {",
    ] {
        let bad = source.replace("foreach var of varlist a-c {", header);
        assert!(
            instrument_source(bad.as_bytes(), &spec).is_err(),
            "{header}"
        );
    }
    // A range loop cannot also declare a single hit ordinal.
    let mut ordinal = locked.clone();
    ordinal.estimate.source_line = "main.do:4 (loop iteration 2)".to_string();
    assert!(probe_spec(&ordinal).is_err());
}

/// The W2-5 shape: an EXPLICIT varlist (continued over CRLF `///` lines) whose dataset
/// order differs from `first-last`. The hit identity is the position in the loop's OWN list.
#[test]
fn all_hit_loop_binds_the_enclosing_explicit_varlist() {
    let (mut locked, _) = synthetic_loop_estimate();
    locked.estimate.depvar = Some("data..NoPeop".to_string());
    locked.estimate.source_line = "main.do:6".to_string();
    locked.source_line_start = 6;
    let source = "quietly levelsof g,local(codelist)\t\r\n\
                  foreach group of local codelist {\r\n\
                  di \"Abcode #`group' \" \r\n\
                  foreach var of varlist data people things /// \r\n\
                  GED_R NoPeop {\r\n\
                  sum `var' if g==`group' [aweight=w],mean\r\n\
                  qui replace `var'm=r(mean) if g==`group'\r\n\
                  }\r\n\
                  }\r\n";
    let spec = probe_spec(&locked).unwrap();
    let out = String::from_utf8(instrument_source(source.as_bytes(), &spec).unwrap()).unwrap();
    assert!(
        out.contains("foreach __rsx_v of varlist data people things GED_R NoPeop {\r\n"),
        "{out}"
    );
    assert!(out.contains("local __rsx_p : list posof \"`var'\" in __rsx_rng\r\n"));
    let lines: Vec<&str> = out.split("\r\n").collect();
    assert_eq!(lines[5], "sum `var' if g==`group' [aweight=w],mean");
    assert!(lines[6].starts_with("if `\"$RSXPROBE_HIT\"' == \"\""));
    // The loop's first / last variables must be the declared endpoints.
    let shifted = source.replace("GED_R NoPeop {", "NoPeop GED_R {");
    assert!(instrument_source(shifted.as_bytes(), &spec).is_err());
}

const LOOP_R_NAMES: [&str; 4] = ["N", "mean", "sum", "sum_w"];

/// One engine's all-hit observation over the measures `range` with hit positions `positions`.
fn all_hit_observation(range: &str, positions: &[f64]) -> CapturedObservation {
    let mut obs = CapturedObservation::empty_completed(0);
    let text = |s: &str| ScalarValue::String(s.to_string());
    obs.scalars.insert(
        "scalar(__rsx_rnames)".to_string(),
        text(&LOOP_R_NAMES.join(" ")),
    );
    obs.scalars.insert(
        "scalar(__rsx_rcount)".to_string(),
        ScalarValue::Float(LOOP_R_NAMES.len() as f64),
    );
    obs.scalars.insert(
        "scalar(__rsx_hits)".to_string(),
        ScalarValue::Float(positions.len() as f64),
    );
    obs.scalars
        .insert("scalar(__rsx_range)".to_string(), text(range));
    obs.scalars
        .insert("scalar(__rsx_drift)".to_string(), text("drift:"));
    let mut columns = vec!["__rsx_pos"];
    columns.extend(LOOP_R_NAMES);
    let width = columns.len();
    let rows = PROBE_HIT_BLOCK_ROWS;
    for (b, chunk) in positions.chunks(rows).enumerate() {
        let mut values = vec![NumericCell::Missing(MissingTag::Dot); rows * width];
        for (i, pos) in chunk.iter().enumerate() {
            values[i * width] = NumericCell::Finite(*pos);
            for j in 1..width {
                values[i * width + j] = NumericCell::Finite(10.0 * *pos + j as f64);
            }
        }
        let row_names: Vec<String> = (1..=rows).map(|r| format!("r{r}")).collect();
        let row_refs: Vec<&str> = row_names.iter().map(String::as_str).collect();
        obs.matrices.insert(
            hit_block_name(b + 1),
            StripedMatrix::new(rows, width, stripes(&row_refs), stripes(&columns), values),
        );
    }
    obs
}

fn evaluate_loop(obs: CapturedObservation) -> rustata_stata_test::report::ProbeOutcome {
    let (locked, source) = synthetic_loop_estimate();
    evaluate_identical(&synthetic_staged("main.do", &source), &locked, obs)
}

#[test]
fn all_hit_loop_probe_verifies_every_declared_measure_in_every_iteration() {
    // Positive control: 2 groups x 3 measures.
    let full = [1.0, 2.0, 3.0, 1.0, 2.0, 3.0];
    let outcome = evaluate_loop(all_hit_observation("a b c", &full));
    assert!(outcome.passed(), "{outcome:?}");
    assert!(
        outcome
            .detail
            .contains("all 6 hits verified (2 loop iterations x 3 declared measures a..c"),
        "{}",
        outcome.detail
    );

    // The old single-hit probe: only hit 1 observed.
    let hit1 = evaluate_loop(all_hit_observation("a b c", &[1.0]));
    assert!(!hit1.passed());
    assert!(has_failure(&hit1, "are not whole iterations"), "{hit1:?}");
    // A repeated, missing or out-of-range measure in any iteration fails.
    for (label, positions) in [
        ("measure repeated", vec![1.0, 2.0, 3.0, 1.0, 2.0, 2.0]),
        (
            "measure outside the range",
            vec![1.0, 2.0, 3.0, 1.0, 0.0, 3.0],
        ),
        (
            "position past the range",
            vec![1.0, 2.0, 3.0, 1.0, 2.0, 4.0],
        ),
        ("short final iteration", vec![1.0, 2.0, 3.0, 1.0, 2.0]),
    ] {
        let outcome = evaluate_loop(all_hit_observation("a b c", &positions));
        assert!(!outcome.passed(), "{label}: {outcome:?}");
    }
    // The declared range must expand to exactly first..last.
    for range in ["a b", "b c", "a b c d", ""] {
        let outcome = evaluate_loop(all_hit_observation(range, &full));
        assert!(!outcome.passed(), "range {range:?}: {outcome:?}");
    }
    // A stray block beyond the recorded hits, or values past the last hit, fail.
    let mut stray = all_hit_observation("a b c", &full);
    let extra = stray.matrices[&hit_block_name(1)].clone();
    stray.matrices.insert(hit_block_name(2), extra);
    let outcome = evaluate_loop(stray);
    assert!(
        has_failure(&outcome, "exists beyond the 6 recorded hits"),
        "{outcome:?}"
    );
    let mut trailing = all_hit_observation("a b c", &full);
    let width = LOOP_R_NAMES.len() + 1;
    trailing
        .matrices
        .get_mut(&hit_block_name(1))
        .unwrap()
        .values[6 * width] = NumericCell::Finite(1.0);
    let outcome = evaluate_loop(trailing);
    assert!(
        has_failure(&outcome, "holds values past hit 6"),
        "{outcome:?}"
    );
    // A hit-count claim the blocks cannot back fails closed.
    let mut overclaim = all_hit_observation("a b c", &full);
    overclaim
        .scalars
        .insert("scalar(__rsx_hits)".to_string(), ScalarValue::Float(600.0));
    assert!(!evaluate_loop(overclaim).passed());
    // A drifted inventory may drop the declared r(mean) ONLY at an empty-sample hit (r(N) == 0,
    // the result undefined and recorded missing), as `summarize` does for an empty group.
    let drift = |obs: &mut CapturedObservation, text: &str| {
        obs.scalars.insert(
            "scalar(__rsx_drift)".to_string(),
            ScalarValue::String(text.to_string()),
        );
    };
    let width = LOOP_R_NAMES.len() + 1;
    let (n_col, mean_col) = (1, 2);
    let mut drifted = all_hit_observation("a b c", &full);
    drift(&mut drifted, "drift:h4=N sum sum_w;");
    let outcome = evaluate_loop(drifted.clone());
    assert!(
        has_failure(&outcome, "declared r(mean) is missing at hit 4"),
        "{outcome:?}"
    );
    let block = drifted.matrices.get_mut(&hit_block_name(1)).unwrap();
    block.values[3 * width + n_col] = NumericCell::Finite(0.0);
    let n_only = drifted.clone();
    assert!(
        !evaluate_loop(n_only).passed(),
        "a recorded r(mean) value contradicts the drift"
    );
    drifted.matrices.get_mut(&hit_block_name(1)).unwrap().values[3 * width + mean_col] =
        NumericCell::Missing(MissingTag::Dot);
    let outcome = evaluate_loop(drifted.clone());
    assert!(outcome.passed(), "{outcome:?}");
    assert!(
        outcome
            .detail
            .contains("1 inventory drifts, 1 of them empty-sample hits"),
        "{}",
        outcome.detail
    );
    // A drift entry naming no hit (or hit 1, or past the last hit) fails closed.
    for text in [
        "drift:h0=N;",
        "drift:h1=N;",
        "drift:h7=N;",
        "drift:x=N;",
        "drift:h4N;",
    ] {
        let mut malformed = drifted.clone();
        drift(&mut malformed, text);
        assert!(!evaluate_loop(malformed).passed(), "{text}");
    }
    // The run must end normally (the sentinel abort is never an all-hit observation).
    let mut aborted = all_hit_observation("a b c", &full);
    aborted.observed_rc = PROBE_SENTINEL_RC;
    assert!(!evaluate_loop(aborted).passed());
}

/// at W2-5 scale: 26 measures x 486 groups = 12,636 hits across 51 block matrices.
#[test]
fn all_hit_loop_probe_scales_to_the_w2_5_loop() {
    let (mut locked, source) = synthetic_loop_estimate();
    let measures: Vec<String> = (1..=26).map(|i| format!("m{i}")).collect();
    locked.estimate.depvar = Some("m1..m26".to_string());
    let source = source.replace("varlist a-c", "varlist m1-m26");
    let positions: Vec<f64> = (0..486)
        .flat_map(|g| {
            // Each group visits the 26 measures in a (rotated) order of its own.
            (0..26).map(move |i| ((i + g) % 26 + 1) as f64)
        })
        .collect();
    let staged = synthetic_staged("main.do", &source);
    let obs = all_hit_observation(&measures.join(" "), &positions);
    assert_eq!(
        obs.matrices.len(),
        12_636usize.div_ceil(PROBE_HIT_BLOCK_ROWS)
    );
    let outcome = evaluate_identical(&staged, &locked, obs.clone());
    assert!(outcome.passed(), "{outcome:?}");
    assert!(
        outcome.detail.contains(
            "all 12636 hits verified (486 loop iterations x 26 declared measures m1..m26"
        ),
        "{}",
        outcome.detail
    );
    // Dropping the very last measure of the very last group fails.
    let mut truncated = positions;
    truncated.pop();
    let outcome = evaluate_identical(
        &staged,
        &locked,
        all_hit_observation(&measures.join(" "), &truncated),
    );
    assert!(!outcome.passed());
}

// ---------------------------------------------------------------------------------------------
// Offline wiring: benchmark + report
// ---------------------------------------------------------------------------------------------

#[test]
fn bench_entry_script_drops_the_marker_and_records_completion() {
    let harness = format!(
        "* harness\nglobal RUSTATA_STAGE_ROOT \"`c(pwd)'\"\nmkdir \"out\"\ndo \"main.do\"\n{DEFAULT_OBSERVATION_MARKER}\n"
    );
    let script = bench_entry_script(&harness).unwrap();
    assert!(!script.contains("@OBSERVE"));
    // `clear all` (Java) comes before everything, and only the `do` line is between the markers.
    assert!(script.starts_with("clear all\nlocal __rsb_root `\"`c(pwd)'\"'\n* harness\n"));
    let marker = |file: &str, word: &str| {
        format!(
            "file open __rsb_fh using `\"`__rsb_root'/{file}\"', write replace\nfile write __rsb_fh \"{word}\" _n\nfile close __rsb_fh\n"
        )
    };
    let timed = format!(
        "\nmkdir \"out\"\n{}do \"main.do\"\n{}",
        marker(bench::BENCH_START_FILE, "start"),
        marker(bench::BENCH_DONE_FILE, "done")
    );
    assert!(script.ends_with(&timed), "{script}");
    let no_marker = "do \"main.do\"\n";
    assert!(bench_entry_script(no_marker).is_err());
    let marker_not_last = format!("{DEFAULT_OBSERVATION_MARKER}\ndo \"main.do\"\n");
    assert!(bench_entry_script(&marker_not_last).is_err());
    // The clock must wrap the workflow's `do` line, so nothing may follow it.
    for untimed in [
        format!("do \"main.do\"\ndisplay 1\n{DEFAULT_OBSERVATION_MARKER}\n"),
        format!("{DEFAULT_OBSERVATION_MARKER}\n"),
    ] {
        let err = bench_entry_script(&untimed).unwrap_err().to_string();
        assert!(err.contains("`do` line directly before"), "{err}");
    }
}

#[test]
fn bench_statistics() {
    assert_eq!(median(&[]), None);
    assert_eq!(median(&[3.0, 1.0, 2.0]), Some(2.0));
    assert_eq!(median(&[4.0, 1.0, 2.0, 3.0]), Some(2.5));
    assert_eq!(speedup(300.0, 100.0), Some(3.0));
    assert_eq!(speedup(300.0, 0.0), None);
    let g = geometric_mean(&[2.0, 8.0]).unwrap();
    assert!((g - 4.0).abs() < 1e-12);
    assert_eq!(geometric_mean(&[]), None);
    assert_eq!(
        bench::parse_timing_record("1000000 251000000 0\n"),
        Ok(bench::TimingRecord {
            process_ms: 250.0,
            exited_at: std::time::UNIX_EPOCH + std::time::Duration::from_millis(251),
            exit_code: 0,
        })
    );
    assert!(bench::parse_timing_record("5 4 0").is_err());
    assert!(bench::parse_timing_record("garbage").is_err());
}

#[test]
fn dep_info_parsing() {
    let dir = tempfile::tempdir().unwrap();
    let binary = dir.path().join("release").join("rustata-cli");
    let src = dir.path().join("my src.rs");
    let escaped = |p: &Path| p.display().to_string().replace(' ', "\\ ");
    let text = format!(
        "{}: {}\n\n{}:\n",
        escaped(&binary),
        escaped(&src),
        escaped(&src)
    );
    assert_eq!(parse_dep_info(&text, &binary).unwrap(), vec![src]);
    assert!(parse_dep_info("other: x\n", &binary).is_err());
    assert_eq!(
        release_binary_path(Path::new("/t")),
        PathBuf::from("/t/release/rustata-cli")
    );
}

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

fn synthetic_report() -> ReplicationReport {
    let workflows = (1..=5)
        .map(|k| WorkflowReport {
            slot: format!("W2-{k}"),
            workflow_id: format!("wf{k}"),
            doi: format!("doi:10.1/{k}"),
            title: format!("Workflow {k}"),
            entrypoint: "main.do".to_string(),
            parity_passed: true,
            observables: vec![ObservableCheck {
                kind: "estimate".to_string(),
                name: "est|1".to_string(),
                passed: true,
                detail: "e(b) 1x2".to_string(),
            }],
            observables_verified: 1,
            observables_total: 1,
            declared_outputs: 0,
            declared_estimates: 1,
            expected_estimate_probes: 1,
            failures: Vec::new(),
            timing: Some(timing(
                [1000.0 * k as f64, 900.0 * k as f64, 1100.0 * k as f64],
                [100.0 * k as f64, 90.0 * k as f64, 110.0 * k as f64],
            )),
            reference_cache: None,
        })
        .collect();
    let mut report = ReplicationReport {
        schema: "rustata.replication_report".to_string(),
        schema_version: REPORT_SCHEMA_VERSION,
        scope: "W2".to_string(),
        generated_at_utc: "2026-12-08T00:00:00Z".to_string(),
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
        reference_cache: ReferenceCache::disabled("synthetic")
            .evidence(&Err("synthetic".to_string())),
        benchmark_protocol: Some(BenchmarkProtocol::standard(BENCH_WARMUPS, BENCH_REPS)),
        denominator: W2_SLOTS,
        manifest_amendments: Vec::new(),
        workflows,
        summary: ReportSummary::default(),
    };
    report.summarize();
    report
}

#[test]
fn report_summary_rendering_and_round_trip() {
    let report = synthetic_report();
    let s = &report.summary;
    assert!(s.all_passed, "{:?}", report.problems());
    assert_eq!(
        (s.denominator, s.parity_passed, s.missing_workflows),
        (5, 5, 0)
    );
    assert_eq!(s.benchmarks_completed, 5);
    assert!(report.benchmarks_complete);
    assert_eq!(s.median_speedup, Some(10.0));
    assert!((s.geometric_mean_speedup.unwrap() - 10.0).abs() < 1e-9);
    assert_eq!(s.stata_se_total_median_ms, Some(15000.0));
    assert_eq!(s.rustata_total_median_ms, Some(1500.0));
    assert_eq!(s.aggregate_speedup, Some(10.0));

    let md = render_markdown(&report);
    assert!(md.contains("- Denominator: 5"));
    assert!(md.contains("**PASS**"));
    assert!(md.contains(&format!("`{}` (clean tree)", "0".repeat(40))));
    assert!(md.contains("| W2-3 | wf3 | PASS | 1/1 | 3000.0 | 300.0 | 10.00× | 3000.0, 2700.0, 3300.0 | 300.0, 270.0, 330.0 |"));
    assert!(md.contains("est\\|1"), "table cells are escaped");

    let dir = tempfile::tempdir().unwrap();
    let (json_path, md_path) = write_report(&report, dir.path(), W2_REPORT_STEM).unwrap();
    assert!(json_path.ends_with("replication-report-w2.json"));
    assert!(md_path.ends_with("replication-report-w2.md"));
    let back: ReplicationReport =
        serde_json::from_str(&fs::read_to_string(json_path).unwrap()).unwrap();
    assert_eq!(back, report);
}

#[test]
fn report_fails_closed_on_any_failure_skip_or_stale_binary() {
    let mut failed = synthetic_report();
    failed.workflows[1].parity_passed = false;
    failed.workflows[1]
        .failures
        .push("estimate x: mismatch".to_string());
    failed.summarize();
    assert!(!failed.summary.all_passed);
    assert_eq!(failed.summary.parity_failed, 1);

    let mut skipped = synthetic_report();
    skipped.workflows.pop();
    skipped.summarize();
    assert!(!skipped.summary.all_passed);
    assert_eq!(skipped.summary.missing_workflows, 1);

    let mut timed_out = synthetic_report();
    {
        let t = timed_out.workflows[0].timing.as_mut().unwrap();
        t.rustata.reps_ms.pop();
        t.rustata.timeouts = 1;
        t.rustata.failures.push("rep 3: timed out".to_string());
    }
    timed_out.summarize();
    assert!(!timed_out.summary.all_passed);
    assert_eq!(timed_out.summary.benchmark_timeouts, 1);
    assert_eq!(timed_out.summary.benchmarks_completed, 4);
    assert!(!timed_out.benchmarks_complete);

    let mut stale = synthetic_report();
    stale.release_binary.fresh = false;
    stale.summarize();
    assert!(!stale.summary.all_passed);
    assert!(render_markdown(&stale).contains("STALE"));

    // Parity must have run with the benchmarked release binary (never a debug build).
    let mut debug_parity = synthetic_report();
    debug_parity.parity_binary = "/t/debug/rustata-cli".to_string();
    debug_parity.summarize();
    assert!(!debug_parity.summary.all_passed);
    assert!(
        debug_parity
            .problems()
            .iter()
            .any(|p| p.contains("the tested binary must be the benchmarked binary"))
    );
    assert!(render_markdown(&debug_parity).contains("MISMATCH"));

    // The release binary may not be swapped while the report runs.
    let mut swapped = synthetic_report();
    swapped.release_binary_sha256_after_run = "c".repeat(64);
    swapped.summarize();
    assert!(!swapped.summary.all_passed);
    assert!(render_markdown(&swapped).contains("CHANGED"));
}

// ---------------------------------------------------------------------------------------------
// Live: parity + release benchmark of the five locked W2 workflows
// ---------------------------------------------------------------------------------------------

// ---------------------------------------------------------------------------------------------
// Release freshness + bench execution policy
// ---------------------------------------------------------------------------------------------

/// A fake workspace holding every fingerprinted source location.
fn fake_workspace(root: &Path) {
    for dir in bench::FINGERPRINT_SOURCE_DIRS {
        let dir = root.join(dir);
        fs::create_dir_all(dir.join("commands")).unwrap();
        fs::write(dir.join("lib.rs"), b"pub fn f() -> u8 { 1 }\n").unwrap();
        fs::write(dir.join("commands").join("run.rs"), b"pub fn run() {}\n").unwrap();
    }
    for file in bench::FINGERPRINT_SOURCE_FILES {
        let path = root.join(file);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, format!("# {file}\n")).unwrap();
    }
}

/// A fake `target/release/rustata-cli` (a shell script printing `fingerprint` for the hidden
/// `__build-fingerprint` subcommand) plus its cargo dep-info listing `extra_inputs`, every
/// fingerprinted file and a build-script output under the target directory.
fn fake_release_binary(
    root: &Path,
    fingerprint: &BuildFingerprint,
    extra_inputs: &[PathBuf],
) -> PathBuf {
    let release = root.join("target").join("release");
    let out_dir = release.join("build").join("rustata-cli-0123").join("out");
    fs::create_dir_all(&out_dir).unwrap();
    fs::write(out_dir.join("source_manifest.txt"), b"generated\n").unwrap();
    let json = root.join("target").join("fingerprint.json");
    fs::write(&json, serde_json::to_vec(fingerprint).unwrap()).unwrap();
    let binary = release.join("rustata-cli");
    let script = format!(
        "#!/bin/sh\n[ \"$1\" = \"{}\" ] || exit 2\ncat '{}'\n",
        bench::BUILD_FINGERPRINT_SUBCOMMAND,
        json.display()
    );
    fs::write(&binary, script).unwrap();
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&binary, fs::Permissions::from_mode(0o755)).unwrap();
    }
    let mut inputs: Vec<PathBuf> = fingerprint
        .files
        .iter()
        .map(|f| root.join(&f.path))
        .collect();
    // Cargo lists the build script's `rerun-if-changed` directories themselves too.
    inputs.extend(bench::FINGERPRINT_SOURCE_DIRS.iter().map(|d| root.join(d)));
    inputs.push(out_dir.join("source_manifest.txt"));
    inputs.extend_from_slice(extra_inputs);
    let listed: Vec<String> = inputs.iter().map(|p| p.display().to_string()).collect();
    fs::write(
        binary.with_extension("d"),
        format!("{}: {}\n", binary.display(), listed.join(" ")),
    )
    .unwrap();
    binary
}

fn fingerprint_of(root: &Path, profile: &str) -> BuildFingerprint {
    let files = workspace_source_manifest(root).unwrap();
    BuildFingerprint {
        schema: bench::BUILD_FINGERPRINT_SCHEMA.to_string(),
        source_sha256: manifest_digest(&files),
        profile: profile.to_string(),
        opt_level: "3".to_string(),
        files,
    }
}

/// `release_binary_evidence`, retrying the (test-only) ETXTBSY race of a freshly written script.
fn freshness(binary: &Path, root: &Path) -> Result<ReleaseBinaryEvidence, String> {
    for _ in 0..50 {
        match release_binary_evidence(binary, root) {
            Err(err) if err.to_string().contains("Text file busy") => {
                std::thread::sleep(Duration::from_millis(20));
            }
            other => return other.map_err(|err| err.to_string()),
        }
    }
    Err("the fake binary stayed busy".to_string())
}

fn set_mtime(path: &Path, when: SystemTime) {
    fs::File::options()
        .write(true)
        .open(path)
        .unwrap()
        .set_modified(when)
        .unwrap();
}

/// An attack: change a source byte after the build, then backdate the file's mtime
/// to before the binary. Freshness is decided by the embedded source CONTENT, so it fails.
#[test]
fn release_freshness_fails_closed_on_a_backdated_source_change() {
    let ws = tempfile::tempdir().unwrap();
    let root = ws.path();
    fake_workspace(root);
    let built = fingerprint_of(root, "release");
    let binary = fake_release_binary(root, &built, &[]);

    let fresh = freshness(&binary, root).unwrap();
    assert!(fresh.fresh, "{:?}", fresh.stale_inputs);
    assert_eq!(fresh.profile, "release");
    assert_eq!(fresh.embedded_source_sha256, fresh.workspace_source_sha256);
    assert_eq!(fresh.inputs_checked, built.files.len());
    assert_eq!(fresh.sha256.len(), 64);

    // An attack: one byte changed, mtime restored to well before the binary was written.
    let victim = root.join("crates/rustata-kernel/src/lib.rs");
    let original = fs::read(&victim).unwrap();
    let old = SystemTime::UNIX_EPOCH + Duration::from_secs(1_000_000_000);
    let mut tampered = original.clone();
    tampered[original.len() - 4] = b'2';
    fs::write(&victim, &tampered).unwrap();
    set_mtime(&victim, old);
    let binary_mtime = fs::metadata(&binary).unwrap().modified().unwrap();
    assert!(fs::metadata(&victim).unwrap().modified().unwrap() < binary_mtime);
    let stale = freshness(&binary, root).unwrap();
    assert!(
        !stale.fresh,
        "a backdated source change must never read as fresh"
    );
    assert!(
        stale.stale_inputs.iter().any(
            |s| s.contains("crates/rustata-kernel/src/lib.rs (content changed since the build")
        ),
        "{:?}",
        stale.stale_inputs
    );
    assert_ne!(stale.embedded_source_sha256, stale.workspace_source_sha256);

    // Restoring the bytes restores freshness whatever the mtimes say (a newer mtime alone is
    // not a change).
    fs::write(&victim, &original).unwrap();
    set_mtime(&victim, SystemTime::now() + Duration::from_secs(3600));
    assert!(freshness(&binary, root).unwrap().fresh);

    // A file added to (or removed from) a fingerprinted directory is drift.
    let added = root.join("crates/rustata-cli/src/commands/new_command.rs");
    fs::write(&added, b"pub fn g() {}\n").unwrap();
    let evidence = freshness(&binary, root).unwrap();
    assert!(!evidence.fresh);
    assert!(
        evidence
            .stale_inputs
            .iter()
            .any(|s| s.contains("new_command.rs (added since the build)")),
        "{:?}",
        evidence.stale_inputs
    );
    fs::remove_file(&added).unwrap();
    let removed = root.join("crates/rustata-cli/src/commands/run.rs");
    fs::remove_file(&removed).unwrap();
    let evidence = freshness(&binary, root).unwrap();
    assert!(!evidence.fresh);
    assert!(
        evidence
            .stale_inputs
            .iter()
            .any(|s| s.contains("commands/run.rs (removed since the build)")),
        "{:?}",
        evidence.stale_inputs
    );
    fs::write(&removed, b"pub fn run() {}\n").unwrap();
    assert!(freshness(&binary, root).unwrap().fresh);
}

/// The binary must be a release build of exactly the fingerprinted inputs.
#[test]
fn release_freshness_requires_release_profile_and_full_input_coverage() {
    let ws = tempfile::tempdir().unwrap();
    let root = ws.path();
    fake_workspace(root);

    let debug = fake_release_binary(root, &fingerprint_of(root, "debug"), &[]);
    let evidence = freshness(&debug, root).unwrap();
    assert!(!evidence.fresh);
    assert!(
        evidence
            .stale_inputs
            .iter()
            .any(|s| s.contains("\"debug\" profile")),
        "{:?}",
        evidence.stale_inputs
    );

    // A build input outside the fingerprint (e.g. an `include_str!` of an unlisted file).
    let unlisted = root.join("crates/rustata-cli/assets/banner.txt");
    fs::create_dir_all(unlisted.parent().unwrap()).unwrap();
    fs::write(&unlisted, b"hi\n").unwrap();
    let binary = fake_release_binary(root, &fingerprint_of(root, "release"), &[unlisted]);
    let evidence = freshness(&binary, root).unwrap();
    assert!(!evidence.fresh);
    assert!(
        evidence
            .stale_inputs
            .iter()
            .any(|s| s.contains("banner.txt (a build input not covered by the source fingerprint)")),
        "{:?}",
        evidence.stale_inputs
    );
    // ... or an unlisted directory.
    let assets = root.join("crates/rustata-cli/assets");
    let binary = fake_release_binary(root, &fingerprint_of(root, "release"), &[assets]);
    let evidence = freshness(&binary, root).unwrap();
    assert!(!evidence.fresh);
    assert!(
        evidence
            .stale_inputs
            .iter()
            .any(|s| s.ends_with("assets (a build input not covered by the source fingerprint)")),
        "{:?}",
        evidence.stale_inputs
    );

    // An embedded manifest that does not hash to its embedded digest.
    let mut forged = fingerprint_of(root, "release");
    forged.source_sha256 = "0".repeat(64);
    let binary = fake_release_binary(root, &forged, &[]);
    assert!(!freshness(&binary, root).unwrap().fresh);

    // A binary without the embedded fingerprint, a missing binary or missing dep-info: Err.
    let binary = fake_release_binary(root, &fingerprint_of(root, "release"), &[]);
    assert!(freshness(&binary, root).unwrap().fresh);
    fs::remove_file(binary.with_extension("d")).unwrap();
    assert!(freshness(&binary, root).is_err());
    let binary = fake_release_binary(root, &fingerprint_of(root, "release"), &[]);
    fs::write(
        root.join("target").join("fingerprint.json"),
        b"{\"schema\":\"x\"}",
    )
    .unwrap();
    assert!(freshness(&binary, root).is_err());
    let no_subcommand = root.join("target").join("release").join("old-cli");
    fs::write(&no_subcommand, b"#!/bin/sh\nexit 2\n").unwrap();
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&no_subcommand, fs::Permissions::from_mode(0o755)).unwrap();
    }
    fs::write(
        no_subcommand.with_extension("d"),
        format!("{}:\n", no_subcommand.display()),
    )
    .unwrap();
    assert!(freshness(&no_subcommand, root).is_err());
    assert!(freshness(&root.join("target/release/missing"), root).is_err());
}

/// `build.rs` and the harness fingerprint the SAME files: the provisioned CLI's embedded
/// manifest is drift-free against the live workspace.
#[test]
fn provisioned_cli_embeds_the_live_workspace_source_fingerprint() {
    let binary = RustataEngine::new()
        .cli_binary()
        .expect("provisioned rustata-cli");
    let embedded = rustata_stata_test::report::read_build_fingerprint(&binary).unwrap();
    let live = workspace_source_manifest(&bundles::workspace_root()).unwrap();
    assert_eq!(
        rustata_stata_test::report::fingerprint_drift(&embedded, &live),
        Vec::<String>::new()
    );
    assert_eq!(embedded.source_sha256, manifest_digest(&live));
    assert!(
        live.iter()
            .any(|f| f.path == "crates/rustata-kernel/src/lib.rs")
    );
    assert!(live.iter().any(|f| f.path == "Cargo.lock"));
}

fn bench_policy_case() -> (DiffCase, String) {
    let harness = format!("* harness\ndo \"main.do\"\n{DEFAULT_OBSERVATION_MARKER}\n");
    let case = DiffCase::workflow("w2.bench_policy", harness.clone())
        .with_input_file("main.do", b"display 1 + 1\n".to_vec())
        .with_input_file("payload.txt", b"display \"payload ran\"\n".to_vec());
    (case, harness)
}

#[test]
fn bench_execution_policy_admits_only_staged_sources_and_the_entry() {
    let (case, harness) = bench_policy_case();
    let script = bench_entry_script(&harness).unwrap();
    let mut stage = Stage::new().unwrap();
    stage.stage_inputs(&case).unwrap();
    let policy = BenchExecutionPolicy::for_stage(&case, &stage, &script);
    assert_eq!(policy.schema, "rustata.execution_policy");
    assert_eq!(policy.version, 1);
    assert_eq!(policy.root, stage.path());
    let admitted: Vec<&str> = policy.admitted_sources.keys().map(String::as_str).collect();
    assert_eq!(admitted, [bench::BENCH_ENTRY_DO, "main.do"]);
    assert_eq!(
        policy.admitted_sources["main.do"],
        rustata_stata_test::sha256_hex(b"display 1 + 1\n")
    );
    assert_eq!(
        policy.admitted_sources[bench::BENCH_ENTRY_DO],
        rustata_stata_test::sha256_hex(script.as_bytes())
    );
}

/// Every timed / warm-up Rustata run enforces the admitted-source policy: an unadmitted
/// staged file or a `.do` written at run time is refused, while the declared workflow runs.
#[test]
fn bench_rustata_runs_refuse_unadmitted_sources() {
    if let Err(reason) = probe_bwrap() {
        assert!(
            !matches!(ExecutionMode::from_env(), Ok(ExecutionMode::Live)),
            "live mode requires bubblewrap: {reason}"
        );
        eprintln!("skipping bench policy run: {reason}");
        return;
    }
    let binaries = BenchBinaries {
        stata_se: PathBuf::from("/nonexistent/stata-se"),
        rustata_release: RustataEngine::new()
            .cli_binary()
            .expect("provisioned rustata-cli"),
    };
    let (case, harness) = bench_policy_case();
    let run = |script: &str| {
        run_bench_once(
            BenchEngine::Rustata,
            &case,
            script,
            &binaries,
            60,
            rustata_stata_test::report::accept_outputs(),
        )
    };
    // Positive control: the declared workflow runs under its policy.
    run(&bench_entry_script(&harness).unwrap()).expect("admitted workflow");

    // A staged data file run as code.
    let payload = run("do \"payload.txt\"\n").expect_err("payload.txt is not admitted");
    assert!(
        payload
            .message
            .contains("payload.txt is not an admitted source"),
        "{}",
        payload.message
    );
    // A `.do` written during the run (never staged, never pinned).
    let rogue = run("file open __fh using \"rogue.do\", write text replace\n\
         file write __fh \"display 42\" _n\n\
         file close __fh\n\
         do \"rogue.do\"\n")
    .expect_err("rogue.do is not admitted");
    assert!(
        rogue.message.contains("rogue.do is not an admitted source"),
        "{}",
        rogue.message
    );
}

/// The reported time is the paper's `do` line, not the harness lines before it.
#[test]
fn bench_times_only_the_paper_and_fails_closed_without_a_start_marker() {
    if let Err(reason) = probe_bwrap() {
        assert!(
            !matches!(ExecutionMode::from_env(), Ok(ExecutionMode::Live)),
            "live mode requires bubblewrap: {reason}"
        );
        eprintln!("skipping bench clock run: {reason}");
        return;
    }
    // `/bin/true` stands in for an engine that exits 0 without ever running the script.
    let binaries = BenchBinaries {
        stata_se: PathBuf::from("/bin/true"),
        rustata_release: RustataEngine::new()
            .cli_binary()
            .expect("provisioned rustata-cli"),
    };
    let harness = format!("sleep 600\ndo \"main.do\"\n{DEFAULT_OBSERVATION_MARKER}\n");
    let run = |engine: BenchEngine, paper: &str, script: Option<&str>| {
        let case = DiffCase::workflow("w2.bench_clock", harness.clone())
            .with_input_file("main.do", paper.as_bytes().to_vec());
        let entry = bench_entry_script(&harness).unwrap();
        run_bench_once(
            engine,
            &case,
            script.unwrap_or(&entry),
            &binaries,
            60,
            rustata_stata_test::report::accept_outputs(),
        )
    };

    let done = run(BenchEngine::Rustata, "sleep 200\n", None).unwrap();
    assert_eq!(done.paper.end, PaperEnd::DoneMarker);
    assert!(done.paper.ms >= 195.0, "{done:?}");
    assert!(done.process_ms >= done.paper.ms + 590.0, "{done:?}");
    assert!(done.wall_ms >= done.process_ms, "{done:?}");

    // A session that ends inside the paper never reaches the done marker: timed to the process exit.
    let entry = bench_entry_script(&harness).unwrap();
    let (ends_early, _) = entry
        .rsplit_once("file open __rsb_fh")
        .expect("the done marker is the last file written");
    let early = run(BenchEngine::Rustata, "sleep 200\n", Some(ends_early)).unwrap();
    assert_eq!(early.paper.end, PaperEnd::ProcessExit);
    assert!(early.paper.ms >= 195.0, "{early:?}");
    assert!(early.process_ms >= early.paper.ms + 590.0, "{early:?}");

    for err in [
        run(BenchEngine::StataSe, "display 1\n", None),
        run(
            BenchEngine::Rustata,
            "display 1\n",
            Some("do \"main.do\"\n"),
        ),
    ] {
        let err = err.expect_err("a run without a start marker is never timed");
        assert!(err.message.contains("no start marker"), "{}", err.message);
        assert!(!err.timed_out);
    }
}
