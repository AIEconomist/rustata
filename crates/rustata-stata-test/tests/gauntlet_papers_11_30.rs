//! Papers 11–30 fixed-denominator fast 1-pass compatibility gauntlet.
//!
//! The offline tests always run under `cargo test --workspace`: they pin the frozen 20 + 3
//! denominator and the 5 canaries, prove a reserve can never mask a blocked original slot, keep
//! the three license / access fields separate, round-trip every schema, and exercise the
//! fail-closed checks (roster, patches, report accounting, reference cache, ivcrc digest).
//!
//! The live run is opt-in (`RUSTATA_STATA_MODE=live RUSTATA_GAUNTLET_W2=1`, after
//! `cargo build --release --locked -p rustata-cli`): every slot is provisioned into the untracked
//! gauntlet cache, run once in stata-se (reference, cached fail-closed outside git) and once in
//! the release `rustata-cli`, both strictly single-threaded, and the report is written to
//! `target/gauntlet-papers-11-30.{json,md}`. `RUSTATA_GAUNTLET_FILTER` selects a subset
//! (reported `filtered: true`, never a full-denominator result).

use std::collections::BTreeMap;
use std::path::PathBuf;

use rustata_stata_test::gauntlet_w2::{
    CHECKPOINT_REPEATED, CachedReference, CheckpointResults, DONE_FILE, ENV_GAUNTLET,
    ENV_GAUNTLET_FILTER, EngineCapture, GRAPH_EXPORT_DIR, GauntletBinaries, GauntletCheck,
    GauntletRefCache, GauntletReport, GauntletRoster, GauntletRun, GauntletSlot,
    IVCRC_FIXTURE_SHA256, LinePatch, OBS_BEGIN, OBS_END, ORIGINAL_IDS, ObservationCheckpoint,
    OutputKind, PatchAction, PatchKind, PinnedPayloads, REF_CAPTURE_SCHEMA_VERSION, REPORT_SCHEMA,
    REPORT_SCHEMA_VERSION, RESERVE_IDS, ROSTER_JSON, RefCacheEvidence, RequiredCheck,
    RequiredCheckKind, STAGE_ROOT_GLOBAL, Scoreboard, SlotReport, SlotRole, SlotStatus,
    apply_file_edits, apply_patches, checkpoint_block, checkpoint_file, classify_output,
    compare_output, digest_only_marker, dta_observation_count, evaluate_slot, frozen_dir,
    gauntlet_cache_root, graph_export_path, harness_script, lines_sha256, numeric_observables,
    parse_digest_only, parse_filter, parse_observation, render_markdown, run_gauntlet, stage_slot,
    uncacheable_reason, validate_figure, verify_ivcrc_fixture, write_report,
};
use rustata_stata_test::report::bench::{
    ReleaseBinaryEvidence, release_binary_evidence, release_binary_path,
};
use rustata_stata_test::report::ref_cache::StataSeIdentity;
use rustata_stata_test::report::{
    ENGINE_THREADS_PER_CAPTURE, GitEvidence, ReplicationSettings, git_evidence, report_target_dir,
};
use rustata_stata_test::{LocalStataEngine, sha256_hex};

fn roster() -> GauntletRoster {
    GauntletRoster::tracked().expect("the tracked gauntlet roster is valid")
}

// ---------------------------------------------------------------------------------------------
// Fixed denominator
// ---------------------------------------------------------------------------------------------

#[test]
fn roster_pins_twenty_originals_three_reserves_and_five_canaries() {
    let roster = roster();
    assert_eq!(roster.frozen_roster_version, 6);
    assert_eq!(roster.denominator_policy.parity_threads, 1);
    assert_eq!(roster.denominator_policy.fixed_original_count, 20);
    assert_eq!(roster.denominator_policy.reserve_count, 3);
    assert_eq!(roster.denominator_policy.canary_count, 5);
}

#[test]
fn every_slot_runs_or_records_an_exact_blocker() {
    for slot in &roster().slots {
        assert!(
            !slot.runs.is_empty(),
            "{}: every slot executes for evidence, blocked or not",
            slot.id
        );
        for entry in &slot.frozen_entrypoints {
            assert!(
                slot.runs.iter().any(|r| &r.frozen_entrypoint == entry),
                "{}: frozen entrypoint {entry:?} is never run",
                slot.id
            );
        }
    }
}

#[test]
fn license_and_access_fields_stay_separate() {
    let roster = roster();
    for slot in &roster.slots {
        let row = SlotReport::new(slot);
        assert_eq!(row.bundle_license, slot.bundle_license);
        assert_eq!(row.dependency_license, slot.dependency_license);
        assert_eq!(row.data_access, slot.data_access);
    }
    let s28 = roster.slot("#28").unwrap();
    assert!(
        s28.bundle_license.contains("NC"),
        "#28 keeps its CC-BY-NC bundle license verbatim: {}",
        s28.bundle_license
    );
}

#[test]
fn roster_encodes_the_frozen_v6_roster_verbatim_when_available() {
    let Some(dir) = frozen_dir() else {
        eprintln!("frozen anchors not present on this host; digest-pinned fields still checked");
        return;
    };
    let bytes = std::fs::read(dir.join("roster.json")).unwrap();
    let roster = roster();
    assert_eq!(
        sha256_hex(&bytes),
        roster.frozen_roster_sha256,
        "frozen roster.json v6 drifted"
    );
    let blueprint = std::fs::read(dir.join("blueprint.md")).unwrap();
    assert_eq!(sha256_hex(&blueprint), roster.frozen_blueprint_sha256);
    let frozen: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
    let pool: Vec<&serde_json::Value> = frozen["slots"]
        .as_array()
        .unwrap()
        .iter()
        .chain(frozen["reserves"].as_array().unwrap())
        .collect();
    assert_eq!(pool.len(), 23);
    for entry in pool {
        // Originals carry an integer `slot`; reserves carry a string `id` (`R1`..`R3`).
        let id = entry["id"]
            .as_str()
            .map_or_else(|| format!("#{}", entry["slot"]), ToString::to_string);
        let slot = roster.slot(&id).unwrap_or_else(|| panic!("{id} missing"));
        let strings = |v: &serde_json::Value| -> Vec<String> {
            v.as_array()
                .map(|a| a.iter().map(|x| x.as_str().unwrap().to_string()).collect())
                .unwrap_or_default()
        };
        assert_eq!(
            slot.frozen_entrypoints,
            strings(&entry["entrypoints"]),
            "{id} entrypoints"
        );
        assert_eq!(
            slot.frozen_exclusions,
            strings(&entry["exclusions"]),
            "{id} exclusions"
        );
        assert_eq!(
            slot.bundle_license,
            entry["bundle_license"].as_str().unwrap(),
            "{id}"
        );
        assert_eq!(
            slot.dependency_license,
            entry["dependency_license"].as_str().unwrap(),
            "{id}"
        );
        assert_eq!(
            slot.data_access,
            entry["data_access"].as_str().unwrap(),
            "{id}"
        );
        assert_eq!(
            slot.pinned_version,
            entry["pinned_version"].as_str().unwrap(),
            "{id}"
        );
        assert_eq!(
            slot.canary,
            entry["canary"].as_bool().unwrap_or(false),
            "{id} canary"
        );
    }
}

// ---------------------------------------------------------------------------------------------
// Reserves never mask originals; accounting fails closed
// ---------------------------------------------------------------------------------------------

fn passing_row(slot: &GauntletSlot) -> SlotReport {
    let mut row = SlotReport::new(slot);
    row.blocker = None;
    row.checks = vec![
        GauntletCheck {
            kind: "entrypoint_rc".to_string(),
            path: "x.do".to_string(),
            passed: true,
            detail: "stata-se rc 0; rustata rc 0".to_string(),
        },
        GauntletCheck {
            kind: "required".to_string(),
            path: "expected_outputs[0]".to_string(),
            passed: true,
            detail: "1 passing table checks".to_string(),
        },
    ];
    row.finish();
    assert_eq!(row.status, SlotStatus::Pass);
    row
}

fn failing_row(slot: &GauntletSlot) -> SlotReport {
    let mut row = SlotReport::new(slot);
    row.blocker = None;
    row.checks = vec![GauntletCheck {
        kind: "entrypoint_rc".to_string(),
        path: "x.do".to_string(),
        passed: false,
        detail: "stata-se rc 0; rustata rc 198".to_string(),
    }];
    row.finish();
    assert_eq!(row.status, SlotStatus::Fail);
    row
}

fn blocked_row(slot: &GauntletSlot) -> SlotReport {
    let mut row = SlotReport::new(slot);
    row.blocker = Some(rustata_stata_test::gauntlet_w2::SlotBlocker {
        kind: rustata_stata_test::gauntlet_w2::BlockerKind::DataAccess,
        root_cause: "restricted microdata".to_string(),
        file: "a.do".to_string(),
        line: 3,
    });
    row.finish();
    assert_eq!(row.status, SlotStatus::Blocked);
    row
}

fn report_with(rows: Vec<SlotReport>, filtered: bool) -> GauntletReport {
    let scoreboard = Scoreboard::tally(&rows);
    GauntletReport {
        schema: REPORT_SCHEMA.to_string(),
        schema_version: REPORT_SCHEMA_VERSION,
        generated_at_utc: "2026-12-10T00:00:00Z".to_string(),
        roster_schema_version: 1,
        frozen_roster_version: 6,
        frozen_roster_sha256: "0".repeat(64),
        git: GitEvidence {
            sha: "f".repeat(40),
            clean: true,
            dirty_entries: Vec::new(),
        },
        release_binary: ReleaseBinaryEvidence {
            path: "target/release/rustata-cli".to_string(),
            sha256: "a".repeat(64),
            byte_length: 1,
            fresh: true,
            profile: "release".to_string(),
            embedded_source_sha256: "b".repeat(64),
            workspace_source_sha256: "b".repeat(64),
            dep_info_path: "target/release/rustata-cli.d".to_string(),
            inputs_checked: 1,
            stale_inputs: Vec::new(),
        },
        release_binary_sha256_after_run: "a".repeat(64),
        engine_threads_per_capture: ENGINE_THREADS_PER_CAPTURE,
        parity_jobs: 4,
        mode: "parity".to_string(),
        stata_se: None,
        reference_cache: RefCacheEvidence {
            enabled: false,
            root: None,
            refresh: false,
            schema: "x".to_string(),
            schema_version: 1,
            disabled_reason: Some("test".to_string()),
        },
        rtol: 1e-6,
        atol: 1e-8,
        filtered,
        filter_tokens: Vec::new(),
        full_denominator: !filtered,
        slots: rows,
        scoreboard,
    }
}

#[test]
fn reserves_never_mask_a_blocked_or_failed_original() {
    let roster = roster();
    let mut rows = Vec::new();
    for slot in &roster.slots {
        rows.push(match slot.id.as_str() {
            // Two originals blocked, one failed, every reserve passes.
            "#12" | "#22" => blocked_row(slot),
            "#13" => failing_row(slot),
            _ => passing_row(slot),
        });
    }
    let board = Scoreboard::tally(&rows);
    assert_eq!(board.original_total, 20);
    assert_eq!(
        board.original_pass, 17,
        "three reserve passes never lift the original numerator"
    );
    assert_eq!(board.original_blocked, 2, "blocked originals stay visible");
    assert_eq!(board.original_fail, 1);
    assert_eq!(board.reserve_pass, 3);
    assert_eq!(board.canary_total, 5);
    assert_eq!(board.canary_pass, 4, "canary #12 is blocked");
    assert_eq!(
        board.headline(),
        "original_pass 17/20 · original_blocked 2/20 · canary_pass 4/5 · reserve_pass 3/3"
    );
    let report = report_with(rows.clone(), false);
    assert!(report.problems().is_empty(), "{:?}", report.problems());

    // A reserve relabelled as an original (substitution) is rejected.
    let mut substituted = rows.clone();
    let r1 = substituted.iter().position(|r| r.id == "R1").unwrap();
    substituted[r1].role = SlotRole::Original;
    let report = report_with(substituted, false);
    assert!(
        report.problems().iter().any(|p| p.contains("R1: role")),
        "{:?}",
        report.problems()
    );

    // Dropping a blocked original (so a reserve "replaces" it) breaks the fixed denominator.
    let dropped: Vec<SlotReport> = rows.iter().filter(|r| r.id != "#12").cloned().collect();
    let report = report_with(dropped, false);
    assert!(
        report
            .problems()
            .iter()
            .any(|p| p.contains("exactly the 20 originals")),
        "{:?}",
        report.problems()
    );
    // Totals are fixed denominators, never the row count.
    let partial = Scoreboard::tally(&rows[..3]);
    assert_eq!(
        (
            partial.original_total,
            partial.reserve_total,
            partial.canary_total
        ),
        (20, 3, 5)
    );
}

#[test]
fn report_accounting_fails_closed() {
    let roster = roster();
    let rows: Vec<SlotReport> = roster.slots.iter().map(passing_row).collect();

    let mut lying = report_with(rows.clone(), false);
    lying.scoreboard.original_pass = 20;
    lying.scoreboard.reserve_pass = 0;
    lying.slots[0].status = SlotStatus::Fail;
    lying.slots[0].failures.push("x".to_string());
    assert!(
        lying
            .problems()
            .iter()
            .any(|p| p.contains("does not match the rows"))
    );

    let mut filtered = report_with(rows[..2].to_vec(), true);
    filtered.full_denominator = true;
    assert!(
        filtered
            .problems()
            .iter()
            .any(|p| p.contains("claims the full denominator"))
    );
    let honest_filtered = {
        let mut r = report_with(rows[..2].to_vec(), true);
        r.full_denominator = false;
        r
    };
    assert!(
        honest_filtered.problems().is_empty(),
        "{:?}",
        honest_filtered.problems()
    );

    let mut threads = report_with(rows.clone(), false);
    threads.engine_threads_per_capture = 4;
    assert!(
        threads
            .problems()
            .iter()
            .any(|p| p.contains("engine_threads_per_capture"))
    );

    let mut stale = report_with(rows.clone(), false);
    stale.release_binary.fresh = false;
    assert!(stale.problems().iter().any(|p| p.contains("stale")));
    let mut swapped = report_with(rows.clone(), false);
    swapped.release_binary_sha256_after_run = "c".repeat(64);
    assert!(
        swapped
            .problems()
            .iter()
            .any(|p| p.contains("changed during the run"))
    );

    let mut fake_pass = report_with(rows.clone(), false);
    fake_pass.slots[3].checks[0].passed = false;
    assert!(
        fake_pass
            .problems()
            .iter()
            .any(|p| p.contains("pass with failing checks"))
    );

    let mut silent_block = report_with(rows.clone(), false);
    silent_block.slots[1].status = SlotStatus::Blocked;
    silent_block.slots[1].blocker = None;
    silent_block.scoreboard = Scoreboard::tally(&silent_block.slots);
    assert!(
        silent_block
            .problems()
            .iter()
            .any(|p| p.contains("blocked without root cause"))
    );

    let mut silent_fail = report_with(rows.clone(), false);
    silent_fail.slots[2].status = SlotStatus::Fail;
    silent_fail.slots[2].failures.clear();
    silent_fail.scoreboard = Scoreboard::tally(&silent_fail.slots);
    assert!(
        silent_fail
            .problems()
            .iter()
            .any(|p| p.contains("fail without a recorded failure"))
    );

    let mut empty_license = report_with(rows, false);
    empty_license.slots[5].dependency_license = " ".to_string();
    assert!(
        empty_license
            .problems()
            .iter()
            .any(|p| p.contains("empty dependency_license"))
    );
}

