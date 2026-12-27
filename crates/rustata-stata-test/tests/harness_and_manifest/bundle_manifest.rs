//! Replication-corpus manifest, cache provisioner and stata-se qualification.
//!
//! - Offline (default): freeze-commit pins, typed round-trip of the frozen queue, the locked
//!   5 W2 + 5 W3 (>= 2 Mata) denominator, staging-plan / fingerprint consistency, the
//!   denominator log + selection replay, ZIP-extraction safety and fail-closed cache checks.
//! - `cargo test -p rustata-stata-test --test bundle_manifest -- --ignored provision_bundle_cache`
//!   populates / verifies the untracked `.rustata-corpus-cache/` (idempotent; the only network
//!   code path).
//! - `RUSTATA_STATA_MODE=live RUSTATA_BUNDLES=1 cargo test -p rustata-stata-test --test
//!   bundle_manifest` re-runs the 10 locked workflows in bwrap-confined stata-se (private HOME,
//!   masked host `~/ado`, network + PID namespaces), verifies every output against its frozen
//!   semantic reference and the run against itself (presence contract), and fails closed when
//!   the cache is missing or corrupt (it never downloads).
//! - `qualify_workflow_denominator` (ignored, live + `RUSTATA_BUNDLES=1`) re-runs the frozen
//!   qualification and rewrites `manifest.json` / `denominator_log.json`.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::{Cursor, Write};
use std::path::Path;

use rustata_stata_test::bundles::{
    self, AppliedRootNormalization, BundleManifest, CANDIDATES_FROZEN_COMMIT,
    CANDIDATES_FROZEN_FILE, CANDIDATES_FROZEN_SHA256, CandidatesFrozen, CorpusCache,
    DENOMINATOR_LOG_FILE, DenominatorLog, EntrypointKind, ExpectedOutput, FROZEN_QUEUES,
    FrozenCandidate, INITIAL_FREEZE_COMMIT, InputOrigin, LockedExpectedOutput, LockedWorkflow,
    MANIFEST_FILE, MIN_TABLE_DATA_NUMBERS, PERMITTED_BUNDLE_LICENSES, PinPolicy,
    ReferenceEngineInfo, STAGE_ROOT_REFERENCE, SelectionCandidate, SelectionDecision,
    SemanticReference, SlotState, Stratum, ZipMember, apply_root_normalization, bundles_dir,
    cache_file_specs, extract_allowlisted_zip_members, harness_do_script, is_sha256_hex, outcome,
    planned_staging_paths, render_stage_template, select_workflow_denominator,
    selection_candidates_from_log, stage_locked_workflow, stage_workflow_case,
    validate_download_content, validate_safe_relative_path, verify_frozen_commit,
    verify_workflow_observables, workspace_root,
};
use rustata_stata_test::compare::{compare_csv_row_multiset_bytes, compare_dta_row_multiset_bytes};
use rustata_stata_test::report::{ResultFamily, probe_specs};
use rustata_stata_test::{
    CapturedRun, DiffCase, DifferentialEngine, ExecutionMode, LocalStataEngine, NumericCell,
    OutputDecoder, RustataEngine, ScalarValue, TraceKind, compare_csv_bytes, compare_dta_bytes,
    compare_runs, scalar_key, sha256_hex, validate_do_script,
};
use serde_json::Value;
use tempfile::TempDir;
use zip::write::SimpleFileOptions;

fn frozen() -> CandidatesFrozen {
    bundles::load_frozen().expect("candidates_frozen.json loads as typed metadata")
}

fn manifest() -> BundleManifest {
    bundles::load_locked_manifest().expect("manifest.json loads and pins the freeze")
}

fn denominator_log() -> DenominatorLog {
    bundles::load_denominator_log(&bundles_dir().join(DENOMINATOR_LOG_FILE))
        .expect("denominator_log.json loads")
}

fn candidate<'a>(frozen: &'a CandidatesFrozen, workflow_id: &str) -> &'a FrozenCandidate {
    frozen
        .candidate(workflow_id)
        .unwrap_or_else(|| panic!("{workflow_id} is a frozen candidate"))
}

fn live_bundles_enabled() -> bool {
    matches!(
        ExecutionMode::from_env().expect("valid RUSTATA_STATA_MODE"),
        ExecutionMode::Live
    ) && bundles::bundles_enabled()
}

fn reference_engine_info(engine: &LocalStataEngine) -> ReferenceEngineInfo {
    ReferenceEngineInfo {
        engine: engine.name().to_string(),
        binary: engine.binary().display().to_string(),
        invocation: "stata-se -q -b do <harness>.do (multi-checkpoint workflow case, EOF contract)"
            .to_string(),
        sandbox: "bwrap --ro-bind / / --tmpfs <host ~/ado> --tmpfs <host ~/.stata*> --ro-bind /dev/null <host ~/profile.do> --bind <stage> <stage> --ro-bind <staged input> <staged input> --ro-bind <reference SSC plus> <stage>/.home/ado/plus --dev /dev --proc /proc --unshare-net --unshare-pid --die-with-parent --chdir <stage> (private HOME=<stage>/.home, S_ADO unset)"
            .to_string(),
    }
}

// ---------------------------------------------------------------------------------------------
// Freeze pins
// ---------------------------------------------------------------------------------------------

#[test]
fn freeze_commit_pins_candidates_frozen_json() {
    let evidence = verify_frozen_commit(&workspace_root())
        .expect("the working tree hashes to the pinned sha256");
    assert_eq!(evidence.working_tree_sha256, CANDIDATES_FROZEN_SHA256);
    assert_eq!(
        CANDIDATES_FROZEN_COMMIT,
        "f71b419563de9a19369b0b325b6a09e377edefef"
    );
    assert_eq!(
        CANDIDATES_FROZEN_SHA256,
        "b1a321f4fb1a21aba34034b0587a7d7fa18be866c5b767a0745db164483ff2fc"
    );
    // The supplement freeze is an append-only extension of the initial #1-#25 freeze.
    assert_eq!(
        INITIAL_FREEZE_COMMIT,
        "ab05bbcccccacc477f5b326e5baa888fd4d93c06"
    );
    assert_eq!(evidence.initial_candidate_count, 25);
    assert_eq!(evidence.candidate_count, 26);

    let manifest = manifest();
    assert_eq!(
        manifest.candidates_frozen_path,
        format!("{}/{CANDIDATES_FROZEN_FILE}", bundles::BUNDLES_DIR)
    );
}

#[test]
fn candidates_frozen_typed_view_preserves_every_field() {
    let path = bundles_dir().join(CANDIDATES_FROZEN_FILE);
    let raw: Value = serde_json::from_str(&fs::read_to_string(&path).expect("read frozen queue"))
        .expect("frozen queue is JSON");
    let typed = frozen();
    let round_trip = serde_json::to_value(&typed).expect("serialize typed frozen queue");
    assert_eq!(
        round_trip, raw,
        "typed CandidatesFrozen must round-trip candidates_frozen.json without loss"
    );
    assert_eq!(typed.candidates.len(), 26);
    for c in &typed.candidates {
        assert!(
            FROZEN_QUEUES.contains(&c.queue.as_str()),
            "{}: {}",
            c.workflow_id,
            c.queue
        );
    }
    let supplement = &typed.candidates[25];
    assert_eq!(supplement.order, 26);
    assert_eq!(supplement.queue, "targeted_mata_ado_supplement");
    assert!(supplement.is_admissible() && supplement.is_mata_eligible());
    assert!(typed.frozen_before_engine_execution);
}

#[test]
fn bundle_metadata_typed_views_round_trip() {
    for (file, typed) in [
        (
            MANIFEST_FILE,
            serde_json::to_value(manifest()).expect("serialize manifest"),
        ),
        (
            DENOMINATOR_LOG_FILE,
            serde_json::to_value(denominator_log()).expect("serialize log"),
        ),
    ] {
        let raw: Value =
            serde_json::from_str(&fs::read_to_string(bundles_dir().join(file)).expect("read"))
                .expect("JSON");
        assert_eq!(typed, raw, "{file} must round-trip through its typed view");
    }
}