#[test]
fn a_blocker_always_wins_over_passing_checks() {
    let roster = roster();
    let slot = roster.slot("#12").unwrap();
    assert!(
        slot.blocker.is_some(),
        "#12 is blocked by restricted register data"
    );
    let mut row = SlotReport::new(slot);
    row.checks = vec![GauntletCheck {
        kind: "entrypoint_rc".to_string(),
        path: "x".to_string(),
        passed: true,
        detail: String::new(),
    }];
    row.finish();
    assert_eq!(
        row.status,
        SlotStatus::Blocked,
        "a blocked slot never counts as a pass"
    );
    // A row with no executed entrypoint can never pass.
    let unblocked = roster.slot("#19").unwrap();
    let mut empty = SlotReport::new(unblocked);
    empty.finish();
    assert_eq!(empty.status, SlotStatus::Fail);
}

// ---------------------------------------------------------------------------------------------
// Schema round-trips and roster validation
// ---------------------------------------------------------------------------------------------

#[test]
fn schemas_round_trip_and_reject_unknown_fields() {
    let roster = roster();
    let json = serde_json::to_string(&roster).unwrap();
    let back: GauntletRoster = serde_json::from_str(&json).unwrap();
    assert_eq!(back, roster);
    let raw: GauntletRoster = serde_json::from_str(ROSTER_JSON).unwrap();
    assert_eq!(raw, roster);

    let mut value: serde_json::Value = serde_json::from_str(ROSTER_JSON).unwrap();
    value["slots"][0]["surprise"] = serde_json::json!(true);
    assert!(
        serde_json::from_value::<GauntletRoster>(value).is_err(),
        "deny_unknown_fields"
    );

    let rows: Vec<SlotReport> = roster.slots.iter().map(passing_row).collect();
    let report = report_with(rows, false);
    let text = serde_json::to_string_pretty(&report).unwrap();
    let parsed: GauntletReport = serde_json::from_str(&text).unwrap();
    assert_eq!(parsed, report);
    let md = render_markdown(&report);
    assert!(md.contains("original_pass 20/20"));
    assert!(md.contains("reserve_pass 3/3"));
    for id in ORIGINAL_IDS.iter().chain(&RESERVE_IDS) {
        assert!(
            md.contains(&format!("| {id} ")),
            "{id} row in the Markdown table"
        );
    }
}

#[test]
fn roster_validation_fails_closed() {
    let base = roster();
    let mut missing = base.clone();
    missing.slots.retain(|s| s.id != "#20");
    assert!(!missing.problems().is_empty(), "19 originals");

    let mut canary = base.clone();
    canary
        .slots
        .iter_mut()
        .find(|s| s.id == "#11")
        .unwrap()
        .canary = true;
    assert!(canary.problems().iter().any(|p| p.contains("#11: canary")));

    let mut reserve_canary = base.clone();
    reserve_canary
        .slots
        .iter_mut()
        .find(|s| s.id == "R1")
        .unwrap()
        .canary = true;
    assert!(
        reserve_canary
            .problems()
            .iter()
            .any(|p| p.contains("never be a canary"))
    );

    let mut threads = base.clone();
    threads.denominator_policy.parity_threads = 2;
    assert!(threads.problems().iter().any(|p| p.contains("threads")));

    let mut bad_pin = base.clone();
    bad_pin.slots[0].deposit[0].sha256 = "nothex".to_string();
    assert!(bad_pin.problems().iter().any(|p| p.contains("bad pin")));

    let mut log = base.clone();
    log.slots[0].deposit[0].cache_path = "11/x/run.log".to_string();
    assert!(log.problems().iter().any(|p| p.contains("raw Stata log")));

    let mut blocker = base.clone();
    blocker
        .slots
        .iter_mut()
        .find(|s| s.id == "#12")
        .unwrap()
        .blocker
        .as_mut()
        .unwrap()
        .line = 0;
    assert!(
        blocker
            .problems()
            .iter()
            .any(|p| p.contains("exact root cause"))
    );

    let mut unhandled = base.clone();
    unhandled
        .slots
        .iter_mut()
        .find(|s| s.id == "#13")
        .unwrap()
        .exclusion_handling
        .clear();
    assert!(
        unhandled
            .problems()
            .iter()
            .any(|p| p.contains("exclusion handling"))
    );

    let mut unknown_dep = base;
    unknown_dep.slots[0]
        .dependencies
        .push("nosuchpkg".to_string());
    assert!(
        unknown_dep
            .problems()
            .iter()
            .any(|p| p.contains("unknown dependency"))
    );
}

#[test]
fn tracked_metadata_carries_no_payload_bytes() {
    // Metadata only: patches never embed third-party line text (Replace lines are
    // Rustata-authored harness lines; Substitute carries a short token).
    let roster = roster();
    for slot in &roster.slots {
        for patch in &slot.patches {
            match &patch.action {
                PatchAction::Replace { lines } => {
                    for line in lines {
                        assert!(
                            line.contains("{STAGE}") || line.starts_with("* [AIE-106"),
                            "{}: replacement line is Rustata-authored: {line:?}",
                            slot.id
                        );
                    }
                }
                PatchAction::Substitute { find, replace } => {
                    assert!(
                        find.len() <= 32 && replace.len() <= 64,
                        "{}: short token",
                        slot.id
                    );
                }
                PatchAction::Elide => {}
            }
        }
        for d in &slot.deposit {
            assert!(d.url.starts_with("https://") || d.url.starts_with("local:"));
        }
    }
    assert!(
        ROSTER_JSON.len() < 512 * 1024,
        "the tracked roster is metadata-sized"
    );
}

// ---------------------------------------------------------------------------------------------
// ivcrc frozen fixture digest
// ---------------------------------------------------------------------------------------------

#[test]
fn ivcrc_fixture_digest_is_pinned_and_verified() {
    let roster = roster();
    let s24 = roster.slot("#24").unwrap();
    let fixture = s24
        .deposit
        .iter()
        .find(|d| d.url == "local:fixtures/ivcrc_canonical.do")
        .expect("#24 stages the frozen fixture from the frozen anchor directory");
    assert_eq!(fixture.sha256, IVCRC_FIXTURE_SHA256);
    assert_eq!(
        s24.frozen_entrypoints,
        vec![".scratch/papers-11-30/fixtures/ivcrc_canonical.do".to_string()]
    );
    assert!(
        verify_ivcrc_fixture(b"* tampered\n").is_err(),
        "a drifted fixture fails closed"
    );
    if let Some(dir) = frozen_dir() {
        let bytes = std::fs::read(dir.join("fixtures/ivcrc_canonical.do")).unwrap();
        verify_ivcrc_fixture(&bytes).expect("frozen ivcrc fixture matches its pin");
        assert_eq!(bytes.len() as u64, fixture.bytes);
    }
}

// ---------------------------------------------------------------------------------------------
// Patches, harness, outputs, figures, reference cache
// ---------------------------------------------------------------------------------------------

fn line_patch(first: usize, last: usize, original: &[&str], action: PatchAction) -> LinePatch {
    LinePatch {
        file: "a.do".to_string(),
        first_line: first,
        last_line: last,
        original_sha256: lines_sha256(original),
        action,
        kind: PatchKind::PathNormalization,
        exclusion_index: None,
        reason: "test".to_string(),
    }
}

#[test]
fn patches_apply_exactly_and_fail_closed_on_drift() {
    let src = b"use \"data\\x.dta\"\r\nreg y x\r\ncd \"C:/author\"\r\n";
    let sub = line_patch(
        1,
        1,
        &["use \"data\\x.dta\""],
        PatchAction::Substitute {
            find: "data\\".to_string(),
            replace: "data/".to_string(),
        },
    );
    let rep = line_patch(
        3,
        3,
        &["cd \"C:/author\""],
        PatchAction::Replace {
            lines: vec!["cd \"{STAGE}/pkg\"".to_string()],
        },
    );
    let out = apply_patches(src, &[&sub, &rep], STAGE_ROOT_GLOBAL).unwrap();
    assert_eq!(
        String::from_utf8(out).unwrap(),
        "use \"data/x.dta\"\r\nreg y x\r\ncd \"${RUSTATA_STAGE_ROOT}/pkg\"\r\n",
        "line endings preserved, stage root is stage-independent"
    );
    let elide = LinePatch {
        kind: PatchKind::PreFreezeExclusion,
        exclusion_index: Some(0),
        ..line_patch(2, 2, &["reg y x"], PatchAction::Elide)
    };
    let out = String::from_utf8(apply_patches(src, &[&elide], STAGE_ROOT_GLOBAL).unwrap()).unwrap();
    assert_eq!(out.lines().count(), 3, "elision preserves the line count");
    assert!(out.lines().nth(1).unwrap().starts_with('*'));

    let drifted = line_patch(2, 2, &["reg y x z"], PatchAction::Elide);
    assert!(
        apply_patches(src, &[&drifted], STAGE_ROOT_GLOBAL).is_err(),
        "source drift"
    );
    let out_of_range = line_patch(4, 9, &["x"], PatchAction::Elide);
    assert!(apply_patches(src, &[&out_of_range], STAGE_ROOT_GLOBAL).is_err());
    let missing_token = line_patch(
        2,
        2,
        &["reg y x"],
        PatchAction::Substitute {
            find: "\\".to_string(),
            replace: "/".to_string(),
        },
    );
    assert!(apply_patches(src, &[&missing_token], STAGE_ROOT_GLOBAL).is_err());
    // Latin-1 do-files patch losslessly.
    let latin = b"* K\xf6ln\nuse a\n";
    let p = line_patch(
        2,
        2,
        &["use a"],
        PatchAction::Replace {
            lines: vec!["use b".to_string()],
        },
    );
    assert_eq!(
        apply_patches(latin, &[&p], STAGE_ROOT_GLOBAL).unwrap(),
        b"* K\xf6ln\nuse b\n"
    );
}

#[test]
fn harness_runs_every_entrypoint_and_records_rcs() {
    let roster = roster();
    for slot in &roster.slots {
        let script = harness_script(slot);
        assert_eq!(
            script,
            harness_script(slot),
            "deterministic (keys the reference cache)"
        );
        assert_eq!(
            script.matches("capture noisily do ").count(),
            slot.runs.len()
        );
        for k in 1..=slot.runs.len() {
            assert!(script.contains(&format!("__gauntlet_rc_{k}.txt")));
            assert!(script.contains(&format!("__gauntlet_obs_{k}.txt")));
        }
        assert!(script.contains(DONE_FILE));
        assert!(
            !script.contains("{STAGE}"),
            "preamble placeholders are expanded"
        );
        assert!(
            !script.to_ascii_lowercase().contains("log using"),
            "the harness never logs"
        );
    }
}

#[test]
fn outputs_compare_by_kind() {
    assert_eq!(classify_output("out/t.tex"), OutputKind::Table);
    assert_eq!(classify_output("out/t.csv"), OutputKind::Table);
    assert_eq!(classify_output("d/x.dta"), OutputKind::Dataset);
    assert_eq!(classify_output("f/Figure 1.PDF"), OutputKind::Figure);
    assert_eq!(classify_output("e/m.ster"), OutputKind::Artifact);
    let roster = roster();
    let mut slot = roster.slot("#19").unwrap().clone();
    slot.required_checks = vec![required_paths(0, RequiredCheckKind::Table, &["t.csv"])];
    let slot = &slot;
    let reference = EngineCapture {
        completed: true,
        entry_rcs: vec![Some(0)],
        outputs: BTreeMap::from([("t.csv".to_string(), b"a,b\n1,2.0000001\n".to_vec())]),
        observables: BTreeMap::from([(1, observation(&["e(N) 1.0000000000000000e+02"]))]),
        ..EngineCapture::default()
    };
    let close = EngineCapture {
        completed: true,
        entry_rcs: vec![Some(0)],
        outputs: BTreeMap::from([("t.csv".to_string(), b"a,b\n1,2.0000002\n".to_vec())]),
        observables: BTreeMap::from([(1, observation(&["e(N) 1.0000000000000000e+02"]))]),
        ..EngineCapture::default()
    };
    let checks = evaluate_slot(slot, &reference, &close);
    assert!(checks.iter().all(|c| c.passed), "{checks:?}");
    assert!(
        checks.iter().any(|c| c.kind == "required" && c.passed),
        "{checks:?}"
    );
    let far = EngineCapture {
        outputs: BTreeMap::from([("t.csv".to_string(), b"a,b\n1,2.1\n".to_vec())]),
        ..close.clone()
    };
    assert!(
        evaluate_slot(slot, &reference, &far)
            .iter()
            .any(|c| !c.passed)
    );
    let missing = EngineCapture {
        outputs: BTreeMap::new(),
        ..close
    };
    assert!(
        evaluate_slot(slot, &reference, &missing)
            .iter()
            .any(|c| !c.passed && c.detail.contains("rustata did not"))
    );
}