#[test]
fn only_tracked_bundle_metadata_lives_under_bundles_dir() {
    let mut names: Vec<String> = fs::read_dir(bundles_dir())
        .expect("bundles dir")
        .map(|e| e.expect("entry").file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    let mut expected: Vec<String> = bundles::TRACKED_BUNDLE_METADATA
        .iter()
        .map(|s| (*s).to_string())
        .collect();
    expected.sort();
    assert_eq!(names, expected);
}

// ---------------------------------------------------------------------------------------------
// Locked workflow denominator
// ---------------------------------------------------------------------------------------------

#[test]
fn manifest_locks_exactly_five_w2_and_five_w3_with_two_mata() {
    let manifest = manifest();
    let frozen = frozen();
    assert_eq!(manifest.quota, frozen.selection_protocol.quota);
    let w2: Vec<&LockedWorkflow> = manifest
        .workflows
        .iter()
        .filter(|w| w.stratum == Stratum::W2)
        .collect();
    let w3: Vec<&LockedWorkflow> = manifest
        .workflows
        .iter()
        .filter(|w| w.stratum == Stratum::W3)
        .collect();
    assert_eq!(w2.len(), 5, "exactly 5 W2 workflows");
    assert_eq!(w3.len(), 5, "exactly 5 W3 workflows");
    assert_eq!(manifest.workflows.len(), 10);
    let dois: BTreeSet<&str> = manifest.workflows.iter().map(|w| w.doi.as_str()).collect();
    assert_eq!(dois.len(), 10, "10 distinct persistent DOIs");
    let ids: BTreeSet<&str> = manifest
        .workflows
        .iter()
        .map(|w| w.workflow_id.as_str())
        .collect();
    assert_eq!(ids.len(), 10);

    let mata: Vec<&&LockedWorkflow> = w3
        .iter()
        .filter(|w| !w.expected_mata_functions.is_empty())
        .collect();
    assert!(mata.len() >= 2, "at least 2 W3 workflows exercise Mata");
    for w in &w3 {
        assert_eq!(w.mata_slot, !w.expected_mata_functions.is_empty());
        assert!(
            !w.expected_disk_ados.is_empty(),
            "{}: W3 requires executed disk .ado files",
            w.workflow_id
        );
        for ado in &w.expected_disk_ados {
            assert!(
                is_sha256_hex(&ado.sha256),
                "{}: {} has an invalid sha256",
                w.workflow_id,
                ado.relative_path
            );
        }
        let expected = if w.mata_slot {
            outcome::QUALIFIED_W3_ADO_MATA
        } else {
            outcome::QUALIFIED_W3_ADO
        };
        assert_eq!(w.qualification_outcome, expected);
    }
    for w in &w2 {
        assert!(!w.mata_slot);
        assert_eq!(w.qualification_outcome, outcome::QUALIFIED_W2);
    }

    let mut slots: Vec<&str> = manifest.workflows.iter().map(|w| w.slot.as_str()).collect();
    slots.sort_unstable();
    assert_eq!(
        slots,
        [
            "W2-1", "W2-2", "W2-3", "W2-4", "W2-5", "W3-1", "W3-2", "W3-3", "W3-4", "W3-5"
        ]
    );
    let orders: Vec<u32> = manifest.workflows.iter().map(|w| w.order).collect();
    let mut sorted = orders.clone();
    sorted.sort_unstable();
    assert_eq!(orders, sorted, "manifest lists workflows in frozen order");
}

#[test]
fn manifest_terms_licenses_and_pins_are_explicit() {
    let manifest = manifest();
    for w in &manifest.workflows {
        let id = &w.workflow_id;
        assert!(
            PERMITTED_BUNDLE_LICENSES.contains(&w.bundle_license.name.as_str()),
            "{id}: bundle license {:?} is not admitted",
            w.bundle_license.name
        );
        assert!(!w.bundle_license.uri.is_empty(), "{id}: bundle license uri");
        let terms = &w.source_access_terms;
        assert!(!terms.repository.is_empty() && !terms.retrieval.is_empty());
        assert!(!terms.file_endpoint.is_empty() && !terms.metadata_endpoint.is_empty());
        assert!(!terms.guestbook_required, "{id}: guestbook-gated bundle");
        assert!(!terms.login_required, "{id}: login-gated bundle");
        assert_eq!(
            terms.restricted_files_in_version, 0,
            "{id}: restricted files"
        );
        let data = &w.data_input_terms;
        // `rights` is the explicit data-input rights statement (`notes` may be empty).
        assert!(!data.rights.trim().is_empty(), "{id}: data input rights");
        assert!(
            data.all_declared_inputs_unrestricted,
            "{id}: restricted data input"
        );
        assert!(!data.external_data_required, "{id}: external data required");
        assert!(w.timeout_secs == 120 || w.timeout_secs == 300);

        let mut paths = BTreeSet::new();
        for input in &w.input_files {
            validate_safe_relative_path(&input.relative_staging_path)
                .unwrap_or_else(|e| panic!("{id}: {e}"));
            assert!(
                paths.insert(input.relative_staging_path.as_str()),
                "{id}: duplicate staging path {}",
                input.relative_staging_path
            );
            assert!(is_sha256_hex(&input.sha256), "{id}: {input:?}");
            assert!(is_sha256_hex(&input.staged_sha256), "{id}: {input:?}");
            assert!(input.byte_length > 0, "{id}: empty staged input {input:?}");
            assert_eq!(
                input.normalized,
                input.sha256 != input.staged_sha256,
                "{id}: only a normalized file may differ from its pinned bytes"
            );
            match input.origin {
                InputOrigin::HarnessWrapper => assert!(input.cache_path.is_none()),
                _ => assert!(input.cache_path.is_some() && input.source_url.is_some()),
            }
            let lower = input.relative_staging_path.to_ascii_lowercase();
            if lower.ends_with(".ado") || lower.ends_with(".mata") || lower.ends_with(".class") {
                assert!(input.pin.is_some(), "{id}: unpinned executable {lower}");
            }
            if input.origin == InputOrigin::PinnedDependency {
                assert!(
                    input.relative_staging_path.starts_with("ado/ssc/"),
                    "{id}: SSC dependency outside ado/ssc"
                );
            }
        }
        assert!(
            w.input_files.iter().filter(|i| i.normalized).count() <= 1,
            "{id}: at most one normalized staged file"
        );
        for output in &w.expected_outputs {
            assert!(is_sha256_hex(&output.sha256), "{id}: {output:?}");
            assert!(output.byte_length > 0);
            assert!(
                !paths.contains(output.relative_staging_path.as_str()),
                "{id}: expected output {} is staged as an input",
                output.relative_staging_path
            );
        }
        assert!(!w.expected_outputs.is_empty(), "{id}: no expected outputs");
        assert!(!w.expected_estimates.is_empty(), "{id}: no named estimates");
        assert!(is_sha256_hex(&w.harness_do_script_sha256));
        let q = &w.stata_se_qualification;
        assert!(
            q.eof_completed && q.eof_rc == 0,
            "{id}: unclean stata-se EOF"
        );
        assert_eq!(q.fresh_outputs_verified, w.expected_outputs.len());
        assert!(q.runtime_secs <= w.timeout_secs as f64);
        assert_eq!(q.timeout_secs, w.timeout_secs);
        assert!(q.sandbox.starts_with("bwrap"));
    }
}

/// The workflows whose locked entries carry recorded amendments, with the exact amended
/// fields; every other workflow matches its frozen candidate strictly.
const AMENDED_FIELDS: [(&str, &[&str]); 2] = [
    (
        "W3-3",
        &[
            "expected_outputs[regressors.csv].row_order_invariant",
            "expected_outputs[IFbounds.csv].row_order_invariant",
            "expected_estimates[generateIF_density_at_median].row_order_invariant",
        ],
    ),
    (
        "W3-4",
        &[
            "expected_disk_ados",
            "expected_estimates",
            "expected_outputs[replication_package/data/temp/attrition_check.dta].row_order_invariant",
            "expected_outputs[replication_package/data/temp/main_reg_data.dta].row_order_invariant",
        ],
    ),
];

/// Record `label` when the locked value differs from the frozen one.
fn same<T: PartialEq + std::fmt::Debug + ?Sized>(
    problems: &mut Vec<String>,
    label: impl std::fmt::Display,
    locked: &T,
    frozen: &T,
) {
    if locked != frozen {
        problems.push(format!("{label}: locked {locked:?} != frozen {frozen:?}"));
    }
}

/// Every way the locked `manifest` deviates from the frozen queue (empty when it matches): the
/// recorded amendments verify and are exactly the ones, and every locked workflow field,
/// declared output (EVERY frozen [`ExpectedOutput`] provenance field, destructured exhaustively),
/// declared estimate, disk ado and input pin equals its frozen (amended) value.
fn manifest_frozen_mismatches(frozen: &CandidatesFrozen, manifest: &BundleManifest) -> Vec<String> {
    let mut problems = Vec::new();
    // The frozen queue never changes (see `freeze_commit_pins_candidates_frozen_json`); a locked
    // entry deviates from its frozen candidate ONLY where a typed amendment records it.
    if let Err(err) = bundles::verify_manifest_amendments(manifest, frozen) {
        problems.push(format!("verify_manifest_amendments: {err}"));
    }
    let mut recorded: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
    for a in &manifest.manifest_amendments {
        match manifest
            .workflows
            .iter()
            .find(|w| w.workflow_id == a.workflow_id)
        {
            Some(w) => recorded
                .entry(w.slot.as_str())
                .or_default()
                .push(a.field.as_str()),
            None => problems.push(format!("amendment {} names no locked workflow", a.field)),
        }
        same(
            &mut problems,
            format!("amendment {} ticket", a.field),
            a.ticket.as_str(),
            "AIE-102",
        );
        if a.reason.trim().is_empty() {
            problems.push(format!("amendment {} has no reason", a.field));
        }
    }
    let expected: BTreeMap<&str, Vec<&str>> = AMENDED_FIELDS
        .iter()
        .map(|(slot, fields)| (*slot, fields.to_vec()))
        .collect();
    same(
        &mut problems,
        "exactly the AIE-102 amendments are recorded",
        &recorded,
        &expected,
    );
    for w in &manifest.workflows {
        let slot = w.slot.as_str();
        let Some(c) = frozen.candidate(&w.workflow_id) else {
            problems.push(format!(
                "{slot}: {} is not a frozen candidate",
                w.workflow_id
            ));
            continue;
        };
        let amended = match bundles::amended_candidate(c, &manifest.manifest_amendments) {
            Ok(amended) => amended,
            Err(e) => {
                problems.push(format!("{slot}: amendments do not apply: {e}"));
                continue;
            }
        };
        if !expected.contains_key(slot) {
            // Strict: no amendment, no row-order flag, and the frozen fields verbatim.
            same(&mut problems, format!("{slot}: unamended"), &amended, c);
            if !(w.expected_outputs.iter().all(|o| !o.row_order_invariant)
                && w.expected_estimates.iter().all(|e| !e.row_order_invariant))
            {
                problems.push(format!(
                    "{slot}: an unamended workflow keeps every output row-ordered"
                ));
            }
        }
        if !c.is_admissible() {
            problems.push(format!("{slot}: locked but not admissible"));
        }
        let f = |field: &str| format!("{slot}.{field}");
        same(&mut problems, f("order"), &w.order, &c.order);
        same(&mut problems, f("doi"), &w.doi, &c.doi);
        same(
            &mut problems,
            f("dataset_version"),
            &w.dataset_version,
            &c.dataset_version,
        );
        same(&mut problems, f("title"), &w.title, &c.title);
        same(&mut problems, f("stratum"), &w.stratum, &c.stratum);
        same(
            &mut problems,
            f("mata_slot"),
            &w.mata_slot,
            &c.is_mata_eligible(),
        );
        same(
            &mut problems,
            f("bundle_license"),
            &w.bundle_license,
            &c.bundle_license,
        );
        same(
            &mut problems,
            f("source_access_terms"),
            &w.source_access_terms,
            &c.source_access_terms,
        );
        same(
            &mut problems,
            f("data_input_terms"),
            &w.data_input_terms,
            &c.data_input_terms,
        );
        same(
            &mut problems,
            f("timeout_secs"),
            &w.timeout_secs,
            &c.timeout_secs,
        );
        same(&mut problems, f("entrypoint"), &w.entrypoint, &c.entrypoint);
        same(
            &mut problems,
            f("entrypoint_kind"),
            &w.entrypoint_kind,
            &c.entrypoint_kind,
        );
        same(
            &mut problems,
            f("working_directory"),
            &w.working_directory,
            &c.working_directory,
        );
        same(
            &mut problems,
            f("adopath_prepend"),
            &w.adopath_prepend,
            &c.adopath_prepend,
        );
        same(
            &mut problems,
            f("staging_directories"),
            &w.staging_directories,
            &c.staging_directories,
        );
        same(
            &mut problems,
            f("stata_dependency_packages"),
            &w.stata_dependency_packages,
            &c.stata_dependency_packages,
        );
        same(
            &mut problems,
            f("expected_disk_ados"),
            &w.expected_disk_ados,
            &amended.expected_disk_ados,
        );
        same(
            &mut problems,
            f("expected_mata_functions"),
            &w.expected_mata_functions,
            &c.expected_mata_functions,
        );
        same(
            &mut problems,
            f("excluded_preshipped_outputs"),
            &w.excluded_preshipped_outputs,
            &c.excluded_preshipped_outputs,
        );
        let estimates: Vec<_> = w.expected_estimates.iter().map(|e| &e.estimate).collect();
        same(
            &mut problems,
            f("expected_estimates"),
            &estimates,
            &amended.expected_estimates.iter().collect::<Vec<_>>(),
        );

        // Declared outputs: the same outputs in the same order, each with EVERY frozen
        // provenance field. Exhaustive destructuring: a new `ExpectedOutput` field does not
        // compile until it is compared here. No amendment can change an output declaration.
        same(
            &mut problems,
            f("expected_outputs.len()"),
            &w.expected_outputs.len(),
            &c.expected_outputs.len(),
        );
        for (locked, declared) in w.expected_outputs.iter().zip(&c.expected_outputs) {
            let ExpectedOutput {
                relative_staging_path,
                kind,
                comparator,
                tolerance,
                produced_by,
                decoder,
                sha256,
            } = declared;
            let o =
                |field: &str| format!("{slot}.expected_outputs[{relative_staging_path}].{field}");
            same(
                &mut problems,
                o("relative_staging_path"),
                &locked.relative_staging_path,
                relative_staging_path,
            );
            same(&mut problems, o("kind"), &locked.kind, kind);
            same(
                &mut problems,
                o("comparator"),
                &locked.comparator,
                comparator,
            );
            same(&mut problems, o("tolerance"), &locked.tolerance, tolerance);
            same(
                &mut problems,
                o("produced_by"),
                &locked.produced_by,
                produced_by,
            );
            same(&mut problems, o("decoder"), &locked.decoder, decoder);
            if let Some(pin) = sha256 {
                same(&mut problems, o("sha256"), &locked.sha256, pin);
            }
        }

        // Input pins agree with the frozen deposit / ZIP / dependency pins.
        let mut frozen_pins: BTreeMap<String, String> = BTreeMap::new();
        for input in &c.input_files {
            if let Some(archive) = &input.archive {
                for m in &archive.zip_members_allowlist {
                    frozen_pins.insert(m.relative_staging_path.clone(), m.sha256.clone());
                }
            } else if let (Some(path), Some(sha)) = (&input.relative_staging_path, &input.sha256) {
                frozen_pins.insert(path.clone(), sha.clone());
            } else {
                problems.push(format!(
                    "{slot}: a frozen deposit input has no staging path / sha256 pin"
                ));
            }
        }
        match bundles::pinned_dependency_packages(frozen, c) {
            Ok(packages) => {
                for pkg in packages {
                    for file in &pkg.files {
                        frozen_pins.insert(file.relative_staging_path.clone(), file.sha256.clone());
                        let staged = w
                            .input_files
                            .iter()
                            .find(|i| i.relative_staging_path == file.relative_staging_path);
                        same(
                            &mut problems,
                            format!("{slot}: pinned dependency {}", file.relative_staging_path),
                            &staged.map(|s| s.pin),
                            &Some(Some(if file.community_ado {
                                PinPolicy::CommunityAdo
                            } else {
                                PinPolicy::Strict
                            })),
                        );
                    }
                }
            }
            Err(e) => problems.push(format!("{slot}: dependency pins: {e}")),
        }
        if let Some(seq) = &c.subscript_sequence {
            frozen_pins.insert(
                seq.wrapper_relative_staging_path.clone(),
                seq.wrapper_template_sha256.clone(),
            );
        }
        let locked_pins: BTreeMap<String, String> = w
            .input_files
            .iter()
            .map(|i| (i.relative_staging_path.clone(), i.sha256.clone()))
            .collect();
        same(&mut problems, f("staged pins"), &locked_pins, &frozen_pins);
        for ado in &c.expected_disk_ados {
            let staged = w
                .input_files
                .iter()
                .find(|i| i.relative_staging_path == ado.relative_path);
            same(
                &mut problems,
                format!("{slot}: disk ado {}", ado.relative_path),
                &staged.map(|s| (s.sha256.as_str(), s.pin)),
                &Some((
                    ado.sha256.as_str(),
                    Some(if ado.community_ado {
                        PinPolicy::CommunityAdo
                    } else {
                        PinPolicy::Strict
                    }),
                )),
            );
        }
    }
    problems
}

/// The locked manifest matches the frozen queue in every field (see
/// [`manifest_frozen_mismatches`]).
fn assert_manifest_matches_frozen(frozen: &CandidatesFrozen, manifest: &BundleManifest) {
    let problems = manifest_frozen_mismatches(frozen, manifest);
    assert!(
        problems.is_empty(),
        "the locked manifest deviates from the frozen queue:\n{}",
        problems.join("\n")
    );
}

#[test]
fn manifest_entries_match_frozen_candidates() {
    let frozen = frozen();
    let manifest = manifest();
    assert_manifest_matches_frozen(&frozen, &manifest);

    // W3-4: cgmwildboot_2 is the only expected disk ado; unique.ado stays a pinned,
    // staged dependency (cgmwildboot_2 line 55 `capture which unique`).
    let w34 = manifest
        .workflows
        .iter()
        .find(|w| w.slot == "W3-4")
        .expect("W3-4");
    let programs: Vec<&str> = w34
        .expected_disk_ados
        .iter()
        .map(|a| a.program.as_str())
        .collect();
    assert_eq!(programs, ["cgmwildboot_2"]);
    assert!(
        candidate(&frozen, &w34.workflow_id)
            .expected_disk_ados
            .iter()
            .any(|a| a.program == "unique"),
        "the frozen candidate still lists unique"
    );
    assert!(
        w34.stata_dependency_packages
            .iter()
            .any(|p| p.name == "unique")
    );
    let unique = w34
        .input_files
        .iter()
        .find(|i| i.relative_staging_path == "ado/ssc/unique.ado")
        .expect("unique.ado staged");
    assert_eq!(unique.pin, Some(PinPolicy::CommunityAdo));
    // The four declared loops now probe the `reg ..., cluster(school_no)` of each loop: the
    // same 12 depvars, the treatment / _cons stripe, a real estimation command.
    let mut depvars = 0;
    for (e, line) in w34.expected_estimates.iter().zip([69, 160, 253, 327]) {
        assert_eq!(e.source_line_start, line, "{}", e.estimate.name);
        assert_eq!(
            e.source_relative_staging_path,
            "replication_package/do_files/2_table_1.do"
        );
        assert!(e.estimate.command.starts_with("reg `dep' treatment"));
        assert!(e.estimate.command.ends_with(", cluster(school_no)"));
        assert_eq!(e.estimate.vce.as_deref(), Some("cluster(school_no)"));
        assert_eq!(e.estimate.coefficient_stripe, ["treatment", "_cons"]);
        let specs = probe_specs(e).expect("probe specs");
        depvars += specs.len();
        assert!(specs.iter().all(|s| s.family == ResultFamily::Coefficients));
        assert!(specs.iter().all(|s| s.posts_estimation_results()));
    }
    assert_eq!(depvars, 12);
}

/// A locked output whose provenance drifts from its frozen
/// declaration (W3-4 `attrition_check.dta` `produced_by` -> `wrong.do:1`, and every other
/// `ExpectedOutput` field) fails the frozen-queue gate without an amendment, both the test
/// helper and the library gate `verify_manifest_amendments` (`load_locked_manifest`).
#[test]
fn locked_output_provenance_drift_fails_the_frozen_gate() {
    let frozen = frozen();
    let base = manifest();
    assert!(manifest_frozen_mismatches(&frozen, &base).is_empty());
    let w34 = base
        .workflows
        .iter()
        .position(|w| w.slot == "W3-4")
        .expect("W3-4");
    let attrition = base.workflows[w34]
        .expected_outputs
        .iter()
        .position(|o| o.relative_staging_path.ends_with("/attrition_check.dta"))
        .expect("W3-4 attrition_check.dta");
    let drift_with = |edit: &dyn Fn(&mut LockedExpectedOutput)| -> BundleManifest {
        let mut drifted = base.clone();
        edit(&mut drifted.workflows[w34].expected_outputs[attrition]);
        drifted
    };

    let wrong_producer = drift_with(&|o| o.produced_by = "wrong.do:1".to_string());
    let problems = manifest_frozen_mismatches(&frozen, &wrong_producer);
    assert!(
        problems
            .iter()
            .any(|p| p.contains("attrition_check.dta].produced_by") && p.contains("wrong.do:1")),
        "{problems:?}"
    );
    let gate = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        assert_manifest_matches_frozen(&frozen, &wrong_producer);
    }));
    assert!(
        gate.is_err(),
        "assert_manifest_matches_frozen rejects the drifted produced_by"
    );
    let err = bundles::verify_manifest_amendments(&wrong_producer, &frozen).unwrap_err();
    assert!(
        err.contains("attrition_check.dta).produced_by") && err.contains("wrong.do:1"),
        "{err}"
    );
    bundles::load_locked_manifest().expect("the tracked manifest still loads");

    type Edit = Box<dyn Fn(&mut LockedExpectedOutput)>;
    let edits: Vec<(&str, Edit)> = vec![
        ("kind", Box::new(|o| o.kind = "csv".to_string())),
        ("comparator", Box::new(|o| o.comparator.push_str("_loose"))),
        ("tolerance", Box::new(|o| o.tolerance.rel *= 10.0)),
        ("tolerance", Box::new(|o| o.tolerance.abs = 0.0)),
        ("decoder", Box::new(|o| o.decoder = "bytes".to_string())),
        (
            "relative_staging_path",
            Box::new(|o| o.relative_staging_path.push_str(".bak")),
        ),
    ];
    for (field, edit) in edits {
        let drifted = drift_with(edit.as_ref());
        let problems = manifest_frozen_mismatches(&frozen, &drifted);
        assert!(
            problems.iter().any(|p| p.contains(&format!("].{field}"))),
            "{field}: {problems:?}"
        );
        let err = bundles::verify_manifest_amendments(&drifted, &frozen).unwrap_err();
        assert!(err.contains(&format!(").{field}")), "{field}: {err}");
    }
    let mut dropped = base.clone();
    dropped.workflows[w34].expected_outputs.remove(attrition);
    let err = bundles::verify_manifest_amendments(&dropped, &frozen).unwrap_err();
    assert!(err.contains("expected outputs"), "{err}");
    assert!(
        manifest_frozen_mismatches(&frozen, &dropped)
            .iter()
            .any(|p| p.contains("expected_outputs.len()")),
        "a dropped output is drift"
    );
}