#[test]
fn figures_are_validated_by_magic_and_dimensions() {
    let mut png = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR".to_vec();
    png.extend(640u32.to_be_bytes());
    png.extend(480u32.to_be_bytes());
    assert_eq!(validate_figure("a.png", &png).unwrap(), "png 640x480");
    let mut flat = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR".to_vec();
    flat.extend(0u32.to_be_bytes());
    flat.extend(480u32.to_be_bytes());
    assert!(validate_figure("a.png", &flat).is_err());
    let pdf = b"%PDF-1.4\n1 0 obj << /Type /Page /MediaBox [0 0 396 288] >> endobj\n%%EOF\n";
    assert!(validate_figure("a.pdf", pdf).unwrap().contains("396x288"));
    assert!(
        validate_figure("a.pdf", b"%PDF-1.4\n%%EOF\n").is_err(),
        "no MediaBox"
    );
    let eps = b"%!PS-Adobe-3.0 EPSF-3.0\n%%BoundingBox: 0 0 400 300\n";
    assert!(validate_figure("a.eps", eps).is_ok());
    assert!(validate_figure("a.eps", b"%!PS-Adobe-3.0\n%%BoundingBox: 0 0 0 0\n").is_err());
    assert!(validate_figure("a.svg", b"<svg width=\"10\" height=\"5\">").is_ok());
    assert!(validate_figure("a.svg", b"<svg viewBox=\"0 0 10 5\">").is_ok());
    assert!(validate_figure("a.svg", b"<html/>").is_err());
    assert!(validate_figure("a.gph", b"").is_err(), "empty figure");
}

#[test]
fn raw_stata_logs_are_recognised_whatever_their_extension() {
    use rustata_stata_test::gauntlet_w2::is_stata_log_head;
    // A `log using x.txt, text` target and an SMCL log are logs; outreg2 / esttab text tables
    // (and a bare dashed rule) are not.
    let text_log = format!(
        "{}\n      name:  <unnamed>\n       log:  /stage/Logfiles/x.txt\n  log type:  text\n",
        "-".repeat(79)
    );
    assert!(is_stata_log_head(text_log.as_bytes()));
    assert!(is_stata_log_head(b"{smcl}\n{txt}{sf}{ul off}"));
    assert!(!is_stata_log_head(b"\t(1)\t(2)\nVARIABLES\tN\tmean\n"));
    assert!(!is_stata_log_head(
        format!("{}\nVARIABLES  N  mean\n", "-".repeat(79)).as_bytes()
    ));
    assert!(!is_stata_log_head(b""));
}

#[test]
fn reference_cache_is_fail_closed() {
    let roster = roster();
    let slot = roster.slot("#19").unwrap();
    let clean = EngineCapture {
        completed: true,
        entry_rcs: vec![Some(0)],
        outputs: BTreeMap::from([("postfile-results.dta".to_string(), b"x".to_vec())]),
        observables: BTreeMap::from([(1, observation(&["e(N) 1.0000000000000000e+00"]))]),
        ..EngineCapture::default()
    };
    assert!(uncacheable_reason(slot, &clean).is_none());
    let pinned = roster.pinned_payloads();
    for (bad, why) in [
        (
            EngineCapture {
                entry_rcs: vec![Some(198)],
                ..clean.clone()
            },
            "non-zero",
        ),
        (
            EngineCapture {
                completed: false,
                ..clean.clone()
            },
            "completion",
        ),
        (
            EngineCapture {
                timed_out: true,
                ..clean.clone()
            },
            "timed out",
        ),
        (
            EngineCapture {
                error: Some("killed".to_string()),
                ..clean.clone()
            },
            "aborted",
        ),
        (
            EngineCapture {
                outputs: BTreeMap::from([("run.log".to_string(), b"x".to_vec())]),
                ..clean.clone()
            },
            "log",
        ),
    ] {
        let reason = uncacheable_reason(slot, &bad).unwrap_or_default();
        assert!(reason.contains(why), "{why}: {reason}");
    }

    let dir = tempfile::tempdir().unwrap();
    let cache = GauntletRefCache::at(dir.path(), false);
    let key = "k".repeat(64);
    let aborted = EngineCapture {
        entry_rcs: vec![Some(601)],
        ..clean.clone()
    };
    assert!(
        cache.store(slot, &key, &aborted, &pinned).is_err(),
        "aborted captures are never stored"
    );
    assert!(cache.load(slot, &key, &pinned).0.is_none());
    cache.store(slot, &key, &clean, &pinned).unwrap();
    let (hit, detail) = cache.load(slot, &key, &pinned);
    let hit = hit.unwrap_or_else(|| panic!("{detail}"));
    assert_eq!(hit.outputs, clean.outputs);
    assert_eq!(hit.observables, clean.observables);
    assert!(
        cache.load(slot, &"j".repeat(64), &pinned).0.is_none(),
        "a changed key is stale"
    );
    let entry = cache.entry_path(&slot.id).unwrap();
    let text = std::fs::read_to_string(&entry).unwrap();
    assert!(
        !text.contains("stdout") && !text.contains(".log\""),
        "no console / log persisted"
    );
    // Corrupt a blob: the entry degrades to a miss, never a wrong hit.
    let blob = walk(dir.path())
        .into_iter()
        .find(|p| p.parent().unwrap().parent().unwrap().ends_with("blobs"))
        .unwrap();
    std::fs::write(&blob, b"tampered").unwrap();
    assert!(
        cache.load(slot, &key, &pinned).0.is_none(),
        "corrupt blob is a miss"
    );
    let refresh = GauntletRefCache::at(dir.path(), true);
    assert!(refresh.load(slot, &key, &pinned).0.is_none());

    let workspace = rustata_stata_test::bundles::workspace_root().join("target/inside-cache");
    let inside = GauntletRefCache::from_vars(|name| match name {
        "RUSTATA_GAUNTLET_REF_CACHE" => Some(workspace.display().to_string()),
        _ => None,
    });
    assert!(
        inside.is_err(),
        "a cache root inside the git workspace is refused"
    );
    let relative = GauntletRefCache::from_vars(|name| match name {
        "RUSTATA_GAUNTLET_REF_CACHE" => Some("relative/cache".to_string()),
        _ => None,
    });
    assert!(relative.is_err());
    let off = GauntletRefCache::from_vars(|name| match name {
        "RUSTATA_GAUNTLET_REF_CACHE" => Some("off".to_string()),
        _ => None,
    })
    .unwrap();
    assert!(!off.evidence().enabled);
}

fn walk(dir: &std::path::Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    for entry in std::fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            out.extend(walk(&path));
        } else {
            out.push(path);
        }
    }
    out
}

#[test]
fn filter_parsing_is_strict() {
    assert_eq!(
        parse_filter("#12, 14,r1").unwrap(),
        vec!["#12", "#14", "R1"]
    );
    assert!(parse_filter("#31").is_err());
    assert!(parse_filter(" , ").is_err());
}

// ---------------------------------------------------------------------------------------------
// Verifier P1 #1 (required outputs / r() observations / in-memory
// figures), #3 (missing observations), #4 (tab-delimited cells), #5 (pinned payload digests)
// ---------------------------------------------------------------------------------------------

/// A valid observation dump (`e(cmd)` / `e(N)` lines added when absent).
fn observation(lines: &[&str]) -> Vec<u8> {
    let mut text = format!("{OBS_BEGIN}\n");
    if !lines.iter().any(|l| l.starts_with("e(cmd) ")) {
        text.push_str("e(cmd) []\n");
    }
    if !lines.iter().any(|l| l.starts_with("e(N) ")) {
        text.push_str("e(N)                        .\n");
    }
    for line in lines {
        text.push_str(line);
        text.push('\n');
    }
    text.push_str(OBS_END);
    text.push('\n');
    text.into_bytes()
}

fn required(
    expected_output: usize,
    kind: RequiredCheckKind,
    prefix: &str,
    min_count: usize,
) -> RequiredCheck {
    RequiredCheck {
        expected_output,
        kind,
        required_paths: Vec::new(),
        exact_rows: None,
        prefix: prefix.to_string(),
        min_count,
        checkpoints: Vec::new(),
        note: "test".to_string(),
    }
}

/// A table / figure requirement over exact paths.
fn required_paths(
    expected_output: usize,
    kind: RequiredCheckKind,
    paths: &[&str],
) -> RequiredCheck {
    RequiredCheck {
        expected_output,
        kind,
        required_paths: paths.iter().map(ToString::to_string).collect(),
        exact_rows: None,
        prefix: String::new(),
        min_count: 0,
        checkpoints: Vec::new(),
        note: "test".to_string(),
    }
}

/// `.dta` bytes with `rows` observations of one double variable `x` (value `base + i`).
fn dta_bytes(rows: usize, base: f64) -> Vec<u8> {
    use rustata_kernel::dataset::{
        ColumnData, PackedDouble, StataDataset, StataVariable, write_dta,
    };
    let dir = tempfile::tempdir().unwrap();
    let mut ds = StataDataset::with_obs(rows);
    let column = ColumnData::Double(
        (0..rows)
            .map(|i| PackedDouble::finite(base + i as f64))
            .collect(),
    );
    ds.add_variable(StataVariable::new("x", column)).unwrap();
    let path = dir.path().join("t.dta");
    write_dta(&ds, &path).unwrap();
    std::fs::read(&path).unwrap()
}

/// Valid figure bytes for `path`'s format.
fn figure_bytes(path: &str) -> Vec<u8> {
    let lower = path.to_ascii_lowercase();
    if lower.ends_with(".png") {
        let mut png = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR".to_vec();
        png.extend(640u32.to_be_bytes());
        png.extend(480u32.to_be_bytes());
        png
    } else if lower.ends_with(".pdf") {
        b"%PDF-1.4\n1 0 obj << /Type /Page /MediaBox [0 0 396 288] >> endobj\n%%EOF\n".to_vec()
    } else if lower.ends_with(".svg") {
        b"<svg width=\"10\" height=\"5\"></svg>".to_vec()
    } else {
        b"saved graph bytes".to_vec()
    }
}

/// Comparable table bytes for `path`'s format (`.dta`: `rows` observations).
fn table_bytes(path: &str, n: usize, rows: Option<u64>) -> Vec<u8> {
    let lower = path.to_ascii_lowercase();
    if lower.ends_with(".dta") {
        dta_bytes(rows.map_or(1, |r| r as usize), n as f64)
    } else if lower.ends_with(".csv") {
        format!("a,b\n{n},2.5\n").into_bytes()
    } else if lower.ends_with(".tex") {
        format!("x & {n} & 2.5 \\\\\n").into_bytes()
    } else {
        format!("a\tb\n{n}\t2.5\n").into_bytes()
    }
}

fn settle(slot: &GauntletSlot, reference: &EngineCapture, candidate: &EngineCapture) -> SlotReport {
    let mut row = SlotReport::new(slot);
    row.checks = evaluate_slot(slot, reference, candidate);
    row.finish();
    row
}

/// A clean capture whose outputs / observations / checkpoint dumps satisfy every required check
/// of `slot` except the one at index `skip` (every declared checkpoint still writes a valid
/// dump).
fn satisfying_capture(slot: &GauntletSlot, skip: Option<usize>) -> EngineCapture {
    let mut outputs = BTreeMap::new();
    let mut lines: Vec<String> = Vec::new();
    let mut checkpoint_lines: BTreeMap<&str, Vec<String>> = slot
        .checkpoints
        .iter()
        .map(|ck| (ck.id.as_str(), Vec::new()))
        .collect();
    for (i, rc) in slot.required_checks.iter().enumerate() {
        if Some(i) == skip {
            continue;
        }
        match rc.kind {
            RequiredCheckKind::Table => {
                for (n, path) in rc.required_paths.iter().enumerate() {
                    outputs.insert(path.clone(), table_bytes(path, n, rc.exact_rows));
                }
            }
            RequiredCheckKind::Figure => {
                for path in &rc.required_paths {
                    outputs.insert(path.clone(), figure_bytes(path));
                }
            }
            RequiredCheckKind::Observable => {
                let generated = (0..rc.min_count)
                    .map(|n| format!("{}~gen{i}_{n} 1.2500000000000000e+00", rc.prefix));
                if rc.checkpoints.is_empty() {
                    lines.extend(generated);
                } else {
                    let generated: Vec<String> = generated.collect();
                    for id in &rc.checkpoints {
                        checkpoint_lines
                            .get_mut(id.as_str())
                            .expect("declared checkpoint")
                            .extend(generated.iter().cloned());
                    }
                }
            }
        }
    }
    let dump = |lines: &[String]| {
        let refs: Vec<&str> = lines.iter().map(String::as_str).collect();
        observation(&refs)
    };
    let obs = dump(&lines);
    let observables: BTreeMap<usize, Vec<u8>> =
        (1..=slot.runs.len()).map(|k| (k, obs.clone())).collect();
    let checkpoints: BTreeMap<String, Vec<u8>> = checkpoint_lines
        .iter()
        .map(|(id, lines)| ((*id).to_string(), dump(lines)))
        .collect();
    let (alt_observables, alt_checkpoints) = if slot.sortseed_invariance.is_some() {
        let mut alt_obs = observables.clone();
        let mut alt_chks = checkpoints.clone();
        // Vary the first numeric observable in the alt capture so the fail-closed witness check
        // sees genuine Stata sortseed sensitivity.
        let vary_first = |bytes: &Vec<u8>| -> Option<Vec<u8>> {
            let text = String::from_utf8(bytes.clone()).ok()?;
            text.contains("1.2500000000000000e+00").then(|| {
                text.replacen("1.2500000000000000e+00", "1.5000000000000000e+00", 1)
                    .into_bytes()
            })
        };
        if let Some((_, first_chk)) = alt_chks.iter_mut().next()
            && let Some(varied) = vary_first(first_chk)
        {
            *first_chk = varied;
        } else if let Some(first_obs) = alt_obs.get_mut(&1)
            && let Some(varied) = vary_first(first_obs)
        {
            *first_obs = varied;
        }
        (alt_obs, alt_chks)
    } else {
        (BTreeMap::new(), BTreeMap::new())
    };
    EngineCapture {
        completed: true,
        entry_rcs: vec![Some(0); slot.runs.len()],
        outputs,
        observables,
        checkpoints,
        alt_observables,
        alt_checkpoints,
        ..EngineCapture::default()
    }
}

/// `capture` with every occurrence of `find` replaced in checkpoint `id`'s dump.
fn with_checkpoint_edit(
    capture: &EngineCapture,
    id: &str,
    find: &str,
    replace: &str,
) -> EngineCapture {
    let mut capture = capture.clone();
    let text = String::from_utf8(capture.checkpoints[id].clone()).unwrap();
    assert!(text.contains(find), "{id}: {find:?} in {text}");
    capture
        .checkpoints
        .insert(id.to_string(), text.replace(find, replace).into_bytes());
    capture
}

/// The audited runnable slots (every one that was `pass` or ran to a parity comparison).
const AUDITED_SLOTS: [&str; 10] = [
    "#11", "#13", "#16", "#17", "#19", "#20", "#23", "#24", "#25", "#27",
];