/// Every way a locked entry could drift from the frozen queue without a matching amendment, or
/// an amendment could misstate what it changed, fails `verify_manifest_amendments` (and so
/// `load_locked_manifest`) closed.
#[test]
fn manifest_amendments_fail_closed_on_unrecorded_drift() {
    let frozen = frozen();
    let base = manifest();
    let slot = |m: &mut BundleManifest, slot: &str| -> usize {
        m.workflows
            .iter()
            .position(|w| w.slot == slot)
            .unwrap_or_else(|| panic!("{slot}"))
    };
    let field = |m: &BundleManifest, f: &str| -> usize {
        m.manifest_amendments
            .iter()
            .position(|a| a.field == f)
            .unwrap_or_else(|| panic!("amendment {f}"))
    };
    type Edit = Box<dyn Fn(&mut BundleManifest)>;
    let cases: Vec<(&str, Edit)> = vec![
        (
            "expected_disk_ados deviate",
            Box::new(move |m| {
                let i = field(m, "expected_disk_ados");
                m.manifest_amendments.remove(i);
            }),
        ),
        (
            "expected_estimates deviate",
            Box::new(move |m| {
                let i = slot(m, "W3-4");
                m.workflows[i].expected_estimates[0]
                    .estimate
                    .coefficient_stripe
                    .push("x".to_string());
            }),
        ),
        (
            "not the frozen value",
            Box::new(move |m| {
                let i = field(m, "expected_disk_ados");
                m.manifest_amendments[i].before = Value::Array(Vec::new());
            }),
        ),
        (
            "without a recorded amendment",
            Box::new(move |m| {
                let i = slot(m, "W2-1");
                m.workflows[i].expected_outputs[0].row_order_invariant = true;
            }),
        ),
        (
            "without a recorded amendment",
            Box::new(move |m| {
                let i = field(
                    m,
                    "expected_estimates[generateIF_density_at_median].row_order_invariant",
                );
                m.manifest_amendments.remove(i);
            }),
        ),
        (
            "the locked flag is not set",
            Box::new(move |m| {
                let i = slot(m, "W3-3");
                for o in &mut m.workflows[i].expected_outputs {
                    o.row_order_invariant = false;
                }
            }),
        ),
        (
            "recorded twice",
            Box::new(move |m| {
                let dup = m.manifest_amendments[0].clone();
                m.manifest_amendments.push(dup);
            }),
        ),
        (
            "names no locked entry",
            Box::new(move |m| {
                let mut a = m.manifest_amendments.last().unwrap().clone();
                a.field = "expected_outputs[nope.csv].row_order_invariant".to_string();
                m.manifest_amendments.push(a);
            }),
        ),
        (
            "not an amendable field",
            Box::new(move |m| {
                let mut a = m.manifest_amendments[0].clone();
                a.field = "timeout_secs".to_string();
                m.manifest_amendments.push(a);
            }),
        ),
        (
            "nothing amended",
            Box::new(move |m| {
                let i = field(m, "expected_outputs[IFbounds.csv].row_order_invariant");
                m.manifest_amendments[i].before = Value::Bool(true);
            }),
        ),
        (
            "ticket, ISO date and reason",
            Box::new(move |m| {
                m.manifest_amendments[0].date = "Dec 9".to_string();
            }),
        ),
        (
            "not a locked workflow",
            Box::new(move |m| {
                let mut a = m.manifest_amendments[0].clone();
                a.workflow_id = "no-such-workflow".to_string();
                m.manifest_amendments.push(a);
            }),
        ),
    ];
    for (needle, edit) in cases {
        let mut drifted = base.clone();
        edit(&mut drifted);
        let err = bundles::verify_manifest_amendments(&drifted, &frozen).unwrap_err();
        assert!(err.contains(needle), "expected {needle:?} in {err}");
    }
    bundles::verify_manifest_amendments(&base, &frozen).expect("the tracked manifest verifies");
}

#[test]
fn preshipped_outputs_are_never_staged() {
    let frozen = frozen();
    for c in frozen.candidates.iter().filter(|c| c.is_admissible()) {
        let planned: BTreeSet<String> = planned_staging_paths(&frozen, c)
            .expect("staging plan")
            .into_iter()
            .collect();
        for excluded in &c.excluded_preshipped_outputs {
            assert!(
                !planned.contains(excluded),
                "{}: pre-shipped output {excluded} is in the staging plan",
                c.workflow_id
            );
        }
        for output in &c.expected_outputs {
            assert!(
                !planned.contains(&output.relative_staging_path),
                "{}: expected output {} is in the staging plan",
                c.workflow_id,
                output.relative_staging_path
            );
        }
    }
}

#[test]
fn manifest_staging_plan_and_harness_are_reproducible_offline() {
    let frozen = frozen();
    let manifest = manifest();
    let mut all_paths: BTreeSet<String> = BTreeSet::new();
    for w in &manifest.workflows {
        let c = candidate(&frozen, &w.workflow_id);
        let planned = planned_staging_paths(&frozen, c).expect("staging plan");
        let locked: Vec<String> = w
            .input_files
            .iter()
            .map(|i| i.relative_staging_path.clone())
            .collect();
        assert_eq!(
            planned.iter().collect::<BTreeSet<_>>(),
            locked.iter().collect::<BTreeSet<_>>(),
            "{}: manifest inputs follow the frozen staging plan",
            w.workflow_id
        );
        let script = harness_do_script(c, &locked).expect("harness script");
        validate_do_script(&script).expect("harness script passes the clean-room scan");
        assert_eq!(sha256_hex(script.as_bytes()), w.harness_do_script_sha256);
        assert!(script.contains(&bundles::harness_stage_root_line()));
        assert!(script.trim_end().ends_with("* @OBSERVE"));
        for dir in &w.adopath_prepend {
            assert!(script.contains(&format!("adopath ++ \"`c(pwd)'/{dir}\"")));
        }
        // Staging paths are namespaced per run, but must be unique within a workflow.
        for path in &locked {
            all_paths.insert(format!("{}/{path}", w.workflow_id));
        }
    }
    assert_eq!(
        all_paths.len(),
        manifest
            .workflows
            .iter()
            .map(|w| w.input_files.len())
            .sum::<usize>()
    );
}

#[test]
fn root_normalizations_and_wrappers_are_fingerprinted() {
    let frozen = frozen();
    let manifest = manifest();
    let mut deposit_normalizations = 0;
    let mut wrappers = 0;
    for w in &manifest.workflows {
        let c = candidate(&frozen, &w.workflow_id);
        match (&c.root_normalization, &w.root_normalization) {
            (None, None) => {}
            (Some(declared), Some(applied)) => {
                check_applied_root(declared, applied, w);
            }
            other => panic!("{}: root normalization mismatch {other:?}", w.workflow_id),
        }
        match (&c.subscript_sequence, &w.option2_wrapper) {
            (None, None) => {
                assert_eq!(c.entrypoint_kind, EntrypointKind::DepositFile);
                if let Some(applied) = &w.root_normalization {
                    deposit_normalizations += 1;
                    assert_eq!(applied.applied_in, "deposit_file");
                    let staged = w
                        .input_files
                        .iter()
                        .find(|i| i.relative_staging_path == applied.relative_path)
                        .expect("normalized deposit file staged");
                    assert!(staged.normalized);
                    assert_eq!(staged.sha256, applied.before_sha256);
                    assert_eq!(staged.staged_sha256, applied.after_sha256);
                }
            }
            (Some(seq), Some(applied)) => {
                wrappers += 1;
                assert_eq!(c.entrypoint_kind, EntrypointKind::HarnessOption2Wrapper);
                assert_eq!(
                    sha256_hex(seq.wrapper_template.as_bytes()),
                    seq.wrapper_template_sha256
                );
                assert_eq!(applied.before_sha256, seq.wrapper_template_sha256);
                let rendered = render_stage_template(&seq.wrapper_template).expect("render");
                assert_eq!(applied.after_sha256, sha256_hex(rendered.as_bytes()));
                assert_eq!(applied.sequence, seq.sequence);
                assert_eq!(applied.prelude_source_sha256, seq.prelude_source.sha256);
                assert_eq!(
                    applied.verbatim_master_lines_verified,
                    seq.wrapper_lines
                        .iter()
                        .filter(|l| !l.normalized_root)
                        .count()
                );
                let root = w.root_normalization.as_ref().expect("wrapper root line");
                assert_eq!(root.applied_in, "option2_wrapper");
                assert_eq!(root.after_sha256, applied.after_sha256);
                assert_eq!(root.before_sha256, seq.prelude_source.sha256);
                let wrapper = w
                    .input_files
                    .iter()
                    .find(|i| i.relative_staging_path == seq.wrapper_relative_staging_path)
                    .expect("wrapper staged");
                assert_eq!(wrapper.origin, InputOrigin::HarnessWrapper);
                assert_eq!(wrapper.staged_sha256, applied.after_sha256);
                validate_do_script(&rendered).expect("wrapper passes the clean-room scan");
            }
            other => panic!("{}: Option 2 wrapper mismatch {other:?}", w.workflow_id),
        }
    }
    assert!(deposit_normalizations + wrappers > 0);
}

fn check_applied_root(
    declared: &bundles::RootNormalization,
    applied: &AppliedRootNormalization,
    w: &LockedWorkflow,
) {
    assert_eq!(
        applied.relative_path, declared.relative_path,
        "{}",
        w.workflow_id
    );
    assert_eq!(applied.line_number, declared.line_number);
    assert_eq!(applied.original_line, declared.original_line);
    assert_eq!(applied.replacement_template, declared.replacement_template);
    let rendered = render_stage_template(&declared.replacement_template).expect("render");
    assert_eq!(applied.rendered_line, rendered);
    assert!(rendered.contains(STAGE_ROOT_REFERENCE));
    assert_eq!(
        applied.original_line_sha256,
        sha256_hex(declared.original_line.as_bytes())
    );
    assert_eq!(
        applied.rendered_line_sha256,
        sha256_hex(rendered.as_bytes())
    );
    assert!(is_sha256_hex(&applied.before_sha256) && is_sha256_hex(&applied.after_sha256));
    assert_ne!(applied.before_sha256, applied.after_sha256);
}

// ---------------------------------------------------------------------------------------------
// Denominator log + deterministic selection replay
// ---------------------------------------------------------------------------------------------

#[test]
fn denominator_log_records_every_frozen_candidate_in_order() {
    let frozen = frozen();
    let log = denominator_log();
    assert_eq!(log.entries.len(), frozen.candidates.len());
    assert_eq!(log.quota, frozen.selection_protocol.quota);
    assert_eq!(
        log.excluded_probed_dois_not_queued,
        frozen.excluded_probed_dois.len()
    );
    for (entry, c) in log.entries.iter().zip(&frozen.candidates) {
        assert_eq!(entry.order, c.order);
        assert_eq!(entry.workflow_id, c.workflow_id);
        assert_eq!(entry.doi, c.doi);
        assert_eq!(entry.stratum, c.stratum);
        assert_eq!(entry.mata_eligible, c.is_mata_eligible());
        assert_eq!(entry.admissible, c.is_admissible());
        assert_eq!(entry.timeout_secs, c.timeout_secs);
        assert_eq!(
            entry.predicted_outcome,
            c.pre_execution_assessment.predicted_outcome
        );
        assert!(
            log.outcome_taxonomy.contains(&entry.outcome),
            "{}: outcome {:?} outside the taxonomy",
            entry.workflow_id,
            entry.outcome
        );
        assert!(!entry.note.is_empty());
        if !entry.admissible {
            assert!(!entry.executed && entry.stata_se.is_none());
            assert_eq!(entry.outcome_basis, "frozen_pre_execution_screen");
            assert_eq!(
                entry.blockers,
                c.pre_execution_assessment.predicted_blockers
            );
        }
        if entry.executed {
            let run = entry
                .stata_se
                .as_ref()
                .expect("executed entries record the run");
            assert_eq!(entry.outcome_basis, "stata_se_execution");
            assert!(run.sandbox.starts_with("bwrap"));
            assert_eq!(run.timeout_secs, c.timeout_secs);
        } else {
            assert!(entry.stata_se.is_none());
        }
        assert_eq!(entry.selected, entry.slot.is_some());
        if entry.selected {
            assert_eq!(entry.outcome, c.qualified_label());
        }
    }
    let selected: Vec<(&str, &str)> = log
        .entries
        .iter()
        .filter(|e| e.selected)
        .map(|e| {
            (
                e.workflow_id.as_str(),
                e.slot.as_deref().unwrap_or_default(),
            )
        })
        .collect();
    let manifest = manifest();
    let locked: Vec<(&str, &str)> = manifest
        .workflows
        .iter()
        .map(|w| (w.workflow_id.as_str(), w.slot.as_str()))
        .collect();
    assert_eq!(selected, locked, "denominator log and manifest agree");
}

#[test]
fn selection_replay_reproduces_the_locked_denominator() {
    let log = denominator_log();
    let decisions =
        select_workflow_denominator(&selection_candidates_from_log(&log)).expect("no shortfall");
    for ((decision, slot), entry) in decisions.iter().zip(&log.entries) {
        assert_eq!(
            slot.as_deref(),
            entry.slot.as_deref(),
            "{}",
            entry.workflow_id
        );
        match decision {
            SelectionDecision::PredictedBlocked => assert!(!entry.admissible),
            SelectionDecision::NotExecuted { reason } => {
                assert!(!entry.executed);
                assert_eq!(&entry.outcome, reason);
            }
            SelectionDecision::Execute => assert!(entry.executed),
        }
    }
}

fn sel(order: u32, stratum: Stratum, mata: bool, qualified: Option<bool>) -> SelectionCandidate {
    SelectionCandidate {
        order,
        workflow_id: format!("c{order}"),
        stratum,
        mata_eligible: mata,
        admissible: true,
        qualified,
    }
}

#[test]
fn selection_reserves_two_w3_slots_for_mata() {
    let mut cands = vec![
        sel(1, Stratum::W3, false, Some(true)),
        sel(2, Stratum::W3, false, Some(true)),
        sel(3, Stratum::W3, false, Some(true)),
        sel(4, Stratum::W3, false, None), // fourth ado-only W3 must wait for Mata
        sel(5, Stratum::W3, true, Some(false)),
        sel(6, Stratum::W3, true, Some(true)),
        sel(7, Stratum::W3, true, Some(true)),
        sel(8, Stratum::W3, false, None),
    ];
    for order in 9..=13 {
        cands.push(sel(order, Stratum::W2, false, Some(true)));
    }
    cands.push(sel(14, Stratum::W2, false, None));
    let decisions = select_workflow_denominator(&cands).expect("complete selection");
    assert_eq!(
        decisions[3].0,
        SelectionDecision::NotExecuted {
            reason: outcome::NOT_EXECUTED_W3_RESERVED_FOR_MATA
        }
    );
    assert_eq!(decisions[4], (SelectionDecision::Execute, None));
    assert_eq!(decisions[6].1.as_deref(), Some("W3-5"));
    assert_eq!(
        decisions[7].0,
        SelectionDecision::NotExecuted {
            reason: outcome::NOT_EXECUTED_STRATUM_FILLED
        }
    );
    assert_eq!(
        decisions[13].0,
        SelectionDecision::NotExecuted {
            reason: outcome::NOT_EXECUTED_STRATUM_FILLED
        }
    );

    let mut state = SlotState::default();
    state.fill(Stratum::W3, false);
    state.fill(Stratum::W3, false);
    state.fill(Stratum::W3, true);
    assert_eq!(state.w3_ado_limit(), 4);
    assert_eq!(state.blocked_reason(Stratum::W3, false), None);
    state.fill(Stratum::W3, false);
    assert_eq!(
        state.blocked_reason(Stratum::W3, false),
        Some(outcome::NOT_EXECUTED_W3_RESERVED_FOR_MATA)
    );
    assert_eq!(state.blocked_reason(Stratum::W3, true), None);
}

#[test]
fn selection_shortfall_is_reported_not_hidden() {
    let mut cands: Vec<SelectionCandidate> = (1..=5)
        .map(|o| sel(o, Stratum::W2, false, Some(true)))
        .collect();
    cands.push(sel(6, Stratum::W3, true, Some(true)));
    cands.push(sel(7, Stratum::W3, false, Some(false)));
    let err = select_workflow_denominator(&cands).expect_err("shortfall must fail");
    assert!(err.to_string().contains("shortfall"), "{err}");
}

// ---------------------------------------------------------------------------------------------
// Normalization + download validation units
// ---------------------------------------------------------------------------------------------

#[test]
fn root_normalization_replaces_exactly_one_line_and_keeps_terminators() {
    let original = b"* header\r\ngl Outputs \"$folder\\3_Outputs\"\r\nuse x, clear\r\n";
    let rendered = render_stage_template("gl Outputs \"{STAGE}/3_Outputs\"").expect("render");
    assert_eq!(rendered, "gl Outputs \"${RUSTATA_STAGE_ROOT}/3_Outputs\"");
    let out = apply_root_normalization(original, 2, "gl Outputs \"$folder\\3_Outputs\"", &rendered)
        .expect("normalize");
    assert_eq!(
        out,
        b"* header\r\ngl Outputs \"${RUSTATA_STAGE_ROOT}/3_Outputs\"\r\nuse x, clear\r\n"
    );
    let cr_only = b"a\rb\rc";
    let out = apply_root_normalization(cr_only, 2, "b", "B").expect("CR-only lines");
    assert_eq!(out, b"a\rB\rc");

    let err = apply_root_normalization(original, 1, "gl Outputs", &rendered)
        .expect_err("line must match the frozen original exactly");
    assert!(
        err.to_string().contains("not the frozen original line"),
        "{err}"
    );
    apply_root_normalization(original, 9, "x", "y").expect_err("out-of-range line");
    render_stage_template("cd \"C:/data\"").expect_err("template must contain {STAGE}");
}

#[test]
fn download_validation_rejects_guestbook_pages_and_bad_magic() {
    let html = b"  <!DOCTYPE html><html><body>Guestbook</body></html>";
    assert!(validate_download_content(html, "binary_or_text", None).is_err());
    assert!(validate_download_content(b"<html>", "text", None).is_err());
    let json = br#"{"status":"ERROR","message":"guestbook response required"}"#;
    assert!(validate_download_content(json, "binary_or_text", None).is_err());
    assert!(
        validate_download_content(b"<stata_dta><header>", "dta_xml_header", Some("text/html"))
            .is_err(),
        "an HTML Content-Type is rejected even with a valid body"
    );
    assert!(validate_download_content(b"x", "binary_or_text", Some("application/json")).is_err());
    assert!(
        validate_download_content(
            b"<stata_dta><header>",
            "dta_xml_header",
            Some("application/x-stata-dta; charset=binary")
        )
        .is_ok()
    );
    assert!(validate_download_content(b"\x72\x02\x01\x00rest", "dta_legacy_v115", None).is_err());
    assert!(validate_download_content(b"\x73\x02\x01\x00rest", "dta_legacy_v115", None).is_ok());
    assert!(validate_download_content(b"\x71\x01\x01\x00rest", "dta_legacy_v113", None).is_ok());
    assert!(validate_download_content(b"PK\x03\x04....", "zip_pk0304", None).is_ok());
    assert!(validate_download_content(b"PK\x05\x06....", "zip_pk0304", None).is_err());
    assert!(validate_download_content(b"", "binary_or_text", None).is_err());
    assert!(validate_download_content(b"clear all\n", "text", Some("text/plain")).is_ok());
}

#[test]
fn every_admissible_candidate_has_tabular_original_and_valid_pins() {
    let frozen = frozen();
    for c in frozen.candidates.iter().filter(|c| c.is_admissible()) {
        let specs = cache_file_specs(&frozen, c).expect("cache specs");
        let mut seen = BTreeSet::new();
        for spec in &specs {
            assert!(is_sha256_hex(&spec.sha256));
            assert!(seen.insert(spec.cache_rel_path.clone()), "{spec:?}");
            assert!(
                spec.url.starts_with("https://") || spec.url.starts_with("http://fmwww.bc.edu/")
            );
            if spec.tabular_ingested_original_format {
                assert!(spec.url.contains("format=original"), "{spec:?}");
            }
        }
        assert!(
            ["CC0 1.0", "CC-BY-4.0", "MIT"].contains(&c.bundle_license.name.as_str()),
            "{}",
            c.workflow_id
        );
    }
}

// ---------------------------------------------------------------------------------------------
// ZIP safety
// ---------------------------------------------------------------------------------------------

fn zip_bytes(entries: &[(&str, &[u8])], symlinks: &[(&str, &str)]) -> Vec<u8> {
    let mut writer = zip::ZipWriter::new(Cursor::new(Vec::new()));
    let options = SimpleFileOptions::default();
    for (name, bytes) in entries {
        writer.start_file(*name, options).expect("start file");
        writer.write_all(bytes).expect("write member");
    }
    for (name, target) in symlinks {
        writer
            .add_symlink(*name, *target, options)
            .expect("add symlink");
    }
    writer.finish().expect("finish zip").into_inner()
}

fn member(name: &str, bytes: &[u8], staging: &str) -> ZipMember {
    ZipMember {
        member: name.to_string(),
        byte_length: bytes.len() as u64,
        sha256: sha256_hex(bytes),
        relative_staging_path: staging.to_string(),
    }
}

#[test]
fn zip_extraction_writes_only_allowlisted_members() {
    let data: &[u8] = b"declared data input";
    let archive = zip_bytes(
        &[
            ("pkg/data/input.csv", data),
            ("pkg/output/table1.tex", b"pre-shipped output"),
            ("../escape.txt", b"traversal"),
            ("/abs/path.txt", b"absolute"),
        ],
        &[("pkg/link", "/etc/passwd")],
    );
    let dest = TempDir::new().expect("tempdir");
    let allow = [member("pkg/data/input.csv", data, "data/input.csv")];
    let result = extract_allowlisted_zip_members(&archive, &allow, dest.path()).expect("extract");
    assert_eq!(result.extracted, ["data/input.csv"]);
    assert_eq!(
        fs::read(dest.path().join("data/input.csv")).expect("extracted"),
        data
    );
    for undeclared in [
        "pkg/output/table1.tex",
        "../escape.txt",
        "/abs/path.txt",
        "pkg/link",
    ] {
        assert!(
            result.rejected_undeclared.iter().any(|r| r == undeclared),
            "{undeclared} must be reported as undeclared"
        );
    }
    let mut written = Vec::new();
    collect_files(dest.path(), dest.path(), &mut written);
    assert_eq!(
        written,
        ["data/input.csv"],
        "nothing but the allowlist is written"
    );
    assert!(
        !dest
            .path()
            .parent()
            .expect("parent")
            .join("escape.txt")
            .exists()
    );
}

fn collect_files(root: &Path, dir: &Path, out: &mut Vec<String>) {
    for entry in fs::read_dir(dir).expect("read dir") {
        let path = entry.expect("entry").path();
        if path.is_dir() {
            collect_files(root, &path, out);
        } else {
            out.push(
                path.strip_prefix(root)
                    .expect("under root")
                    .to_string_lossy()
                    .into_owned(),
            );
        }
    }
}

#[test]
fn zip_extraction_rejects_traversal_and_absolute_allowlist_entries() {
    let archive = zip_bytes(&[("../escape.txt", b"x"), ("/abs.txt", b"y")], &[]);
    let dest = TempDir::new().expect("tempdir");
    for (name, staging) in [
        ("../escape.txt", "escape.txt"),
        ("/abs.txt", "abs.txt"),
        ("ok.txt", "../escape.txt"),
        ("ok.txt", "/tmp/abs.txt"),
        ("ok.txt", "C:/abs.txt"),
        ("a\\..\\b.txt", "b.txt"),
    ] {
        let err =
            extract_allowlisted_zip_members(&archive, &[member(name, b"x", staging)], dest.path())
                .expect_err("unsafe allowlist entry must be refused");
        assert!(
            err.to_string().contains("unsafe"),
            "{name} -> {staging}: {err}"
        );
    }
    assert!(fs::read_dir(dest.path()).expect("dest").next().is_none());
}

#[test]
fn zip_extraction_rejects_symlink_members() {
    let archive = zip_bytes(&[], &[("data/input.csv", "/etc/passwd")]);
    let dest = TempDir::new().expect("tempdir");
    let err = extract_allowlisted_zip_members(
        &archive,
        &[member("data/input.csv", b"/etc/passwd", "data/input.csv")],
        dest.path(),
    )
    .expect_err("symlink members are never extracted");
    assert!(err.to_string().contains("symlink"), "{err}");
    assert!(!dest.path().join("data/input.csv").exists());
}

#[test]
fn zip_extraction_refuses_symlinked_directories_beneath_the_destination() {
    let data: &[u8] = b"declared data input";
    let archive = zip_bytes(&[("pkg/data/input.csv", data)], &[]);
    let outside = TempDir::new().expect("outside");
    for (link_at, staging) in [
        ("data", "data/input.csv"),
        ("real/sub", "real/sub/input.csv"),
    ] {
        let dest = TempDir::new().expect("tempdir");
        let link = dest.path().join(link_at);
        fs::create_dir_all(link.parent().expect("parent")).expect("parent dir");
        std::os::unix::fs::symlink(outside.path(), &link).expect("symlink");
        let result = extract_allowlisted_zip_members(
            &archive,
            &[member("pkg/data/input.csv", data, staging)],
            dest.path(),
        );
        assert!(
            result.is_err(),
            "{staging}: a symlinked directory must abort extraction: {result:?}"
        );
        assert!(
            fs::read_dir(outside.path())
                .expect("outside")
                .next()
                .is_none(),
            "{staging}: nothing may be written through the symlink"
        );
    }
}

fn table_case() -> DiffCase {
    DiffCase::new("semantic_reference_self_test", "display 1\n* @OBSERVE\n")
}

const TABLE_A: &[u8] = b"\\begin{tabular}{lc}\nVariable & (1) \\\\\nTreatment & 0.153*** \\\\\n & (0.021) \\\\\nObservations & 1,204 \\\\\n\\end{tabular}\n";

#[test]
fn degenerate_tables_are_rejected_as_outputs() {
    let case = table_case();
    for (decoder, bytes) in [
        (
            OutputDecoder::LatexTable,
            &b"\\begin{table}\\caption{Table 1}\\end{table}\n"[..],
        ),
        (OutputDecoder::TextTable, &b"Table 1\n(1)\n"[..]),
        (OutputDecoder::CsvTable, &b"\"Table 1\"\n\"\",\"(1)\"\n"[..]),
    ] {
        let err = bundles::decode_output(&case, "t", decoder, bytes)
            .expect_err("a caption-only table is degenerate");
        assert!(err.contains("degenerate"), "{decoder:?}: {err}");
        assert!(
            bundles::table_data_numeric_count(decoder, bytes).expect("parses")
                < MIN_TABLE_DATA_NUMBERS
        );
    }
    bundles::decode_output(&case, "t.tex", OutputDecoder::LatexTable, TABLE_A)
        .expect("a real coefficient table decodes");
}

#[test]
fn semantic_references_reject_drift_dims_and_schema_changes() {
    let (abs, rel) = (1e-8, 1e-6);
    let reference = bundles::semantic_reference(OutputDecoder::LatexTable, TABLE_A, abs, rel)
        .expect("reference");
    assert_eq!(reference.decoder, "latex_table");
    assert!(reference.data_numeric_count >= MIN_TABLE_DATA_NUMBERS as u64);
    assert_eq!(
        (
            reference.quantization_abs_tol,
            reference.quantization_rel_tol
        ),
        (abs, rel),
        "the quantization tolerance is recorded"
    );
    let check = |bytes: &[u8]| {
        let actual = bundles::semantic_reference(OutputDecoder::LatexTable, bytes, abs, rel)
            .expect("decode");
        bundles::verify_semantic_reference(&reference, &actual, abs, rel)
    };
    check(TABLE_A).expect("identical output verifies");
    // Formatting-only differences (spacing) keep shape, schema and numbers.
    check(b"\\begin{tabular}{lc}\nVariable &  (1) \\\\\nTreatment &   0.153*** \\\\\n & (0.021)\\\\\nObservations & 1,204 \\\\\n\\end{tabular}\n")
        .expect("spacing-only change verifies");
    // LaTeX `%` comments (writers stamp times there) are not table content; `\%` is.
    check(b"% time: 09:15:42\n\\begin{tabular}{lc}\nVariable & (1) \\\\\nTreatment & 0.153*** \\\\ % note 17\n & (0.021) \\\\\nObservations & 1,204 \\\\\n\\end{tabular}\n")
        .expect("comment-only differences verify");
    assert_eq!(
        rustata_stata_test::compare::strip_latex_comment("5\\% & 0.25 % stamp 12:00"),
        "5\\% & 0.25 "
    );
    // (b) numeric drift beyond tolerance.
    let err = check(b"\\begin{tabular}{lc}\nVariable & (1) \\\\\nTreatment & 0.154*** \\\\\n & (0.021) \\\\\nObservations & 1,204 \\\\\n\\end{tabular}\n")
        .expect_err("coefficient drift");
    assert!(err.contains("drift") || err.contains("digest"), "{err}");
    // (c) dims: an extra row.
    let err = check(b"\\begin{tabular}{lc}\nVariable & (1) \\\\\nTreatment & 0.153*** \\\\\n & (0.021) \\\\\nControls & Yes \\\\\nObservations & 1,204 \\\\\n\\end{tabular}\n")
        .expect_err("extra row");
    assert!(err.contains("dims"), "{err}");
    // (c) schema: a relabelled row.
    let err = check(b"\\begin{tabular}{lc}\nVariable & (1) \\\\\nPlacebo & 0.153*** \\\\\n & (0.021) \\\\\nObservations & 1,204 \\\\\n\\end{tabular}\n")
        .expect_err("relabelled row");
    assert!(err.contains("schema"), "{err}");
    // A different decoder never verifies.
    let as_text =
        bundles::semantic_reference(OutputDecoder::TextTable, TABLE_A, abs, rel).expect("text");
    assert!(bundles::verify_semantic_reference(&reference, &as_text, abs, rel).is_err());
    // A requested tolerance TIGHTER than the frozen quantization tolerance is refused (a
    // quantized match only proves agreement at the recorded tolerance).
    let same =
        bundles::semantic_reference(OutputDecoder::LatexTable, TABLE_A, abs, rel).expect("decode");
    let err = bundles::verify_semantic_reference(&reference, &same, abs, rel / 10.0)
        .expect_err("tighter requested rel tolerance");
    assert!(err.contains("tighter"), "{err}");
    let err = bundles::verify_semantic_reference(&reference, &same, abs / 10.0, rel)
        .expect_err("tighter requested abs tolerance");
    assert!(err.contains("tighter"), "{err}");
    bundles::verify_semantic_reference(&reference, &same, abs * 10.0, rel * 10.0)
        .expect("a looser requested tolerance is fine");
    // A candidate quantized at another tolerance never verifies.
    let other = bundles::semantic_reference(OutputDecoder::LatexTable, TABLE_A, abs, rel * 2.0)
        .expect("decode");
    let err = bundles::verify_semantic_reference(&reference, &other, abs, rel * 2.0)
        .expect_err("mismatched quantization tolerance");
    assert!(err.contains("quantized at"), "{err}");
}