#[test]
fn harness_observes_r_and_e_results_before_any_harness_command() {
    let roster = roster();
    for slot in &roster.slots {
        let script = harness_script(slot);
        for k in 1..=slot.runs.len() {
            let rc = script
                .find(&format!("local __g_rc{k} = _rc"))
                .expect("rc local");
            let obs = script[rc..]
                .find(&format!("__gauntlet_obs_{k}.txt"))
                .map(|i| rc + i)
                .expect("observation dump");
            let close = script[rc..]
                .find("capture log close _all")
                .map(|i| rc + i)
                .expect("log close");
            let marker = script[rc..]
                .find(&format!("__gauntlet_rc_{k}.txt"))
                .map(|i| rc + i)
                .expect("rc marker");
            assert!(
                obs < close && obs < marker,
                "{}: entrypoint {k} is observed before any harness command can replace r()",
                slot.id
            );
            // `r()` is read before anything else in the dump.
            let block = &script[obs..close];
            let rs = block
                .find("local __g_rs : r(scalars)")
                .expect("r() scalars");
            let rm = block
                .find("local __g_rm : r(matrices)")
                .expect("r() matrices");
            let ecmd = block.find("e(cmd)").expect("e(cmd)");
            assert!(rs < ecmd && rm < ecmd, "{}: r() first", slot.id);
            for needle in [
                "local __g_rs : list sort __g_rs",
                "local __g_es : e(scalars)",
                "local __g_em : e(matrices)",
                OBS_BEGIN,
                OBS_END,
            ] {
                assert!(block.contains(needle), "{}: {needle}", slot.id);
            }
        }
    }
}

#[test]
fn observations_parse_fail_closed_and_count_numeric_values() {
    let good = observation(&[
        "r(p_value)   1.2500000000000000e-01",
        "r(T)                        .",
        "r(M)[1,2]   -3.0000000000000000e+00",
        "e(b)[1,1]    2.0000000000000000e+00",
    ]);
    let values = parse_observation(&good).unwrap();
    assert_eq!(
        numeric_observables(&values, "r("),
        2,
        "a missing r() is not numeric"
    );
    assert_eq!(
        numeric_observables(&values, "e("),
        1,
        "e(N) . is not numeric"
    );
    assert_eq!(numeric_observables(&values, "e(b)"), 1);
    // The pre-v3 dump (no markers) and every truncated / empty / foreign dump is invalid.
    for (bad, why) in [
        (b"".to_vec(), "empty"),
        (b"e(cmd) \ne(N)                        .\n".to_vec(), "open"),
        (
            format!("{OBS_BEGIN}\ne(cmd) []\ne(N) .\nr(p) 1\n").into_bytes(),
            "close",
        ),
        (format!("{OBS_BEGIN}\n{OBS_END}\n").into_bytes(), "e(cmd)"),
        (
            format!("{OBS_BEGIN}\ne(cmd) []\ne(N) .\nr(p)\n{OBS_END}\n").into_bytes(),
            "<name> <value>",
        ),
        (
            format!("{OBS_BEGIN}\ne(cmd) []\ne(N) .\nx 1\n{OBS_END}\n").into_bytes(),
            "names no",
        ),
        (vec![0xff, 0xfe], "UTF-8"),
    ] {
        let err = parse_observation(&bad).expect_err(why);
        assert!(err.contains(why), "{why}: {err}");
    }
}

#[test]
fn rclass_permutation_slot_passes_only_on_compared_r_values() {
    // #20 `rdperm` is r-class: the old e()-only dump (`e(cmd)` + `e(N) .`) "passed" with zero
    // compared statistics.
    let roster = roster();
    let slot = roster.slot("#20").unwrap();
    let r_req = slot
        .required_checks
        .iter()
        .find(|r| {
            r.kind == RequiredCheckKind::Observable && r.prefix == "r(" && r.checkpoints.is_empty()
        })
        .expect("#20 requires numeric r() permutation statistics");
    assert!(r_req.min_count >= 2, "p-values AND test statistics");
    // ...of EVERY rdperm call, not only the terminal joint CvM test.
    assert_eq!(
        slot.checkpoints.len(),
        8,
        "6 covariate tests + joint max + joint CvM"
    );
    for prefix in ["r(pval)", "r("] {
        let rc = slot
            .required_checks
            .iter()
            .find(|r| r.prefix == prefix && !r.checkpoints.is_empty())
            .unwrap_or_else(|| panic!("#20 requires {prefix} in every rdperm checkpoint"));
        assert_eq!(rc.checkpoints.len(), 8, "{prefix}");
        assert!(prefix == "r(pval)" || rc.min_count >= 2, "{prefix}");
    }
    assert!(
        slot.checkpoints
            .iter()
            .all(|ck| ck.results == CheckpointResults::R && ck.statistics.is_empty()),
        "rdperm is r-class: each checkpoint dumps its r()"
    );
    assert!(
        slot.patches
            .iter()
            .any(|p| p.kind == PatchKind::ObservationGuard),
        "#20's trailing log command (which replaces rdperm's r()) is elided"
    );

    let mut empty = satisfying_capture(slot, None);
    for obs in empty.observables.values_mut() {
        *obs = observation(&[]);
    }
    let empty_obs = parse_observation(&empty.observables[&1]).unwrap();
    assert_eq!(
        numeric_observables(&empty_obs, ""),
        0,
        "e(cmd) / e(N) . only"
    );
    let row = settle(slot, &empty, &empty);
    assert_eq!(row.status, SlotStatus::Fail, "{:?}", row.failures);
    assert_eq!(row.observables_checked, 1 + 8, "terminal + 8 checkpoints");
    assert_eq!(
        row.observables_passed,
        1 + 8,
        "the empty dumps are identical..."
    );
    assert!(
        row.failures
            .iter()
            .any(|f| f.starts_with("required expected_outputs[0]")),
        "...but satisfy no numeric requirement: {:?}",
        row.failures
    );

    let full = satisfying_capture(slot, None);
    let row = settle(slot, &full, &full);
    assert_eq!(row.status, SlotStatus::Pass, "{:?}", row.failures);

    // A drifted permutation statistic fails.
    let mut drifted = full.clone();
    let text = String::from_utf8(drifted.observables[&1].clone()).unwrap();
    drifted.observables.insert(
        1,
        text.replacen("1.2500000000000000e+00", "1.3", 1)
            .into_bytes(),
    );
    let row = settle(slot, &full, &drifted);
    assert_eq!(row.status, SlotStatus::Fail);
}

#[test]
fn sortseed_invariance_is_fail_closed() {
    let roster = roster();
    let slot = roster.slot("#20").unwrap();
    assert!(slot.sortseed_invariance.is_some());
    let full = satisfying_capture(slot, None);
    let first_id = slot.checkpoints[0].id.clone();

    // Candidate matching the alt sortseed realization consistently across the slot passes.
    let mut match_alt = full.clone();
    match_alt.checkpoints = full.alt_checkpoints.clone();
    match_alt.observables = full.alt_observables.clone();
    let row = settle(slot, &full, &match_alt);
    assert_eq!(row.status, SlotStatus::Pass, "{:?}", row.failures);

    // Hybrid candidate mixing primary and alt sortseed values within one dump MUST fail closed
    // (every observable in one dump must come from a single consistent Stata realization).
    let mut hybrid_dump = full.clone();
    let p_two = b"__gauntlet_observation_start\nr(a) 1.0000000000000000e+00\nr(b) 2.0000000000000000e+00\n__gauntlet_observation_end\n".to_vec();
    let a_two = b"__gauntlet_observation_start\nr(a) 3.0000000000000000e+00\nr(b) 4.0000000000000000e+00\n__gauntlet_observation_end\n".to_vec();
    let h_two = b"__gauntlet_observation_start\nr(a) 1.0000000000000000e+00\nr(b) 4.0000000000000000e+00\n__gauntlet_observation_end\n".to_vec();
    let mut two_ref = full.clone();
    two_ref.checkpoints.insert(first_id.clone(), p_two);
    two_ref.alt_checkpoints.insert(first_id.clone(), a_two);
    hybrid_dump.checkpoints.insert(first_id.clone(), h_two);
    assert_eq!(
        settle(slot, &two_ref, &hybrid_dump).status,
        SlotStatus::Fail,
        "per-value hybrid dump must fail"
    );

    // Candidate matching NEITHER primary nor alt sortseed fails even on the tie-sensitive observable.
    let mut match_neither = full.clone();
    let text = String::from_utf8(match_neither.checkpoints[&first_id].clone()).unwrap();
    match_neither.checkpoints.insert(
        first_id.clone(),
        text.replacen("1.2500000000000000e+00", "1.3500000000000000e+00", 1)
            .into_bytes(),
    );
    assert_eq!(settle(slot, &full, &match_neither).status, SlotStatus::Fail);

    // Missing alt capture fails closed.
    let mut no_alt = full.clone();
    no_alt.alt_checkpoints.clear();
    assert_eq!(settle(slot, &full, &full).status, SlotStatus::Pass);
    assert_eq!(settle(slot, &no_alt, &full).status, SlotStatus::Fail);

    // Identical primary and alt captures fail closed (prevents bogus sortseed_invariance waivers).
    let mut no_diff = full.clone();
    no_diff.alt_checkpoints = no_diff.checkpoints.clone();
    no_diff.alt_observables = no_diff.observables.clone();
    let row = settle(slot, &no_diff, &no_diff);
    assert_eq!(row.status, SlotStatus::Fail, "{:?}", row.checks);
}

#[test]
fn in_memory_figures_are_exported_and_required() {
    let roster = roster();
    let slot = roster.slot("#25").unwrap();
    let exports: Vec<&String> = slot
        .runs
        .iter()
        .flat_map(|r| r.export_graphs.iter())
        .collect();
    assert!(!exports.is_empty(), "#25 exports its in-memory sdid graphs");
    let script = harness_script(slot);
    for name in &exports {
        // stata-se batch exports only the current graph: each one is displayed first.
        assert!(
            script.contains(&format!(
                "capture noisily graph display {name}\ncapture noisily graph export `\"`__g_root'/{GRAPH_EXPORT_DIR}/e1_{name}.svg\"', name({name}) replace\n"
            )),
            "{name}"
        );
    }
    let fig = slot
        .required_checks
        .iter()
        .position(|r| {
            r.kind == RequiredCheckKind::Figure
                && r.required_paths
                    .iter()
                    .all(|p| p.starts_with(GRAPH_EXPORT_DIR))
        })
        .expect("#25 requires the exported trends plots");
    // Every exported graph, by its exact harness path.
    let want: Vec<String> = exports
        .iter()
        .map(|name| graph_export_path(1, name))
        .collect();
    assert_eq!(slot.required_checks[fig].required_paths, want);
    assert_eq!(want.len(), 7);

    // Without the figure (the old harness: `figures_checked = 0`), #25 fails.
    let no_figure = satisfying_capture(slot, Some(fig));
    let row = settle(slot, &no_figure, &no_figure);
    assert_eq!(row.status, SlotStatus::Fail, "{:?}", row.failures);
    assert_eq!(row.figures_checked, 0);
    // Stata rendered it but Rustata never created the graph: fails.
    let full = satisfying_capture(slot, None);
    let row = settle(slot, &full, &no_figure);
    assert_eq!(row.status, SlotStatus::Fail);
    assert!(
        row.failures
            .iter()
            .any(|f| f.contains("stata-se produced it; rustata did not"))
    );
    let row = settle(slot, &full, &full);
    assert_eq!(row.status, SlotStatus::Pass, "{:?}", row.failures);
    assert!(row.figures_checked >= 1);
}

#[test]
fn every_runnable_slot_machine_checks_every_expected_output() {
    let roster = roster();
    for slot in &roster.slots {
        if slot.blocker.is_some() {
            continue;
        }
        assert!(
            AUDITED_SLOTS.contains(&slot.id.as_str()),
            "{}: an unblocked slot outside the audited set",
            slot.id
        );
    }
    for id in AUDITED_SLOTS {
        let slot = roster.slot(id).unwrap();
        assert!(slot.blocker.is_none(), "{id} is runnable");
        // Satisfying every requirement passes; dropping the evidence of ANY one fails.
        let full = satisfying_capture(slot, None);
        let row = settle(slot, &full, &full);
        assert_eq!(row.status, SlotStatus::Pass, "{id}: {:?}", row.failures);
        for skip in 0..slot.required_checks.len() {
            let partial = satisfying_capture(slot, Some(skip));
            let row = settle(slot, &partial, &partial);
            assert_eq!(
                row.status,
                SlotStatus::Fail,
                "{id}: required check {skip} ({:?}) is enforced",
                slot.required_checks[skip]
            );
        }
        // An empty observation block never satisfies a numeric requirement.
        if slot
            .required_checks
            .iter()
            .any(|r| r.kind == RequiredCheckKind::Observable)
        {
            let mut empty = full.clone();
            for obs in empty.observables.values_mut() {
                *obs = observation(&[]);
            }
            assert_eq!(
                settle(slot, &empty, &empty).status,
                SlotStatus::Fail,
                "{id}"
            );
        }
    }
    // A report row claiming `pass` without a satisfied requirement is rejected.
    let rows: Vec<SlotReport> = roster.slots.iter().map(passing_row).collect();
    let mut report = report_with(rows, false);
    report.slots[0].checks.retain(|c| c.kind != "required");
    assert!(
        report
            .problems()
            .iter()
            .any(|p| p.contains("pass without a satisfied output requirement")),
        "{:?}",
        report.problems()
    );
    // finish() never passes an unblocked row that checked no requirement.
    let mut bare = SlotReport::new(roster.slot("#19").unwrap());
    bare.checks = vec![GauntletCheck {
        kind: "entrypoint_rc".to_string(),
        path: "x.do".to_string(),
        passed: true,
        detail: String::new(),
    }];
    bare.finish();
    assert_eq!(bare.status, SlotStatus::Fail);
}