/// The schema digest records ORDERED, TYPED cell positions, so a missing
/// `.dta` value moved to another row fails even though counts, aggregates and the finite-value
/// sequence are unchanged.
#[test]
fn semantic_reference_rejects_a_missing_dta_value_moved_between_rows() {
    use rustata_kernel::dataset::{
        ColumnData, PackedDouble, StataDataset, StataVariable, write_dta,
    };
    let dir = TempDir::new().expect("tempdir");
    let write = |name: &str, x: Vec<Option<f64>>| -> Vec<u8> {
        let mut ds = StataDataset::with_obs(x.len());
        let column = ColumnData::Double(
            x.into_iter()
                .map(|v| v.map_or(PackedDouble::MISSING_DOT, PackedDouble::finite))
                .collect(),
        );
        ds.add_variable(StataVariable::new("x", column))
            .expect("variable");
        let path = dir.path().join(name);
        write_dta(&ds, &path).expect("write dta");
        fs::read(&path).expect("read dta")
    };
    let reference_bytes = write("a.dta", vec![Some(1.0), None, Some(3.0)]);
    let moved_bytes = write("b.dta", vec![Some(1.0), Some(3.0), None]);
    let (abs, rel) = (1e-8, 1e-6);
    let reference =
        bundles::semantic_reference(OutputDecoder::Dta, &reference_bytes, abs, rel).expect("ref");
    let same =
        bundles::semantic_reference(OutputDecoder::Dta, &reference_bytes, abs, rel).expect("same");
    bundles::verify_semantic_reference(&reference, &same, abs, rel).expect("identical verifies");
    let moved =
        bundles::semantic_reference(OutputDecoder::Dta, &moved_bytes, abs, rel).expect("moved");
    assert_eq!(moved.missing_count, reference.missing_count);
    assert_eq!(
        moved.exact_digest, reference.exact_digest,
        "finite sequence unchanged"
    );
    let err = bundles::verify_semantic_reference(&reference, &moved, abs, rel)
        .expect_err("a missing value moved between rows fails");
    assert!(err.contains("schema digest"), "{err}");
}

/// The quantized digest is computed at the declared tolerance, so two CSV
/// values that both round to `1.00000e0` at 6 significant digits but differ by 3e-6 cannot be
/// swapped at a 1e-6 tolerance.
#[test]
fn semantic_reference_rejects_swapped_csv_values_beyond_the_quantization_tolerance() {
    let reference_csv = b"x,y\nrow1,1.000001\nrow2,1.000004\nrow3,2.5\n";
    let swapped_csv = b"x,y\nrow1,1.000004\nrow2,1.000001\nrow3,2.5\n";
    for (abs, rel) in [(1e-6, 1e-6), (0.0, 1e-6), (1e-6, 0.0)] {
        let reference =
            bundles::semantic_reference(OutputDecoder::CsvTable, reference_csv, abs, rel)
                .expect("ref");
        let swapped = bundles::semantic_reference(OutputDecoder::CsvTable, swapped_csv, abs, rel)
            .expect("swapped");
        assert_eq!(swapped.numeric_sum, reference.numeric_sum);
        let err = bundles::verify_semantic_reference(&reference, &swapped, abs, rel)
            .expect_err("swapped values beyond the tolerance fail");
        assert!(err.contains("digest"), "({abs}, {rel}): {err}");
    }
    // Zero tolerance is exact-only: the quantized digest IS the exact digest.
    let exact = bundles::semantic_reference(OutputDecoder::CsvTable, reference_csv, 0.0, 0.0)
        .expect("exact");
    let nudged = bundles::semantic_reference(
        OutputDecoder::CsvTable,
        b"x,y\nrow1,1.0000010000001\nrow2,1.000004\nrow3,2.5\n",
        0.0,
        0.0,
    )
    .expect("nudged");
    assert!(bundles::verify_semantic_reference(&exact, &nudged, 0.0, 0.0).is_err());
    // Soundness of the quantization: equal tokens imply agreement within the tolerance.
    for (a, b, abs, rel) in [
        (1.000001_f64, 1.0000012_f64, 0.0, 1e-6),
        (123_456.7, 123_456.71, 1e-8, 1e-6),
        (0.001, 0.0010000004, 1e-6, 0.0),
    ] {
        if bundles::quantize_value(a, abs, rel) == bundles::quantize_value(b, abs, rel) {
            assert!((a - b).abs() <= abs + rel * a.abs().max(b.abs()), "{a} {b}");
        }
    }
}

/// P0 #13 (a): CSV / table identity tokens are EXACT decimals:
/// `9007199254740993` and `9007199254740992.0` are the same `f64` (identical numeric sums) but
/// different decimals, so a zero-tolerance reference never verifies the other spelling, while
/// equal decimals in different spellings still do.
#[test]
fn semantic_reference_tokens_are_exact_decimals_beyond_f64_precision() {
    type TableFn = fn(&str) -> Vec<u8>;
    let tables: [(OutputDecoder, TableFn); 2] = [
        (OutputDecoder::CsvTable, |v| {
            format!("x,y\nrow1,{v}\nrow2,2.5\n").into_bytes()
        }),
        (OutputDecoder::TextTable, |v| {
            format!("N = {v}\nmean = 2.5\n").into_bytes()
        }),
    ];
    for (decoder, table) in tables {
        let reference = bundles::semantic_reference(decoder, &table("9007199254740993"), 0.0, 0.0)
            .expect("reference");
        for other in [
            "9007199254740992.0",
            "9.007199254740992e15",
            "9007199254740992",
        ] {
            let actual =
                bundles::semantic_reference(decoder, &table(other), 0.0, 0.0).expect("actual");
            assert_eq!(
                actual.numeric_sum, reference.numeric_sum,
                "{decoder:?} {other}"
            );
            let err = bundles::verify_semantic_reference(&reference, &actual, 0.0, 0.0)
                .expect_err("a different decimal must not verify at zero tolerance");
            assert!(err.contains("digest"), "{decoder:?} {other}: {err}");
            assert!(
                bundles::verify_semantic_reference(&actual, &reference, 0.0, 0.0).is_err(),
                "{decoder:?} {other} (reversed)"
            );
        }
        let spelled =
            |v: &str| bundles::semantic_reference(decoder, &table(v), 0.0, 0.0).expect("spelling");
        for (a, b) in [
            ("9007199254740992", "9007199254740992.0"),
            ("9007199254740992", "9.007199254740992e15"),
            ("9007199254740993", "9007199254740993.000"),
            ("9007199254740993", "+9.007199254740993e15"),
            ("1.50", "1.5"),
        ] {
            bundles::verify_semantic_reference(&spelled(a), &spelled(b), 0.0, 0.0)
                .unwrap_or_else(|err| panic!("{decoder:?} {a} vs {b}: {err}"));
        }
    }
    // The identity token is the canonical exact decimal of the literal (of the f64's shortest
    // round-trip text when there is none), so an exactly representable literal shares the
    // token of its f64.
    assert_eq!(
        bundles::exact_value_token(9_007_199_254_740_992.0, Some("9.007199254740992e15")),
        bundles::exact_value_token(9_007_199_254_740_992.0, None)
    );
    assert_ne!(
        bundles::exact_value_token(9_007_199_254_740_992.0, Some("9007199254740993")),
        bundles::exact_value_token(9_007_199_254_740_992.0, Some("9007199254740992"))
    );
}

/// P0 #13 (b): quantization is overflow-safe: at `abs_tol = 1e-310` (a
/// subnormal step) `v / step` overflows to infinity for ordinary values, so `1` and `2` would
/// share the `inf` token; such values fall back to their exact identity token instead.
#[test]
fn semantic_reference_quantization_is_overflow_and_subnormal_safe() {
    let (abs, rel) = (1e-310, 0.0);
    for (reference_csv, actual_csv) in [
        (&b"x,y\nrow1,1\nrow2,2\n"[..], &b"x,y\nrow1,2\nrow2,1\n"[..]),
        (&b"x\n1\n"[..], &b"x\n2\n"[..]),
    ] {
        let reference =
            bundles::semantic_reference(OutputDecoder::CsvTable, reference_csv, abs, rel)
                .expect("reference");
        let actual = bundles::semantic_reference(OutputDecoder::CsvTable, actual_csv, abs, rel)
            .expect("actual");
        let err = bundles::verify_semantic_reference(&reference, &actual, abs, rel)
            .expect_err("1 vs 2 differ far beyond abs_tol = 1e-310");
        assert!(err.contains("digest") || err.contains("sum"), "{err}");
        // Identical bytes still verify.
        let same = bundles::semantic_reference(OutputDecoder::CsvTable, reference_csv, abs, rel)
            .expect("same");
        bundles::verify_semantic_reference(&reference, &same, abs, rel).expect("identical");
    }
    assert_ne!(
        bundles::quantize_value(1.0, abs, rel),
        bundles::quantize_value(2.0, abs, rel)
    );
    for (v, abs, rel) in [
        (1.0, 1e-310, 0.0),
        (1e300, 1e-300, 0.0),
        (1e200, 0.0, 1e-300),
        (5e-324, 0.0, 1e-6),
        (f64::INFINITY, 1e-8, 1e-6),
    ] {
        let token = bundles::quantize_value(v, abs, rel);
        assert!(
            token.starts_with("exact:"),
            "{v} at ({abs}, {rel}): {token}"
        );
    }
    // A literal below the f64 range (parses to 0.0) keeps its exact decimal identity.
    let tiny = |v: &str| {
        bundles::quantize_exact(0.0, &bundles::exact_value_token(0.0, Some(v)), 1e-8, 1e-6)
    };
    assert_ne!(tiny("1e-400"), tiny("2e-400"));
    assert!(tiny("1e-400").starts_with("exact:"));
    // Ordinary values keep the quantized token (the locked manifest digests are unchanged).
    for v in [1.0, 123_456.7, -0.001, 9_007_199_254_740_992.0] {
        let token = bundles::quantize_value(v, 1e-8, 1e-6);
        assert!(!token.starts_with("exact:"), "{v}: {token}");
    }
}

/// Identity tokens are ARBITRARY-PRECISION exact decimals (any exponent
/// length; every zero spelling is `0`), used by the exact digest and by the quantized fallback:
/// (a) `-0.00` and `0` are the same number at zero tolerance; (b) `1e-99999999999999999999` and
/// `2e-99999999999999999999` (both the f64 `0.0`) are different numbers at zero tolerance;
/// (c) `9007199254740993` and `9007199254740992.0` (the same f64) differ; (d) `1` and `2` at
/// `abs_tol = 1e-310` (no sound quantization bucket) differ.
#[test]
fn semantic_reference_tokens_are_arbitrary_precision_exact_decimals() {
    let table = |v: &str| format!("x,y\nrow1,{v}\nrow2,2.5\n").into_bytes();
    let reference = |v: &str, abs: f64, rel: f64| {
        bundles::semantic_reference(OutputDecoder::CsvTable, &table(v), abs, rel)
            .unwrap_or_else(|err| panic!("{v}: {err}"))
    };
    let verify = |a: &str, b: &str, abs: f64, rel: f64| {
        bundles::verify_semantic_reference(
            &reference(a, abs, rel),
            &reference(b, abs, rel),
            abs,
            rel,
        )
    };
    let huge_negative = "99999999999999999999";
    let tiny = |mantissa: &str| format!("{mantissa}e-{huge_negative}");
    // (a) Every zero spelling is the same number.
    for (a, b) in [
        ("-0.00", "0"),
        ("0e-99999999999999999999", "-0"),
        ("+0.0e7", "0.000"),
    ] {
        verify(a, b, 0.0, 0.0).unwrap_or_else(|err| panic!("(a) {a} vs {b}: {err}"));
        verify(b, a, 0.0, 0.0).unwrap_or_else(|err| panic!("(a) {b} vs {a}: {err}"));
        assert_eq!(bundles::exact_value_token(0.0, Some(a)), "0", "(a) {a}");
    }
    assert_eq!(bundles::exact_value_token(-0.0, None), "0");
    assert_eq!(bundles::exact_value_token(0.0, None), "0");
    // (b) Literals beyond any machine exponent keep their exact identity.
    let (one, two) = (tiny("1"), tiny("2"));
    assert_eq!(
        bundles::exact_value_token(0.0, Some(&one)),
        format!("1e-{huge_negative}")
    );
    assert_ne!(
        bundles::exact_value_token(0.0, Some(&one)),
        bundles::exact_value_token(0.0, Some(&two))
    );
    for (abs, rel) in [(0.0, 0.0), (0.0, 1e-6)] {
        let err = verify(&one, &two, abs, rel)
            .expect_err("(b) 1e-99999999999999999999 is not 2e-99999999999999999999");
        assert!(err.contains("digest"), "(b) at ({abs}, {rel}): {err}");
    }
    verify(&one, &tiny("1.000"), 0.0, 0.0).expect("(b) the same tiny decimal in two spellings");
    assert_eq!(
        bundles::exact_value_token(0.0, Some("12.5e-99999999999999999999")),
        format!("1.25e-{}", "99999999999999999998")
    );
    // ... and above it.
    assert_eq!(
        bundles::exact_value_token(f64::INFINITY, Some("3e99999999999999999999")),
        "3e99999999999999999999"
    );
    // (c) Beyond f64 precision.
    for (abs, rel) in [(0.0, 0.0), (0.0, 1e-18)] {
        assert!(
            verify("9007199254740993", "9007199254740992.0", abs, rel).is_err(),
            "(c) at ({abs}, {rel})"
        );
    }
    assert_eq!(
        bundles::exact_value_token(9_007_199_254_740_992.0, Some("9007199254740993")),
        "9.007199254740993e15"
    );
    assert_eq!(
        bundles::exact_value_token(9_007_199_254_740_992.0, Some("9007199254740992.0")),
        "9.007199254740992e15"
    );
    // (d) No sound bucket: the quantized fallback is the exact decimal.
    let err = verify("1", "2", 1e-310, 0.0).expect_err("(d) 1 vs 2 at abs_tol = 1e-310");
    assert!(err.contains("digest") || err.contains("sum"), "(d) {err}");
    assert_eq!(bundles::quantize_value(1.0, 1e-310, 0.0), "exact:1e0");
    assert_eq!(bundles::quantize_value(2.0, 1e-310, 0.0), "exact:2e0");
    // Canonical spellings of ordinary values.
    for (value, literal, token) in [
        (1.5, Some("1.50"), "1.5e0"),
        (1.5, None, "1.5e0"),
        (-0.001, None, "-1e-3"),
        (120.0, Some("1.2e2"), "1.2e2"),
        (5e-324, None, "5e-324"),
        (f64::NAN, None, "NaN"),
        (f64::NEG_INFINITY, None, "-inf"),
    ] {
        assert_eq!(
            bundles::exact_value_token(value, literal),
            token,
            "{value} {literal:?}"
        );
    }
}

/// P0 #13 (a): two `1e308` values whose `f64` sum overflows to infinity. The
/// overflowing aggregates are `None` (never `inf`, which JSON cannot represent and whose
/// difference is `NaN`), so the reference survives a JSON round trip and verifies against itself
/// at zero tolerance, while a different value is still caught by the digests.
#[test]
fn semantic_reference_overflowing_sums_verify_against_themselves() {
    let csv = b"x,y\nrow1,1e308\nrow2,1e308\n";
    for decoder in [OutputDecoder::CsvTable, OutputDecoder::TextTable] {
        let reference = bundles::semantic_reference(decoder, csv, 0.0, 0.0).expect("reference");
        assert_eq!(reference.numeric_count, 2, "{decoder:?}");
        assert_eq!(reference.data_numeric_count, 2, "{decoder:?}");
        assert_eq!(reference.numeric_sum, None, "{decoder:?}: 2e308 overflows");
        assert_eq!(reference.numeric_abs_sum, None, "{decoder:?}");
        assert_eq!(reference.numeric_min, Some(1e308), "{decoder:?}");
        assert_eq!(reference.numeric_max, Some(1e308), "{decoder:?}");
        bundles::verify_semantic_reference(&reference, &reference, 0.0, 0.0)
            .unwrap_or_else(|err| panic!("{decoder:?}: self-verification: {err}"));
        let json = serde_json::to_string(&reference).expect("serialize");
        assert!(json.contains("\"numeric_sum\":null"), "{json}");
        let back: SemanticReference = serde_json::from_str(&json).expect("round trip");
        assert_eq!(back, reference, "{decoder:?}");
        bundles::verify_semantic_reference(&back, &reference, 0.0, 0.0)
            .unwrap_or_else(|err| panic!("{decoder:?}: round trip: {err}"));
        // A different (still overflowing) value: sums both `None`, the digests differ.
        let other =
            bundles::semantic_reference(decoder, b"x,y\nrow1,1e308\nrow2,9e307\n", 0.0, 0.0)
                .expect("other");
        let err = bundles::verify_semantic_reference(&reference, &other, 0.0, 0.0)
            .expect_err("1e308 + 9e307 is not 1e308 + 1e308");
        assert!(err.contains("digest"), "{decoder:?}: {err}");
        assert!(!err.contains("NaN"), "{decoder:?}: {err}");
        // One overflowing sum against a finite one is a mismatch, never a silent pass.
        let finite =
            bundles::semantic_reference(decoder, b"x,y\nrow1,1e308\nrow2,-1e308\n", 0.0, 0.0)
                .expect("finite");
        assert_eq!(finite.numeric_sum, Some(0.0), "{decoder:?}");
        assert_eq!(finite.numeric_abs_sum, None, "{decoder:?}");
        assert!(bundles::verify_semantic_reference(&reference, &finite, 0.0, 0.0).is_err());
        bundles::verify_semantic_reference(&finite, &finite, 0.0, 0.0)
            .unwrap_or_else(|err| panic!("{decoder:?}: finite sum, overflowing |sum|: {err}"));
    }
    // Frozen manifests written with plain `f64` sums deserialize unchanged and re-serialize
    // byte-identically.
    let legacy = r#"{"decoder":"csv_table","dims":[3,2],"schema_digest":"s","numeric_count":2,"missing_count":0,"numeric_sum":705.742,"numeric_abs_sum":720.38,"numeric_min":-7.319,"numeric_max":12.0,"data_numeric_count":2,"exact_digest":"e","quantized_digest":"q","quantization_abs_tol":0.0,"quantization_rel_tol":1e-6}"#;
    let parsed: SemanticReference = serde_json::from_str(legacy).expect("legacy manifest entry");
    assert_eq!(parsed.numeric_sum, Some(705.742));
    assert_eq!(parsed.numeric_abs_sum, Some(720.38));
    assert_eq!(serde_json::to_string(&parsed).expect("serialize"), legacy);
    // The checked-in manifest.json (every semantic reference) round-trips byte-identically
    // through the `Option<f64>` aggregates with the writer `refresh_manifest_semantic_references`
    // uses.
    let path = bundles_dir().join(MANIFEST_FILE);
    let on_disk = fs::read_to_string(&path).expect("manifest.json");
    let manifest = bundles::load_manifest(&path).expect("load manifest.json");
    assert!(
        manifest
            .workflows
            .iter()
            .flat_map(|w| &w.expected_outputs)
            .all(|o| o
                .semantic_reference
                .as_ref()
                .is_some_and(|r| r.numeric_sum.is_some() && r.numeric_abs_sum.is_some())),
        "every frozen reference carries finite sums"
    );
    assert_eq!(
        bundles::to_pretty_json(&manifest).expect("serialize manifest"),
        on_disk,
        "manifest.json must re-serialize byte-identically"
    );
}

/// P0 #13 (b): a CSV literal above `f64::MAX` (`1e400`) is a NUMERIC token
/// (counted, digested by its exact decimal), so it verifies against `10e399` (the same decimal)
/// and fails against `2e400` at zero tolerance.
#[test]
fn semantic_reference_counts_and_digests_literals_beyond_f64_max() {
    let table = |v: &str| format!("x,y\nrow1,{v}\nrow2,2.5\n").into_bytes();
    let reference = |v: &str| {
        bundles::semantic_reference(OutputDecoder::CsvTable, &table(v), 0.0, 0.0)
            .unwrap_or_else(|err| panic!("{v}: {err}"))
    };
    let big = reference("1e400");
    assert!(big.numeric_count >= 1, "{big:?}");
    assert!(big.data_numeric_count >= 1, "{big:?}");
    assert_eq!(big.numeric_count, 2, "1e400 and 2.5");
    assert_eq!(big.data_numeric_count, 2, "1e400 and 2.5");
    // The f64 aggregates cannot describe 1e400: `None`, the digests pin it.
    assert_eq!(
        (
            big.numeric_sum,
            big.numeric_abs_sum,
            big.numeric_min,
            big.numeric_max
        ),
        (None, None, None, None)
    );
    let text = reference("text");
    assert_ne!(
        big.schema_digest, text.schema_digest,
        "1e400 is a number cell, not text"
    );
    bundles::verify_semantic_reference(&big, &reference("10e399"), 0.0, 0.0)
        .expect("1e400 and 10e399 are the same decimal");
    bundles::verify_semantic_reference(&reference("10e399"), &big, 0.0, 0.0)
        .expect("1e400 and 10e399 are the same decimal (reversed)");
    for other in ["2e400", "1.0000000000000001e400", "-1e400", "1e308"] {
        let err =
            bundles::verify_semantic_reference(&big, &reference(other), 0.0, 0.0).expect_err(other);
        assert!(!err.contains("NaN"), "{other}: {err}");
    }
    let err = bundles::verify_semantic_reference(&big, &reference("2e400"), 0.0, 0.0)
        .expect_err("2e400 is not 1e400");
    assert!(err.contains("digest"), "{err}");
    // A JSON round trip keeps it verifiable.
    let back: SemanticReference =
        serde_json::from_str(&serde_json::to_string(&big).expect("serialize")).expect("parse");
    bundles::verify_semantic_reference(&back, &reference("10e399"), 0.0, 0.0)
        .expect("round-tripped reference");
}

/// `1.7976931348623158e308` and `-1.7976931348623158e308` exceed
/// `f64::MAX` (exactly `1.797693134862315708145274237317043567980705675258449965989...e308`)
/// although `parse::<f64>()` rounds them DOWN to the finite `±f64::MAX`. The range is decided on
/// the exact decimal, so every f64 aggregate is `None`, the reference verifies against itself
/// (also after a JSON round trip) and a differing value is still rejected by the digests.
#[test]
fn semantic_reference_literals_just_beyond_f64_max_are_out_of_range() {
    use rustata_stata_test::compare::ExactDecimal;
    let exact_max = ExactDecimal::from_f64(f64::MAX).expect("finite");
    let max_digits = exact_max.canonical();
    assert!(
        max_digits.starts_with("1.797693134862315708145274237317043567980705675258449965989"),
        "{max_digits}"
    );
    // Just above f64::MAX by its last exact digit (still rounds to f64::MAX).
    let just_above = max_digits.replacen("e308", "1e308", 1);
    let beyond = [
        "1.7976931348623158e308",
        "-1.7976931348623158e308",
        just_above.as_str(),
    ];
    for literal in beyond {
        assert_eq!(
            literal.parse::<f64>().map(f64::abs),
            Ok(f64::MAX),
            "{literal} rounds to f64::MAX"
        );
        assert!(
            ExactDecimal::parse(literal).unwrap().exceeds_f64_range(),
            "{literal} exceeds f64::MAX exactly"
        );
    }
    // Inside the range: the shortest spelling of f64::MAX (below it) and its exact value.
    for literal in [
        "1.7976931348623157e308",
        "-1.7976931348623157e308",
        &max_digits,
    ] {
        assert!(
            !ExactDecimal::parse(literal).unwrap().exceeds_f64_range(),
            "{literal}"
        );
    }

    let table = |v: &str| format!("x,y\nrow1,{v}\nrow2,2.5\n").into_bytes();
    for decoder in [OutputDecoder::CsvTable, OutputDecoder::TextTable] {
        let reference = |v: &str| {
            bundles::semantic_reference(decoder, &table(v), 0.0, 0.0)
                .unwrap_or_else(|err| panic!("{decoder:?} {v}: {err}"))
        };
        for literal in beyond {
            let r = reference(literal);
            assert_eq!(r.numeric_count, 2, "{decoder:?} {literal}");
            assert_eq!(r.data_numeric_count, 2, "{decoder:?} {literal}");
            assert_eq!(
                (
                    r.numeric_sum,
                    r.numeric_abs_sum,
                    r.numeric_min,
                    r.numeric_max
                ),
                (None, None, None, None),
                "{decoder:?} {literal}: beyond f64::MAX, no f64 aggregate describes it"
            );
            bundles::verify_semantic_reference(&r, &r, 0.0, 0.0)
                .unwrap_or_else(|err| panic!("{decoder:?} {literal}: self: {err}"));
            let json = serde_json::to_string(&r).expect("serialize");
            assert!(json.contains("\"numeric_max\":null"), "{json}");
            let back: SemanticReference = serde_json::from_str(&json).expect("round trip");
            assert_eq!(back, r, "{decoder:?} {literal}");
            bundles::verify_semantic_reference(&back, &r, 0.0, 0.0)
                .unwrap_or_else(|err| panic!("{decoder:?} {literal}: round trip: {err}"));
            // Every differing value is rejected (in range, the opposite sign, further out).
            let negated = literal
                .strip_prefix('-')
                .map_or_else(|| format!("-{literal}"), str::to_string);
            for other in [
                "1.7976931348623157e308",
                "-1.7976931348623157e308",
                "1.7976931348623159e308",
                "1e400",
                "2.5",
                negated.as_str(),
            ] {
                let err = bundles::verify_semantic_reference(&r, &reference(other), 0.0, 0.0)
                    .expect_err(&format!("{decoder:?}: {literal} vs {other}"));
                assert!(!err.contains("NaN"), "{err}");
                bundles::verify_semantic_reference(&reference(other), &r, 0.0, 0.0)
                    .expect_err(&format!("{decoder:?}: {other} vs {literal}"));
            }
        }
        // In range: the aggregates are present (f64::MAX itself is representable).
        let at_max = reference("1.7976931348623157e308");
        assert_eq!(at_max.numeric_max, Some(f64::MAX), "{decoder:?}");
        assert_eq!(at_max.numeric_min, Some(2.5), "{decoder:?}");
        assert_eq!(at_max.numeric_sum, Some(f64::MAX), "{decoder:?}");
        let exact = reference(&max_digits);
        assert_eq!(
            exact.numeric_max,
            Some(f64::MAX),
            "{decoder:?}: exactly f64::MAX"
        );
        let negative = reference("-1.7976931348623157e308");
        assert_eq!(negative.numeric_min, Some(-f64::MAX), "{decoder:?}");
    }
}

#[test]
fn locked_outputs_require_frozen_semantic_references() {
    let frozen = frozen();
    let manifest = manifest();
    for w in &manifest.workflows {
        for output in &w.expected_outputs {
            let reference = output.semantic_reference.as_ref().unwrap_or_else(|| {
                panic!(
                    "{}: {} has no frozen semantic reference",
                    w.workflow_id, output.relative_staging_path
                )
            });
            assert!(!reference.dims.is_empty() && is_sha256_hex(&reference.schema_digest));
            // A locked `.dta` output pins its dataset metadata: without the digest only the
            // exact data digest would match, and metadata drift would go unchecked.
            let decoder: OutputDecoder =
                serde_json::from_value(Value::String(reference.decoder.clone()))
                    .unwrap_or_else(|e| panic!("{}: decoder: {e}", w.workflow_id));
            if decoder == OutputDecoder::Dta {
                assert!(
                    reference
                        .dta_metadata_digest
                        .as_deref()
                        .is_some_and(is_sha256_hex),
                    "{}: {} has no frozen dta_metadata_digest",
                    w.workflow_id,
                    output.relative_staging_path
                );
            }
            if reference.decoder.ends_with("_table") {
                assert!(
                    reference.data_numeric_count >= MIN_TABLE_DATA_NUMBERS as u64,
                    "{}: {} is a degenerate table",
                    w.workflow_id,
                    output.relative_staging_path
                );
            }
        }
    }
    // (d) A locked output without a semantic reference is refused before any cache access.
    let mut stripped = manifest.workflows[0].clone();
    stripped.expected_outputs[0].semantic_reference = None;
    let missing_cache = CorpusCache::new(TempDir::new().expect("tempdir").path().join("absent"));
    let err = stage_locked_workflow(&frozen, &stripped, &missing_cache)
        .expect_err("missing semantic reference fails closed");
    assert!(err.to_string().contains("semantic reference"), "{err}");
}

#[test]
fn zip_extraction_rejects_missing_duplicate_and_corrupt_members() {
    let data: &[u8] = b"payload";
    let archive = zip_bytes(&[("a.csv", data)], &[]);
    let dest = TempDir::new().expect("tempdir");
    let err =
        extract_allowlisted_zip_members(&archive, &[member("b.csv", data, "b.csv")], dest.path())
            .expect_err("missing allowlisted member");
    assert!(err.to_string().contains("absent"), "{err}");

    let mut tampered = member("a.csv", data, "a.csv");
    tampered.sha256 = sha256_hex(b"different");
    let err = extract_allowlisted_zip_members(&archive, &[tampered], dest.path())
        .expect_err("hash mismatch");
    assert!(err.to_string().contains("SHA-256 mismatch"), "{err}");

    let mut wrong_len = member("a.csv", data, "a.csv");
    wrong_len.byte_length += 3;
    extract_allowlisted_zip_members(&archive, &[wrong_len], dest.path())
        .expect_err("byte length mismatch");

    let err = extract_allowlisted_zip_members(
        &archive,
        &[
            member("a.csv", data, "a.csv"),
            member("a.csv", data, "b.csv"),
        ],
        dest.path(),
    )
    .expect_err("duplicate allowlist entry");
    assert!(err.to_string().contains("twice"), "{err}");

    assert!(fs::read_dir(dest.path()).expect("dest").next().is_none());
}

// ---------------------------------------------------------------------------------------------
// Fail-closed cache checks (offline)
// ---------------------------------------------------------------------------------------------

#[test]
fn staging_fails_closed_without_a_cache() {
    let frozen = frozen();
    let manifest = manifest();
    let missing = TempDir::new()
        .expect("tempdir")
        .path()
        .join("no-cache-here");
    let cache = CorpusCache::new(&missing);
    for w in &manifest.workflows {
        let err = stage_workflow_case(&frozen, candidate(&frozen, &w.workflow_id), &cache)
            .expect_err("a missing cache must fail closed");
        assert!(err.to_string().contains("is missing"), "{err}");
    }
    let empty = TempDir::new().expect("tempdir");
    let err = stage_workflow_case(
        &frozen,
        candidate(&frozen, &manifest.workflows[0].workflow_id),
        &CorpusCache::new(empty.path()),
    )
    .expect_err("a cache without the pinned files must fail closed");
    assert!(err.to_string().contains("missing or unreadable"), "{err}");
}