#[test]
fn required_check_validation_fails_closed() {
    let base = roster();
    let edit = |id: &str, f: &dyn Fn(&mut GauntletSlot)| {
        let mut r = base.clone();
        f(r.slots.iter_mut().find(|s| s.id == id).unwrap());
        r.problems()
    };
    let has = |problems: Vec<String>, needle: &str| {
        assert!(
            problems.iter().any(|p| p.contains(needle)),
            "{needle}: {problems:?}"
        );
    };
    has(
        edit("#20", &|s| s.required_checks.clear()),
        "#20: expected output 0",
    );
    has(
        edit("#25", &|s| {
            s.required_checks.retain(|r| r.expected_output != 1)
        }),
        "#25: expected output 1",
    );
    has(
        edit("#20", &|s| s.required_checks[0].min_count = 0),
        "min_count 0",
    );
    has(
        edit("#20", &|s| s.required_checks[0].expected_output = 9),
        "out of range",
    );
    has(
        edit("#20", &|s| s.required_checks[0].prefix = "x(".to_string()),
        "names no e() / r() value",
    );
    has(
        edit("#19", &|s| {
            s.required_checks.push(required_paths(
                0,
                RequiredCheckKind::Figure,
                &[&graph_export_path(1, "g")],
            ));
        }),
        "names no exported in-memory graph",
    );
    // An exported graph that no requirement names (its export would go unchecked).
    has(
        edit("#25", &|s| {
            s.runs[0].export_graphs.push("g2_2099".to_string())
        }),
        "exported in-memory graph _gauntlet_graph_exports/e1_g2_2099.svg is never a required figure path",
    );
    // Table / figure requirements are exact paths only; observables never name paths.
    has(
        edit("#13", &|s| {
            s.required_checks[0].prefix = "Replication_package_03Oct26/Output/".to_string()
        }),
        "exact required_paths only",
    );
    has(
        edit("#13", &|s| {
            s.required_checks[0].min_count = 22;
        }),
        "exact required_paths only",
    );
    has(
        edit("#13", &|s| s.required_checks[0].required_paths.clear()),
        "no required_paths",
    );
    has(
        edit("#13", &|s| {
            let dup = s.required_checks[0].required_paths[0].clone();
            s.required_checks[0].required_paths.push(dup);
        }),
        "listed twice",
    );
    has(
        edit("#13", &|s| {
            s.required_checks[0]
                .required_paths
                .push("../escape.tex".to_string());
        }),
        "unsafe path",
    );
    has(
        edit("#23", &|s| {
            let fig = s
                .required_checks
                .iter_mut()
                .find(|r| r.kind == RequiredCheckKind::Figure)
                .unwrap();
            fig.required_paths.push("vignette/table.tex".to_string());
        }),
        "not a Figure output",
    );
    has(
        edit("#27", &|s| {
            let csv = s
                .required_checks
                .iter_mut()
                .find(|r| r.required_paths.iter().any(|p| p.ends_with(".csv")))
                .unwrap();
            csv.exact_rows = Some(37);
        }),
        "exact_rows on the non-.dta path",
    );
    has(
        edit("#19", &|s| s.required_checks[0].exact_rows = Some(0)),
        "exact_rows 0",
    );
    has(
        edit("#19", &|s| {
            let mut obs = required(0, RequiredCheckKind::Observable, "e(N)", 1);
            obs.required_paths = vec!["postfile-results.dta".to_string()];
            s.required_checks.push(obs);
        }),
        "an observable requirement names no output path",
    );
    has(
        edit("#19", &|s| {
            s.output_exclusions
                .push(rustata_stata_test::gauntlet_w2::OutputExclusion {
                    prefix: "postfile".to_string(),
                    reason: "test".to_string(),
                });
        }),
        "is excluded from comparison",
    );
    has(
        edit("#25", &|s| {
            s.runs[0].export_graphs.push("bad name".to_string())
        }),
        "not a Stata name",
    );
    has(
        edit("#20", &|s| {
            let guard = s
                .patches
                .iter_mut()
                .find(|p| p.kind == PatchKind::ObservationGuard)
                .unwrap();
            guard.action = PatchAction::Replace {
                lines: vec!["* [AIE-106] x".to_string()],
            };
        }),
        "only elides",
    );
    has(
        edit("#19", &|s| s.expected_outputs.clear()),
        "declares no expected output",
    );
}

/// Pre-Review #2: `ignore_r_observables_reason` leaves the terminal `r()` of an ECLASS slot out
/// of its parity scope (`#19`'s native `rdrobust` does not reproduce the `r(r1)` / `r(r2)`
/// side effects of external `rdrobust.ado`'s internal `_pctile` calls) and can never waive the
/// results of an rclass slot such as `#20`: it needs a reason and a required `e()`
/// observable, is rejected next to any required or presence-only `r()` observable, and a
/// waived `r()` value never satisfies a requirement even when validation is bypassed.
#[test]
fn ignored_r_observables_waive_only_an_eclass_slots_r() {
    let roster = roster();
    let waived: Vec<&str> = roster
        .slots
        .iter()
        .filter(|s| s.ignore_r_observables_reason.is_some())
        .map(|s| s.id.as_str())
        .collect();
    assert_eq!(waived, ["#19"], "only #19 waives its r() observables");
    let s19 = roster.slot("#19").unwrap();
    assert!(
        s19.ignore_r_observables_reason
            .as_deref()
            .is_some_and(|r| r.contains("AIE-108") && r.contains("r(r1)/r(r2)")),
        "{:?}",
        s19.ignore_r_observables_reason
    );
    assert!(s19.ignores_r_observable("r(r1)") && !s19.ignores_r_observable("e(tau_cl)"));

    let full = satisfying_capture(s19, None);
    let with_lines = |capture: &EngineCapture, extra: &str| {
        let mut capture = capture.clone();
        let text = String::from_utf8(capture.observables[&1].clone()).unwrap();
        let text = text.replacen("e(cmd)", &format!("{extra}e(cmd)"), 1);
        capture.observables.insert(1, text.into_bytes());
        capture
    };
    let reference = with_lines(
        &full,
        "r(r1) 3.0000000000000000e+00\nr(r2) 7.0000000000000000e+00\n",
    );
    // The reference's r() never compares: absent or different in Rustata, the slot passes and
    // the observation check says why.
    for candidate in [
        full.clone(),
        with_lines(&full, "r(r1) 1.0000000000000000e+00\n"),
    ] {
        let row = settle(s19, &reference, &candidate);
        assert_eq!(row.status, SlotStatus::Pass, "{:?}", row.failures);
        assert!(
            row.checks.iter().any(|c| c.kind == "observables"
                && c.passed
                && c.detail
                    .contains("r() out of scope (2 stata-se values not compared): rdrobust")),
            "{:?}",
            row.checks
        );
    }
    // Every e() value still compares.
    let mut drifted = full.clone();
    let text = String::from_utf8(drifted.observables[&1].clone()).unwrap();
    drifted.observables.insert(
        1,
        text.replacen("1.2500000000000000e+00", "9.2500000000000000e+00", 1)
            .into_bytes(),
    );
    assert_eq!(settle(s19, &reference, &drifted).status, SlotStatus::Fail);
    // Without the waiver the same r() difference fails #19.
    let mut strict = s19.clone();
    strict.ignore_r_observables_reason = None;
    assert_eq!(settle(&strict, &reference, &full).status, SlotStatus::Fail);

    // Validation: an rclass slot can never waive its r(), nor a slot without a required e()
    // observable, nor one with a presence-only r() exclusion; the reason is never empty.
    let edit = |id: &str, f: &dyn Fn(&mut GauntletSlot)| {
        let mut r = roster.clone();
        f(r.slots.iter_mut().find(|s| s.id == id).unwrap());
        r.problems()
    };
    let has = |problems: &[String], needle: &str| {
        assert!(
            problems.iter().any(|p| p.contains(needle)),
            "{needle}: {problems:?}"
        );
    };
    let reason = |s: &mut GauntletSlot| {
        s.ignore_r_observables_reason = Some("internal side effects".to_string());
    };
    let p20 = edit("#20", &reason);
    has(
        &p20,
        "#20: ignore_r_observables_reason: the slot requires r() observables",
    );
    has(
        &p20,
        "#20: ignore_r_observables_reason: only an eclass slot",
    );
    has(
        &edit("#19", &|s| {
            s.ignore_r_observables_reason = Some(" ".to_string());
        }),
        "#19: ignore_r_observables_reason: empty reason",
    );
    has(
        &edit("#19", &|s| {
            s.required_checks
                .retain(|rc| rc.kind != RequiredCheckKind::Observable);
        }),
        "#19: ignore_r_observables_reason: only an eclass slot",
    );
    has(
        &edit("#19", &|s| {
            s.required_checks
                .push(required(0, RequiredCheckKind::Observable, "r(r1)", 1));
        }),
        "#19: ignore_r_observables_reason: the slot requires r() observables",
    );
    has(
        &edit("#17", &|s| {
            reason(s);
            s.required_checks
                .push(required(0, RequiredCheckKind::Observable, "e(N)", 1));
        }),
        "#17: ignore_r_observables_reason: conflicts with a presence-only r() exclusion",
    );
    // Even with validation bypassed, a waived r() satisfies no requirement: #20 fails.
    let mut forced = roster.slot("#20").unwrap().clone();
    let capture = satisfying_capture(&forced, None);
    assert_eq!(settle(&forced, &capture, &capture).status, SlotStatus::Pass);
    reason(&mut forced);
    let row = settle(&forced, &capture, &capture);
    assert_eq!(row.status, SlotStatus::Fail, "{:?}", row.checks);
}

#[test]
fn timer_observables_are_presence_only() {
    let roster = roster();
    let slot = roster.slot("#17").unwrap();
    let names: Vec<&str> = slot
        .observable_exclusions
        .iter()
        .map(|o| o.name.as_str())
        .collect();
    assert_eq!(names, ["r(t1)", "r(t2)", "r(t3)", "r(t4)", "r(t5)"]);
    let full = satisfying_capture(slot, None);
    let with = |t1: Option<&str>, nt1: &str| {
        let mut capture = full.clone();
        let text = String::from_utf8(capture.observables[&1].clone()).unwrap();
        let mut extra = format!("r(nt1) {nt1}\n");
        if let Some(t1) = t1 {
            extra.push_str(&format!("r(t1) {t1}\n"));
        }
        let text = text.replacen("e(cmd)", &format!("{extra}e(cmd)"), 1);
        capture.observables.insert(1, text.into_bytes());
        capture
    };
    let reference = with(Some("3.8962095482000002e+01"), "1.0000000000000000e+00");
    // Wall-clock seconds never compare...
    let other_clock = with(Some("1.2000000000000000e+01"), "1.0000000000000000e+00");
    let row = settle(slot, &reference, &other_clock);
    assert_eq!(row.status, SlotStatus::Pass, "{:?}", row.failures);
    // ...but the timer must exist in both engines, and the deterministic counts still compare.
    let row = settle(slot, &reference, &with(None, "1.0000000000000000e+00"));
    assert!(
        row.failures.iter().any(|f| f.contains("presence-only")),
        "{:?}",
        row.failures
    );
    let row = settle(
        slot,
        &reference,
        &with(Some("1.2e+01"), "2.0000000000000000e+00"),
    );
    assert_eq!(row.status, SlotStatus::Fail);
    // Exclusions need an exact e() / r() name and a reason.
    let mut bad = roster.clone();
    let s17 = bad.slots.iter_mut().find(|s| s.id == "#17").unwrap();
    s17.observable_exclusions[0].reason = " ".to_string();
    s17.observable_exclusions[1].name = "t2".to_string();
    let problems = bad.problems();
    assert_eq!(
        problems
            .iter()
            .filter(|p| p.contains("observable exclusion"))
            .count(),
        2,
        "{problems:?}"
    );
}

#[test]
fn missing_reference_observation_never_caches_loads_or_passes() {
    // The #19 repro: a "clean" reference (completed, rc 0) with NO observation.
    let roster = roster();
    let slot = roster.slot("#19").unwrap();
    let pinned = roster.pinned_payloads();
    let unobserved = EngineCapture {
        completed: true,
        entry_rcs: vec![Some(0)],
        outputs: BTreeMap::from([("postfile-results.dta".to_string(), b"x".to_vec())]),
        observables: BTreeMap::new(),
        ..EngineCapture::default()
    };
    let reason = uncacheable_reason(slot, &unobserved).unwrap_or_default();
    assert!(reason.contains("no observation"), "{reason}");
    for bad_obs in [
        b"".to_vec(),
        b"e(cmd) \ne(N)                        .\n".to_vec(),
        format!("{OBS_BEGIN}\ne(cmd) []\n").into_bytes(),
    ] {
        let bad = EngineCapture {
            observables: BTreeMap::from([(1, bad_obs)]),
            ..unobserved.clone()
        };
        assert!(uncacheable_reason(slot, &bad).is_some());
    }

    // 1. Cache admission refuses it.
    let dir = tempfile::tempdir().unwrap();
    let cache = GauntletRefCache::at(dir.path(), false);
    let key = "k".repeat(64);
    let err = cache
        .store(slot, &key, &unobserved, &pinned)
        .expect_err("store refuses a capture without its observation");
    assert!(err.contains("no observation"), "{err}");
    assert!(cache.entry_path(&slot.id).is_some_and(|p| !p.exists()));

    // 2. Cache reload rejects an entry (written by hand / an older harness) without it.
    let observed = EngineCapture {
        observables: BTreeMap::from([(1, observation(&["e(N) 1.0000000000000000e+00"]))]),
        ..unobserved.clone()
    };
    cache.store(slot, &key, &observed, &pinned).unwrap();
    assert!(cache.load(slot, &key, &pinned).0.is_some());
    let entry_path = cache.entry_path(&slot.id).unwrap();
    let mut entry: CachedReference =
        serde_json::from_slice(&std::fs::read(&entry_path).unwrap()).unwrap();
    entry.observables.clear();
    std::fs::write(&entry_path, serde_json::to_vec_pretty(&entry).unwrap()).unwrap();
    let (hit, detail) = cache.load(slot, &key, &pinned);
    assert!(hit.is_none(), "a reload without the observation is a miss");
    assert!(detail.contains("no observation"), "{detail}");

    // 3. Evaluation fails the observation check instead of skipping it.
    let row = settle(slot, &unobserved, &observed);
    assert_eq!(row.status, SlotStatus::Fail);
    assert_eq!((row.observables_checked, row.observables_passed), (1, 0));
    assert!(
        row.failures
            .iter()
            .any(|f| f.contains("stata-se wrote no observation for entrypoint 1")),
        "{:?}",
        row.failures
    );
    let row = settle(slot, &observed, &unobserved);
    assert_eq!(row.status, SlotStatus::Fail);
    assert!(
        row.failures
            .iter()
            .any(|f| f.contains("rustata wrote no observation for entrypoint 1"))
    );
}