#[test]
fn staging_fails_closed_on_a_corrupted_cache_file() {
    let frozen = frozen();
    let manifest = manifest();
    for w in &manifest.workflows {
        let c = candidate(&frozen, &w.workflow_id);
        let dir = TempDir::new().expect("tempdir");
        let cache = CorpusCache::new(dir.path());
        let first = cache_file_specs(&frozen, c).expect("specs").remove(0);
        let path = cache.path(&first.cache_rel_path).expect("cache path");
        fs::create_dir_all(path.parent().expect("parent")).expect("mkdir");
        let corrupt = vec![b'x'; usize::try_from(first.byte_length.unwrap_or(16)).expect("len")];
        fs::write(&path, &corrupt).expect("write corrupt file");
        let err = stage_workflow_case(&frozen, c, &cache).expect_err("corrupt cache file");
        assert!(
            err.to_string().contains("corrupt"),
            "{}: {err}",
            w.workflow_id
        );
        assert!(err.to_string().contains("SHA-256 mismatch"), "{err}");
    }
}

#[test]
fn predicted_blocked_candidates_are_never_staged() {
    let frozen = frozen();
    let cache = CorpusCache::default_location();
    for c in frozen.candidates.iter().filter(|c| !c.is_admissible()) {
        let err = stage_workflow_case(&frozen, c, &cache)
            .err()
            .unwrap_or_else(|| panic!("{} must not stage", c.workflow_id));
        let text = err.to_string();
        assert!(
            text.contains("not admissible") || text.contains("is missing"),
            "{}: {text}",
            c.workflow_id
        );
    }
}

// ---------------------------------------------------------------------------------------------
// Cache provisioner (network; ignored)
// ---------------------------------------------------------------------------------------------

/// Populate / verify the untracked corpus cache for every admissible frozen candidate (the
/// qualification queue, a superset of the 10 locked workflows). Idempotent: verified files are
/// never re-downloaded; missing ones are fetched serially with 2.5 s pacing.
#[test]
#[ignore = "network: provisions .rustata-corpus-cache/ from Harvard Dataverse + SSC"]
fn provision_bundle_cache() {
    let frozen = frozen();
    let cache = CorpusCache::default_location();
    let ids: Vec<String> = frozen
        .candidates
        .iter()
        .filter(|c| c.is_admissible())
        .map(|c| c.workflow_id.clone())
        .collect();
    let first = bundles::provision_bundle_cache(&frozen, &ids, &cache, |m| eprintln!("{m}"))
        .expect("provision cache");
    eprintln!("provision: {first:?}");
    let second = bundles::provision_bundle_cache(&frozen, &ids, &cache, |m| eprintln!("{m}"))
        .expect("re-verify cache");
    assert_eq!(
        second.downloaded, 0,
        "a provisioned cache is never re-downloaded"
    );
    assert_eq!(second.zip_members_extracted, 0);
    assert_eq!(second.verified, first.verified + first.downloaded);
    for c in frozen.candidates.iter().filter(|c| c.is_admissible()) {
        for spec in cache_file_specs(&frozen, c).expect("specs") {
            cache.read_verified(&spec).expect("verified cache file");
        }
        let staged =
            stage_workflow_case(&frozen, c, &cache).expect("stages from the verified cache");
        let estimates = bundles::resolve_estimate_sources(c, &staged)
            .expect("every named estimate resolves to a staged script line");
        assert_eq!(estimates.len(), c.expected_estimates.len());
    }
}

// ---------------------------------------------------------------------------------------------
// Live stata-se (bwrap) suites
// ---------------------------------------------------------------------------------------------

/// Re-run the 10 locked workflows in bwrap-confined stata-se (private HOME, masked host `~/ado`,
/// network + PID namespaces) and verify: a clean EOF; every freshly produced output against its
/// FROZEN semantic reference (shape, schema digest, value counts, aggregates within the output's
/// tolerance, exact-or-quantized digest); the recorded terminal estimation; and the run against
/// itself under the locked presence contract (required vs. absent `e()` observables). Never
/// downloads: a missing or corrupt cache fails closed.
#[test]
fn live_manifest_workflows_reproduce_in_stata_se() {
    if !live_bundles_enabled() {
        eprintln!(
            "skipping: set RUSTATA_STATA_MODE=live RUSTATA_BUNDLES=1 to run the locked replication workflows"
        );
        return;
    }
    let frozen = frozen();
    let manifest = manifest();
    let cache = CorpusCache::default_location();
    cache
        .require_present()
        .expect("live replication-bundle runs require a provisioned cache (fail closed)");
    let engine = LocalStataEngine::from_env().expect("live mode requires stata-se");
    let mut failures = Vec::new();
    let mut reproduced = 0usize;
    for w in &manifest.workflows {
        let staged = stage_locked_workflow(&frozen, w, &cache)
            .unwrap_or_else(|e| panic!("{}: fail closed: {e}", w.workflow_id));
        let c = candidate(&frozen, &w.workflow_id);
        let started = std::time::Instant::now();
        let run = match engine.execute_run(&staged.case) {
            Ok(run) => run,
            Err(err) => {
                failures.push(format!("{}: stata-se failed: {err}", w.workflow_id));
                continue;
            }
        };
        eprintln!(
            "{} ({}): {:.1}s",
            w.workflow_id,
            w.slot,
            started.elapsed().as_secs_f64()
        );
        let evidence = run
            .confinement
            .as_ref()
            .unwrap_or_else(|| panic!("{}: confinement evidence", w.workflow_id));
        assert_eq!(evidence.sandbox, "bwrap", "{}", w.workflow_id);
        assert!(
            evidence.network_isolated && evidence.pid_isolated,
            "{}: {evidence:?}",
            w.workflow_id
        );
        assert!(
            evidence
                .private_home
                .as_ref()
                .is_some_and(|home| home.starts_with(&evidence.stage_dir)),
            "{}: {evidence:?}",
            w.workflow_id
        );
        let verification = verify_workflow_observables(c, &staged.case, &run);
        if !verification.is_ok() {
            failures.push(format!("{}: {:?}", w.workflow_id, verification.failures()));
            continue;
        }
        let mut workflow_ok = true;
        for locked in &w.expected_outputs {
            let path = &locked.relative_staging_path;
            let reference = locked
                .semantic_reference
                .as_ref()
                .expect("stage_locked_workflow requires semantic references");
            let Some(check) = verification
                .outputs
                .iter()
                .find(|o| &o.relative_staging_path == path)
            else {
                failures.push(format!("{}: {path} not produced", w.workflow_id));
                workflow_ok = false;
                continue;
            };
            assert_eq!(
                check.multiset.is_some(),
                locked.row_order_invariant,
                "{}: {path}: a row-order-invariant output carries its multiset digests",
                w.workflow_id
            );
            let (abs, rel) = staged.case.output_tolerance(path);
            if let Err(reason) =
                bundles::verify_semantic_reference(reference, &check.semantic, abs, rel)
            {
                failures.push(format!(
                    "{}: {path} drifts from its frozen semantic reference: {reason}",
                    w.workflow_id
                ));
                workflow_ok = false;
            }
        }
        let recorded = w.stata_se_qualification.terminal_estimation.as_ref();
        let observed = verification.terminal_estimation.as_ref();
        if recorded.map(|t| (&t.cmd, &t.depvar, t.n, t.b_columns))
            != observed.map(|t| (&t.cmd, &t.depvar, t.n, t.b_columns))
        {
            failures.push(format!(
                "{}: terminal estimation {observed:?} != recorded {recorded:?}",
                w.workflow_id
            ));
            workflow_ok = false;
        }
        // Presence contract: a workflow without `e(b)` / a terminal estimation declares those
        // observables absent, so the reference run is self-consistent under compare_runs.
        if let Err(report) = compare_runs(&staged.case, &run, &run) {
            failures.push(format!(
                "{}: self-parity under the locked presence contract failed: {report}",
                w.workflow_id
            ));
            workflow_ok = false;
        }
        if workflow_ok {
            reproduced += 1;
        }
    }
    assert!(
        failures.is_empty(),
        "locked workflows failed:\n{}",
        failures.join("\n")
    );
    assert_eq!(reproduced, manifest.workflows.len());
    eprintln!(
        "{reproduced}/{} locked workflows reproduced against frozen semantic references",
        manifest.workflows.len()
    );
}

fn observed_scalar(run: &CapturedRun, name: &str) -> ScalarValue {
    let checkpoint = run.checkpoints.last().expect("one observation checkpoint");
    checkpoint
        .scalars
        .get(&scalar_key::scalar(name))
        .cloned()
        .unwrap_or_else(|| panic!("scalar {name} was not captured"))
}

fn observed_float(run: &CapturedRun, name: &str) -> f64 {
    match observed_scalar(run, name) {
        ScalarValue::Float(v) => v,
        other => panic!("scalar {name} is {other:?}, not a number"),
    }
}

/// Evidence for the W3-4 amendment: OADRDM ships no `cgmreg`, so stata-se's pinned
/// `cgmwildboot_2` passes its line-55 `capture which unique`, fails the line-122
/// `capture cgmreg` (the last `capture` it runs: `_rc` is 199, or the stub's 198), and leaves
/// through the line-128 `exit` (rc 0: the do-file reaches EOF): the line-239 `qui unique`
/// never runs (the `unique` program is never loaded), `e()` keeps the preceding `reg`, and its
/// `e(sample)` survives the package's own preserve/restore. The do-file's outer `restore`
/// (2_table_1.do wraps every `reg` + `cgmwildboot_2` pair in `preserve` ... `restore`) then
/// zeroes `e(sample)` while `e(N)` / `e(b)` stay. A recording `cgmreg` stub proves line 122 is
/// reached exactly once. Rustata reproduces every engine-neutral observable, and its execution
/// trace loads `cgmwildboot_2` from the staged deposit path but never `unique`.
#[test]
fn live_w3_4_cgmwildboot_2_exits_at_line_128_without_running_unique() {
    if !live_bundles_enabled() {
        eprintln!("skipping: set RUSTATA_STATA_MODE=live RUSTATA_BUNDLES=1");
        return;
    }
    let frozen = frozen();
    let manifest = manifest();
    let w = manifest
        .workflows
        .iter()
        .find(|w| w.slot == "W3-4")
        .expect("W3-4");
    let staged = stage_locked_workflow(&frozen, w, &CorpusCache::default_location())
        .unwrap_or_else(|e| panic!("W3-4: fail closed: {e}"));
    let mut script = String::new();
    for dir in w.adopath_prepend.iter().rev() {
        script.push_str(&format!("adopath ++ \"`c(pwd)'/{dir}\"\n"));
    }
    script.push_str(
        r#"clear
set obs 60
gen id = _n
gen school_no = ceil(_n/5)
gen byte treatment = mod(school_no, 2)
gen double y = 1 + 0.5*treatment + mod(_n*13, 7)/3 + mod(school_no*5, 3)
capture cgmreg y treatment, cluster(school_no)
scalar rc_cgmreg_absent = _rc
preserve
reg y treatment, cluster(school_no)
matrix b_reg = e(b)
matrix V_reg = e(V)
cgmwildboot_2 y treatment, cluster(school_no) bootcluster(school_no) null(0) reps(9) seed(1)
scalar rc_wb_last_capture = _rc
scalar ecmd_wb = "`e(cmd)'"
scalar eN_wb = e(N)
matrix b_wb = e(b)
matrix V_wb = e(V)
qui count if e(sample)
scalar nsample_wb = r(N)
capture program list unique
scalar rc_unique_loaded = _rc
restore
qui count if e(sample)
scalar nsample_restore = r(N)
scalar eN_restore = e(N)
scalar ecmd_restore = "`e(cmd)'"
matrix b_restore = e(b)
global cgmreg_calls 0
program define cgmreg
    global cgmreg_calls = $cgmreg_calls + 1
    exit 198
end
preserve
reg y treatment if id > 5, cluster(school_no)
cgmwildboot_2 y treatment if id > 5, cluster(school_no) bootcluster(school_no) null(0) reps(9) seed(1)
scalar rc_wb_stub_last_capture = _rc
scalar cgmreg_calls = $cgmreg_calls
scalar ecmd_wb_stub = "`e(cmd)'"
qui count if e(sample)
scalar nsample_wb_stub = r(N)
capture program list unique
scalar rc_unique_loaded_stub = _rc
restore
qui count if e(sample)
scalar nsample_restore_stub = r(N)
scalar eN_restore_stub = e(N)
* @OBSERVE
"#,
    );
    let shared = [
        "rc_cgmreg_absent",
        "rc_wb_last_capture",
        "ecmd_wb",
        "eN_wb",
        "nsample_wb",
        "nsample_restore",
        "eN_restore",
        "ecmd_restore",
        "rc_wb_stub_last_capture",
        "cgmreg_calls",
        "ecmd_wb_stub",
        "nsample_wb_stub",
        "nsample_restore_stub",
        "eN_restore_stub",
    ];
    let mut case = DiffCase::workflow("bundle_w3_4_cgmwildboot_2_exit_128", script)
        .corpus_workflow(true)
        .timeout_secs(w.timeout_secs)
        .require_scalars(
            shared
                .iter()
                .chain(&["rc_unique_loaded", "rc_unique_loaded_stub"])
                .map(|n| scalar_key::scalar(n))
                .collect::<Vec<_>>(),
        )
        .require_matrices(
            ["b_reg", "V_reg", "b_wb", "V_wb", "b_restore"]
                .iter()
                .map(|n| (*n).to_string())
                .collect::<Vec<_>>(),
        );
    // Only the two pinned ados are staged, unmodified and under their manifest pin policies.
    for path in [
        "replication_package/ado/cgmwildboot_2.ado",
        "ado/ssc/unique.ado",
    ] {
        let bytes = staged
            .case
            .input_files
            .get(path)
            .unwrap_or_else(|| panic!("{path} is a staged W3-4 input"))
            .clone();
        let pin = staged
            .case
            .pinned_sources
            .get(path)
            .unwrap_or_else(|| panic!("{path} is pinned"))
            .clone();
        assert_eq!(sha256_hex(&bytes), pin.sha256, "{path}");
        case.input_files.insert(path.to_string(), bytes);
        case.pinned_sources.insert(path.to_string(), pin);
    }
    case.validate().expect("the probe case is clean-room valid");

    let stata = LocalStataEngine::from_env().expect("live mode requires stata-se");
    let reference = stata.execute_run(&case).expect("stata-se run");
    assert!(
        reference.eof_completed && reference.eof_rc == 0,
        "stata-se: cgmwildboot_2 returns rc 0 and the do-file reaches EOF"
    );
    let n_stub = 55.0;
    for (name, want) in [
        ("rc_cgmreg_absent", 199.0),
        ("rc_wb_last_capture", 199.0),
        ("eN_wb", 60.0),
        ("nsample_wb", 60.0),
        ("rc_unique_loaded", 111.0),
        ("nsample_restore", 0.0),
        ("eN_restore", 60.0),
        ("rc_wb_stub_last_capture", 198.0),
        ("cgmreg_calls", 1.0),
        ("nsample_wb_stub", n_stub),
        ("rc_unique_loaded_stub", 111.0),
        ("nsample_restore_stub", 0.0),
        ("eN_restore_stub", n_stub),
    ] {
        assert_eq!(observed_float(&reference, name), want, "stata-se {name}");
    }
    for name in ["ecmd_wb", "ecmd_restore", "ecmd_wb_stub"] {
        assert_eq!(
            observed_scalar(&reference, name),
            ScalarValue::String("regress".to_string()),
            "stata-se {name}"
        );
    }
    let matrices = &reference.checkpoints.last().expect("checkpoint").matrices;
    for (left, right) in [("b_reg", "b_wb"), ("V_reg", "V_wb"), ("b_reg", "b_restore")] {
        assert_eq!(
            matrices[left], matrices[right],
            "stata-se e() is untouched: {left} == {right}"
        );
    }

    let rustata = RustataEngine::new()
        .execute_run(&case)
        .expect("rustata run");
    assert!(rustata.eof_completed && rustata.eof_rc == 0, "rustata EOF");
    for name in shared {
        assert_eq!(
            observed_scalar(&rustata, name),
            observed_scalar(&reference, name),
            "rustata {name} matches stata-se"
        );
    }
    let rustata_matrices = &rustata.checkpoints.last().expect("checkpoint").matrices;
    for name in ["b_reg", "b_wb", "b_restore"] {
        let (r, c) = (&matrices[name], &rustata_matrices[name]);
        assert_eq!(
            (r.rows, r.cols, &r.row_stripes, &r.col_stripes),
            (c.rows, c.cols, &c.row_stripes, &c.col_stripes),
            "{name}"
        );
        for (a, b) in r.values.iter().zip(&c.values) {
            let (NumericCell::Finite(a), NumericCell::Finite(b)) = (a, b) else {
                panic!("{name}: {a} vs {b}");
            };
            assert!(
                (a - b).abs() <= 1e-9 * a.abs().max(1.0),
                "{name}: {a} vs {b}"
            );
        }
    }
    let wb = staged
        .case
        .pinned_sources
        .get("replication_package/ado/cgmwildboot_2.ado")
        .expect("pin");
    let disk = |name: &str| {
        rustata
            .execution_trace
            .iter()
            .filter(|e| e.kind == TraceKind::DiskAdo && e.name == name)
            .collect::<Vec<_>>()
    };
    let loaded = disk("cgmwildboot_2");
    assert!(!loaded.is_empty(), "rustata loads cgmwildboot_2 from disk");
    assert!(loaded.iter().all(|e| e.source_sha256 == wb.sha256
        && e.source_path.as_deref().is_some_and(|p| {
            p.ends_with(Path::new("replication_package/ado/cgmwildboot_2.ado"))
        })));
    assert!(
        disk("unique").is_empty(),
        "rustata never loads unique: {:#?}",
        rustata.execution_trace
    );
}