#[test]
fn tab_delimited_tables_never_accept_a_shifted_column() {
    let roster = roster();
    let slot = roster.slot("#17").unwrap();
    let reference = b"term\tModel A\tModel B\nx\t2.5\t";
    let shifted = b"term\tModel A\tModel B\nx\t\t2.5";
    for path in ["table.tsv", "table.txt", "out/Table_1.xls"] {
        let check = compare_output(slot, path, reference, shifted);
        assert!(
            !check.passed,
            "{path}: a coefficient in the wrong model column"
        );
        assert!(check.detail.contains("col[2]"), "{path}: {}", check.detail);
        assert!(
            !compare_output(slot, path, shifted, reference).passed,
            "{path}"
        );
        assert!(
            compare_output(slot, path, reference, reference).passed,
            "{path}"
        );
        // A terminal tab is layout only.
        assert!(
            compare_output(slot, path, b"x\t2.5\t\n", b"x\t2.5\n").passed,
            "{path}"
        );
    }
    // outreg2-style tab-delimited tables keep numeric tolerance per cell.
    let outreg_ref = b"\t(1)\t(2)\nVARIABLES\ty\ty\n\t\t\nx\t0.123***\t0.456\n\t(0.0451)\t(0.100)\n\t\t\nObservations\t100\t100\n";
    let outreg_close = b"\t(1)\t(2)\nVARIABLES\ty\ty\n\t\t\nx\t0.12300000001***\t0.456\n\t(0.0451)\t(0.100)\n\t\t\nObservations\t100\t100\n";
    let outreg_far = b"\t(1)\t(2)\nVARIABLES\ty\ty\n\t\t\nx\t0.124***\t0.456\n\t(0.0451)\t(0.100)\n\t\t\nObservations\t100\t100\n";
    for path in ["Tables/Table_1.txt", "Tables/Table_1.xls", "t.tsv"] {
        let ok = compare_output(slot, path, outreg_ref, outreg_close);
        assert!(ok.passed, "{path}: {}", ok.detail);
        assert!(!compare_output(slot, path, outreg_ref, outreg_far).passed);
    }
    // Other formats keep working: CSV, LaTeX (padding-insensitive), space-aligned text.
    assert!(compare_output(slot, "t.csv", b"a,b\n1,2.0000001\n", b"a,b\n1,2.0000002\n").passed);
    assert!(
        compare_output(
            slot,
            "t.tex",
            b"x & 0.5000001 & (0.1) \\\\\n",
            b"x &   0.5000002 &  (0.1)\\\\\n"
        )
        .passed
    );
    assert!(
        compare_output(
            slot,
            "t.txt",
            b"VARIABLES      N     mean\nx            100   0.5000001\n",
            b"VARIABLES    N   mean\nx   100     0.5000002\n"
        )
        .passed
    );
    assert!(
        !compare_output(
            slot,
            "t.txt",
            b"VARIABLES      N     mean\nx            100   0.5\n",
            b"VARIABLES    N   mean\nx   100     0.6\n"
        )
        .passed
    );
}

#[test]
fn pinned_payload_outputs_are_cached_and_compared_digest_only() {
    assert_eq!(
        REF_CAPTURE_SCHEMA_VERSION, 4,
        "v4 (checkpoint dumps) never reuses a v3 capture"
    );
    let roster = roster();
    let roster_pins = roster.pinned_payloads();
    // The #26 output that matched three pinned deposit files.
    assert!(
        roster_pins.contains("d968e9eb244fd43c1a7fbd9ec804ad9d500e878add056539a60e8034b5ee8039")
    );
    let s20 = roster.slot("#20").unwrap();
    assert!(
        roster_pins.contains(&s20.deposit[0].sha256),
        "deposit archives are pinned"
    );
    let dep = &roster.dependency_packages[0].files[0];
    assert!(
        roster_pins.contains(&dep.sha256),
        "dependency files are pinned"
    );

    let slot = roster.slot("#19").unwrap();
    let payload = b"third-party deposit payload bytes\n".to_vec();
    let sha = sha256_hex(&payload);
    let pinned = PinnedPayloads::from_digests([sha.clone()]);
    let capture = EngineCapture {
        completed: true,
        entry_rcs: vec![Some(0)],
        outputs: BTreeMap::from([
            ("copied/deposit.dta".to_string(), payload.clone()),
            ("results.csv".to_string(), b"a,b\n1,2\n".to_vec()),
            (
                "huge.dta".to_string(),
                digest_only_marker(&"c".repeat(64), 1 << 40),
            ),
        ]),
        observables: BTreeMap::from([(1, observation(&["e(N) 1.0000000000000000e+00"]))]),
        ..EngineCapture::default()
    };
    let dir = tempfile::tempdir().unwrap();
    let cache = GauntletRefCache::at(dir.path(), false);
    let key = "k".repeat(64);
    cache.store(slot, &key, &capture, &pinned).unwrap();
    let entry_path = cache.entry_path(&slot.id).unwrap();
    assert!(
        entry_path.to_string_lossy().contains("/v4/"),
        "{}",
        entry_path.display()
    );
    // ZERO blob bytes for the pinned payload (and none for digest-only evidence).
    let files = walk(dir.path());
    let blobs: Vec<&PathBuf> = files
        .iter()
        .filter(|p| p.components().any(|c| c.as_os_str() == "blobs"))
        .collect();
    assert_eq!(
        blobs.len(),
        2,
        "results.csv + the observation only: {blobs:?}"
    );
    for blob in &blobs {
        let bytes = std::fs::read(blob).unwrap();
        assert_ne!(bytes, payload, "the payload bytes are never persisted");
        assert!(!blob.ends_with(&sha));
    }
    for file in &files {
        assert_ne!(std::fs::read(file).unwrap(), payload);
    }
    let entry: CachedReference =
        serde_json::from_slice(&std::fs::read(&entry_path).unwrap()).unwrap();
    let rec = entry
        .outputs
        .iter()
        .find(|o| o.path == "copied/deposit.dta")
        .unwrap();
    assert!(rec.digest_only && rec.sha256 == sha && rec.bytes == payload.len() as u64);

    // Reload: digest-only evidence, compared strictly by SHA-256 + byte length.
    let (hit, detail) = cache.load(slot, &key, &pinned);
    let hit = hit.unwrap_or_else(|| panic!("{detail}"));
    let evidence = &hit.outputs["copied/deposit.dta"];
    assert_eq!(
        parse_digest_only(evidence),
        Some((sha.clone(), payload.len() as u64))
    );
    assert_eq!(hit.outputs["results.csv"], b"a,b\n1,2\n".to_vec());
    let same = compare_output(slot, "copied/deposit.dta", evidence, &payload);
    assert!(same.passed, "{}", same.detail);
    let same = compare_output(
        slot,
        "copied/deposit.dta",
        evidence,
        &digest_only_marker(&sha, payload.len() as u64),
    );
    assert!(same.passed, "{}", same.detail);
    assert!(
        !compare_output(slot, "copied/deposit.dta", evidence, b"other bytes").passed,
        "different bytes never match a digest"
    );
    assert!(
        !compare_output(
            slot,
            "copied/deposit.dta",
            evidence,
            &digest_only_marker(&sha, payload.len() as u64 + 1)
        )
        .passed,
        "byte length is part of the evidence"
    );

    // Fail closed: an entry whose on-disk blob holds a pinned payload is rejected on reload.
    let mut leaky = entry.clone();
    for o in &mut leaky.outputs {
        if o.path == "copied/deposit.dta" {
            o.digest_only = false;
        }
    }
    let blob = dir
        .path()
        .join(format!("v{REF_CAPTURE_SCHEMA_VERSION}"))
        .join("blobs")
        .join(&sha[..2])
        .join(&sha);
    std::fs::create_dir_all(blob.parent().unwrap()).unwrap();
    std::fs::write(&blob, &payload).unwrap();
    std::fs::write(&entry_path, serde_json::to_vec_pretty(&leaky).unwrap()).unwrap();
    let (hit, detail) = cache.load(slot, &key, &pinned);
    assert!(hit.is_none(), "a persisted payload blob is never loaded");
    assert!(detail.contains("pinned payload"), "{detail}");
}

// ---------------------------------------------------------------------------------------------
// Verifier P1 #1 (exact required paths / dataset rows) and P1 #2
// (intermediate required estimates observed by checkpoints)
// ---------------------------------------------------------------------------------------------

/// `capture` with `edit` applied to output `path` (`None` removes it) in place.
fn with_output(capture: &EngineCapture, path: &str, bytes: Option<Vec<u8>>) -> EngineCapture {
    let mut capture = capture.clone();
    match bytes {
        Some(b) => {
            capture.outputs.insert(path.to_string(), b);
        }
        None => {
            assert!(capture.outputs.remove(path).is_some(), "{path} present");
        }
    }
    capture
}

/// `capture` with `line` added to checkpoint `id`'s dump (or, for `None`, the terminal one).
fn with_dump_line(capture: &EngineCapture, id: Option<&str>, line: &str) -> EngineCapture {
    let mut capture = capture.clone();
    let bytes = match id {
        Some(id) => capture
            .checkpoints
            .get_mut(id)
            .expect("declared checkpoint"),
        None => capture.observables.get_mut(&1).expect("entrypoint 1"),
    };
    let text = String::from_utf8(bytes.clone()).unwrap();
    *bytes = text
        .replacen(OBS_END, &format!("{line}\n{OBS_END}"), 1)
        .into_bytes();
    capture
}

/// `slot` as the earlier verifier saw it: no checkpoints, no checkpoint requirements.
fn without_checkpoints(slot: &GauntletSlot) -> GauntletSlot {
    let mut slot = slot.clone();
    slot.checkpoints.clear();
    slot.required_checks.retain(|rc| rc.checkpoints.is_empty());
    slot
}

#[test]
fn review2_p1_1_exact_paths_and_rows_reject_the_three_bypasses() {
    let roster = roster();

    // 1. #19 with ONE posted RD row in both engines (the frozen script posts six).
    let s19 = roster.slot("#19").unwrap();
    let rows = s19
        .required_checks
        .iter()
        .find(|rc| rc.required_paths == ["postfile-results.dta"])
        .expect("#19 requires its posted dataset by exact path");
    assert_eq!(rows.exact_rows, Some(6));
    let full = satisfying_capture(s19, None);
    assert_eq!(
        dta_observation_count(&full.outputs["postfile-results.dta"]),
        Ok(6)
    );
    assert_eq!(settle(s19, &full, &full).status, SlotStatus::Pass);
    let one_row = with_output(&full, "postfile-results.dta", Some(dta_bytes(1, 0.0)));
    assert_eq!(
        dta_observation_count(&one_row.outputs["postfile-results.dta"]),
        Ok(1)
    );
    let row = settle(s19, &one_row, &one_row);
    assert_eq!(row.status, SlotStatus::Fail, "1 posted row MUST NOT PASS");
    assert!(
        row.checks
            .iter()
            .any(|c| c.kind == "dataset" && c.path == "postfile-results.dta" && c.passed),
        "the two identical 1-row datasets do compare equal..."
    );
    assert!(
        row.failures.iter().any(|f| f
            .contains("postfile-results.dta: stata-se has 1 rows (need exactly 6)")
            && f.contains("postfile-results.dta: rustata has 1 rows (need exactly 6)")),
        "...but the exact row count fails: {:?}",
        row.failures
    );
    // A row count drift in one engine fails too, as does digest-only evidence.
    assert_eq!(settle(s19, &full, &one_row).status, SlotStatus::Fail);
    let digest = with_output(
        &full,
        "postfile-results.dta",
        Some(digest_only_marker(&"d".repeat(64), 9015)),
    );
    let row = settle(s19, &digest, &digest);
    assert_eq!(row.status, SlotStatus::Fail);
    assert!(
        row.failures.iter().any(|f| f.contains("digest-only")),
        "{:?}",
        row.failures
    );

    // 2. #25 with g2_2013.svg absent from both captures and a duplicate g2_2012_copy.svg.
    let s25 = roster.slot("#25").unwrap();
    let full = satisfying_capture(s25, None);
    assert_eq!(settle(s25, &full, &full).status, SlotStatus::Pass);
    let g2012 = graph_export_path(1, "g2_2012");
    let copy = format!("{GRAPH_EXPORT_DIR}/e1_g2_2012_copy.svg");
    let swapped = with_output(
        &with_output(&full, &graph_export_path(1, "g2_2013"), None),
        &copy,
        Some(full.outputs[&g2012].clone()),
    );
    assert_eq!(
        swapped
            .outputs
            .keys()
            .filter(|p| p.starts_with(&format!("{GRAPH_EXPORT_DIR}/e1_g2_")))
            .count(),
        7,
        "the old prefix count is still 7"
    );
    let row = settle(s25, &swapped, &swapped);
    assert_eq!(
        row.status,
        SlotStatus::Fail,
        "a _copy MUST NOT stand in for g2_2013"
    );
    assert!(
        row.failures
            .iter()
            .any(|f| f.starts_with("required expected_outputs[1]")
                && f.contains("6/7 exact paths")
                && f.contains("e1_g2_2013.svg")),
        "{:?}",
        row.failures
    );

    // 3. #23 with oster_idset_4_copy.png in place of oster_idset_5.png.
    let s23 = roster.slot("#23").unwrap();
    let full = satisfying_capture(s23, None);
    assert_eq!(settle(s23, &full, &full).status, SlotStatus::Pass);
    let swapped = with_output(
        &with_output(&full, "vignette/oster_idset_5.png", None),
        "vignette/oster_idset_4_copy.png",
        Some(full.outputs["vignette/oster_idset_4.png"].clone()),
    );
    let row = settle(s23, &swapped, &swapped);
    assert_eq!(
        row.status,
        SlotStatus::Fail,
        "a _copy MUST NOT stand in for oster_idset_5"
    );
    assert!(
        row.failures
            .iter()
            .any(|f| f.contains("10/11 exact paths") && f.contains("oster_idset_5.png")),
        "{:?}",
        row.failures
    );
    // A required path only one engine produced fails as well.
    let row = settle(s23, &full, &swapped);
    assert_eq!(row.status, SlotStatus::Fail);
}

#[test]
fn every_required_output_is_an_exact_path() {
    let roster = roster();
    let paths = |id: &str, kind: RequiredCheckKind| -> Vec<String> {
        roster
            .slot(id)
            .unwrap()
            .required_checks
            .iter()
            .filter(|rc| rc.kind == kind)
            .flat_map(|rc| rc.required_paths.clone())
            .collect()
    };
    assert_eq!(
        paths("#11", RequiredCheckKind::Figure),
        [
            "replication package/outputs/Figure 1.pdf",
            "replication package/outputs/Figure1.gph"
        ]
    );
    let mut want23: Vec<String> = (1..=4)
        .map(|n| format!("vignette/dmp_bounds_{n}.png"))
        .chain((1..=2).map(|n| format!("vignette/dmp_breakdown_{n}.png")))
        .chain((1..=5).map(|n| format!("vignette/oster_idset_{n}.png")))
        .collect();
    let mut got23 = paths("#23", RequiredCheckKind::Figure);
    want23.sort();
    got23.sort();
    assert_eq!(got23, want23);
    assert_eq!(paths("#13", RequiredCheckKind::Table).len(), 22);
    assert_eq!(paths("#13", RequiredCheckKind::Figure).len(), 8);
    assert_eq!(paths("#16", RequiredCheckKind::Table).len(), 3);
    assert_eq!(paths("#17", RequiredCheckKind::Table).len(), 20);
    assert_eq!(paths("#17", RequiredCheckKind::Figure).len(), 14);
    assert_eq!(paths("#27", RequiredCheckKind::Figure).len(), 7);
    let s27 = roster.slot("#27").unwrap();
    assert!(s27.required_checks.iter().any(|rc| {
        rc.required_paths == ["data/sreg_output/sreg_results.dta"] && rc.exact_rows == Some(37)
    }));
}

#[test]
fn review2_p1_2_checkpoints_reject_the_two_intermediate_bypasses() {
    let roster = roster();

    // 1. #25: an earlier bootstrap SE 0.10 (stata-se) vs 0.90 (rustata), both ending at 0.25.
    let s25 = roster.slot("#25").unwrap();
    let full = satisfying_capture(s25, None);
    let fixture = |early_se: &str| {
        let c = with_dump_line(&full, Some("sdid_ot_bs"), &format!("e(se) {early_se}"));
        with_dump_line(&c, None, "e(se) 2.5000000000000000e-01")
    };
    let reference = fixture("1.0000000000000001e-01");
    let candidate = fixture("9.0000000000000002e-01");
    assert_eq!(
        settle(&without_checkpoints(s25), &reference, &candidate).status,
        SlotStatus::Pass,
        "the pre-Review #2 verifier (terminal e() only) passed this fixture"
    );
    let row = settle(s25, &reference, &candidate);
    assert_eq!(
        row.status,
        SlotStatus::Fail,
        "an earlier SE drift MUST FAIL"
    );
    assert!(
        row.failures
            .iter()
            .any(|f| f.starts_with("checkpoint __gauntlet_chk_sdid_ot_bs.txt")),
        "{:?}",
        row.failures
    );
    assert_eq!(settle(s25, &reference, &reference).status, SlotStatus::Pass);
    // Every bootstrap / placebo / jackknife specification is observed the same way.
    for id in [
        "sdid_ot_pl",
        "sdid_ot_jk",
        "sdid_st_bs",
        "sdid_st_pl",
        "sdid_st_jk",
        "sdid_st_jk_proj",
    ] {
        let drifted = with_dump_line(&reference, Some(id), "e(se) 9.0000000000000002e-01");
        let base = with_dump_line(&reference, Some(id), "e(se) 1.0000000000000001e-01");
        assert_eq!(
            settle(s25, &base, &drifted).status,
            SlotStatus::Fail,
            "{id}"
        );
    }
    // An unobserved (missing) or re-executed checkpoint fails closed too.
    let mut missing = reference.clone();
    missing.checkpoints.remove("sdid_ot_bs");
    let row = settle(s25, &reference, &missing);
    assert_eq!(row.status, SlotStatus::Fail);
    assert!(
        row.failures
            .iter()
            .any(|f| f.contains("rustata wrote no checkpoint sdid_ot_bs")),
        "{:?}",
        row.failures
    );
    let mut repeated = reference.clone();
    repeated.checkpoints.insert(
        "sdid_ot_bs".to_string(),
        format!("{CHECKPOINT_REPEATED}\n").into_bytes(),
    );
    let row = settle(s25, &repeated, &repeated);
    assert_eq!(row.status, SlotStatus::Fail);
    assert!(
        row.failures
            .iter()
            .any(|f| f.contains("ran more than once")),
        "{:?}",
        row.failures
    );

    // 2. #11: matching Figure 1 + final did_multiplegt_dyn e(), missing / wrong LP weights.
    let s11 = roster.slot("#11").unwrap();
    let full = satisfying_capture(s11, None);
    assert_eq!(settle(s11, &full, &full).status, SlotStatus::Pass);
    let lp = |cells: &[&str]| -> Vec<u8> { observation(cells) };
    let real = lp(&[
        "r(StatTotal)[1,1]   2.5900000000000000e+03",
        "r(StatTotal)[2,1]   1.0000000000000000e+00",
    ]);
    let wrong = lp(&[
        "r(StatTotal)[1,1]   2.5900000000000000e+03",
        "r(StatTotal)[2,1]   0.0000000000000000e+00",
    ]);
    let all_missing = lp(&["r(StatTotal)[1,1] .", "r(StatTotal)[2,1] ."]);
    let mut reference = full.clone();
    reference
        .checkpoints
        .insert("lp_weights".to_string(), real.clone());
    let mut absent = full.clone();
    absent.checkpoints.remove("lp_weights");
    let mut zero = full.clone();
    zero.checkpoints.insert("lp_weights".to_string(), wrong);
    let mut missing_both = full.clone();
    missing_both
        .checkpoints
        .insert("lp_weights".to_string(), all_missing);
    // The earlier verifier passed every one of these: only EOF of 3_Figure 1.do was seen.
    for candidate in [&absent, &zero] {
        assert_eq!(
            settle(&without_checkpoints(s11), &reference, candidate).status,
            SlotStatus::Pass
        );
        let row = settle(s11, &reference, candidate);
        assert_eq!(
            row.status,
            SlotStatus::Fail,
            "missing / wrong LP weights MUST FAIL"
        );
        assert!(
            row.failures
                .iter()
                .any(|f| f.starts_with("checkpoint __gauntlet_chk_lp_weights.txt")),
            "{:?}",
            row.failures
        );
    }
    let row = settle(s11, &missing_both, &missing_both);
    assert_eq!(
        row.status,
        SlotStatus::Fail,
        "missing LP weights in BOTH engines MUST FAIL"
    );
    assert!(
        row.failures
            .iter()
            .any(|f| f.starts_with("required expected_outputs[0]") && f.contains("lp_weights=0")),
        "{:?}",
        row.failures
    );
}

#[test]
fn checkpoints_back_every_intermediate_required_estimate() {
    let roster = roster();
    let ids = |slot: &GauntletSlot| -> Vec<String> {
        slot.checkpoints.iter().map(|c| c.id.clone()).collect()
    };
    let requires = |slot: &GauntletSlot, prefix: &str, id: &str| {
        slot.required_checks.iter().any(|rc| {
            rc.prefix == prefix && rc.min_count >= 1 && rc.checkpoints.iter().any(|c| c == id)
        })
    };
    // #25: every design x VCE x covariate specification of sdidExamples.do.
    let s25 = roster.slot("#25").unwrap();
    let all25 = ids(s25);
    assert_eq!(all25.len(), 18);
    for design in ["ot", "st"] {
        for vce in ["bs", "pl", "jk"] {
            for cov in ["", "_cov", "_proj"] {
                let id = format!("sdid_{design}_{vce}{cov}");
                assert!(all25.contains(&id), "{id}");
                for prefix in ["e(ATT)", "e(se)", "e(V)"] {
                    assert!(requires(s25, prefix, &id), "#25 {id} {prefix}");
                }
            }
        }
    }
    assert!(
        s25.checkpoints
            .iter()
            .all(|c| c.results == CheckpointResults::E)
    );
    // #11: the LP weights tables (statistics under `_return hold`) and every Figure 1 estimation.
    let s11 = roster.slot("#11").unwrap();
    let lp = s11
        .checkpoints
        .iter()
        .find(|c| c.id == "lp_weights")
        .unwrap();
    assert_eq!(
        lp.file,
        "replication package/dofiles/2_LP weights analysis.do"
    );
    assert_eq!(lp.results, CheckpointResults::R);
    assert_eq!(lp.statistics.len(), 1);
    assert!(lp.statistics[0].starts_with("quietly tabstat w1_lp "));
    assert!(lp.statistics[0].ends_with(", statistics(count sum mean min max sd) save"));
    for var in ["w9_lp", "posW_1", "posW_9", "negW_1", "negW_9"] {
        assert!(lp.statistics[0].contains(&format!(" {var}")), "{var}");
    }
    let lp_req = s11
        .required_checks
        .iter()
        .find(|rc| rc.checkpoints == ["lp_weights"])
        .unwrap();
    assert_eq!(lp_req.expected_output, 0, "the LP weights tables");
    assert_eq!(lp_req.prefix, "r(StatTotal)");
    for id in [
        "did_loan_placebo",
        "did_price_placebo",
        "did_price_normalized",
        "did_loan_normalized",
    ] {
        assert!(requires(s11, "e(Effect_", id), "{id}");
        assert!(requires(s11, "e(se_effect_", id), "{id}");
    }
    // #23: every regsensitivity analysis before the terminal one.
    let s23 = roster.slot("#23").unwrap();
    assert!(ids(s23).len() >= 17, "{:?}", ids(s23));
    // Single-estimation (#24) and dataset-backed (#19) slots need none.
    assert!(roster.slot("#24").unwrap().checkpoints.is_empty());
    assert!(roster.slot("#19").unwrap().checkpoints.is_empty());
}

/// A checkpoint on line `line` of the test do-file below.
fn test_checkpoint(id: &str, line: usize, results: CheckpointResults) -> ObservationCheckpoint {
    let lines: Vec<&str> = CHECKPOINT_DO.lines().collect();
    ObservationCheckpoint {
        id: id.to_string(),
        file: "a.do".to_string(),
        file_sha256: sha256_hex(CHECKPOINT_DO.as_bytes()),
        after_line: line,
        anchor_sha256: lines_sha256(&[lines[line - 1]]),
        results,
        statistics: Vec::new(),
        reason: "test".to_string(),
    }
}

const CHECKPOINT_DO: &str = "sysuse auto\r\nregress price mpg\r\nsummarize price\r\n#delimit ;\r\nreg price\r\n  weight;\r\n#delimit cr\r\nlocal a = 1 ///\r\n  + 2\r\ndisplay `a'\r\n";

#[test]
fn checkpoints_insert_at_pinned_anchors_and_preserve_state() {
    let src = CHECKPOINT_DO.as_bytes();
    let mut ck = test_checkpoint("reg_e", 2, CheckpointResults::E);
    let mut stats = test_checkpoint("sum_r", 3, CheckpointResults::R);
    stats.statistics = vec!["quietly tabstat price, statistics(count mean) save".to_string()];
    let out =
        String::from_utf8(apply_file_edits(src, &[], &[&ck, &stats], STAGE_ROOT_GLOBAL).unwrap())
            .unwrap();
    let lines: Vec<&str> = out.split("\r\n").collect();
    assert!(
        out.contains("\r\n_return hold __g_ckr\r\n"),
        "CRLF preserved"
    );
    assert_eq!(lines[1], "regress price mpg");
    let block: Vec<String> = checkpoint_block(&ck);
    assert_eq!(
        &lines[2..2 + block.len()],
        block.as_slice(),
        "inserted right after line 2"
    );
    assert_eq!(
        lines[2 + block.len()],
        "summarize price",
        "original line 3 follows"
    );
    let text = block.join("\n");
    // r() held before anything runs and restored exactly afterwards; _rc re-established; the
    // dump goes to the stage-root file; a re-execution poisons it.
    let pos = |needle: &str| {
        text.find(needle)
            .unwrap_or_else(|| panic!("{needle}: {text}"))
    };
    assert!(pos("local __g_ckrc = _rc") < pos("_return hold __g_ckr\n"));
    assert!(pos("_return hold __g_ckr\n") < pos("_return restore __g_ckr, hold"));
    assert!(pos("_return restore __g_ckr, hold") < pos(OBS_BEGIN));
    assert!(pos(OBS_END) < text.rfind("_return restore __g_ckr\n").unwrap());
    assert!(text.rfind("_return restore __g_ckr\n").unwrap() < pos("capture error `__g_ckrc'"));
    assert!(text.contains("`\"${RUSTATA_STAGE_ROOT}/__gauntlet_chk_reg_e.txt\"'"));
    assert!(text.contains(&format!("file write __g_ck \"{CHECKPOINT_REPEATED}\" _n")));
    assert!(text.contains("if \"${RUSTATA_GCK_reg_e}\" != \"\" {"));
    assert!(text.contains("global RUSTATA_GCK_reg_e 1"));
    assert!(text.contains("local __g_es : e(scalars)") && !text.contains("r(scalars)"));
    assert!(
        !text.contains("_estimates") && !text.contains("ereturn"),
        "e() is only read"
    );
    let stats_text = checkpoint_block(&stats).join("\n");
    assert!(stats_text.contains("r(scalars)") && !stats_text.contains("e(scalars)"));
    assert!(
        stats_text.find("quietly tabstat price").unwrap() < stats_text.find("r(scalars)").unwrap(),
        "statistics run before the dump reads r()"
    );
    assert_eq!(checkpoint_file("reg_e"), "__gauntlet_chk_reg_e.txt");

    // Patches keep addressing ORIGINAL line numbers around an insertion.
    let patch = LinePatch {
        file: "a.do".to_string(),
        first_line: 1,
        last_line: 1,
        original_sha256: lines_sha256(&["sysuse auto"]),
        action: PatchAction::Replace {
            lines: vec!["* [AIE-106] a".to_string(), "* [AIE-106] b".to_string()],
        },
        kind: PatchKind::PathNormalization,
        exclusion_index: None,
        reason: "test".to_string(),
    };
    let patched =
        String::from_utf8(apply_file_edits(src, &[&patch], &[&ck], STAGE_ROOT_GLOBAL).unwrap())
            .unwrap();
    assert!(patched.starts_with("* [AIE-106] a\r\n* [AIE-106] b\r\nregress price mpg\r\n* [rustata gauntlet AIE-106 ObservationCheckpoint reg_e] begin"));

    // Fail closed: drifted file / anchor, an anchor under `#delimit ;`, on a `///` line, inside a
    // patch, out of range, or shared by two checkpoints.
    let err = |cks: &[&ObservationCheckpoint], patches: &[&LinePatch]| {
        apply_file_edits(src, patches, cks, STAGE_ROOT_GLOBAL).unwrap_err()
    };
    let mut drift = ck.clone();
    drift.file_sha256 = "0".repeat(64);
    assert!(err(&[&drift], &[]).contains("source drift"));
    let mut drift = ck.clone();
    drift.anchor_sha256 = lines_sha256(&["regress price weight"]);
    assert!(err(&[&drift], &[]).contains("source drift"));
    assert!(err(&[&test_checkpoint("d", 5, CheckpointResults::E)], &[]).contains("#delimit ;"));
    assert!(
        apply_file_edits(
            src,
            &[],
            &[&test_checkpoint("d", 7, CheckpointResults::E)],
            STAGE_ROOT_GLOBAL
        )
        .is_ok(),
        "after #delimit cr"
    );
    assert!(err(&[&test_checkpoint("c", 8, CheckpointResults::E)], &[]).contains("///"));
    assert!(
        err(&[&test_checkpoint("p", 1, CheckpointResults::E)], &[&patch])
            .contains("inside a line patch")
    );
    ck.after_line = 99;
    assert!(err(&[&ck], &[]).contains("out of range"));
    let twin = test_checkpoint("twin", 2, CheckpointResults::R);
    let again = test_checkpoint("again", 2, CheckpointResults::E);
    assert!(err(&[&twin, &again], &[]).contains("two checkpoints"));
}