/// The staged workflow `case` with stata-se's sort-tie stream reseeded: W3-4's harness-generated
/// Option 2 wrapper replaces its `set sortseed 2000` prelude line (the only one the workflow
/// runs); a workflow without one (W3-3) gets `set sortseed <seed>` right after the harness
/// stage-root line.
fn with_sortseed(case: &DiffCase, w: &LockedWorkflow, seed: u32) -> DiffCase {
    let mut case = case.clone();
    case.case_id = format!("{}_sortseed_{seed}", case.case_id);
    if let Some(wrapper) = &w.option2_wrapper {
        let path = &wrapper.wrapper_relative_staging_path;
        assert!(
            !case.pinned_sources.contains_key(path),
            "the Option 2 wrapper is harness-generated, not a pinned deposit file"
        );
        let text = String::from_utf8(
            case.input_files
                .get(path)
                .unwrap_or_else(|| panic!("{path} is staged"))
                .clone(),
        )
        .expect("UTF-8 wrapper");
        assert_eq!(text.matches("set sortseed 2000").count(), 1, "{path}");
        let text = text.replacen("set sortseed 2000", &format!("set sortseed {seed}"), 1);
        case.input_files.insert(path.clone(), text.into_bytes());
    } else {
        assert!(!case.do_script.contains("sortseed"));
        let root = bundles::harness_stage_root_line();
        assert_eq!(case.do_script.matches(&root).count(), 1);
        case.do_script = case
            .do_script
            .replacen(&root, &format!("{root}\nset sortseed {seed}"), 1);
    }
    case.validate()
        .expect("the reseeded case is clean-room valid");
    case
}

/// The four row-order-invariant outputs are written after unstable sorts (W3-3
/// `STARdata.do` `bys schid: egen` / `bysort Z: gen`, then `outsheet`; W3-4 `1_cleaning.do`
/// `bys treatment: sum(...)`, then `save`), so their row order is stata-se's sort-tie stream,
/// not an observable of the replication code. Reseeding it (`set sortseed 1002` vs `1001`)
/// changes the exact row order of every flagged output -- the row-ordered comparator and the
/// ordered semantic digests both reject the pair -- while the 1-to-1 row multiset, the multiset
/// digests and the order-invariant aggregates stay identical.
#[test]
fn live_sortseed_reorders_flagged_outputs_without_changing_their_row_multiset() {
    if !live_bundles_enabled() {
        eprintln!("skipping: set RUSTATA_STATA_MODE=live RUSTATA_BUNDLES=1");
        return;
    }
    let frozen = frozen();
    let manifest = manifest();
    let cache = CorpusCache::default_location();
    let engine = LocalStataEngine::from_env().expect("live mode requires stata-se");
    let mut reordered = Vec::new();
    for slot in ["W3-3", "W3-4"] {
        let w = manifest
            .workflows
            .iter()
            .find(|w| w.slot == slot)
            .unwrap_or_else(|| panic!("{slot}"));
        let staged = stage_locked_workflow(&frozen, w, &cache)
            .unwrap_or_else(|e| panic!("{slot}: fail closed: {e}"));
        let flagged: Vec<&str> = w
            .expected_outputs
            .iter()
            .filter(|o| o.row_order_invariant)
            .map(|o| o.relative_staging_path.as_str())
            .collect();
        assert_eq!(flagged.len(), 2, "{slot}");
        let outputs = |seed: u32| -> BTreeMap<String, Vec<u8>> {
            let case = with_sortseed(&staged.case, w, seed);
            let run = engine
                .execute_run(&case)
                .unwrap_or_else(|e| panic!("{slot} sortseed {seed}: stata-se failed: {e}"));
            assert!(
                run.eof_completed && run.eof_rc == 0,
                "{slot} sortseed {seed}: {:?}",
                run.eof_diagnostic
            );
            let checkpoint = run.checkpoints.first().expect("workflow checkpoint");
            flagged
                .iter()
                .map(|path| {
                    let bytes = checkpoint
                        .output_files
                        .get(*path)
                        .unwrap_or_else(|| panic!("{slot} sortseed {seed}: {path} not written"));
                    ((*path).to_string(), bytes.clone())
                })
                .collect()
        };
        let (first, second) = (outputs(1001), outputs(1002));
        let mut ordered_case = staged.case.clone();
        ordered_case.row_order_invariant_outputs.clear();
        for path in &flagged {
            let (a, b) = (&first[*path], &second[*path]);
            let decoder = staged.case.output_decoder(path);
            let (abs, rel) = staged.case.output_tolerance(path);
            assert!(staged.case.output_row_order_invariant(path));

            // The exact row order differs ...
            assert_ne!(a, b, "{slot} {path}: sortseed 1002 rewrites the bytes");
            let mut ordered = Vec::new();
            match decoder {
                OutputDecoder::Dta => compare_dta_bytes(&ordered_case, path, a, b, &mut ordered),
                OutputDecoder::CsvTable => {
                    compare_csv_bytes(&ordered_case, path, a, b, &mut ordered)
                }
                other => panic!("{slot} {path}: {other:?} is not a row decoder"),
            }
            .unwrap_or_else(|e| panic!("{slot} {path}: decode: {e}"));
            assert!(
                !ordered.is_empty(),
                "{slot} {path}: the row-ordered comparator sees the reseeded tie order"
            );
            let (sa, sb) = (
                bundles::semantic_reference(decoder, a, abs, rel).expect("semantic 1001"),
                bundles::semantic_reference(decoder, b, abs, rel).expect("semantic 1002"),
            );
            assert!(
                bundles::verify_semantic_reference(&sa, &sb, abs, rel).is_err(),
                "{slot} {path}: the ordered digests pin the tie order"
            );

            // ... while the row multiset is identical.
            let mut multiset = Vec::new();
            match decoder {
                OutputDecoder::Dta => {
                    compare_dta_row_multiset_bytes(&staged.case, path, a, b, &mut multiset)
                }
                _ => compare_csv_row_multiset_bytes(&staged.case, path, a, b, &mut multiset),
            }
            .unwrap_or_else(|e| panic!("{slot} {path}: decode: {e}"));
            assert!(
                multiset.is_empty(),
                "{slot} {path}: the reseeded output is the same row multiset: {multiset:?}"
            );
            let (da, db) = (
                bundles::multiset_digests(decoder, a, abs, rel).expect("digests 1001"),
                bundles::multiset_digests(decoder, b, abs, rel).expect("digests 1002"),
            );
            assert_eq!(da, db, "{slot} {path}: multiset digests");
            bundles::verify_semantic_reference_order_invariant(&sa, &sb, abs, rel)
                .unwrap_or_else(|e| panic!("{slot} {path}: order-invariant aggregates: {e}"));
            reordered.push(format!(
                "{slot} {path}: {} row-ordered mismatches, multiset identical ({} rows)",
                ordered.len(),
                da.rows
            ));
        }
    }
    assert_eq!(reordered.len(), 4);
    eprintln!("{}", reordered.join("\n"));
}

/// Re-run the frozen stata-se qualification and rewrite `manifest.json` + `denominator_log.json`.
/// A shortfall preserves the denominator log and fails with the exact stata-se diagnostics.
#[test]
#[ignore = "live stata-se qualification: rewrites manifest.json and denominator_log.json"]
fn qualify_workflow_denominator() {
    assert!(
        live_bundles_enabled(),
        "qualification requires RUSTATA_STATA_MODE=live RUSTATA_BUNDLES=1"
    );
    let frozen = frozen();
    verify_frozen_commit(&workspace_root()).expect("freeze pins hold before qualification");
    let cache = CorpusCache::default_location();
    let engine = LocalStataEngine::from_env().expect("stata-se");
    let reference = reference_engine_info(&engine);
    let outcome = bundles::qualify_frozen_candidates(&frozen, &engine, &reference, &cache, |m| {
        eprintln!("{m}");
    })
    .expect("qualification runs");
    let log_path = bundles_dir().join(DENOMINATOR_LOG_FILE);
    fs::write(
        &log_path,
        bundles::to_pretty_json(&outcome.log).expect("serialize log"),
    )
    .expect("write denominator_log.json");
    if let Some(shortfall) = &outcome.shortfall {
        let diagnostics: Vec<String> = outcome
            .log
            .entries
            .iter()
            .filter(|e| e.executed && !e.selected)
            .map(|e| {
                format!(
                    "#{} {} -> {}: {:?}",
                    e.order,
                    e.workflow_id,
                    e.outcome,
                    e.stata_se.as_ref().and_then(|r| r.diagnostic.clone())
                )
            })
            .collect();
        panic!(
            "{shortfall}; denominator_log.json preserved at {}\n{}",
            log_path.display(),
            diagnostics.join("\n")
        );
    }
    let manifest = outcome.manifest.expect("manifest when the quota is met");
    fs::write(
        bundles_dir().join(MANIFEST_FILE),
        bundles::to_pretty_json(&manifest).expect("serialize manifest"),
    )
    .expect("write manifest.json");
}

/// Re-run the 10 locked workflows in bwrap stata-se and rewrite ONLY the `semantic_reference` of
/// every locked output in `manifest.json` (ordered typed schema digest; quantized digest at the
/// output's declared tolerance, recorded in the reference). Every other manifest field is kept;
/// nothing is written unless every workflow verifies cleanly.
#[test]
#[ignore = "live stata-se: rewrites the semantic references in manifest.json"]
fn refresh_manifest_semantic_references() {
    assert!(
        live_bundles_enabled(),
        "refresh requires RUSTATA_STATA_MODE=live RUSTATA_BUNDLES=1"
    );
    let path = bundles_dir().join(MANIFEST_FILE);
    let mut raw: Value =
        serde_json::from_str(&fs::read_to_string(&path).expect("read manifest")).expect("JSON");
    // A pre-refresh reference lacks the recorded quantization tolerance: mark it exact-only so
    // the typed manifest loads (every reference is recomputed below).
    for workflow in raw["workflows"].as_array_mut().expect("workflows") {
        for output in workflow["expected_outputs"]
            .as_array_mut()
            .expect("outputs")
        {
            if let Some(sem) = output
                .get_mut("semantic_reference")
                .and_then(Value::as_object_mut)
            {
                sem.entry("quantization_abs_tol")
                    .or_insert(Value::from(0.0));
                sem.entry("quantization_rel_tol")
                    .or_insert(Value::from(0.0));
            }
        }
    }
    let mut manifest: BundleManifest = serde_json::from_value(raw).expect("typed manifest");
    let frozen = frozen();
    let cache = CorpusCache::default_location();
    cache.require_present().expect("provisioned cache");
    let engine = LocalStataEngine::from_env().expect("stata-se");
    let mut refreshed = 0usize;
    for w in &mut manifest.workflows {
        let staged = stage_locked_workflow(&frozen, w, &cache)
            .unwrap_or_else(|e| panic!("{}: fail closed: {e}", w.workflow_id));
        let c = candidate(&frozen, &w.workflow_id);
        let started = std::time::Instant::now();
        let run = engine
            .execute_run(&staged.case)
            .unwrap_or_else(|e| panic!("{}: stata-se failed: {e}", w.workflow_id));
        let verification = verify_workflow_observables(c, &staged.case, &run);
        assert!(
            verification.is_ok(),
            "{}: {:?}",
            w.workflow_id,
            verification.failures()
        );
        for output in &mut w.expected_outputs {
            let check = verification
                .outputs
                .iter()
                .find(|o| o.relative_staging_path == output.relative_staging_path)
                .unwrap_or_else(|| {
                    panic!(
                        "{}: {} not produced",
                        w.workflow_id, output.relative_staging_path
                    )
                });
            let (abs, rel) = staged.case.output_tolerance(&output.relative_staging_path);
            assert_eq!(
                (
                    check.semantic.quantization_abs_tol,
                    check.semantic.quantization_rel_tol
                ),
                (abs, rel)
            );
            output.semantic_reference = Some(check.semantic.clone());
            refreshed += 1;
        }
        eprintln!(
            "{} ({}): {:.1}s, {} output(s) refreshed",
            w.workflow_id,
            w.slot,
            started.elapsed().as_secs_f64(),
            w.expected_outputs.len()
        );
    }
    fs::write(
        &path,
        bundles::to_pretty_json(&manifest).expect("serialize manifest"),
    )
    .expect("write manifest.json");
    eprintln!("{refreshed} locked output semantic references refreshed");
}

/// Debug aid: stage + run one frozen candidate named by
/// `RUSTATA_BUNDLE_WORKFLOW` in bwrap stata-se and print its verification (writes nothing).
#[test]
#[ignore = "live debug aid: RUSTATA_BUNDLE_WORKFLOW=<workflow_id>"]
fn run_single_frozen_candidate() {
    assert!(
        live_bundles_enabled(),
        "requires RUSTATA_STATA_MODE=live RUSTATA_BUNDLES=1"
    );
    let id = std::env::var("RUSTATA_BUNDLE_WORKFLOW").expect("RUSTATA_BUNDLE_WORKFLOW");
    let frozen = frozen();
    let c = candidate(&frozen, &id);
    let staged = stage_workflow_case(&frozen, c, &CorpusCache::default_location())
        .expect("stage from the verified cache");
    eprintln!("{}", staged.harness_do_script);
    let engine = LocalStataEngine::from_env().expect("stata-se");
    let started = std::time::Instant::now();
    let run = engine.execute_run(&staged.case);
    eprintln!("runtime {:.1}s", started.elapsed().as_secs_f64());
    let run = run.expect("stata-se run");
    let verification = verify_workflow_observables(c, &staged.case, &run);
    eprintln!("{verification:#?}");
    assert!(verification.is_ok(), "{:?}", verification.failures());
}