#[test]
fn tracked_checkpoints_render_valid_guarded_blocks() {
    let roster = roster();
    let mut total = 0;
    for slot in &roster.slots {
        for ck in &slot.checkpoints {
            total += 1;
            let block = checkpoint_block(ck).join("\n");
            let global = format!("RUSTATA_GCK_{}", ck.id);
            assert!(global.len() <= 32, "{}: {global} is a Stata name", slot.id);
            assert!(block.contains(&format!("global {global} 1")));
            assert!(block.contains(&checkpoint_file(&ck.id)));
            for line in &ck.statistics {
                assert!(block.contains(line.as_str()));
            }
        }
    }
    assert!(total >= 4 + 1 + 8 + 17 + 18, "{total} checkpoints");
    // When the deposit cache is provisioned, the staged #20 do-file carries all 8 blocks right
    // after the pinned rdperm lines (no network: staging only verifies cached pins).
    let slot = roster.slot("#20").unwrap();
    let Ok(cache) = gauntlet_cache_root() else {
        return;
    };
    let dir = tempfile::tempdir().unwrap();
    if stage_slot(&roster, slot, &cache, dir.path()).is_err() {
        eprintln!("#20 deposit not provisioned on this host; staging check skipped");
        return;
    }
    let staged =
        std::fs::read_to_string(dir.path().join("v.4.0.0/rdperm_v400/rdperm_example.do")).unwrap();
    for ck in &slot.checkpoints {
        assert_eq!(
            staged
                .matches(&format!("ObservationCheckpoint {}] begin", ck.id))
                .count(),
            1,
            "{}",
            ck.id
        );
    }
    let lines: Vec<&str> = staged.lines().collect();
    let first = lines
        .iter()
        .position(|l| l.contains("ObservationCheckpoint rdperm_demshareprev] begin"))
        .unwrap();
    assert!(
        lines[first - 1].starts_with("rdperm "),
        "{}",
        lines[first - 1]
    );
}

#[test]
fn checkpoint_dumps_are_cached_and_required_fail_closed() {
    let roster = roster();
    let slot = roster.slot("#20").unwrap();
    let pinned = roster.pinned_payloads();
    let clean = satisfying_capture(slot, None);
    assert_eq!(clean.checkpoints.len(), 8);
    assert!(uncacheable_reason(slot, &clean).is_none());
    let mut missing = clean.clone();
    missing.checkpoints.remove("rdperm_joint_max");
    assert!(
        uncacheable_reason(slot, &missing)
            .unwrap_or_default()
            .contains("reference wrote no checkpoint rdperm_joint_max")
    );
    let mut repeated = clean.clone();
    repeated.checkpoints.insert(
        "rdperm_joint_max".to_string(),
        format!("{CHECKPOINT_REPEATED}\n").into_bytes(),
    );
    assert!(
        uncacheable_reason(slot, &repeated)
            .unwrap_or_default()
            .contains("ran more than once")
    );
    let mut undeclared = clean.clone();
    undeclared
        .checkpoints
        .insert("nosuch".to_string(), observation(&[]));
    assert!(
        uncacheable_reason(slot, &undeclared)
            .unwrap_or_default()
            .contains("undeclared checkpoint nosuch")
    );

    let dir = tempfile::tempdir().unwrap();
    let cache = GauntletRefCache::at(dir.path(), false);
    let key = "k".repeat(64);
    let err = cache.store(slot, &key, &missing, &pinned).unwrap_err();
    assert!(err.contains("no checkpoint"), "{err}");
    cache.store(slot, &key, &clean, &pinned).unwrap();
    let (hit, detail) = cache.load(slot, &key, &pinned);
    let hit = hit.unwrap_or_else(|| panic!("{detail}"));
    assert_eq!(hit.checkpoints, clean.checkpoints);
    // A reload that lost a checkpoint record is a miss, never a hit without it.
    let entry_path = cache.entry_path(&slot.id).unwrap();
    let mut entry: CachedReference =
        serde_json::from_slice(&std::fs::read(&entry_path).unwrap()).unwrap();
    assert_eq!(entry.checkpoints.len(), 8);
    entry
        .checkpoints
        .retain(|r| r.path != "__gauntlet_chk_rdperm_joint_max.txt");
    std::fs::write(&entry_path, serde_json::to_vec_pretty(&entry).unwrap()).unwrap();
    let (hit, detail) = cache.load(slot, &key, &pinned);
    assert!(hit.is_none());
    assert!(
        detail.contains("no checkpoint rdperm_joint_max"),
        "{detail}"
    );
}

#[test]
fn checkpoint_validation_fails_closed() {
    let base = roster();
    let edit = |id: &str, f: &dyn Fn(&mut GauntletSlot)| {
        let mut r = base.clone();
        f(r.slots.iter_mut().find(|s| s.id == id).unwrap());
        r.problems()
    };
    let has = |problems: Vec<String>, needle: &str| {
        assert!(
            problems.iter().any(|p| p.contains(needle)),
            "{needle}: {problems:?}"
        );
    };
    has(
        edit("#20", &|s| {
            s.required_checks[0].checkpoints.push("nosuch".to_string());
        }),
        "unknown checkpoint \"nosuch\"",
    );
    has(
        edit("#20", &|s| {
            s.required_checks.retain(|rc| rc.checkpoints.is_empty())
        }),
        "checkpoint rdperm_demshareprev backs no required check",
    );
    has(
        edit("#20", &|s| s.checkpoints[0].id = "Bad-Id".to_string()),
        "must be [a-z][a-z0-9_]*",
    );
    has(
        edit("#20", &|s| s.checkpoints[0].id = "x".repeat(21)),
        "at most 20 characters",
    );
    has(
        edit("#20", &|s| {
            s.checkpoints[1].id = s.checkpoints[0].id.clone()
        }),
        "declared twice",
    );
    has(
        edit("#11", &|s| {
            s.checkpoints[0].statistics = vec!["regress y x".to_string()];
        }),
        "not a single quietly tabstat / summarize command",
    );
    has(
        edit("#11", &|s| {
            s.checkpoints[0].statistics = vec!["quietly tabstat x } y".to_string()];
        }),
        "not a single quietly tabstat / summarize command",
    );
    has(
        edit("#11", &|s| {
            let ck = s
                .checkpoints
                .iter_mut()
                .find(|c| c.id == "did_loan_normalized")
                .unwrap();
            ck.after_line = 269; // the pinned cleanplots scheme patch
        }),
        "is inside a line patch",
    );
    has(
        edit("#25", &|s| {
            s.checkpoints[1].after_line = s.checkpoints[0].after_line
        }),
        "a second checkpoint at sdidExamples.do:19",
    );
    has(
        edit("#25", &|s| {
            s.checkpoints[0].file = "sdidExamples.ado".to_string()
        }),
        "must be a staged .do file",
    );
    has(
        edit("#25", &|s| s.checkpoints[0].file_sha256 = "e".repeat(64)),
        "pinned to two different original digests",
    );
    has(
        edit("#25", &|s| {
            s.checkpoints[0].anchor_sha256 = "nothex".to_string()
        }),
        "bad file / anchor pin",
    );
    has(
        edit("#25", &|s| s.checkpoints[0].reason = " ".to_string()),
        "no reason",
    );
    // A checkpoint dump never satisfies a requirement whose checkpoint check failed.
    let slot = base.slot("#20").unwrap();
    let full = satisfying_capture(slot, None);
    let drifted = with_checkpoint_edit(&full, "rdperm_demwinprev", "1.2500000000000000e+00", "1.3");
    let row = settle(slot, &full, &drifted);
    assert_eq!(row.status, SlotStatus::Fail);
    assert!(
        row.failures
            .iter()
            .any(|f| f.starts_with("required expected_outputs[0]")
                && f.contains("rdperm_demwinprev=0")),
        "{:?}",
        row.failures
    );
}

// ---------------------------------------------------------------------------------------------
// Live gauntlet
// ---------------------------------------------------------------------------------------------

fn live_enabled() -> bool {
    std::env::var("RUSTATA_STATA_MODE").is_ok_and(|v| v == "live")
        && std::env::var(ENV_GAUNTLET).is_ok_and(|v| v == "1")
}

/// Debugging aid (no engine runs): `RUSTATA_GAUNTLET_STAGE_SLOT=<id>` and
/// `RUSTATA_GAUNTLET_STAGE_DIR=<empty dir outside the workspace>` stage that slot exactly as the
/// live run does (pinned deposit, patches, private PLUS, harness do-file) and keep it, so one
/// entrypoint can be rerun by hand in either engine.
#[test]
fn stage_one_slot_for_debugging() {
    let (Ok(id), Ok(dir)) = (
        std::env::var("RUSTATA_GAUNTLET_STAGE_SLOT"),
        std::env::var("RUSTATA_GAUNTLET_STAGE_DIR"),
    ) else {
        return;
    };
    let roster = roster();
    let slot = roster
        .slots
        .iter()
        .find(|s| s.id == id)
        .unwrap_or_else(|| panic!("no slot {id}"));
    let dir = PathBuf::from(dir);
    let workspace = rustata_stata_test::bundles::workspace_root();
    assert!(!dir.starts_with(&workspace), "stage outside the workspace");
    std::fs::create_dir_all(&dir).expect("stage dir");
    assert!(
        std::fs::read_dir(&dir).expect("stage dir").next().is_none(),
        "stage dir must start empty"
    );
    let cache = gauntlet_cache_root().expect("gauntlet cache root");
    let mut pacer =
        rustata_stata_test::bundles::Pacer::new(rustata_stata_test::bundles::DATAVERSE_PACING);
    rustata_stata_test::gauntlet_w2::provision_slot(&roster, slot, &cache, &mut pacer, |m| {
        eprintln!("[gauntlet] {m}");
    })
    .expect("provision the slot");
    stage_slot(&roster, slot, &cache, &dir).expect("stage the slot");
    std::fs::write(dir.join("__gauntlet_harness.do"), harness_script(slot)).expect("harness");
    eprintln!("[gauntlet] staged {id} at {}", dir.display());
}

#[test]
fn live_papers_11_30_gauntlet() {
    if !live_enabled() {
        eprintln!(
            "skipping: set RUSTATA_STATA_MODE=live and {ENV_GAUNTLET}=1 for the live gauntlet"
        );
        return;
    }
    let roster = roster();
    let workspace = rustata_stata_test::bundles::workspace_root();
    let target = report_target_dir();
    let rustata_release = release_binary_path(&target);
    let release_binary = release_binary_evidence(&rustata_release, &workspace)
        .expect("release rustata-cli evidence (cargo build --release --locked -p rustata-cli)");
    assert!(
        release_binary.fresh,
        "release rustata-cli is stale: {:?}",
        release_binary.stale_inputs
    );
    let stata = LocalStataEngine::from_env().expect("local stata-se");
    let stata_identity = StataSeIdentity::probe(&stata).map_err(|e| e.to_string());
    let filter = std::env::var(ENV_GAUNTLET_FILTER)
        .ok()
        .filter(|v| !v.trim().is_empty())
        .map(|raw| parse_filter(&raw).expect("valid RUSTATA_GAUNTLET_FILTER"));
    let settings = ReplicationSettings::from_env().expect("parity job settings");
    let run = GauntletRun {
        roster: &roster,
        cache_root: gauntlet_cache_root().expect("gauntlet cache root"),
        binaries: GauntletBinaries {
            stata_se: stata.binary().to_path_buf(),
            rustata_release,
        },
        ref_cache: GauntletRefCache::from_env().expect("gauntlet reference cache"),
        stata_identity,
        release_binary,
        git: git_evidence(&workspace).expect("git evidence"),
        jobs: settings.jobs,
        filter,
        diagnostics_dir: Some(target.join("gauntlet-papers-11-30-logs")),
    };
    let report = run_gauntlet(&run);
    let (json, md) = write_report(&report, &target).expect("write the gauntlet report");
    eprintln!("[gauntlet] {}", report.scoreboard.headline());
    eprintln!("[gauntlet] report: {} / {}", json.display(), md.display());
    for row in &report.slots {
        eprintln!(
            "[gauntlet] {:>3} {:<7} {:?}{}",
            row.id,
            if row.canary { "canary" } else { "" },
            row.status,
            row.blocker.as_ref().map_or_else(
                || row.failures.first().map_or_else(String::new, |f| format!(
                    " — {}",
                    f.chars().take(200).collect::<String>()
                )),
                |b| format!(" — {:?} at {}:{}", b.kind, b.file, b.line)
            )
        );
    }
    let problems = report.problems();
    assert!(
        problems.is_empty(),
        "gauntlet report is not well-formed: {problems:#?}"
    );
    assert_eq!(report.engine_threads_per_capture, 1);
    assert_eq!(report.scoreboard.original_total, 20);
    assert_eq!(report.scoreboard.reserve_total, 3);
    assert_eq!(report.scoreboard.canary_total, 5);
    if report.filtered {
        assert!(!report.full_denominator);
    } else {
        assert!(
            report.full_denominator,
            "an unfiltered run covers all 23 rows"
        );
        assert_eq!(report.slots.len(), 23);
    }
}
