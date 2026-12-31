//! Offline unit & integration tests for the two-tier Rustata Crater corpus harness:
//! - Deterministic 75/25 `SHA256(doi + fixed_salt)` Dev / Sealed Hold-Out partition
//! - Strict Hold-Out firewall enforcement & aggregate-only blind checkpoint redaction
//! - Tier A static parser, command/SSC frequency, journal/year breakdown, and 6 footgun detectors
//! - Tier B entrypoint discovery, root-path binding, failure taxonomy, clustering, and report I/O

use std::collections::BTreeMap;

use rustata_stata_test::crater::{
    BlindHoldOutCheckpoint, CraterReport, ENV_CRATER_SPLIT_SALT, HoldOutFirewall, LicenseKind,
    LockedPartition, SpeedupSummary, Split, assign_split,
    census::{
        analyze_script, canonicalize_command, classify_ssc_command, run_tier_a_census_with_salt,
    },
    doi_slug,
    ingest::{deposit_has_data_payload, deposit_has_extracted_data_payload, seed_local_deposit},
    normalize_doi, render_crater_markdown, resolve_default_ssc_plus_dir,
    runner::{
        DevOutcome, DevRunReport, FailureCluster, HoldOutRawOutcome, MechanicalTransform,
        QualificationRecord, QualificationReport, StataQualCategory, classify_stata_failure,
        diff_output_files, discover_entrypoint, eval_blind_holdout_with_cache,
        normalize_failure_signature, prepare_staged_deposit, qualify_tier_b_with_cache,
        run_dev_split_with_cache,
    },
    ssc_stage::{StageSscConfig, list_staged_ssc_packages, stage_ssc_packages},
    write_crater_report,
};
use rustata_stata_test::report::{EngineClocks, PaperClocks, PaperEnd, PaperTime, TimingBasis};

/// Synthetic partition salt: tests never read the host's real split salt.
const TEST_SPLIT_SALT: &str = "test-synthetic-split-salt-v0";

/// Graphs are checked for the format of Stata's file, not for the one its name says: `graph save
/// fig.pdf` writes a saved graph. The files of Rustata are real ones.
#[test]
fn graph_files_are_checked_for_the_format_of_the_reference() {
    let dir = tempfile::tempdir().unwrap();
    let script = "set obs 9\ngenerate x = _n\ntwoway scatter x x, saving(saved.png)\n\
        graph save saved.pdf\ngraph export real.pdf\ngraph export real.png\ngraph export real.jpg\n";
    rustata_kernel::StataSession::new(dir.path())
        .run_script(script)
        .unwrap();
    let file = |name: &str| std::fs::read(dir.path().join(name)).unwrap();
    let outcome = |name: &str, rustata: &[u8], stata: &[u8]| {
        let only = |bytes: &[u8]| BTreeMap::from([(name.to_string(), bytes.to_vec())]);
        diff_output_files(&only(rustata), &only(stata))
    };
    let saved = file("saved.pdf");
    let half = &saved[..saved.len() / 2];
    for stata in [
        &b"StataFileTM:00001:01000:LiveGPH:                       :"[..],
        b"\x81\x84\x24\x02\x94\x20\x01\x94\x21\x00\x00",
        b"\x81\x84\x08\x02\x94\x20\x00\x94\x21\x01\x00",
    ] {
        for ext in ["pdf", "png", "emf", "eps", "svg", "jpg", "tif"] {
            let name = format!("f.{ext}");
            assert_eq!(outcome(&name, &saved, stata), Ok(1));
            assert_eq!(outcome(&name, &file("saved.png"), stata), Ok(1));
            for rustata in [
                &b""[..],
                b"RUSTATA-GPH 1\n",
                b"RUSTATA-GPH 1\n{}",
                b"RUSTATA-GPH 1\n{\"x\":1}",
                half,
                stata,
                &file("real.pdf"),
                &file("real.jpg"),
            ] {
                let error = Err(format!("invalid_gph:{name}"));
                assert_eq!(outcome(&name, rustata, stata), error);
            }
        }
    }
    let jpeg = b"\xff\xd8\xff\xe0\x00\x10JFIF\x00";
    for (name, stata, kind) in [
        ("real.pdf", &b"%PDF-1.3\n"[..], "invalid_pdf"),
        ("real.png", b"\x89PNG\r\n\x1a\n", "invalid_png"),
        ("real.jpg", jpeg, "invalid_jpg"),
        ("real.jpeg", jpeg, "invalid_jpg"),
    ] {
        let real = file(&name.replace("jpeg", "jpg"));
        assert_eq!(outcome(name, &real, stata), Ok(1));
        for rustata in [&b""[..], &real[..40], &real[1..], &saved] {
            let error = Err(format!("{kind}:{name}"));
            assert_eq!(outcome(name, rustata, stata), error);
        }
    }
    let real = file("real.jpg");
    let cut = outcome("f.jpg", &real[..real.len() - 2], jpeg);
    assert_eq!(cut, Err("invalid_jpg:f.jpg".to_string()));
    // A picture that is only copied: short, or with bytes after its end mark.
    for copied in [jpeg.to_vec(), [&real[..], b"\x00\x00"].concat()] {
        assert_eq!(outcome("f.jpg", &copied, &copied), Ok(1));
        let shorter = outcome("f.jpg", &copied[..copied.len() - 1], &copied);
        assert_eq!(shorter, Err("invalid_jpg:f.jpg".to_string()));
    }
    // Anything else under such a name is still compared byte for byte.
    let other = outcome("f.jpg", &real, b"\x00\x01\x02");
    assert_eq!(other, Err("binary_mismatch:f.jpg".to_string()));
}

#[test]
fn deterministic_sealed_75_25_split_and_firewall() {
    // Normalization invariance.
    let s1 = assign_split("10.7910/DVN/ABC123", TEST_SPLIT_SALT);
    let s2 = assign_split("doi:10.7910/dvn/abc123", TEST_SPLIT_SALT);
    let s3 = assign_split("https://doi.org/10.7910/DVN/ABC123", TEST_SPLIT_SALT);
    assert_eq!(s1, s2);
    assert_eq!(s2, s3);

    // Statistical balance over 2,000 distinct DOIs (~25% hold-out, ~75% dev).
    let dois: Vec<String> = (0..2000)
        .map(|i| format!("10.7910/DVN/PAPER{i:05}"))
        .collect();
    let part = LockedPartition::build(&dois, TEST_SPLIT_SALT);
    assert_eq!(part.qualified_total, 2000);
    assert_eq!(part.dev_dois.len() + part.holdout_dois.len(), 2000);
    let holdout_pct = (part.holdout_dois.len() as f64) * 100.0 / 2000.0;
    assert!(
        (21.0..=29.0).contains(&holdout_pct),
        "expected ~25% holdout, got {holdout_pct:.2}%"
    );

    // Strict firewall: every Dev DOI allowed, every Hold-Out DOI rejected.
    for d in part.dev_dois.iter().take(20) {
        assert!(HoldOutFirewall::assert_dev_allowed(&part, d).is_ok());
    }
    for h in part.holdout_dois.iter().take(20) {
        let err = HoldOutFirewall::assert_dev_allowed(&part, h)
            .expect_err("hold-out DOI must be rejected in Dev mode");
        assert!(err.contains("FIREWALL VIOLATION"));
    }

    // Blind Hold-Out checkpoint MUST contain ONLY aggregate counts/speedups/licenses,
    // never any individual DOI, script name, or error log.
    let raw_outcomes = vec![
        HoldOutRawOutcome {
            pass: true,
            rustata_ms: 100,
            stata_ms: 400,
            rustata_paper: None,
            stata_paper: None,
            license: LicenseKind::Cc0,
            is_v2_fresh: None,
            cohort_bucket: None,
        },
        HoldOutRawOutcome {
            pass: false,
            rustata_ms: 50,
            stata_ms: 200,
            rustata_paper: None,
            stata_paper: None,
            license: LicenseKind::CcBy,
            is_v2_fresh: None,
            cohort_bucket: None,
        },
        HoldOutRawOutcome {
            pass: true,
            rustata_ms: 200,
            stata_ms: 600,
            rustata_paper: None,
            stata_paper: None,
            license: LicenseKind::Cc0,
            is_v2_fresh: None,
            cohort_bucket: None,
        },
    ];
    let cp = HoldOutFirewall::summarize_blind_holdout("release-rc1", &raw_outcomes);
    assert!(cp.firewall_redacted);
    assert_eq!(cp.passed, 2);
    assert_eq!(cp.n_holdout, 3);
    assert!((cp.pass_rate - (2.0 / 3.0)).abs() < 1e-12);
    assert!((cp.speedup.aggregate - (1000.0 / 300.0)).abs() < 1e-12);
    let json = serde_json::to_string(&cp).unwrap();
    assert!(!json.contains("10.7910"));
    assert!(!json.contains("error"));
    assert!(!json.contains(".do"));
    assert_eq!(normalize_doi("DOI:10.1257/AER.2020"), "10.1257/aer.2020");
    assert_eq!(part.split_of(&part.holdout_dois[0]), Some(Split::HoldOut));
}

fn clocks(stata: (f64, Option<f64>), rustata: (f64, Option<f64>)) -> PaperClocks {
    let engine = |(process_ms, paper_ms)| EngineClocks {
        process_ms,
        paper_ms,
    };
    PaperClocks {
        stata: engine(stata),
        rustata: engine(rustata),
    }
}

/// A stata-se time that includes the Java start is never divided by a paper-only Rustata time.
#[test]
fn crater_speedups_compare_one_timing_basis() {
    let timed = [
        clocks((1_300.0, Some(100.0)), (60.0, Some(50.0))),
        clocks((21_200.0, Some(20_000.0)), (2_010.0, Some(2_000.0))),
        clocks((1_600.0, Some(400.0)), (110.0, Some(100.0))),
    ];
    let s = SpeedupSummary::from_clocks(&timed);
    assert_eq!(s.timing_basis, TimingBasis::PaperOnly);
    assert_eq!((s.count, s.papers_with_paper_time), (3, 3));
    assert_eq!((s.total_stata_ms, s.total_rustata_ms), (20_500, 2_150));
    assert!((s.median - 4.0).abs() < 1e-12, "{s:?}");
    assert!((s.aggregate - 20_500.0 / 2_150.0).abs() < 1e-12);
    let papers: Vec<usize> = s.by_paper_length.iter().map(|b| b.papers).collect();
    assert_eq!(papers, [2, 0, 1, 0]);
    assert!(SpeedupSummary::paper_only_subset(&timed).is_none());

    // One capture without a paper-only time moves the WHOLE summary to whole processes; the
    // papers that do have one are summarized separately.
    let mut mixed = timed;
    mixed[1].stata.paper_ms = None;
    let s = SpeedupSummary::from_clocks(&mixed);
    assert_eq!(s.timing_basis, TimingBasis::ProcessWall);
    assert_eq!((s.count, s.papers_with_paper_time), (3, 2));
    assert_eq!((s.total_stata_ms, s.total_rustata_ms), (24_100, 2_180));
    assert!((s.median - 1_600.0 / 110.0).abs() < 1e-12, "{s:?}");
    let papers: Vec<usize> = s.by_paper_length.iter().map(|b| b.papers).collect();
    assert_eq!(papers, [0, 2, 1, 0], "bucketed by the whole-process time");
    let subset = SpeedupSummary::paper_only_subset(&mixed).unwrap();
    assert_eq!(subset.timing_basis, TimingBasis::PaperOnly);
    assert_eq!((subset.total_stata_ms, subset.total_rustata_ms), (500, 150));

    // No capture has one.
    let old = timed.map(|mut c| {
        c.stata.paper_ms = None;
        c
    });
    let s = SpeedupSummary::from_clocks(&old);
    assert_eq!(s.timing_basis, TimingBasis::ProcessWall);
    assert_eq!((s.count, s.papers_with_paper_time), (3, 0));
    assert!(SpeedupSummary::paper_only_subset(&old).is_none());

    // The ratio of the totals is taken before they are rounded to milliseconds.
    let s = SpeedupSummary::from_clocks(&[clocks((1_000.0, Some(2.4)), (50.0, Some(1.4)))]);
    assert_eq!((s.total_stata_ms, s.total_rustata_ms), (2, 1));
    assert_eq!(Some(s.aggregate), s.by_paper_length[0].aggregate_speedup);

    let s = SpeedupSummary::from_clocks(&[]);
    assert_eq!((s.count, s.timing_basis), (0, TimingBasis::ProcessWall));
    assert_eq!(s.basis_label(), "none", "no paper, no basis");
}

#[test]
fn crater_report_states_basis_totals_and_paper_length() {
    let outcome = |stata_paper, rustata_paper, speedup| DevOutcome {
        doi: "10.1/a".into(),
        slug: doi_slug("10.1/a"),
        pass: true,
        rustata_rc: 0,
        rustata_ms: 60,
        stata_ms: 1_300,
        rustata_paper,
        stata_paper,
        timing_basis: TimingBasis::PaperOnly,
        speedup,
        failure_signature: None,
        static_missing_gt_traps: 0,
        files_compared: 1,
        deposit_files_compared: 1,
    };
    let time = |ms| {
        Some(PaperTime {
            ms,
            end: PaperEnd::DoneMarker,
        })
    };
    let report = |papers: &[PaperClocks], o: DevOutcome| CraterReport {
        schema_version: 1,
        threads: 1,
        tier_a: None,
        qualification: None,
        dev: Some(DevRunReport {
            schema_version: 1,
            threads: 1,
            total_dev: papers.len(),
            passed: papers.len(),
            pass_rate: 1.0,
            speedup: SpeedupSummary::from_clocks(papers),
            speedup_paper_only_subset: SpeedupSummary::paper_only_subset(papers),
            failure_clusters: Vec::new(),
            outcomes: vec![o],
        }),
        blind_holdout: Some(HoldOutFirewall::summarize_blind_holdout(
            "rc",
            &[HoldOutRawOutcome {
                pass: true,
                rustata_ms: 60,
                stata_ms: 1_300,
                rustata_paper: time(50.0),
                stata_paper: time(100.0),
                license: LicenseKind::Cc0,
                is_v2_fresh: None,
                cohort_bucket: None,
            }],
        )),
    };
    let timed = clocks((1_300.0, Some(100.0)), (60.0, Some(50.0)));
    let untimed = clocks((61_300.0, None), (1_000.0, Some(990.0)));

    let all_timed = report(&[timed], outcome(time(100.0), time(50.0), 2.0));
    let md = render_crater_markdown(&all_timed);
    assert!(
        md.contains("- 1-pass parity speedup vs `stata-se`, paper only time: median **2.00x**"),
        "{md}"
    );
    assert!(
        md.contains("- Total paper only time of those 1 passing papers: **0.1s** Stata vs **0.1s** Rustata (**2.00x**)"),
        "{md}"
    );
    assert!(
        md.contains("| stata-se time (paper only) | Papers |"),
        "{md}"
    );
    assert!(md.contains("| under 1 s | 1 | 0.10 | 0.05 | 2.00× | 2.00× |"));
    assert!(!md.contains("Not a paper-only figure"), "{md}");
    // The Hold-Out checkpoint states its basis but never a per-length breakdown, not even from a
    // checkpoint file that carries one.
    let mut tampered = all_timed.clone();
    let h = tampered.blind_holdout.as_mut().unwrap();
    assert_eq!(h.speedup.timing_basis, TimingBasis::PaperOnly);
    assert!((h.speedup.median - 2.0).abs() < 1e-12);
    assert!(h.speedup.by_paper_length.is_empty());
    h.speedup.by_paper_length = SpeedupSummary::from_clocks(&[timed]).by_paper_length;
    tampered.dev = None;
    let dir = tempfile::tempdir().unwrap();
    write_crater_report(&tampered, dir.path()).unwrap();
    for name in ["crater-report.json", "crater-report.md"] {
        let text = std::fs::read_to_string(dir.path().join(name)).unwrap();
        assert!(!text.contains("under 1 s"), "{name}: {text}");
    }

    // Without a passing paper there is no basis to state and no capture to blame.
    let md = render_crater_markdown(&report(&[], outcome(None, None, 0.0)));
    let dev = md.split("Blind Sealed Hold-Out").next().unwrap();
    assert!(dev.contains("none (no passing paper was timed)"), "{md}");
    assert!(!dev.contains("Not a paper-only figure"), "{md}");
    assert!(!dev.contains("whole process"), "{md}");

    let mixed = report(&[timed, untimed], outcome(time(100.0), time(50.0), 2.0));
    let md = render_crater_markdown(&mixed);
    assert!(
        md.contains("- 1-pass parity speedup vs `stata-se`, whole process time: median"),
        "{md}"
    );
    assert!(
        md.contains("**Not a paper-only figure:**")
            && md.contains("1 of 2 passing papers have a paper-only time in both engines"),
        "{md}"
    );
    assert!(md.contains("| stata-se time (whole process) | Papers |"));
    assert!(md.contains("Papers with a paper-only time in both engines:"));

    write_crater_report(&mixed, dir.path()).unwrap();
    let json = std::fs::read_to_string(dir.path().join("crater-report.json")).unwrap();
    let back: CraterReport = serde_json::from_str(&json).unwrap();
    let dev = back.dev.unwrap();
    assert_eq!(dev.speedup.timing_basis, TimingBasis::ProcessWall);
    assert_eq!(dev.speedup.by_paper_length.len(), 4);
    assert_eq!(dev.speedup_paper_only_subset.unwrap().count, 1);

    // A dev-report.json written before the paper-only clock: every basis reads as whole process.
    let mut old: serde_json::Value = serde_json::to_value(mixed.dev.unwrap()).unwrap();
    let object = |v: &mut serde_json::Value, keys: &[&str]| {
        for key in keys {
            assert!(v.as_object_mut().unwrap().remove(*key).is_some(), "{key}");
        }
    };
    object(&mut old, &["speedup_paper_only_subset"]);
    object(
        &mut old["speedup"],
        &["timing_basis", "papers_with_paper_time", "by_paper_length"],
    );
    object(
        &mut old["outcomes"][0],
        &["timing_basis", "stata_paper", "rustata_paper"],
    );
    let old: DevRunReport = serde_json::from_value(old).unwrap();
    assert_eq!(old.speedup.timing_basis, TimingBasis::ProcessWall);
    assert_eq!(old.outcomes[0].timing_basis, TimingBasis::ProcessWall);
    assert_eq!(
        old.outcomes[0].clocks().matched().unwrap().basis,
        TimingBasis::ProcessWall
    );
}

#[test]
fn tier_a_parser_command_ssc_and_six_footgun_census() {
    let script = r#"
global root "C:\Users\researcher\Dropbox\project"
use "$root/data.dta", clear
gen hh_id = _n * 1000000
gen double ok_id = _n * 1000000
gen u = runiform()
sort state
gen first_in_state = (_n == 1)
reg y x if income > 50000
reg y x if income > 50000 & !missing(income)
reghdfe y x, absorb(state year)
esttab using "table1.tex", replace
capture drop tmp_var
di "done without checking rc"
"#;

    let sc = analyze_script("test.do", script);
    assert!(sc.clean_parse);
    assert!(sc.command_count >= 12);
    assert_eq!(sc.command_counts.get("regress"), Some(&2));
    assert_eq!(sc.command_counts.get("generate"), Some(&4));
    assert_eq!(sc.ssc_counts.get("reghdfe"), Some(&1));
    assert_eq!(sc.ssc_counts.get("estout"), Some(&1));

    // Verify all 6 static footgun detectors fired accurately.
    assert_eq!(sc.footguns.hardcoded_abs_path, 1);
    assert_eq!(sc.footguns.if_gt_missing_trap, 1); // guarded second `reg` NOT flagged
    assert_eq!(sc.footguns.unstable_sort_before_order_dep, 1);
    assert_eq!(sc.footguns.default_float_id, 1); // `double ok_id` NOT flagged
    assert_eq!(sc.footguns.unseeded_random_or_sort, 1);
    assert_eq!(sc.footguns.silent_capture, 1);

    assert_eq!(canonicalize_command("reg"), "regress");
    assert_eq!(canonicalize_command("bys"), "bysort");
    assert_eq!(classify_ssc_command("gcollapse"), Some("gtools"));
    assert_eq!(classify_ssc_command("maptile"), Some("maptile"));

    // End-to-end Tier A directory census with journal & year breakdown (skipping non-script blobs).
    let tmp = tempfile::tempdir().unwrap();
    let src = tmp.path().join("src_dep");
    std::fs::create_dir_all(&src).unwrap();
    std::fs::write(src.join("master.do"), script).unwrap();
    std::fs::write(src.join("huge.dta"), b"NOT_COPIED_IN_TIER_A").unwrap();

    let tier_a = tmp.path().join("tier-a");
    let manifest = seed_local_deposit(
        &src,
        &tier_a,
        "10.7910/DVN/TEST01",
        "QJE",
        Some(2024),
        LicenseKind::Cc0,
        true,
    )
    .unwrap();
    assert_eq!(manifest.script_files, vec!["master.do"]);
    assert_eq!(manifest.all_files, vec!["master.do"]);
    assert!(!tier_a.join(&manifest.slug).join("huge.dta").exists());

    let report = run_tier_a_census_with_salt(&tier_a, TEST_SPLIT_SALT).unwrap();
    assert_eq!(report.deposits_scanned, 1);
    assert_eq!(report.scripts_parsed, 1);
    assert_eq!(report.scripts_clean, 1);
    assert_eq!(report.by_journal.get("QJE").unwrap().deposits, 1);
    assert_eq!(report.by_year.get("2024").unwrap().scripts, 1);
    assert_eq!(report.licenses.get("CC0"), Some(&1));
}

#[test]
fn tier_b_entrypoint_path_binding_taxonomy_clustering_and_report_io() {
    let tmp = tempfile::tempdir().unwrap();
    let dep = tmp.path().join("dep");
    std::fs::create_dir_all(dep.join("code")).unwrap();
    std::fs::write(dep.join("code/helper.do"), "di 1\n").unwrap();
    std::fs::write(
        dep.join("master.do"),
        "cd \"C:\\Users\\alice\\paper\"\nreg y x\n",
    )
    .unwrap();

    let entry = discover_entrypoint(&dep).expect("discover master.do");
    assert_eq!(entry.to_string_lossy(), "master.do");

    assert_eq!(
        classify_stata_failure(0, "", false),
        StataQualCategory::Pass
    );
    assert_eq!(
        classify_stata_failure(124, "", true),
        StataQualCategory::Timeout
    );
    assert_eq!(
        classify_stata_failure(601, "file C:\\Users\\foo\\bar.dta not found", false),
        StataQualCategory::HardcodedPath
    );
    assert_eq!(
        classify_stata_failure(601, "file raw_data.dta not found", false),
        StataQualCategory::MissingData
    );
    assert_eq!(
        classify_stata_failure(199, "command reghdfe is unrecognized", false),
        StataQualCategory::MissingSscPackage
    );
    assert_eq!(
        classify_stata_failure(198, "calling python script failed", false),
        StataQualCategory::NonStataDependency
    );

    assert_eq!(
        normalize_failure_signature(
            1,
            "run: error (r(199)): not implemented: xtabond2 (r(199))",
            None
        ),
        "r(199):not_implemented:xtabond2"
    );
    assert_eq!(
        normalize_failure_signature(0, "", Some("csv_mismatch:out.csv:row 2")),
        "diff:csv_mismatch"
    );
    assert_eq!(
        LicenseKind::normalize(Some("Creative Commons CC0 1.0 Public Domain Waiver")),
        LicenseKind::Cc0
    );
    assert_eq!(
        LicenseKind::normalize(Some("CC-BY-NC 4.0")),
        LicenseKind::CcByNc
    );

    let sp = SpeedupSummary::from_samples(&[2.0, 4.0, 6.0, 8.0], 2000, 500);
    assert_eq!(sp.count, 4);
    assert!((sp.aggregate - 4.0).abs() < 1e-12);
    assert!(sp.median >= 4.0 && sp.median <= 6.0);

    let full_report = CraterReport {
        schema_version: 1,
        threads: 1,
        tier_a: None,
        qualification: Some(QualificationReport {
            schema_version: 1,
            total_sampled: 4,
            qualified_count: 3,
            taxonomy_counts: BTreeMap::from([("pass".into(), 3), ("missing_data".into(), 1)]),
            licenses: BTreeMap::from([("CC0".into(), 4)]),
            partition: LockedPartition::build(
                &["10.1/a".into(), "10.1/b".into(), "10.1/c".into()],
                TEST_SPLIT_SALT,
            ),
            records: Vec::new(),
        }),
        dev: Some(DevRunReport {
            schema_version: 1,
            threads: 1,
            total_dev: 2,
            passed: 1,
            pass_rate: 0.5,
            speedup: sp.clone(),
            speedup_paper_only_subset: None,
            failure_clusters: vec![FailureCluster {
                signature: "r(199):not_implemented:xtabond2".into(),
                count: 1,
                sample_dois: vec!["10.1/a".into()],
            }],
            outcomes: Vec::new(),
        }),
        blind_holdout: Some(HoldOutFirewall::summarize_blind_holdout(
            "pilot",
            &[HoldOutRawOutcome {
                pass: true,
                rustata_ms: 100,
                stata_ms: 350,
                rustata_paper: None,
                stata_paper: None,
                license: LicenseKind::Cc0,
                is_v2_fresh: None,
                cohort_bucket: None,
            }],
        )),
    };
    let out_dir = tmp.path().join("out");
    write_crater_report(&full_report, &out_dir).unwrap();
    let md = render_crater_markdown(&full_report);
    assert!(md.contains("Blind Sealed Hold-Out Checkpoint"));
    assert!(md.contains("r(199):not_implemented:xtabond2"));
    assert!(out_dir.join("crater-report.json").is_file());
    assert!(out_dir.join("crater-report.md").is_file());
}

#[test]
fn crater_security_taxonomy_salt_lock_and_symlink_hygiene() {
    assert_eq!(
        classify_stata_failure(170, "unable to chdir", false),
        StataQualCategory::HardcodedPath
    );
    assert_eq!(
        classify_stata_failure(631, "ssc install outreg2\nhost not found", false),
        StataQualCategory::MissingSscPackage
    );
    assert_eq!(
        classify_stata_failure(631, "copy https://example.org/x.dta\nhost not found", false),
        StataQualCategory::MissingData
    );

    let tmp = tempfile::tempdir().unwrap();
    // Locked partition salt mismatch must fail closed.
    let tier_b = tmp.path().join("tier-b");
    std::fs::create_dir_all(&tier_b).unwrap();
    let locked = LockedPartition::build(&["10.1/a".into()], TEST_SPLIT_SALT);
    std::fs::write(
        tier_b.join("partition.json"),
        serde_json::to_string_pretty(&locked).unwrap(),
    )
    .unwrap();
    let err = qualify_tier_b_with_cache(
        &tier_b,
        &tmp.path().join("cache"),
        None,
        1,
        30,
        "different-salt",
    )
    .expect_err("mismatched salt must fail closed");
    assert!(err.contains("salt mismatch"));

    // Symlinks inside a deposit must never be followed during Tier A seeding or census.
    #[cfg(unix)]
    {
        let secret = tmp.path().join("outside_secret.do");
        std::fs::write(&secret, "di \"SECRET\"\n").unwrap();
        let src = tmp.path().join("src_sym");
        std::fs::create_dir_all(&src).unwrap();
        std::fs::write(src.join("clean.do"), "di 1\n").unwrap();
        std::os::unix::fs::symlink(&secret, src.join("link.do")).unwrap();

        let tier_a = tmp.path().join("tier-a");
        let manifest = seed_local_deposit(
            &src,
            &tier_a,
            "10.9999/symlink.1",
            "Test",
            Some(2026),
            LicenseKind::Cc0,
            true,
        )
        .unwrap();
        assert_eq!(manifest.script_files, vec!["clean.do"]);
        assert!(!tier_a.join(&manifest.slug).join("link.do").exists());

        // Even if a symlink is manually placed in tier_a, census skips it.
        std::os::unix::fs::symlink(&secret, tier_a.join(&manifest.slug).join("injected.do"))
            .unwrap();
        let report = run_tier_a_census_with_salt(&tier_a, TEST_SPLIT_SALT).unwrap();
        assert_eq!(report.scripts_parsed, 1);
    }
}

#[test]
fn live_tier_b_qualify_dev_and_blind_holdout_end_to_end() {
    if std::env::var("RUSTATA_STATA_MODE").as_deref() != Ok("live") {
        return;
    }
    let cli = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../target/release/rustata-cli");
    if !cli.is_file() {
        panic!(
            "live crater test requires release rustata-cli at {}",
            cli.display()
        );
    }

    let tmp = tempfile::tempdir().unwrap();
    let tier_b = tmp.path().join("tier-b");
    let cache = tmp.path().join("ref-cache");

    let scripts: &[(&str, &str)] = &[
        (
            "10.9999/crater.ols.1",
            "clear\nassert !fileexists(\"/var/run/docker.sock\")\nset obs 40\ngen double x = _n\ngen double y = 1.5 + 2.5*x\nregress y x, robust\nsave \"ols.dta\", replace\n",
        ),
        (
            "10.9999/crater.collapse.2",
            "clear\nset obs 50\ngen int g = mod(_n, 5)\ngen double v = _n * 1.25\ncollapse (mean) m=v (sum) s=v, by(g)\nexport delimited using \"agg.csv\", replace\n",
        ),
        (
            "10.9999/crater.fe.3",
            "clear\nset obs 60\ngen int id = ceil(_n / 6)\ngen int t = mod(_n - 1, 6) + 1\ngen double x = sin(_n)\ngen double y = 0.5*id + 2*x\nxtset id t\nxtreg y x, fe\nsave \"fe.dta\", replace\n",
        ),
        (
            "10.9999/crater.iv.4",
            "clear\nset obs 80\ngen double z = cos(_n)\ngen double u = sin(_n) * 0.1\ngen double x = 0.8*z + u\ngen double y = 1 + 3*x + u\nivregress 2sls y (x = z)\nsave \"iv.dta\", replace\n",
        ),
        (
            "10.9999/crater.graph.5",
            "clear\nset obs 30\ngen double x = _n\ngen double y = x^2\ntwoway scatter y x\ngraph export \"fig1.svg\", replace\n",
        ),
        (
            "10.9999/crater.panel.6",
            "clear\nlocal pad : display _dup(95) \"x\"\nforvalues i = 1/26000 {\n    display \"`pad'\"\n}\nset obs 40\ngen int g = ceil(_n / 10)\ngen double x = _n\nbysort g (x): gen double cumx = sum(x)\nsave \"panel.dta\", replace\n",
        ),
        (
            "10.9999/crater.logit.7",
            "clear\nset obs 60\ngen double x = (_n - 30) / 10\ngen byte y = (mod(_n, 3) == 0 | _n > 40)\nlogit y x\npredict double p, pr\nsave \"logit.dta\", replace\n",
        ),
        (
            "10.9999/test.1",
            "clear\nset obs 25\ngen double x = _n\ngen double y = 3*x + 2\nregress y x\nexport delimited using \"holdout_tbl.csv\", replace\n",
        ),
        // Two-engine `#delimit ;` fixture verifying exact span edits & SSC short-circuit preserve
        // trailing same-line commands and `;` delimiters symmetrically in Stata and Rustata.
        (
            "10.9999/crater.delimit.9",
            "#delimit ;\ncd \"/Users/alice/Dropbox/proj\"; clear; set obs 30;\nssc install fakehelper, replace; gen double x = _n;\ngen double y = 2*x + 1; regress y x; export delimited using \"delimit_out.csv\", replace;\n#delimit cr\n",
        ),
        // Intentionally missing data file to exercise baseline Stata qualification failure taxonomy.
        (
            "10.9999/crater.missing.8",
            "clear\nuse \"nonexistent_restricted_file.dta\", clear\n",
        ),
    ];

    let ssc_plus = tmp.path().join("ssc-plus");
    std::fs::create_dir_all(ssc_plus.join("f")).unwrap();
    std::fs::write(
        ssc_plus.join("stata.trk"),
        "* 00000001\nS http://fmwww.bc.edu/repec/bocode/f/\nN fakehelper.pkg\nf f/fakehelper.ado\ne\n",
    )
    .unwrap();
    std::fs::write(
        ssc_plus.join("f/fakehelper.ado"),
        "program define fakehelper\n    di \"ok\"\nend\n",
    )
    .unwrap();
    std::fs::write(
        ssc_plus.join("stage-ssc-summary.json"),
        "{\"schema_version\":1,\"attempted\":1}\n",
    )
    .unwrap();

    for (doi, body) in scripts {
        let src = tmp.path().join(doi.replace('/', "_"));
        std::fs::create_dir_all(&src).unwrap();
        std::fs::write(src.join("master.do"), body).unwrap();
        seed_local_deposit(
            &src,
            &tier_b,
            doi,
            "CraterTest",
            Some(2026),
            LicenseKind::Cc0,
            false,
        )
        .unwrap();
    }

    let qual = qualify_tier_b_with_cache(&tier_b, &cache, Some(&ssc_plus), 4, 60, TEST_SPLIT_SALT)
        .expect("qualify");
    assert_eq!(qual.total_sampled, 10);
    assert_eq!(qual.qualified_count, 9);
    assert_eq!(qual.taxonomy_counts.get("missing_data"), Some(&1));
    assert!(!qual.partition.dev_dois.is_empty(), "need >=1 Dev DOI");
    assert!(
        !qual.partition.holdout_dois.is_empty(),
        "need >=1 Hold-Out DOI"
    );

    // Mutating `stage-ssc-summary.json` (diagnostic metadata only) MUST NOT invalidate ref-cache.
    std::fs::write(
        ssc_plus.join("stage-ssc-summary.json"),
        "{\"schema_version\":1,\"attempted\":999,\"note\":\"idempotent rerun\"}\n",
    )
    .unwrap();

    let dev = run_dev_split_with_cache(
        &tier_b,
        &cache,
        &cli,
        Some(&ssc_plus),
        4,
        60,
        TEST_SPLIT_SALT,
    )
    .expect("run-dev");
    assert_eq!(dev.total_dev, qual.partition.dev_dois.len());
    assert_eq!(
        dev.passed, dev.total_dev,
        "dev outcomes: {:?}",
        dev.outcomes
    );
    assert!(
        dev.outcomes.iter().all(|o| o.deposit_files_compared > 0),
        "all synthetic fixtures write deposit artifacts: {:?}",
        dev.outcomes
    );
    assert_eq!(dev.threads, 1);

    // Fresh captures carry the paper-only time of both engines, inside the whole-process time.
    assert_eq!(dev.speedup.timing_basis, TimingBasis::PaperOnly);
    assert_eq!(dev.speedup.papers_with_paper_time, dev.passed);
    assert!(dev.speedup_paper_only_subset.is_none());
    for o in &dev.outcomes {
        assert_eq!(o.timing_basis, TimingBasis::PaperOnly, "{o:?}");
        for (paper, process_ms) in [
            (o.stata_paper.unwrap(), o.stata_ms),
            (o.rustata_paper.unwrap(), o.rustata_ms),
        ] {
            assert_eq!(paper.end, PaperEnd::DoneMarker, "{o:?}");
            assert!(paper.ms <= process_ms as f64 + 5.0, "{o:?}");
        }
    }

    // A capture taken before the timing markers existed stays valid (no re-capture, same key) and
    // is only compared whole process against whole process.
    let old_doi = &qual.partition.dev_dois[0];
    let old_key = qual
        .records
        .iter()
        .find(|r| &r.doi == old_doi)
        .and_then(|r| r.ref_cache_key.clone())
        .unwrap();
    let old_path = cache.join(format!("{old_key}.json"));
    let fresh_capture = std::fs::read_to_string(&old_path).unwrap();
    let mut old_capture: serde_json::Value = serde_json::from_str(&fresh_capture).unwrap();
    assert!(
        old_capture
            .as_object_mut()
            .unwrap()
            .remove("stata_paper")
            .is_some()
    );
    let old_capture = serde_json::to_string(&old_capture).unwrap();
    std::fs::write(&old_path, &old_capture).unwrap();
    let mixed = run_dev_split_with_cache(
        &tier_b,
        &cache,
        &cli,
        Some(&ssc_plus),
        4,
        60,
        TEST_SPLIT_SALT,
    )
    .expect("run-dev with one capture that predates the markers");
    assert_eq!(mixed.passed, mixed.total_dev);
    assert_eq!(mixed.speedup.timing_basis, TimingBasis::ProcessWall);
    assert_eq!(mixed.speedup.count, mixed.passed);
    assert_eq!(mixed.speedup.papers_with_paper_time, mixed.passed - 1);
    assert_eq!(
        mixed.speedup.total_stata_ms,
        mixed.outcomes.iter().map(|o| o.stata_ms).sum::<u64>()
    );
    assert_eq!(
        mixed.speedup_paper_only_subset.as_ref().map(|s| s.count),
        (mixed.passed > 1).then(|| mixed.passed - 1)
    );
    for o in &mixed.outcomes {
        let old = &o.doi == old_doi;
        assert_eq!(o.stata_paper.is_none(), old, "{o:?}");
        assert!(o.rustata_paper.is_some(), "{o:?}");
        if old {
            assert_eq!(o.timing_basis, TimingBasis::ProcessWall);
            let whole = o.stata_ms as f64 / o.rustata_ms as f64;
            assert!((o.speedup - whole).abs() < 1e-12, "{o:?}");
        }
    }
    assert_eq!(
        std::fs::read_to_string(&old_path).unwrap(),
        old_capture,
        "run-dev never rewrites a cached capture"
    );
    std::fs::write(&old_path, &fresh_capture).unwrap();

    let holdout = eval_blind_holdout_with_cache(
        &tier_b,
        &cache,
        &cli,
        Some(&ssc_plus),
        "live-e2e-check",
        4,
        60,
        TEST_SPLIT_SALT,
    )
    .expect("eval-holdout");
    assert!(holdout.firewall_redacted);
    assert_eq!(holdout.evaluation_count, 1);
    assert_eq!(holdout.n_holdout, qual.partition.holdout_dois.len());
    assert_eq!(holdout.passed, holdout.n_holdout);
    let holdout2 = eval_blind_holdout_with_cache(
        &tier_b,
        &cache,
        &cli,
        Some(&ssc_plus),
        "live-e2e-check-2",
        4,
        60,
        TEST_SPLIT_SALT,
    )
    .expect("eval-holdout-2");
    assert_eq!(holdout2.evaluation_count, 2);

    // Corrupt `holdout-checkpoint.json` must fail closed rather than resetting `evaluation_count`.
    let cp_path = tier_b.join("holdout-checkpoint.json");
    let cp_saved = std::fs::read_to_string(&cp_path).unwrap();
    std::fs::write(&cp_path, "{corrupt json").unwrap();
    let cp_err = eval_blind_holdout_with_cache(
        &tier_b,
        &cache,
        &cli,
        Some(&ssc_plus),
        "live-e2e-corrupt",
        1,
        30,
        TEST_SPLIT_SALT,
    )
    .expect_err("corrupt holdout-checkpoint.json must fail closed");
    assert!(
        cp_err.contains("refusing to reset evaluation_count"),
        "unexpected err: {cp_err}"
    );
    std::fs::write(&cp_path, &cp_saved).unwrap();

    let cp_raw = std::fs::read_to_string(tier_b.join("holdout-checkpoint.json")).unwrap();
    for h_doi in &qual.partition.holdout_dois {
        assert!(
            !cp_raw.contains(h_doi),
            "holdout checkpoint leaked DOI {h_doi}"
        );
    }

    let report_dir = tmp.path().join("reports");
    write_crater_report(
        &CraterReport {
            schema_version: 1,
            threads: 1,
            tier_a: None,
            qualification: Some(qual.clone()),
            dev: Some(dev),
            blind_holdout: Some(holdout2),
        },
        &report_dir,
    )
    .unwrap();
    assert!(report_dir.join("crater-report.json").is_file());
    assert!(report_dir.join("crater-report.md").is_file());

    // Combined report MUST also redact every Hold-Out DOI, entrypoint, and ref_cache_key.
    let combined_json = std::fs::read_to_string(report_dir.join("crater-report.json")).unwrap();
    for h_doi in &qual.partition.holdout_dois {
        assert!(
            !combined_json.contains(h_doi),
            "crater-report.json leaked Hold-Out DOI {h_doi}"
        );
    }

    // Failed refresh (`RUSTATA_REFRESH_STATA_CACHE=1`) MUST evict any stale pass `.json` capture
    // rather than letting a subsequent non-refresh run resurrect it.
    let fail_tmp = tempfile::tempdir().unwrap();
    let fail_tier_b = fail_tmp.path().join("tier-b");
    let cli_cache = fail_tmp.path().join("crater-v1");
    let fail_src = fail_tmp.path().join("src_fail");
    std::fs::create_dir_all(&fail_src).unwrap();
    std::fs::write(
        fail_src.join("master.do"),
        "clear\nuse \"nonexistent_restricted_file.dta\", clear\n",
    )
    .unwrap();
    seed_local_deposit(
        &fail_src,
        &fail_tier_b,
        "10.9999/crater.refresh.10",
        "CraterTest",
        Some(2026),
        LicenseKind::Cc0,
        false,
    )
    .unwrap();
    // First run populates `{key}.fail.json` under `<fail_tmp>/crater-v1`, letting us discover the key.
    let crater_bin = env!("CARGO_BIN_EXE_rustata-crater");
    let status_refresh = std::process::Command::new(crater_bin)
        .env(ENV_CRATER_SPLIT_SALT, TEST_SPLIT_SALT)
        .args([
            "qualify",
            "--root",
            &fail_tmp.path().display().to_string(),
            "--no-ssc-plus",
            "--jobs",
            "1",
            "--timeout-secs",
            "30",
        ])
        .env("RUSTATA_STATA_REF_CACHE", fail_tmp.path())
        .status()
        .expect("run rustata-crater init");
    assert!(status_refresh.success());
    let cli_fail_path = std::fs::read_dir(&cli_cache)
        .unwrap()
        .filter_map(Result::ok)
        .map(|e| e.path())
        .find(|p| p.to_string_lossy().ends_with(".fail.json"))
        .expect("cli fail cache file");
    let cli_key = cli_fail_path
        .file_name()
        .unwrap()
        .to_string_lossy()
        .trim_end_matches(".fail.json")
        .to_string();
    let cli_stale_pass = cli_cache.join(format!("{cli_key}.json"));
    std::fs::write(
        &cli_stale_pass,
        "{\"doi\":\"10.9999/crater.refresh.10\",\"entrypoint\":\"master.do\",\"stata_rc\":0,\"stata_ms\":10,\"output_files\":{},\"mechanical_transforms\":[]}",
    )
    .unwrap();
    assert!(cli_stale_pass.is_file());
    let status_refresh2 = std::process::Command::new(crater_bin)
        .env(ENV_CRATER_SPLIT_SALT, TEST_SPLIT_SALT)
        .args([
            "qualify",
            "--root",
            &fail_tmp.path().display().to_string(),
            "--no-ssc-plus",
            "--jobs",
            "1",
            "--timeout-secs",
            "30",
        ])
        .env("RUSTATA_STATA_REF_CACHE", fail_tmp.path())
        .env("RUSTATA_REFRESH_STATA_CACHE", "1")
        .status()
        .expect("run rustata-crater refresh 2");
    assert!(status_refresh2.success());
    assert!(
        !cli_stale_pass.exists(),
        "failed refresh must evict stale pass capture"
    );
    let r_after = qualify_tier_b_with_cache(&fail_tier_b, &cli_cache, None, 1, 30, TEST_SPLIT_SALT)
        .expect("post-refresh qualify");
    assert_eq!(r_after.qualified_count, 0);

    // Adding an empty directory or a `__crater_driver_data.csv` file to a Dev deposit without
    // requalifying must invalidate the ref-cache key (`stale_ref_cache_key`).
    let dev_doi = &qual.partition.dev_dois[0];
    let dev_slug = doi_slug(dev_doi);
    let empty_dir_probe = tier_b.join(&dev_slug).join("probe_empty_dir");
    std::fs::create_dir_all(&empty_dir_probe).unwrap();
    let stale_empty_dir = run_dev_split_with_cache(
        &tier_b,
        &cache,
        &cli,
        Some(&ssc_plus),
        1,
        60,
        TEST_SPLIT_SALT,
    )
    .expect("stale dir");
    let stale_dir_rec = stale_empty_dir
        .outcomes
        .iter()
        .find(|o| &o.doi == dev_doi)
        .expect("dev outcome");
    assert!(!stale_dir_rec.pass);
    assert_eq!(
        stale_dir_rec.failure_signature.as_deref(),
        Some("stale_ref_cache_key")
    );
    std::fs::remove_dir(&empty_dir_probe).unwrap();

    let driver_named = tier_b.join(&dev_slug).join("__crater_driver_data.csv");
    std::fs::write(&driver_named, "x\n10\n").unwrap();
    let stale_driver_file = run_dev_split_with_cache(
        &tier_b,
        &cache,
        &cli,
        Some(&ssc_plus),
        1,
        60,
        TEST_SPLIT_SALT,
    )
    .expect("stale driver file");
    let stale_df_rec = stale_driver_file
        .outcomes
        .iter()
        .find(|o| &o.doi == dev_doi)
        .expect("dev outcome");
    assert!(!stale_df_rec.pass);
    assert_eq!(
        stale_df_rec.failure_signature.as_deref(),
        Some("stale_ref_cache_key")
    );
    std::fs::remove_file(&driver_named).unwrap();

    // Mutating a Dev deposit script without requalifying must also fail closed with `stale_ref_cache_key`.
    std::fs::write(
        tier_b.join(&dev_slug).join("master.do"),
        "clear\nset obs 5\ngen x = _n\n",
    )
    .unwrap();
    let stale_dev = run_dev_split_with_cache(
        &tier_b,
        &cache,
        &cli,
        Some(&ssc_plus),
        1,
        60,
        TEST_SPLIT_SALT,
    )
    .expect("stale dev");
    let stale_rec = stale_dev
        .outcomes
        .iter()
        .find(|o| &o.doi == dev_doi)
        .expect("dev outcome");
    assert!(!stale_rec.pass);
    assert_eq!(
        stale_rec.failure_signature.as_deref(),
        Some("stale_ref_cache_key")
    );

    // Tampering a cached reference capture's DOI or `stata_rc` must fail closed (`corrupt_ref_cache`).
    let dev2_rec = qual
        .records
        .iter()
        .find(|r| r.doi == qual.partition.dev_dois[1])
        .expect("second dev record");
    let ref_key2 = dev2_rec.ref_cache_key.as_ref().unwrap();
    let cap_path2 = cache.join(format!("{ref_key2}.json"));
    let mut cap_json: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&cap_path2).unwrap()).unwrap();
    cap_json["doi"] = serde_json::Value::String("10.9999/wrong.doi".into());
    cap_json["stata_rc"] = serde_json::Value::from(199);
    std::fs::write(&cap_path2, serde_json::to_string(&cap_json).unwrap()).unwrap();
    let tamper_dev = run_dev_split_with_cache(
        &tier_b,
        &cache,
        &cli,
        Some(&ssc_plus),
        1,
        60,
        TEST_SPLIT_SALT,
    )
    .expect("tamper dev");
    let tamper_rec = tamper_dev
        .outcomes
        .iter()
        .find(|o| o.doi == dev2_rec.doi)
        .expect("tampered dev outcome");
    assert!(!tamper_rec.pass);
    assert_eq!(
        tamper_rec.failure_signature.as_deref(),
        Some("corrupt_ref_cache")
    );
}

#[test]
fn crater_redaction_vacuous_diff_and_slug_traversal_hardening() {
    // 1. `doi_slug` never emits `.`, `..`, leading `.`, or traversal segments.
    for bad in [".", "..", "../etc/passwd", ".hidden", "..."] {
        let slug = doi_slug(bad);
        assert_ne!(slug, ".");
        assert_ne!(slug, "..");
        assert!(!slug.starts_with('.'));
        assert!(!slug.contains(".."));
        assert!(!slug.contains('/'));
    }

    // 2. Empty comparable outputs fail closed instead of vacuously passing, and unknown
    //    text/binary outputs (e.g. `.out`, `.bin`) compare actual content rather than non-empty only.
    let empty = BTreeMap::new();
    let err = diff_output_files(&empty, &empty).expect_err("empty outputs must fail closed");
    assert_eq!(err, "no_comparable_outputs");

    let s_out = BTreeMap::from([("results.out".to_string(), b"mean_x,3\n".to_vec())]);
    let r_out_bad = BTreeMap::from([("results.out".to_string(), b"mean_x,1003\n".to_vec())]);
    let err_out = diff_output_files(&r_out_bad, &s_out)
        .expect_err("divergent .out numeric content must fail closed");
    assert!(
        err_out.starts_with("text_mismatch:results.out:"),
        "unexpected error: {err_out}"
    );
    let r_out_ok = BTreeMap::from([("results.out".to_string(), b"mean_x,3.0000\n".to_vec())]);
    assert_eq!(diff_output_files(&r_out_ok, &s_out).unwrap(), 1);

    let s_bin = BTreeMap::from([("blob.bin".to_string(), vec![0u8, 1, 2, 3])]);
    let r_bin_bad = BTreeMap::from([("blob.bin".to_string(), vec![0u8, 1, 2, 4])]);
    let err_bin = diff_output_files(&r_bin_bad, &s_bin)
        .expect_err("divergent unknown binary output must fail closed");
    assert_eq!(err_bin, "binary_mismatch:blob.bin");

    // 3. `write_crater_report` strips Hold-Out records & DOIs from combined JSON while keeping counts.
    let part = LockedPartition::build(
        &["10.9999/test.5".into(), "10.9999/crater.graph.5".into()],
        TEST_SPLIT_SALT,
    );
    assert!(part.holdout_dois.contains(&"10.9999/test.5".to_string()));
    let qual = QualificationReport {
        schema_version: 1,
        total_sampled: 2,
        qualified_count: 2,
        taxonomy_counts: BTreeMap::from([("pass".into(), 2)]),
        licenses: BTreeMap::from([("CC0".into(), 2)]),
        partition: part,
        records: vec![
            QualificationRecord {
                doi: "10.9999/test.5".into(),
                slug: doi_slug("10.9999/test.5"),
                license: LicenseKind::Cc0,
                entrypoint: Some("secret_holdout.do".into()),
                category: StataQualCategory::Pass,
                stata_rc: 0,
                stata_ms: 100,
                output_files: 1,
                ref_cache_key: Some("secret_ref_key_123".into()),
                mechanical_transforms: Vec::new(),
                missing_command_hint: None,
            },
            QualificationRecord {
                doi: "10.9999/crater.graph.5".into(),
                slug: doi_slug("10.9999/crater.graph.5"),
                license: LicenseKind::Cc0,
                entrypoint: Some("dev_master.do".into()),
                category: StataQualCategory::Pass,
                stata_rc: 0,
                stata_ms: 100,
                output_files: 1,
                ref_cache_key: Some("dev_ref_key_456".into()),
                mechanical_transforms: Vec::new(),
                missing_command_hint: None,
            },
        ],
    };
    let tmp = tempfile::tempdir().unwrap();
    write_crater_report(
        &CraterReport {
            schema_version: 1,
            threads: 1,
            tier_a: None,
            qualification: Some(qual),
            dev: None,
            blind_holdout: None,
        },
        tmp.path(),
    )
    .unwrap();
    let json = std::fs::read_to_string(tmp.path().join("crater-report.json")).unwrap();
    assert!(!json.contains("10.9999/test.5"));
    assert!(!json.contains("secret_holdout.do"));
    assert!(!json.contains("secret_ref_key_123"));
    assert!(json.contains("dev_master.do"));
    let md = std::fs::read_to_string(tmp.path().join("crater-report.md")).unwrap();
    assert!(md.contains("Sealed Hold-Out: **1**"));
}

#[test]
fn mechanical_staging_transforms_entrypoint_hints_and_zero_data_filter() {
    // 1. Zero-data filter skips code-only / README-only deposits and admits real data or zips.
    assert!(!deposit_has_data_payload(&[
        "master.do".into(),
        "README.txt".into(),
        "LICENSE.txt".into(),
    ]));
    assert!(deposit_has_data_payload(&[
        "master.do".into(),
        "data/survey.dta".into(),
    ]));
    assert!(deposit_has_data_payload(&["bundle.zip".into(),]));

    // 2. Improved `discover_entrypoint`: `0_runall.do`, `Step00_*.do`, README hint, `01_*.do`.
    let tmp = tempfile::tempdir().unwrap();
    let d1 = tmp.path().join("d_runall");
    std::fs::create_dir_all(d1.join("pkg/0_code")).unwrap();
    std::fs::write(d1.join("pkg/0_code/0_runall.do"), "di 1\n").unwrap();
    std::fs::write(d1.join("pkg/0_code/02_tables.do"), "di 2\n").unwrap();
    assert_eq!(
        discover_entrypoint(&d1).unwrap().to_string_lossy(),
        "pkg/0_code/0_runall.do"
    );

    let d2 = tmp.path().join("d_readme");
    std::fs::create_dir_all(&d2).unwrap();
    std::fs::write(d2.join("a_helper.do"), "di 1\n").unwrap();
    std::fs::write(d2.join("z_driver.do"), "di 2\n").unwrap();
    std::fs::write(
        d2.join("README.md"),
        "To reproduce all tables, run `z_driver.do` in Stata.\n",
    )
    .unwrap();
    assert_eq!(
        discover_entrypoint(&d2).unwrap().to_string_lossy(),
        "z_driver.do"
    );

    let d3 = tmp.path().join("d_step01");
    std::fs::create_dir_all(&d3).unwrap();
    std::fs::write(d3.join("01_build.do"), "di 1\n").unwrap();
    std::fs::write(d3.join("02_analyze.do"), "di 2\n").unwrap();
    assert_eq!(
        discover_entrypoint(&d3).unwrap().to_string_lossy(),
        "01_build.do"
    );

    // 3. Full symmetric `prepare_staged_deposit`: multi-file root binding, unique-basename
    //    rebinding, staged SSC short-circuit, and output subdir creation.
    let ssc_plus = tmp.path().join("ssc-plus");
    std::fs::create_dir_all(ssc_plus.join("e")).unwrap();
    std::fs::write(
        ssc_plus.join("stata.trk"),
        "* 00000001\nS http://fmwww.bc.edu/repec/bocode/e/\nN estout.pkg\nf e/estout.ado\ne\n",
    )
    .unwrap();
    std::fs::write(
        ssc_plus.join("e/estout.ado"),
        "program define estout\nend\n",
    )
    .unwrap();
    assert!(list_staged_ssc_packages(&ssc_plus).contains("estout"));
    assert_eq!(
        resolve_default_ssc_plus_dir(tmp.path(), None, false),
        Some(std::fs::canonicalize(&ssc_plus).unwrap())
    );
    assert_eq!(resolve_default_ssc_plus_dir(tmp.path(), None, true), None);

    let dep = tmp.path().join("dep_multi");
    std::fs::create_dir_all(dep.join("PaperRep/code")).unwrap();
    std::fs::create_dir_all(dep.join("PaperRep/data")).unwrap();
    std::fs::write(dep.join("PaperRep/data/panel_main.dta"), b"fake-dta").unwrap();
    std::fs::write(
        dep.join("PaperRep/code/0_runall.do"),
        "global my_custom_root \"C:\\Users\\alice\\Dropbox\\Paper\"\n\
         local custom_data \"/Users/alice/Dropbox/Paper/data\"\n\
         cd \"/Users/alice/Dropbox/Paper\"\n\
         ssc install estout, replace\n\
         ssc install unstaged_pkg, replace\n\
         do \"scripts/01_clean.do\"\n",
    )
    .unwrap();
    std::fs::write(
        dep.join("PaperRep/code/01_clean.do"),
        "use \"D:\\old_machine\\raw\\panel_main.dta\", clear\n\
         save \"output/tables/clean.dta\", replace\n\
         graph export \"figures/fig1.pdf\", replace\n",
    )
    .unwrap();

    let stage = tmp.path().join("stage_multi");
    let entry_rel = std::path::PathBuf::from("PaperRep/code/0_runall.do");
    let transforms =
        prepare_staged_deposit(&dep, &stage, &entry_rel, Some(&ssc_plus)).expect("prepare stage");

    let runall = std::fs::read_to_string(stage.join(&entry_rel)).unwrap();
    let expected_root = stage.join("PaperRep").display().to_string();
    let expected_data = stage.join("PaperRep/data").display().to_string();
    assert!(
        runall.contains(&format!("global my_custom_root \"{expected_root}\"")),
        "{runall}"
    );
    assert!(
        runall.contains(&format!("local custom_data \"{expected_data}\"")),
        "{runall}"
    );
    assert!(
        runall.contains(&format!("cd \"{expected_root}\"")),
        "{runall}"
    );
    assert!(
        runall.contains("/* [crater: short-circuited already-staged SSC package estout] */"),
        "{runall}"
    );
    assert!(
        runall.contains("ssc install unstaged_pkg, replace"),
        "unstaged SSC package must NOT be short-circuited: {runall}"
    );
    assert!(
        runall.contains(
            &stage
                .join("PaperRep/code/01_clean.do")
                .display()
                .to_string()
        ),
        "child script should rebind by unique basename: {runall}"
    );

    let clean_do = std::fs::read_to_string(stage.join("PaperRep/code/01_clean.do")).unwrap();
    assert!(
        clean_do.contains(
            &stage
                .join("PaperRep/data/panel_main.dta")
                .display()
                .to_string()
        ),
        "child .do hardcoded data path must rebind: {clean_do}"
    );
    assert!(stage.join("PaperRep/output/tables").is_dir());
    assert!(stage.join("PaperRep/figures").is_dir());

    assert!(transforms.iter().any(|t| matches!(
        t,
        MechanicalTransform::ShortCircuitStagedSsc { package, .. } if package == "estout"
    )));
    assert!(
        transforms
            .iter()
            .any(|t| matches!(t, MechanicalTransform::BindRootPath { .. }))
    );
    assert!(
        transforms
            .iter()
            .any(|t| matches!(t, MechanicalTransform::RebindUniqueBasename { .. }))
    );
    assert!(
        transforms
            .iter()
            .any(|t| matches!(t, MechanicalTransform::CreateOutputDirs { .. }))
    );

    // 4. Lone `.dta` Dataverse auto-preload (`AutoPreloadLoneDta`).
    let lone = tmp.path().join("dep_lone");
    std::fs::create_dir_all(&lone).unwrap();
    std::fs::write(lone.join("survey.dta"), b"fake-dta").unwrap();
    std::fs::write(
        lone.join("analysis.do"),
        "* Analysis script expecting data already open\nset more off\nreg y x\n",
    )
    .unwrap();
    let lone_stage = tmp.path().join("stage_lone");
    let lone_tx = prepare_staged_deposit(
        &lone,
        &lone_stage,
        std::path::Path::new("analysis.do"),
        None,
    )
    .expect("prepare lone");
    let lone_after = std::fs::read_to_string(lone_stage.join("analysis.do")).unwrap();
    assert!(
        lone_after.contains("set more off\nuse \"") && lone_after.contains("survey.dta\", clear"),
        "{lone_after}"
    );
    assert!(
        lone_tx
            .iter()
            .any(|t| matches!(t, MechanicalTransform::AutoPreloadLoneDta { .. }))
    );

    // Deposit that already loads data MUST NOT trigger AutoPreloadLoneDta.
    let lone_has_use = tmp.path().join("dep_lone_use");
    std::fs::create_dir_all(&lone_has_use).unwrap();
    std::fs::write(lone_has_use.join("survey.dta"), b"fake-dta").unwrap();
    std::fs::write(
        lone_has_use.join("analysis.do"),
        "use survey.dta, clear\nreg y x\n",
    )
    .unwrap();
    let lone_use_stage = tmp.path().join("stage_lone_use");
    let lone_use_tx = prepare_staged_deposit(
        &lone_has_use,
        &lone_use_stage,
        std::path::Path::new("analysis.do"),
        None,
    )
    .expect("prepare lone with use");
    assert!(
        !lone_use_tx
            .iter()
            .any(|t| matches!(t, MechanicalTransform::AutoPreloadLoneDta { .. }))
    );

    // 5. Multi-space / tab-aligned `global` + `adopath ++` + `code/master.do` loading `data/survey.dta`.
    let aligned = tmp.path().join("dep_aligned");
    std::fs::create_dir_all(aligned.join("code")).unwrap();
    std::fs::create_dir_all(aligned.join("data")).unwrap();
    std::fs::create_dir_all(aligned.join("ado")).unwrap();
    std::fs::write(aligned.join("data/survey.dta"), b"fake-dta").unwrap();
    std::fs::write(
        aligned.join("code/master.do"),
        "global   root    \"/Users/author/Dropbox/paper\"\n\
         adopath ++ \"/Users/author/Dropbox/paper/ado\"\n\
         use \"data/survey.dta\", clear\n\
         reg y x\n",
    )
    .unwrap();
    let aligned_stage = tmp.path().join("stage_aligned");
    let _aligned_tx = prepare_staged_deposit(
        &aligned,
        &aligned_stage,
        std::path::Path::new("code/master.do"),
        None,
    )
    .expect("prepare aligned");
    let aligned_after = std::fs::read_to_string(aligned_stage.join("code/master.do")).unwrap();
    assert!(
        !aligned_after.contains("/Users/author"),
        "aligned global and adopath must be rebound: {aligned_after}"
    );
    assert!(
        aligned_after.contains(&aligned_stage.join("data/survey.dta").display().to_string()),
        "code/master.do relative project-root path must be rebound to absolute stage path: {aligned_after}"
    );
}

#[test]
fn stage_ssc_loopback_stages_pure_source_and_blocks_opaque_binaries() {
    use std::io::{Read as _, Write as _};
    use std::net::{TcpListener, TcpStream};
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};

    let listener = TcpListener::bind("127.0.0.1:0").expect("bind loopback");
    let addr = listener.local_addr().expect("addr");
    let stop = Arc::new(AtomicBool::new(false));
    let stop_bg = Arc::clone(&stop);
    let server = std::thread::spawn(move || {
        for stream in listener.incoming() {
            if stop_bg.load(Ordering::Acquire) {
                break;
            }
            let Ok(mut stream) = stream else {
                continue;
            };
            let mut buf = [0u8; 2048];
            let Ok(n) = stream.read(&mut buf) else {
                continue;
            };
            let req = String::from_utf8_lossy(&buf[..n]);
            let path = req
                .lines()
                .next()
                .and_then(|l| l.split_whitespace().nth(1))
                .unwrap_or("/");
            let (status, body): (&str, &[u8]) = match path {
                "/p/purepkg.pkg" => (
                    "200 OK",
                    b"v 3\nd 'PUREPKG': synthetic pure SSC\nf purepkg.ado\ne\n",
                ),
                "/p/purepkg.ado" => ("200 OK", b"program define purepkg\n    di \"OK\"\nend\n"),
                "/b/binpkg.pkg" => (
                    "200 OK",
                    b"v 3\nd 'BINPKG': synthetic binary SSC\nf binpkg.ado\nf binpkg.plugin\ne\n",
                ),
                _ => ("404 Not Found", b""),
            };
            let head = format!(
                "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                body.len()
            );
            let _ = stream.write_all(head.as_bytes());
            let _ = stream.write_all(body);
        }
    });

    let tmp = tempfile::tempdir().unwrap();
    let plus = tmp.path().join("ssc-plus");
    let cfg = StageSscConfig {
        top_n: 10,
        explicit_packages: vec!["purepkg".into(), "binpkg".into(), "missingpkg".into()],
        census_report: None,
        qualification_report: None,
        allow_mata_source_fallback: true,
        allow_extra_sources: false,
        replace: false,
        base_url_override: Some(format!("http://{addr}")),
    };
    let s1 = stage_ssc_packages(&plus, &cfg).expect("stage-ssc run 1");
    assert_eq!(s1.installed, vec!["purepkg"]);
    assert_eq!(s1.skipped_opaque_binary, vec!["binpkg"]);
    assert_eq!(s1.not_found, vec!["missingpkg"]);
    assert!(plus.join("p/purepkg.ado").is_file());
    assert!(!plus.join("b/binpkg.ado").exists());
    assert!(plus.join("stage-ssc-summary.json").is_file());

    // Second run with `replace: false` skips already-staged `purepkg` idempotently.
    let s2 = stage_ssc_packages(&plus, &cfg).expect("stage-ssc run 2");
    assert_eq!(s2.already_staged, vec!["purepkg"]);
    assert!(s2.installed.is_empty());

    stop.store(true, Ordering::Release);
    let _ = TcpStream::connect(addr);
    let _ = server.join();
}

#[test]
fn round2_firewall_semantic_safety_delimit_encoding_ssc_conflict_and_zip_regressions() {
    use std::io::{Read as _, Write as _};
    use std::net::{TcpListener, TcpStream};
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};

    // 1. Firewall: hash-bucket redaction strips non-qualified Hold-Out-bucket DOIs, re-redaction is
    //    idempotent/fail-closed on an already-redacted partition, and Custom license text never leaks.
    let dois: Vec<String> = (0..40)
        .map(|i| format!("10.7910/dvn/r2paper{i:03}"))
        .collect();
    let holdout_doi = dois
        .iter()
        .find(|d| assign_split(d, TEST_SPLIT_SALT) == Split::HoldOut)
        .unwrap()
        .clone();
    let dev_doi = dois
        .iter()
        .find(|d| assign_split(d, TEST_SPLIT_SALT) == Split::Dev)
        .unwrap()
        .clone();
    let part = LockedPartition::build(std::slice::from_ref(&dev_doi), TEST_SPLIT_SALT);
    let custom_lic = LicenseKind::Custom(format!("Custom terms for {holdout_doi}"));
    assert_eq!(custom_lic.label(), "Custom");

    let cp = HoldOutFirewall::summarize_blind_holdout(
        "r2-cp",
        &[HoldOutRawOutcome {
            pass: true,
            rustata_ms: 10,
            stata_ms: 100,
            rustata_paper: None,
            stata_paper: None,
            license: custom_lic.clone(),
            is_v2_fresh: None,
            cohort_bucket: None,
        }],
    );
    let cp_json = serde_json::to_string(&cp).unwrap();
    assert!(
        !cp_json.contains(&holdout_doi),
        "custom license leaked DOI: {cp_json}"
    );
    assert_eq!(cp.licenses.get("Custom"), Some(&1));

    let qual = QualificationReport {
        schema_version: 1,
        total_sampled: 2,
        qualified_count: 1,
        taxonomy_counts: BTreeMap::new(),
        licenses: BTreeMap::new(),
        partition: part,
        records: vec![
            QualificationRecord {
                doi: dev_doi.clone(),
                slug: doi_slug(&dev_doi),
                license: LicenseKind::Cc0,
                entrypoint: Some("master.do".into()),
                category: StataQualCategory::Pass,
                stata_rc: 0,
                stata_ms: 100,
                output_files: 1,
                ref_cache_key: Some("k1".into()),
                mechanical_transforms: Vec::new(),
                missing_command_hint: None,
            },
            // Non-qualified DOI hashing to Hold-Out MUST STILL be stripped!
            QualificationRecord {
                doi: holdout_doi.clone(),
                slug: doi_slug(&holdout_doi),
                license: custom_lic,
                entrypoint: Some("secret.do".into()),
                category: StataQualCategory::MissingData,
                stata_rc: 601,
                stata_ms: 50,
                output_files: 0,
                ref_cache_key: None,
                mechanical_transforms: Vec::new(),
                missing_command_hint: None,
            },
        ],
    };
    let report = CraterReport {
        schema_version: 1,
        threads: 1,
        tier_a: None,
        qualification: Some(qual),
        dev: None,
        blind_holdout: None,
    };
    let red1 = report.redacted();
    let red2 = red1.redacted();
    assert_eq!(red1.qualification.as_ref().unwrap().records.len(), 1);
    assert_eq!(red2.qualification.as_ref().unwrap().records.len(), 1);
    assert_eq!(red2.qualification.as_ref().unwrap().records[0].doi, dev_doi);

    // Re-redacting a report whose partition was already redacted but still held a Hold-Out record
    // must STILL strip the Hold-Out record using the surviving salt!
    let mut poisoned = red1.clone();
    poisoned
        .qualification
        .as_mut()
        .unwrap()
        .records
        .push(QualificationRecord {
            doi: holdout_doi.clone(),
            slug: doi_slug(&holdout_doi),
            license: LicenseKind::Cc0,
            entrypoint: Some("leaked.do".into()),
            category: StataQualCategory::Pass,
            stata_rc: 0,
            stata_ms: 10,
            output_files: 1,
            ref_cache_key: None,
            mechanical_transforms: Vec::new(),
            missing_command_hint: None,
        });
    let re_red = poisoned.redacted();
    assert_eq!(re_red.qualification.as_ref().unwrap().records.len(), 1);
    assert!(
        HoldOutFirewall::assert_dev_allowed(
            &re_red.qualification.as_ref().unwrap().partition,
            &holdout_doi
        )
        .is_err()
    );

    // 2. Semantic safety + `#delimit ;` + Latin-1/CRLF byte preservation + generated-file guard.
    let tmp = tempfile::tempdir().unwrap();
    let dep = tmp.path().join("dep_r2");
    std::fs::create_dir_all(dep.join("archive/old")).unwrap();
    std::fs::create_dir_all(dep.join("temp")).unwrap();
    std::fs::write(dep.join("A.dta"), b"fake").unwrap();
    std::fs::write(dep.join("archive/old/clean.dta"), b"old-clean").unwrap();
    std::fs::write(dep.join("foo.dta"), b"foo").unwrap();

    let ssc = tmp.path().join("ssc");
    std::fs::create_dir_all(ssc.join("e")).unwrap();
    std::fs::write(ssc.join("e/estout.ado"), "program define estout\nend\n").unwrap();
    std::fs::write(ssc.join("stata.trk"), "N estout.pkg\nf e/estout.ado\ne\n").unwrap();

    let mut script_bytes = Vec::new();
    // Include Latin-1 `ñ` (0xF1) and CRLF line endings!
    script_bytes.extend_from_slice(b"local lbl \"Espa\xf1a: Distance to city center (km)\"\r\n");
    script_bytes.extend_from_slice(b"global controls center age\r\n");
    script_bytes.extend_from_slice(b"global sample \"if center == 1\"\r\n");
    script_bytes.extend_from_slice(b"local src \"Source: Dropbox survey\"\r\n");
    script_bytes.extend_from_slice(b"use foo.dta if group == \"A\", clear\r\n");
    script_bytes.extend_from_slice(b"save \"temp/clean.dta\", replace\r\n");
    script_bytes.extend_from_slice(b"use \"temp/clean.dta\", clear\r\n");
    script_bytes.extend_from_slice(b"use \"$derived/clean.dta\", clear\r\n");
    script_bytes.extend_from_slice(b"local d \"$root\\data\"\r\n");
    script_bytes.extend_from_slice(b"#delim ;\r\n");
    script_bytes.extend_from_slice(b"cd \"/Users/alice/Dropbox/proj\"; drop if x == 0;\r\n");
    script_bytes.extend_from_slice(b"ssc install estout, replace; display \"after\";\r\n");
    script_bytes.extend_from_slice(b"#delim cr\r\n");
    std::fs::write(dep.join("master.do"), &script_bytes).unwrap();

    let stage = tmp.path().join("stage_r2");
    let tx = prepare_staged_deposit(&dep, &stage, std::path::Path::new("master.do"), Some(&ssc))
        .expect("prepare r2");
    let out_bytes = std::fs::read(stage.join("master.do")).unwrap();

    // Non-ASCII Latin-1 byte 0xF1 and CRLF must survive intact!
    assert!(
        out_bytes.windows(6).any(|w| w == b"Espa\xf1a"),
        "Latin-1 0xF1 was corrupted!"
    );
    assert!(out_bytes.windows(2).any(|w| w == b"\r\n"), "CRLF lost!");
    let out_lossy = String::from_utf8_lossy(&out_bytes);
    assert!(
        out_lossy.contains("global controls center age\r\n"),
        "{out_lossy}"
    );
    assert!(
        out_lossy.contains("global sample \"if center == 1\"\r\n"),
        "{out_lossy}"
    );
    assert!(
        out_lossy.contains("local src \"Source: Dropbox survey\"\r\n"),
        "{out_lossy}"
    );
    assert!(
        out_lossy.contains("use foo.dta if group == \"A\", clear\r\n"),
        "{out_lossy}"
    );
    assert!(
        out_lossy.contains("use \"temp/clean.dta\", clear\r\n"),
        "generated file must NOT be rebound to archive/old/clean.dta: {out_lossy}"
    );
    assert!(
        out_lossy.contains("use \"$derived/clean.dta\", clear\r\n"),
        "macro-based read of generated file must NOT be rebound: {out_lossy}"
    );
    assert!(
        out_lossy.contains("; drop if x == 0;\r\n"),
        "semicolon-delimited trailing command must be preserved: {out_lossy}"
    );
    assert!(
        out_lossy.contains("/* [crater: short-circuited already-staged SSC package estout] */ display \"after\";\r\n"),
        "short-circuited SSC install in `;` mode must preserve trailing command: {out_lossy}"
    );
    assert!(
        tx.iter()
            .any(|t| matches!(t, MechanicalTransform::NormalizeSeparators { .. })),
        "backslash normalization must be logged in provenance: {tx:?}"
    );
    // Provenance must store stage-relative targets (`<stage>...`), never ephemeral temp paths.
    let tx_json = serde_json::to_string(&tx).unwrap();
    assert!(
        !tx_json.contains(&stage.display().to_string()),
        "ephemeral stage path leaked into provenance: {tx_json}"
    );

    // 3. AutoPreloadLoneDta must NOT fire on `append using` or multi-`.do` deposits, and must
    //    insert BEFORE `#delimit ;` when eligible.
    let dep_append = tmp.path().join("dep_append");
    std::fs::create_dir_all(&dep_append).unwrap();
    std::fs::write(dep_append.join("one.dta"), b"fake").unwrap();
    std::fs::write(dep_append.join("run.do"), "append using one.dta\n").unwrap();
    let st_append = tmp.path().join("stage_append");
    let tx_append = prepare_staged_deposit(
        &dep_append,
        &st_append,
        std::path::Path::new("run.do"),
        None,
    )
    .unwrap();
    assert!(
        !tx_append
            .iter()
            .any(|t| matches!(t, MechanicalTransform::AutoPreloadLoneDta { .. }))
    );

    let dep_two_do = tmp.path().join("dep_two_do");
    std::fs::create_dir_all(&dep_two_do).unwrap();
    std::fs::write(dep_two_do.join("one.dta"), b"fake").unwrap();
    std::fs::write(dep_two_do.join("master.do"), "summarize\n").unwrap();
    std::fs::write(dep_two_do.join("helper.do"), "display 1\n").unwrap();
    let st_two_do = tmp.path().join("stage_two_do");
    let tx_two_do = prepare_staged_deposit(
        &dep_two_do,
        &st_two_do,
        std::path::Path::new("master.do"),
        None,
    )
    .unwrap();
    assert!(
        !tx_two_do
            .iter()
            .any(|t| matches!(t, MechanicalTransform::AutoPreloadLoneDta { .. }))
    );

    let dep_semi_preload = tmp.path().join("dep_semi_preload");
    std::fs::create_dir_all(&dep_semi_preload).unwrap();
    std::fs::write(dep_semi_preload.join("one.dta"), b"fake").unwrap();
    std::fs::write(dep_semi_preload.join("run.do"), "#delimit;\nreg y x;\n").unwrap();
    let st_semi = tmp.path().join("stage_semi");
    let _ = prepare_staged_deposit(
        &dep_semi_preload,
        &st_semi,
        std::path::Path::new("run.do"),
        None,
    )
    .unwrap();
    let semi_after = std::fs::read_to_string(st_semi.join("run.do")).unwrap();
    assert!(
        semi_after.find("use \"").unwrap() < semi_after.find("#delimit;").unwrap(),
        "preload must be inserted BEFORE `#delimit;`: {semi_after}"
    );

    // 4. Shallowest-first entrypoint discovery: root `main.do` outranks `sub/master.do`.
    let dep_depth = tmp.path().join("dep_depth");
    std::fs::create_dir_all(dep_depth.join("sub")).unwrap();
    std::fs::write(dep_depth.join("main.do"), "di 1\n").unwrap();
    std::fs::write(dep_depth.join("sub/master.do"), "di 2\n").unwrap();
    assert_eq!(
        discover_entrypoint(&dep_depth).as_deref(),
        Some(std::path::Path::new("main.do"))
    );

    // 5. Post-extraction zero-data filter rejects code-only ZIP file listings.
    assert!(!deposit_has_extracted_data_payload(&[
        "bundle.zip".into(),
        "master.do".into(),
        "README.txt".into()
    ]));
    assert!(deposit_has_extracted_data_payload(&[
        "bundle.zip".into(),
        "master.do".into(),
        "data/panel.dta".into()
    ]));

    // 6. `stage-ssc` with `replace: false` refuses silently overwriting a conflicting member from
    //    a second package.
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind loopback");
    let addr = listener.local_addr().expect("addr");
    let stop = Arc::new(AtomicBool::new(false));
    let stop_bg = Arc::clone(&stop);
    let server = std::thread::spawn(move || {
        for stream in listener.incoming() {
            if stop_bg.load(Ordering::Acquire) {
                break;
            }
            let Ok(mut stream) = stream else { continue };
            let mut buf = [0u8; 2048];
            let Ok(n) = stream.read(&mut buf) else {
                continue;
            };
            let req = String::from_utf8_lossy(&buf[..n]);
            let path = req
                .lines()
                .next()
                .and_then(|l| l.split_whitespace().nth(1))
                .unwrap_or("/");
            let (status, body): (&str, &[u8]) = match path {
                "/p/pkga.pkg" => ("200 OK", b"v 3\nd 'PKGA': first\nf sharedcmd.ado\ne\n"),
                "/p/sharedcmd.ado" => ("200 OK", b"program define sharedcmd\n di \"A\"\nend\n"),
                "/q/qkgb.pkg" => ("200 OK", b"v 3\nd 'QKGB': second\nf sharedcmd.ado\ne\n"),
                "/q/sharedcmd.ado" => ("200 OK", b"program define sharedcmd\n di \"B\"\nend\n"),
                _ => ("404 Not Found", b""),
            };
            let head = format!(
                "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                body.len()
            );
            let _ = stream.write_all(head.as_bytes());
            let _ = stream.write_all(body);
        }
    });
    let conflict_plus = tmp.path().join("conflict-plus");
    let conflict_cfg = StageSscConfig {
        top_n: 10,
        explicit_packages: vec!["pkga".into(), "qkgb".into()],
        census_report: None,
        qualification_report: None,
        allow_mata_source_fallback: true,
        allow_extra_sources: false,
        replace: false,
        base_url_override: Some(format!("http://{addr}")),
    };
    let cs = stage_ssc_packages(&conflict_plus, &conflict_cfg).expect("stage conflict");
    assert_eq!(cs.installed, vec!["pkga"]);
    assert!(
        cs.failed.iter().any(|(p, _, _)| p == "qkgb"),
        "qkgb must fail on member conflict when replace=false: {cs:?}"
    );
    let kept = std::fs::read_to_string(conflict_plus.join("s/sharedcmd.ado")).unwrap();
    assert!(
        kept.contains("\"A\""),
        "original member must not be overwritten: {kept}"
    );
    stop.store(true, Ordering::Release);
    let _ = TcpStream::connect(addr);
    let _ = server.join();

    // 7. Inconsistent / redacted `partition.json` fails closed on qualify, AND InfraError (e.g.
    //    unusable bwrap binary) is never cached to `.fail.json` or counted in empirical taxonomy.
    let bad_part_dir = tmp.path().join("bad_part");
    std::fs::create_dir_all(&bad_part_dir).unwrap();
    let redacted_part = LockedPartition {
        schema_version: 1,
        cohort_version: "v1".into(),
        salt: TEST_SPLIT_SALT.into(),
        holdout_percent: 25,
        qualified_total: 2,
        holdout_count: 1,
        v1_dev_count: 0,
        v2_fresh_dev_count: 0,
        v3_fresh_dev_count: 0,
        v1_holdout_count: 0,
        v2_fresh_holdout_count: 0,
        v3_fresh_holdout_count: 0,
        baseline_missing_dev_count: 0,
        baseline_missing_holdout_count: 0,
        dev_dois: vec![dev_doi.clone()],
        holdout_dois: Vec::new(),
        v1_holdout_dois: Vec::new(),
        v2_fresh_holdout_dois: Vec::new(),
        v3_fresh_holdout_dois: Vec::new(),
    };
    std::fs::write(
        bad_part_dir.join("partition.json"),
        serde_json::to_string_pretty(&redacted_part).unwrap(),
    )
    .unwrap();
    let part_err = qualify_tier_b_with_cache(
        &bad_part_dir,
        &tmp.path().join("bad_cache"),
        None,
        1,
        10,
        TEST_SPLIT_SALT,
    )
    .expect_err("redacted partition.json must fail closed");
    assert!(
        part_err.contains("inconsistent or redacted"),
        "unexpected err: {part_err}"
    );

    let infra_root = tmp.path().join("infra_test");
    let infra_tier_b = infra_root.join("tier-b");
    let infra_src = infra_root.join("src");
    std::fs::create_dir_all(&infra_src).unwrap();
    std::fs::write(
        infra_src.join("master.do"),
        "clear\nset obs 5\ngen x = _n\n",
    )
    .unwrap();
    seed_local_deposit(
        &infra_src,
        &infra_tier_b,
        "10.9999/crater.infra.1",
        "CraterTest",
        Some(2026),
        LicenseKind::Cc0,
        false,
    )
    .unwrap();
    let crater_bin = env!("CARGO_BIN_EXE_rustata-crater");
    let infra_status = std::process::Command::new(crater_bin)
        .env(ENV_CRATER_SPLIT_SALT, TEST_SPLIT_SALT)
        .args([
            "qualify",
            "--root",
            &infra_root.display().to_string(),
            "--no-ssc-plus",
            "--jobs",
            "1",
            "--timeout-secs",
            "10",
        ])
        .env("RUSTATA_STATA_REF_CACHE", &infra_root)
        .env("RUSTATA_BWRAP_BIN", "/nonexistent-bwrap-crater-probe")
        .env_remove("RUSTATA_CRATER_ALLOW_UNSANDBOXED")
        .status()
        .expect("run rustata-crater with broken bwrap");
    assert!(infra_status.success());
    let infra_qual: QualificationReport = serde_json::from_str(
        &std::fs::read_to_string(infra_tier_b.join("qualification.json")).unwrap(),
    )
    .unwrap();
    assert_eq!(infra_qual.qualified_count, 0);
    assert!(
        infra_qual.taxonomy_counts.is_empty(),
        "InfraError must be excluded from empirical taxonomy_counts: {:?}",
        infra_qual.taxonomy_counts
    );
    assert!(matches!(
        infra_qual.records[0].category,
        StataQualCategory::InfraError(_)
    ));
    let infra_cache_dir = infra_root.join("crater-v1");
    let cached_fails: Vec<_> = std::fs::read_dir(&infra_cache_dir)
        .into_iter()
        .flatten()
        .filter_map(Result::ok)
        .collect();
    assert!(
        cached_fails.is_empty(),
        "InfraError must NOT be written to .fail.json cache: {cached_fails:?}"
    );
}

#[test]
fn round3_report_firewall_raw_blocks_regex_non_ascii_continuation_ssc_and_denominator_regressions()
{
    let dois: Vec<String> = (0..40)
        .map(|i| format!("10.7910/dvn/r3paper{i:03}"))
        .collect();
    let holdout_doi = dois
        .iter()
        .find(|d| assign_split(d, TEST_SPLIT_SALT) == Split::HoldOut)
        .unwrap()
        .clone();
    let dev_doi = dois
        .iter()
        .find(|d| assign_split(d, TEST_SPLIT_SALT) == Split::Dev)
        .unwrap()
        .clone();

    // 1. Report firewall scrubs Hold-Out DOIs from `partition.dev_dois`, `dev.outcomes`,
    //    `dev.failure_clusters[*].sample_dois`, and legacy `Custom(...)` license keys everywhere.
    let mut tampered_part = LockedPartition::build(std::slice::from_ref(&dev_doi), TEST_SPLIT_SALT);
    tampered_part.dev_dois.push(holdout_doi.clone());
    let mut legacy_lics = BTreeMap::new();
    legacy_lics.insert(format!("Custom(terms for {holdout_doi})"), 2);
    legacy_lics.insert("CC0".into(), 1);
    let rep = CraterReport {
        schema_version: 1,
        threads: 1,
        tier_a: None,
        qualification: Some(QualificationReport {
            schema_version: 1,
            total_sampled: 2,
            qualified_count: 1,
            taxonomy_counts: BTreeMap::new(),
            licenses: legacy_lics.clone(),
            partition: tampered_part,
            records: Vec::new(),
        }),
        dev: Some(DevRunReport {
            schema_version: 1,
            threads: 1,
            total_dev: 2,
            passed: 1,
            pass_rate: 0.5,
            speedup: SpeedupSummary::from_samples(&[2.0], 200, 100),
            speedup_paper_only_subset: None,
            failure_clusters: vec![FailureCluster {
                signature: "r(199):test".into(),
                count: 1,
                sample_dois: vec![dev_doi.clone(), holdout_doi.clone()],
            }],
            outcomes: vec![
                DevOutcome {
                    doi: dev_doi.clone(),
                    slug: doi_slug(&dev_doi),
                    pass: true,
                    rustata_rc: 0,
                    rustata_ms: 10,
                    stata_ms: 20,
                    rustata_paper: None,
                    stata_paper: None,
                    timing_basis: TimingBasis::ProcessWall,
                    speedup: 2.0,
                    failure_signature: None,
                    static_missing_gt_traps: 0,
                    files_compared: 1,
                    deposit_files_compared: 1,
                },
                DevOutcome {
                    doi: holdout_doi.clone(),
                    slug: doi_slug(&holdout_doi),
                    pass: false,
                    rustata_rc: 199,
                    rustata_ms: 10,
                    stata_ms: 20,
                    rustata_paper: None,
                    stata_paper: None,
                    timing_basis: TimingBasis::ProcessWall,
                    speedup: 2.0,
                    failure_signature: Some("r(199):test".into()),
                    static_missing_gt_traps: 0,
                    files_compared: 0,
                    deposit_files_compared: 0,
                },
            ],
        }),
        blind_holdout: Some(BlindHoldOutCheckpoint {
            schema_version: 1,
            checkpoint: "r3".into(),
            firewall_redacted: false,
            evaluation_count: 1,
            passed: 1,
            n_holdout: 1,
            pass_rate: 1.0,
            v1_passed: None,
            v1_n_holdout: None,
            v2_fresh_passed: None,
            v2_fresh_n_holdout: None,
            v3_fresh_passed: None,
            v3_fresh_n_holdout: None,
            speedup: SpeedupSummary::from_samples(&[2.0], 200, 100),
            licenses: legacy_lics,
        }),
    };
    let safe = rep.redacted();
    let safe_json = serde_json::to_string(&safe).unwrap();
    assert!(
        !safe_json.contains(&holdout_doi),
        "Hold-Out DOI leaked through redacted report: {safe_json}"
    );
    assert_eq!(
        safe.qualification.as_ref().unwrap().licenses.get("Custom"),
        Some(&2)
    );
    assert_eq!(
        safe.blind_holdout.as_ref().unwrap().licenses.get("Custom"),
        Some(&2)
    );
    assert!(safe.blind_holdout.as_ref().unwrap().firewall_redacted);
    assert_eq!(safe.dev.as_ref().unwrap().outcomes.len(), 1);
    assert!(
        safe.dev.as_ref().unwrap().failure_clusters.is_empty(),
        "failure clusters rebuilt from passing Dev outcomes must drop Hold-Out-only cluster"
    );

    // 2. Staging safety regressions:
    //    - regex `^\d+$`, empty `local main ""`, `local x = strpos(s, "/Users/alice")` untouched
    //    - raw `input ... end` data rows untouched
    //    - `save ///` continuation & `copy` destination protected from basename rebinding
    //    - Latin-1 `0xF1` preserved byte-for-byte in path normalization (ZERO `0x1F` sentinel!)
    //    - `net install demo, from("./other")` and `ssc install demo, ///` NOT short-circuited
    //    - `gen x = direxists("results")` MUST NOT create `results/`
    let tmp = tempfile::tempdir().unwrap();
    let dep = tmp.path().join("dep_r3");
    std::fs::create_dir_all(dep.join("archive/old")).unwrap();
    std::fs::create_dir_all(dep.join("temp")).unwrap();
    std::fs::write(dep.join("archive/old/cont.dta"), b"old-cont").unwrap();
    std::fs::write(dep.join("archive/old/copied.dta"), b"old-copied").unwrap();
    std::fs::write(dep.join("src.dta"), b"src").unwrap();

    let ssc = tmp.path().join("ssc_r3");
    std::fs::create_dir_all(ssc.join("d")).unwrap();
    std::fs::create_dir_all(ssc.join("e")).unwrap();
    std::fs::write(ssc.join("d/demo.ado"), "program define demo\nend\n").unwrap();
    std::fs::write(ssc.join("e/estout.ado"), "program define estout\nend\n").unwrap();
    std::fs::write(
        ssc.join("stata.trk"),
        "N demo.pkg\nf d/demo.ado\ne\nN estout.pkg\nf e/estout.ado\ne\n",
    )
    .unwrap();

    let mut script = Vec::new();
    script.extend_from_slice(b"local digits \"^\\d+$\"\n");
    script.extend_from_slice(b"local main \"\"\n");
    script.extend_from_slice(b"local idx = strpos(s, \"/Users/alice/proj\")\n");
    script.extend_from_slice(b"gen byte has_res = direxists(\"results\")\n");
    script.extend_from_slice(b"input str10 op str120 dir\n");
    script.extend_from_slice(b"cd \"/Users/alice/project\"\n");
    script.extend_from_slice(b"end\n");
    script.extend_from_slice(b"save ///\n\"temp/cont.dta\", replace\n");
    script.extend_from_slice(b"use \"temp/cont.dta\", clear\n");
    script.extend_from_slice(b"copy \"src.dta\" \"temp/copied.dta\", replace\n");
    script.extend_from_slice(b"use \"temp/copied.dta\", clear\n");
    script.extend_from_slice(b"use \"Espa\xf1a\\datos.dta\", clear\n");
    script.extend_from_slice(b"net install demo, from(\"./other-package\") replace\n");
    script.extend_from_slice(b"ssc install demo, ///\nreplace\n");
    script.extend_from_slice(b"net from https://fmwww.bc.edu/repec/bocode/e/\n");
    script.extend_from_slice(b"net install estout, replace\n");
    std::fs::write(dep.join("master.do"), &script).unwrap();

    let stage = tmp.path().join("stage_r3");
    let tx = prepare_staged_deposit(&dep, &stage, std::path::Path::new("master.do"), Some(&ssc))
        .expect("prepare r3");
    let out_bytes = std::fs::read(stage.join("master.do")).unwrap();
    assert!(
        !out_bytes.contains(&0x1F),
        "0x1F sentinel leaked into staged script!"
    );
    assert!(
        out_bytes.windows(16).any(|w| w == b"Espa\xf1a/datos.dta"),
        "Latin-1 0xF1 path normalization corrupted bytes!"
    );
    let tx_json = serde_json::to_string(&tx).unwrap();
    assert!(
        !tx_json.contains("\\u001f"),
        "0x1F sentinel leaked into provenance: {tx_json}"
    );
    let out = String::from_utf8_lossy(&out_bytes);
    assert!(out.contains("local digits \"^\\d+$\"\n"), "{out}");
    assert!(out.contains("local main \"\"\n"), "{out}");
    assert!(
        out.contains("local idx = strpos(s, \"/Users/alice/proj\")\n"),
        "{out}"
    );
    assert!(
        out.contains("input str10 op str120 dir\ncd \"/Users/alice/project\"\nend\n"),
        "raw input block was rewritten: {out}"
    );
    assert!(
        out.contains("use \"temp/cont.dta\", clear\n"),
        "continued save target was redirected: {out}"
    );
    assert!(
        out.contains("use \"temp/copied.dta\", clear\n"),
        "copy destination target was redirected: {out}"
    );
    assert!(
        out.contains("net install demo, from(\"./other-package\") replace\n"),
        "local net install was falsely short-circuited: {out}"
    );
    assert!(
        out.contains("ssc install demo, ///\nreplace\n"),
        "continued ssc install was falsely short-circuited: {out}"
    );
    assert!(
        out.contains("/* [crater: short-circuited already-staged SSC package estout] */"),
        "SSC-targeted net install should short-circuit: {out}"
    );
    assert!(
        !stage.join("results").exists(),
        "direxists(\"results\") must NOT create results/ directory"
    );

    // 3. AutoPreloadLoneDta must NOT fire on `#delimit ;` line `display 1; append using one.dta;`.
    let dep_semi_append = tmp.path().join("dep_semi_append");
    std::fs::create_dir_all(&dep_semi_append).unwrap();
    std::fs::write(dep_semi_append.join("one.dta"), b"fake").unwrap();
    std::fs::write(
        dep_semi_append.join("run.do"),
        "#delimit ;\ndisplay 1; append using one.dta;\n#delimit cr\n",
    )
    .unwrap();
    let st_semi_append = tmp.path().join("st_semi_append");
    let tx_sa = prepare_staged_deposit(
        &dep_semi_append,
        &st_semi_append,
        std::path::Path::new("run.do"),
        None,
    )
    .unwrap();
    assert!(
        !tx_sa
            .iter()
            .any(|t| matches!(t, MechanicalTransform::AutoPreloadLoneDta { .. })),
        "semicolon-delimited append must NOT trigger AutoPreloadLoneDta: {tx_sa:?}"
    );

    // 4. Workflow denominator enforcement: partition with 1 Dev DOI + 0 passing records fails closed.
    let denom_dir = tmp.path().join("denom_check");
    std::fs::create_dir_all(&denom_dir).unwrap();
    let valid_part = LockedPartition::build(std::slice::from_ref(&dev_doi), TEST_SPLIT_SALT);
    std::fs::write(
        denom_dir.join("partition.json"),
        serde_json::to_string_pretty(&valid_part).unwrap(),
    )
    .unwrap();
    let empty_qual = QualificationReport {
        schema_version: 1,
        total_sampled: 1,
        qualified_count: 1,
        taxonomy_counts: BTreeMap::new(),
        licenses: BTreeMap::new(),
        partition: valid_part,
        records: Vec::new(),
    };
    std::fs::write(
        denom_dir.join("qualification.json"),
        serde_json::to_string_pretty(&empty_qual).unwrap(),
    )
    .unwrap();
    let denom_err = run_dev_split_with_cache(
        &denom_dir,
        &tmp.path().join("denom_cache"),
        std::path::Path::new("/bin/false"),
        None,
        1,
        10,
        TEST_SPLIT_SALT,
    )
    .expect_err("partition/records denominator mismatch must fail closed");
    assert!(
        denom_err.contains("inconsistent workflow denominator"),
        "unexpected err: {denom_err}"
    );
    let qual_err = qualify_tier_b_with_cache(
        &denom_dir,
        &tmp.path().join("denom_cache"),
        None,
        1,
        10,
        TEST_SPLIT_SALT,
    )
    .expect_err("qualify must also fail closed on inconsistent existing qualification.json");
    assert!(
        qual_err.contains("inconsistent workflow denominator"),
        "unexpected err: {qual_err}"
    );
}

#[test]
fn round4_firewall_operands_preload_raw_blocks_ssc_dir_and_report_regressions() {
    let dois: Vec<String> = (0..40)
        .map(|i| format!("10.7910/dvn/r4paper{i:03}"))
        .collect();
    let holdout_doi = dois
        .iter()
        .find(|d| assign_split(d, TEST_SPLIT_SALT) == Split::HoldOut)
        .unwrap()
        .clone();
    let dev_doi = dois
        .iter()
        .find(|d| assign_split(d, TEST_SPLIT_SALT) == Split::Dev)
        .unwrap()
        .clone();
    let part = LockedPartition::build(std::slice::from_ref(&dev_doi), TEST_SPLIT_SALT);

    // 1. Firewall errors MUST be identifier-free (never echo the rejected Hold-Out DOI).
    let fw_err = HoldOutFirewall::assert_dev_allowed(&part, &holdout_doi)
        .expect_err("Hold-Out DOI must be rejected");
    assert!(fw_err.contains("FIREWALL VIOLATION"));
    assert!(
        !fw_err.contains(&holdout_doi),
        "firewall diagnostic leaked rejected DOI: {fw_err}"
    );

    // 2. Complete report redaction: Tier A licenses, taxonomy keys, cluster rebuild from outcomes.
    let mut dirty_tax = BTreeMap::new();
    dirty_tax.insert(format!("leaked_{holdout_doi}"), 1);
    dirty_tax.insert("pass".into(), 1);
    let mut dirty_tier_a_lic = BTreeMap::new();
    dirty_tier_a_lic.insert(format!("Custom({holdout_doi})"), 3);
    let mut dirty_by_journal = BTreeMap::new();
    dirty_by_journal.insert(
        format!("Dataverse ({holdout_doi})"),
        rustata_stata_test::crater::census::JournalYearBucket::default(),
    );
    let mut clean_qje_bucket = rustata_stata_test::crater::census::JournalYearBucket {
        deposits: 1,
        ..Default::default()
    };
    clean_qje_bucket.top_commands.insert("regress".into(), 10);
    clean_qje_bucket
        .top_commands
        .insert(doi_slug(&holdout_doi), 1);
    dirty_by_journal.insert("QJE".into(), clean_qje_bucket);
    let dirty_rep = CraterReport {
        schema_version: 1,
        threads: 1,
        tier_a: Some(rustata_stata_test::crater::census::TierACensusReport {
            schema_version: 1,
            deposits_scanned: 1,
            holdout_deposits_skipped: 1,
            scripts_parsed: 1,
            scripts_clean: 1,
            scripts_with_parse_errors: 0,
            clean_parse_rate: 1.0,
            total_commands: 1,
            total_diagnostics: 0,
            top_commands: vec![
                ("regress".into(), 10),
                (doi_slug(&holdout_doi), 1),
                (holdout_doi.clone(), 1),
            ],
            top_ssc_packages: Vec::new(),
            diagnostic_codes: BTreeMap::new(),
            footguns: Default::default(),
            by_journal: dirty_by_journal,
            by_year: BTreeMap::new(),
            licenses: dirty_tier_a_lic,
        }),
        qualification: Some(QualificationReport {
            schema_version: 1,
            total_sampled: 1,
            qualified_count: 1,
            taxonomy_counts: dirty_tax,
            licenses: BTreeMap::new(),
            partition: part.clone(),
            records: Vec::new(),
        }),
        dev: Some(DevRunReport {
            schema_version: 1,
            threads: 1,
            total_dev: 1,
            passed: 1,
            pass_rate: 1.0,
            speedup: SpeedupSummary::from_samples(&[2.0], 200, 100),
            speedup_paper_only_subset: None,
            failure_clusters: vec![FailureCluster {
                signature: format!("forged_{holdout_doi}"),
                count: 1,
                sample_dois: vec![holdout_doi.clone()],
            }],
            outcomes: vec![DevOutcome {
                doi: dev_doi.clone(),
                slug: doi_slug(&dev_doi),
                pass: true,
                rustata_rc: 0,
                rustata_ms: 10,
                stata_ms: 20,
                rustata_paper: None,
                stata_paper: None,
                timing_basis: TimingBasis::ProcessWall,
                speedup: 2.0,
                failure_signature: None,
                static_missing_gt_traps: 0,
                files_compared: 1,
                deposit_files_compared: 1,
            }],
        }),
        blind_holdout: None,
    };
    let clean = dirty_rep.redacted();
    let clean_json = serde_json::to_string(&clean).unwrap();
    assert!(
        !clean_json.contains(&holdout_doi),
        "Hold-Out marker leaked into redacted report: {clean_json}"
    );
    assert!(
        !clean_json.contains(&doi_slug(&holdout_doi)),
        "Hold-Out slug leaked into redacted report: {clean_json}"
    );
    let clean_ta = clean.tier_a.as_ref().unwrap();
    assert_eq!(clean_ta.licenses.get("Custom"), Some(&3));
    assert!(clean_ta.by_journal.contains_key("QJE"));
    assert_eq!(clean_ta.by_journal.len(), 1);
    assert_eq!(clean_ta.top_commands, vec![("regress".into(), 10)]);
    assert!(clean.dev.as_ref().unwrap().failure_clusters.is_empty());

    // 3. Staging safety:
    //    - `if s=="A using latest.dta test"` and `do child.do using "old/latest.dta"` untouched
    //    - `/* prep */ input` and `quietly: input` protect raw data rows
    //    - `^$prefix\d+$`, `"D:East"`, `"[Your name]"` untouched
    //    - multiline `;`-delimited `save`, `save /* comment */ latest.dta`, compound quotes, and
    //      macro-concatenated `${out}latest2.dta` protect written basenames
    //    - `save demo.dta, replace // results/new.dta` and `file write h "results/x"` do NOT create `results/`
    //    - local `net install pkg, from("./fmwww.bc.edu/repec/bocode/e/")` NOT short-circuited
    //    - genuine SSC `net from https://fmwww.bc.edu/repec/bocode/e/` + `net install estout` BOTH short-circuited
    //    - stale `stata.trk` entry with zero `f` members NOT treated as staged
    let tmp = tempfile::tempdir().unwrap();
    let ssc = tmp.path().join("ssc_r4");
    std::fs::create_dir_all(ssc.join("e")).unwrap();
    std::fs::write(ssc.join("e/estout.ado"), "program define estout\nend\n").unwrap();
    std::fs::write(
        ssc.join("stata.trk"),
        "N ghost.pkg\ne\nN missingfile.pkg\nf m/missingfile.ado\ne\nN estout.pkg\nf e/estout.ado\ne\n",
    )
    .unwrap();
    let staged_set = list_staged_ssc_packages(&ssc);
    assert!(staged_set.contains("estout"));
    assert!(
        !staged_set.contains("ghost"),
        "empty ledger entry must not be considered staged: {staged_set:?}"
    );
    assert!(
        !staged_set.contains("missingfile"),
        "missing member file must not be considered staged: {staged_set:?}"
    );

    let dep = tmp.path().join("dep_r4");
    std::fs::create_dir_all(dep.join("archive")).unwrap();
    std::fs::write(dep.join("archive/latest.dta"), b"old").unwrap();
    std::fs::write(dep.join("archive/latest2.dta"), b"old2").unwrap();
    std::fs::write(dep.join("archive/mlsemi.dta"), b"old3").unwrap();
    std::fs::write(dep.join("archive/comp.dta"), b"old4").unwrap();
    std::fs::write(dep.join("child.do"), "di 1\n").unwrap();
    std::fs::write(dep.join("base.dta"), b"base").unwrap();
    std::fs::write(
        dep.join("master.do"),
        concat!(
            "use base.dta if s==\"A using latest.dta test\", clear\n",
            "do child.do using \"old/latest.dta\"\n",
            "local re \"^$prefix\\d+$\"\n",
            "local code \"D:East\"\n",
            "local author \"[Your name]\"\n",
            "/* prep */ input str40 x\n",
            "cd \"/Users/alice/project\"\n",
            "end\n",
            "quietly: input str40 y\n",
            "cd \"/Users/bob/project\"\n",
            "end\n",
            "save /* comment */ \"latest.dta\", replace\n",
            "use \"latest.dta\", clear\n",
            "save \"${out}latest2.dta\", replace\n",
            "use \"latest2.dta\", clear\n",
            "save `\"comp.dta\"', replace\n",
            "use \"comp.dta\", clear\n",
            "#delimit ;\n",
            "save\n",
            "    \"mlsemi.dta\", replace;\n",
            "use \"mlsemi.dta\", clear;\n",
            "#delimit cr\n",
            "save demo.dta, replace // results/new.dta\n",
            "file write fh \"results/not_a_dir\" _n\n",
            "net install estout, from(\"./fmwww.bc.edu/repec/bocode/e/\") replace\n",
            "net from https://fmwww.bc.edu/repec/bocode/e/\n",
            "net install estout, replace\n",
        ),
    )
    .unwrap();

    let stage = tmp.path().join("stage_r4");
    let _tx = prepare_staged_deposit(&dep, &stage, std::path::Path::new("master.do"), Some(&ssc))
        .expect("prepare r4");
    let out = std::fs::read_to_string(stage.join("master.do")).unwrap();
    assert!(
        out.contains("use base.dta if s==\"A using latest.dta test\", clear\n"),
        "filter literal using was rewritten: {out}"
    );
    assert!(
        out.contains("do child.do using \"old/latest.dta\"\n"),
        "child script arg was rewritten: {out}"
    );
    assert!(out.contains("local re \"^$prefix\\d+$\"\n"), "{out}");
    assert!(out.contains("local code \"D:East\"\n"), "{out}");
    assert!(out.contains("local author \"[Your name]\"\n"), "{out}");
    assert!(out.contains("cd \"/Users/alice/project\"\nend\n"), "{out}");
    assert!(out.contains("cd \"/Users/bob/project\"\nend\n"), "{out}");
    assert!(out.contains("use \"latest.dta\", clear\n"), "{out}");
    assert!(out.contains("use \"latest2.dta\", clear\n"), "{out}");
    assert!(out.contains("use \"comp.dta\", clear\n"), "{out}");
    assert!(out.contains("use \"mlsemi.dta\", clear;\n"), "{out}");
    assert!(
        out.contains("net install estout, from(\"./fmwww.bc.edu/repec/bocode/e/\") replace\n"),
        "local path mimicking BC URL was falsely short-circuited: {out}"
    );
    assert!(
        out.contains("/* [crater: short-circuited offline SSC net from] */"),
        "SSC net from before staged net install should short-circuit: {out}"
    );
    assert!(
        !stage.join("results").exists(),
        "comment / file write must NOT create results/: {out}"
    );

    // 4. Auto-preload MUST NOT fire on single-line `mata: x = 1` + `append`, `quietly: append`,
    //    or `#delimit ;` with `* note; append using one.dta;`.
    for (name, body) in [
        ("mata_oneline", "mata: x = 1\nappend using one.dta\n"),
        ("qui_colon", "quietly: append using one.dta\n"),
        (
            "semi_star",
            "#delimit ;\n* note; append using one.dta;\n#delimit cr\n",
        ),
    ] {
        let d = tmp.path().join(format!("dep_pl_{name}"));
        let s = tmp.path().join(format!("st_pl_{name}"));
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join("one.dta"), b"fake").unwrap();
        std::fs::write(d.join("run.do"), body).unwrap();
        let tx = prepare_staged_deposit(&d, &s, std::path::Path::new("run.do"), None).unwrap();
        assert!(
            !tx.iter()
                .any(|t| matches!(t, MechanicalTransform::AutoPreloadLoneDta { .. })),
            "case `{name}` falsely triggered AutoPreloadLoneDta: {tx:?}"
        );
    }

    // 5. `rustata-crater report` fails closed when `dev-report.json` has a stale subset of
    //    qualified Dev DOIs (1/1 alongside 2 qualified Dev DOIs).
    let dev2 = dois
        .iter()
        .filter(|d| assign_split(d, TEST_SPLIT_SALT) == Split::Dev)
        .nth(1)
        .unwrap()
        .clone();
    let stale_root = tmp.path().join("stale_dev_rep");
    let stale_tb = stale_root.join("tier-b");
    std::fs::create_dir_all(&stale_tb).unwrap();
    let part2 = LockedPartition::build(&[dev_doi.clone(), dev2.clone()], TEST_SPLIT_SALT);
    std::fs::write(
        stale_tb.join("partition.json"),
        serde_json::to_string_pretty(&part2).unwrap(),
    )
    .unwrap();
    let q2 = QualificationReport {
        schema_version: 1,
        total_sampled: 2,
        qualified_count: 2,
        taxonomy_counts: BTreeMap::from([("pass".into(), 2)]),
        licenses: BTreeMap::from([("CC0".into(), 2)]),
        partition: part2,
        records: vec![
            QualificationRecord {
                doi: dev_doi.clone(),
                slug: doi_slug(&dev_doi),
                license: LicenseKind::Cc0,
                entrypoint: Some("master.do".into()),
                category: StataQualCategory::Pass,
                stata_rc: 0,
                stata_ms: 10,
                output_files: 1,
                ref_cache_key: Some("k1".into()),
                mechanical_transforms: Vec::new(),
                missing_command_hint: None,
            },
            QualificationRecord {
                doi: dev2.clone(),
                slug: doi_slug(&dev2),
                license: LicenseKind::Cc0,
                entrypoint: Some("master.do".into()),
                category: StataQualCategory::Pass,
                stata_rc: 0,
                stata_ms: 10,
                output_files: 1,
                ref_cache_key: Some("k2".into()),
                mechanical_transforms: Vec::new(),
                missing_command_hint: None,
            },
        ],
    };
    std::fs::write(
        stale_tb.join("qualification.json"),
        serde_json::to_string_pretty(&q2).unwrap(),
    )
    .unwrap();
    let stale_dev = DevRunReport {
        schema_version: 1,
        threads: 1,
        total_dev: 1,
        passed: 1,
        pass_rate: 1.0,
        speedup: SpeedupSummary::from_samples(&[2.0], 20, 10),
        speedup_paper_only_subset: None,
        failure_clusters: Vec::new(),
        outcomes: vec![DevOutcome {
            doi: dev_doi.clone(),
            slug: doi_slug(&dev_doi),
            pass: true,
            rustata_rc: 0,
            rustata_ms: 5,
            stata_ms: 10,
            rustata_paper: None,
            stata_paper: None,
            timing_basis: TimingBasis::ProcessWall,
            speedup: 2.0,
            failure_signature: None,
            static_missing_gt_traps: 0,
            files_compared: 1,
            deposit_files_compared: 1,
        }],
    };
    std::fs::write(
        stale_tb.join("dev-report.json"),
        serde_json::to_string_pretty(&stale_dev).unwrap(),
    )
    .unwrap();
    let crater_bin = env!("CARGO_BIN_EXE_rustata-crater");
    let rep_out = std::process::Command::new(crater_bin)
        .env(ENV_CRATER_SPLIT_SALT, TEST_SPLIT_SALT)
        .args(["report", "--root", &stale_root.display().to_string()])
        .output()
        .expect("run report on stale dev-report.json");
    assert!(
        !rep_out.status.success(),
        "stale dev-report.json (1/1 vs 2 Dev DOIs) must fail closed"
    );

    // 6. Tier A census (`run_tier_a_census_with_salt`) strictly skips Hold-Out-bucket DOIs, counting
    //    only `holdout_deposits_skipped` without parsing or aggregating Hold-Out scripts or journals.
    let ta_root = tmp.path().join("tier_a_fw");
    let ta_dev_src = tmp.path().join("ta_dev_src");
    let ta_ho_src = tmp.path().join("ta_ho_src");
    std::fs::create_dir_all(&ta_dev_src).unwrap();
    std::fs::create_dir_all(&ta_ho_src).unwrap();
    std::fs::write(ta_dev_src.join("main.do"), "regress y x\n").unwrap();
    std::fs::write(ta_ho_src.join("secret.do"), "secret_holdout_cmd y x\n").unwrap();
    seed_local_deposit(
        &ta_dev_src,
        &ta_root,
        &dev_doi,
        "DevJournal",
        Some(2025),
        LicenseKind::Cc0,
        true,
    )
    .unwrap();
    seed_local_deposit(
        &ta_ho_src,
        &ta_root,
        &holdout_doi,
        "SecretHoldoutJournal",
        Some(2025),
        LicenseKind::CcBy,
        true,
    )
    .unwrap();
    let ta_rep = run_tier_a_census_with_salt(&ta_root, TEST_SPLIT_SALT).expect("tier-a census");
    assert_eq!(ta_rep.deposits_scanned, 1);
    assert_eq!(ta_rep.holdout_deposits_skipped, 1);
    assert_eq!(ta_rep.scripts_parsed, 1);
    assert!(ta_rep.by_journal.contains_key("DevJournal"));
    assert!(!ta_rep.by_journal.contains_key("SecretHoldoutJournal"));
    assert!(
        !ta_rep
            .top_commands
            .iter()
            .any(|(c, _)| c == "secret_holdout_cmd"),
        "Hold-Out script command entered Tier A census: {:?}",
        ta_rep.top_commands
    );

    // 7. `rustata-crater report` validates `holdout-checkpoint.json` against locked `partition.json`.
    std::fs::remove_file(stale_tb.join("dev-report.json")).unwrap();
    let bad_cp = BlindHoldOutCheckpoint {
        schema_version: 1,
        checkpoint: "bad-cp".into(),
        firewall_redacted: true,
        evaluation_count: 1,
        passed: 1,
        n_holdout: 99, // mismatch vs 0 Hold-Out DOIs in `part2`
        pass_rate: 1.0,
        v1_passed: None,
        v1_n_holdout: None,
        v2_fresh_passed: None,
        v2_fresh_n_holdout: None,
        v3_fresh_passed: None,
        v3_fresh_n_holdout: None,
        speedup: SpeedupSummary::from_samples(&[2.0], 20, 10),
        licenses: BTreeMap::new(),
    };
    std::fs::write(
        stale_tb.join("holdout-checkpoint.json"),
        serde_json::to_string_pretty(&bad_cp).unwrap(),
    )
    .unwrap();
    let bad_cp_out = std::process::Command::new(crater_bin)
        .env(ENV_CRATER_SPLIT_SALT, TEST_SPLIT_SALT)
        .args(["report", "--root", &stale_root.display().to_string()])
        .output()
        .expect("run report on mismatched holdout-checkpoint.json");
    assert!(
        !bad_cp_out.status.success(),
        "mismatched holdout-checkpoint.json (n_holdout=99 vs 0) must fail closed"
    );
}

fn make_test_zip(entries: &[(&str, &[u8], bool)]) -> Vec<u8> {
    use std::io::Write;
    let mut cursor = std::io::Cursor::new(Vec::new());
    {
        let mut zw = zip::ZipWriter::new(&mut cursor);
        for &(name, data, is_symlink) in entries {
            let opts = zip::write::SimpleFileOptions::default()
                .compression_method(zip::CompressionMethod::Deflated);
            if is_symlink {
                zw.add_symlink(name, std::str::from_utf8(data).unwrap(), opts)
                    .unwrap();
            } else {
                zw.start_file(name, opts).unwrap();
                zw.write_all(data).unwrap();
            }
        }
        zw.finish().unwrap();
    }
    cursor.into_inner()
}

fn make_test_gzip(payload: &[u8]) -> Vec<u8> {
    // Compress via zip's deflate backend, then extract the raw DEFLATE stream + CRC32 + ISIZE
    // and wrap in a standard RFC 1952 `.gz` container.
    let z = make_test_zip(&[("inner", payload, false)]);
    // Parse LFH to pull crc32, comp_size, uncomp_size, raw deflate bytes.
    let crc32 = u32::from_le_bytes(z[14..18].try_into().unwrap());
    let comp_len = u32::from_le_bytes(z[18..22].try_into().unwrap()) as usize;
    let name_len = u16::from_le_bytes(z[26..28].try_into().unwrap()) as usize;
    let extra_len = u16::from_le_bytes(z[28..30].try_into().unwrap()) as usize;
    let deflate_start = 30 + name_len + extra_len;
    let deflate_bytes = &z[deflate_start..deflate_start + comp_len];

    let mut gz = Vec::with_capacity(10 + deflate_bytes.len() + 8);
    gz.extend_from_slice(&[0x1f, 0x8b, 0x08, 0x00, 0, 0, 0, 0, 0, 0xff]);
    gz.extend_from_slice(deflate_bytes);
    gz.extend_from_slice(&crc32.to_le_bytes());
    gz.extend_from_slice(&(payload.len() as u32).to_le_bytes());
    gz
}

fn make_test_tar(entries: &[(&str, u8, &[u8])]) -> Vec<u8> {
    let mut tar = Vec::new();
    for &(name, typeflag, data) in entries {
        let mut hdr = [0u8; 512];
        let nb = name.as_bytes();
        hdr[..nb.len().min(100)].copy_from_slice(&nb[..nb.len().min(100)]);
        hdr[100..108].copy_from_slice(b"0000644\0");
        hdr[108..116].copy_from_slice(b"0000000\0");
        hdr[116..124].copy_from_slice(b"0000000\0");
        let sz_oct = format!("{:011o}\0", data.len());
        hdr[124..136].copy_from_slice(sz_oct.as_bytes());
        hdr[136..148].copy_from_slice(b"00000000000\0");
        hdr[148..156].copy_from_slice(b"        ");
        hdr[156] = typeflag;
        hdr[257..263].copy_from_slice(b"ustar\0");
        hdr[263..265].copy_from_slice(b"00");
        let csum: u64 = hdr.iter().map(|&b| b as u64).sum();
        let csum_str = format!("{csum:06o}\0 ");
        hdr[148..156].copy_from_slice(csum_str.as_bytes());
        tar.extend_from_slice(&hdr);
        tar.extend_from_slice(data);
        let rem = data.len() % 512;
        if rem != 0 {
            tar.resize(tar.len() + (512 - rem), 0);
        }
    }
    tar.resize(tar.len() + 1024, 0);
    tar
}

#[test]
fn crater_v2_ssc_foreach_if_rc_feedback_loop_and_native_allowlist() {
    use rustata_stata_test::crater::runner::{
        extract_missing_command_hint, prepare_staged_deposit_with_native,
    };
    use rustata_stata_test::crater::ssc_stage::{
        harvest_dev_missing_ssc_packages, list_staged_stata_native_packages,
        resolve_stage_package_list,
    };

    let tmp = tempfile::tempdir().unwrap();

    // 1. `extract_missing_command_hint` extracts clean single-token identifiers from r(199)/r(631).
    assert_eq!(
        extract_missing_command_hint(199, "command pdslasso is unrecognized\nr(199);\n").as_deref(),
        Some("pdslasso")
    );
    assert_eq!(
        extract_missing_command_hint(
            631,
            ". ssc install grc1leg, replace\nhost not found\nr(631);\n"
        )
        .as_deref(),
        Some("grc1leg")
    );
    assert_eq!(
        extract_missing_command_hint(199, "command ../etc/passwd is unrecognized\nr(199);\n"),
        None
    );

    // 2. Feedback-loop harvester strictly ignores Hold-Out records and ranks Dev hints.
    let dois: Vec<String> = (0..40).map(|i| format!("10.7910/dvn/v2fb{i:03}")).collect();
    let dev1 = dois
        .iter()
        .find(|d| assign_split(d, TEST_SPLIT_SALT) == Split::Dev)
        .unwrap()
        .clone();
    let dev2 = dois
        .iter()
        .filter(|d| assign_split(d, TEST_SPLIT_SALT) == Split::Dev)
        .nth(1)
        .unwrap()
        .clone();
    let ho1 = dois
        .iter()
        .find(|d| assign_split(d, TEST_SPLIT_SALT) == Split::HoldOut)
        .unwrap()
        .clone();
    let qual = QualificationReport {
        schema_version: 1,
        total_sampled: 3,
        qualified_count: 0,
        taxonomy_counts: BTreeMap::from([("missing_ssc_package".into(), 3)]),
        licenses: BTreeMap::from([("CC0".into(), 3)]),
        partition: LockedPartition::build(&[], TEST_SPLIT_SALT),
        records: vec![
            QualificationRecord {
                doi: dev1.clone(),
                slug: doi_slug(&dev1),
                license: LicenseKind::Cc0,
                entrypoint: Some("m.do".into()),
                category: StataQualCategory::MissingSscPackage,
                stata_rc: 199,
                stata_ms: 10,
                output_files: 0,
                ref_cache_key: None,
                mechanical_transforms: Vec::new(),
                missing_command_hint: Some("pdslasso".into()),
            },
            QualificationRecord {
                doi: dev2.clone(),
                slug: doi_slug(&dev2),
                license: LicenseKind::Cc0,
                entrypoint: Some("m.do".into()),
                category: StataQualCategory::MissingSscPackage,
                stata_rc: 199,
                stata_ms: 10,
                output_files: 0,
                ref_cache_key: None,
                mechanical_transforms: Vec::new(),
                missing_command_hint: Some("pdslasso".into()),
            },
            QualificationRecord {
                doi: ho1.clone(),
                slug: doi_slug(&ho1),
                license: LicenseKind::Cc0,
                entrypoint: Some("m.do".into()),
                category: StataQualCategory::MissingSscPackage,
                stata_rc: 199,
                stata_ms: 10,
                output_files: 0,
                ref_cache_key: None,
                mechanical_transforms: Vec::new(),
                missing_command_hint: Some("secret_holdout_pkg".into()),
            },
        ],
    };
    let qual_path = tmp.path().join("qualification.json");
    std::fs::write(&qual_path, serde_json::to_string_pretty(&qual).unwrap()).unwrap();
    let harvested = harvest_dev_missing_ssc_packages(&qual_path).expect("harvest dev");
    assert_eq!(harvested, vec![("pdslasso".to_string(), 2)]);
    let stage_list = resolve_stage_package_list(&StageSscConfig {
        top_n: 5,
        qualification_report: Some(qual_path),
        ..Default::default()
    });
    assert_eq!(stage_list[0], "pdslasso");
    assert!(!stage_list.iter().any(|p| p == "secret_holdout_pkg"));

    // 3. Isolated `stata-native-plus` allowlist admits Rustata native companions (`ivreg2`, `gtools`)
    //    and refuses arbitrary non-allowlisted packages.
    let ssc_plus = tmp.path().join("ssc-plus");
    std::fs::create_dir_all(ssc_plus.join("e")).unwrap();
    std::fs::create_dir_all(ssc_plus.join("o")).unwrap();
    std::fs::write(
        ssc_plus.join("e/estout.ado"),
        "program define estout\nend\n",
    )
    .unwrap();
    std::fs::write(
        ssc_plus.join("o/outreg2.ado"),
        "program define outreg2\nend\n",
    )
    .unwrap();
    std::fs::write(
        ssc_plus.join("stata.trk"),
        "N estout.pkg\nf e/estout.ado\ne\nN outreg2.pkg\nf o/outreg2.ado\ne\n",
    )
    .unwrap();

    let native_plus = tmp.path().join("stata-native-plus");
    std::fs::create_dir_all(native_plus.join("i")).unwrap();
    std::fs::create_dir_all(native_plus.join("u")).unwrap();
    std::fs::write(native_plus.join("i/ivreg2.ado"), "* stub\n").unwrap();
    std::fs::write(native_plus.join("u/unlisted_bin.ado"), "* stub\n").unwrap();
    std::fs::write(
        native_plus.join("stata.trk"),
        "N ivreg2.pkg\nf i/ivreg2.ado\ne\nN unlisted_bin.pkg\nf u/unlisted_bin.ado\ne\n",
    )
    .unwrap();
    let native_set = list_staged_stata_native_packages(&native_plus, Some(&ssc_plus));
    assert!(native_set.contains("ivreg2"));
    assert!(!native_set.contains("unlisted_bin"));

    // 4. Symmetric `foreach` install short-circuiting (all-staged, partial pure-install, mixed
    //    install+analysis, `of local`, `if _rc`, `#delimit ;`, and `if _rc ... else` guard).
    let dep = tmp.path().join("dep_fe");
    std::fs::create_dir_all(&dep).unwrap();
    std::fs::write(
        dep.join("master.do"),
        concat!(
            "local mypkgs \"estout ivreg2\"\n",
            "foreach p of local mypkgs {\n",
            "    ssc install `p', replace\n",
            "}\n",
            "foreach p in estout outreg2 unstaged_x {\n",
            "    capture which `p'\n",
            "    if _rc ssc install `p', replace\n",
            "}\n",
            "foreach p in estout unstaged_y {\n",
            "    ssc install `p', replace\n",
            "    gen flag_`p' = 1\n",
            "}\n",
            "capture which ivreg2\n",
            "if _rc != 0 ssc install ivreg2, replace\n",
            "capture which estout\n",
            "if _rc ssc install estout\n",
            "else display \"kept\"\n",
            "#delimit ;\n",
            "foreach p in estout outreg2 {\n",
            "    ssc install `p', replace; display \"after\";\n",
            "}\n",
            "#delimit cr\n",
        ),
    )
    .unwrap();
    let stage = tmp.path().join("stage_fe");
    let tx = prepare_staged_deposit_with_native(
        &dep,
        &stage,
        std::path::Path::new("master.do"),
        Some(&ssc_plus),
        Some(&native_plus),
    )
    .expect("prepare stage_fe");
    let out = std::fs::read_to_string(stage.join("master.do")).unwrap();
    assert!(
        out.contains(
            "/* [crater: short-circuited already-staged SSC package foreach(estout,ivreg2)] */"
        ),
        "all-staged local foreach must short-circuit inner install: {out}"
    );
    assert!(
        out.contains("foreach p in unstaged_x {\n"),
        "partial pure-install foreach must filter staged packages out of header: {out}"
    );
    assert!(
        out.contains("foreach p in estout unstaged_y {\n"),
        "mixed install+analysis partial foreach must NOT drop analysis iterations: {out}"
    );
    assert!(
        out.contains("/* [crater: short-circuited already-staged SSC package ivreg2] */"),
        "standalone if _rc != 0 ssc install must short-circuit: {out}"
    );
    assert!(
        out.contains("if _rc ssc install estout\nelse display \"kept\"\n"),
        "if _rc followed by else must NOT be commented out: {out}"
    );
    assert!(
        out.contains(
            "/* [crater: short-circuited already-staged SSC package foreach(estout,outreg2)] */ display \"after\";"
        ),
        "semicolon-mode foreach short-circuit must preserve trailing command: {out}"
    );
    assert!(
        tx.iter()
            .any(|t| matches!(t, MechanicalTransform::ShortCircuitStagedSsc { .. }))
    );
}

#[test]
fn crater_v2_cd_username_posix_continuation_and_two_segment_recovery() {
    let tmp = tempfile::tempdir().unwrap();
    let dep = tmp.path().join("dep_paths");
    std::fs::create_dir_all(dep.join("data/clean")).unwrap();
    std::fs::create_dir_all(dep.join("raw")).unwrap();
    std::fs::create_dir_all(dep.join("clean")).unwrap();
    std::fs::write(dep.join("raw/panel.dta"), b"raw-panel").unwrap();
    std::fs::write(dep.join("clean/panel.dta"), b"clean-panel").unwrap();
    std::fs::write(dep.join("data/clean/final.dta"), b"final-data").unwrap();

    // Include Latin-1 `é` (0xE9) and CRLF endings to verify byte-preserving edits across all new
    // Track 2 + Track 3 transforms.
    let mut script = Vec::new();
    script.extend_from_slice(b"* Caf\xe9 study\r\n");
    script.extend_from_slice(b"if \"`c(username)'\" == \"alice\" {\r\n");
    script.extend_from_slice(b"    global root \"/data/alice/paper\"\r\n");
    script.extend_from_slice(b"}\r\n");
    script.extend_from_slice(b"if \"`c(username)'\" == \"bob\" {\r\n");
    script.extend_from_slice(b"    global root \"/scratch/bob/paper\"\r\n");
    script.extend_from_slice(b"}\r\n");
    script.extend_from_slice(b"if c(username) != \"alice\" {\r\n");
    script.extend_from_slice(b"    global neg_keep \"/project/x\"\r\n");
    script.extend_from_slice(b"}\r\n");
    script.extend_from_slice(b"if c(username) == \"alice\" & year == 2020 {\r\n");
    script.extend_from_slice(b"    local guarded = 1\r\n");
    script.extend_from_slice(b"}\r\n");
    script.extend_from_slice(b"global altroot ///\r\n");
    script.extend_from_slice(b"    \"/project/team/paper\"\r\n");
    script.extend_from_slice(b"cd \"$root/Data/Clean\"\r\n");
    script.extend_from_slice(b"cd \"Data/Clean\"\r\n");
    script.extend_from_slice(b"use \"/Users/alice/raw/panel.dta\", clear\r\n");
    script.extend_from_slice(b"merge 1:1 id using \"$root/clean/panel.dta\"\r\n");
    script.extend_from_slice(b"use \"$work/final.dta\", clear\r\n");
    script.extend_from_slice(b"log using \"analysis_logs/run.log\", replace\r\n");
    script.extend_from_slice(b"esttab ///\r\n");
    script.extend_from_slice(b"    using \"Appendix/TableA1.tex\", replace\r\n");
    script.extend_from_slice(b"putdocx save \"WordOut/doc1.docx\", replace\r\n");
    std::fs::write(dep.join("master.do"), &script).unwrap();
    // Separate script whose FIRST `cd` is a literal multi-segment relative `cd "Data/Clean"`.
    std::fs::write(dep.join("sub_cd.do"), b"cd \"Data/Clean\"\r\n").unwrap();

    let stage = tmp.path().join("stage_paths");
    let tx = prepare_staged_deposit(&dep, &stage, std::path::Path::new("master.do"), None)
        .expect("prepare paths");
    let out_bytes = std::fs::read(stage.join("master.do")).unwrap();
    let sub_cd_out = std::fs::read_to_string(stage.join("sub_cd.do")).unwrap();
    assert!(
        out_bytes.windows(5).any(|w| w == b"Caf\xe9 "),
        "Latin-1 0xE9 byte corrupted!"
    );
    assert!(out_bytes.windows(2).any(|w| w == b"\r\n"), "CRLF lost!");
    let out = String::from_utf8_lossy(&out_bytes);

    // 1. First `if c(username)` bound to `1`, consecutive second `if c(username)` left untouched,
    //    `!=` and `&` username guards untouched.
    assert!(
        out.contains("if 1 {\r\n"),
        "first username block must bind: {out}"
    );
    assert!(
        out.contains("if \"`c(username)'\" == \"bob\" {\r\n"),
        "consecutive second username block must NOT also bind: {out}"
    );
    assert!(
        out.contains("if c(username) != \"alice\" {\r\n"),
        "negated username condition must NOT bind: {out}"
    );
    assert!(
        out.contains("if c(username) == \"alice\" & year == 2020 {\r\n"),
        "compound username & model condition must NOT bind: {out}"
    );
    // 2. New POSIX prefixes (`/data/`, `/project/`, `/scratch/`) + `///` continuation bound.
    let stage_s = stage.display().to_string();
    assert!(
        out.contains(&format!("global root \"{stage_s}\"\r\n")),
        "/data/ prefix must bind: {out}"
    );
    assert!(
        out.contains(&format!("global altroot ///\r\n    \"{stage_s}\"\r\n")),
        "/// continued path assignment must bind: {out}"
    );
    // 3. Macro-composed `cd` in `master.do` resolves to `data/clean`, while a second relative `cd`
    //    in the SAME script after an earlier `cd` stays untouched (preserving CWD semantics), and
    //    a literal multi-segment `cd "Data/Clean"` as the FIRST `cd` in `sub_cd.do` resolves cleanly.
    let data_clean_s = stage.join("data/clean").display().to_string();
    assert_eq!(
        out.matches(&format!("cd \"{data_clean_s}\"\r\n")).count(),
        1,
        "macro-composed cd must resolve while subsequent relative cd preserves CWD: {out}"
    );
    assert!(
        out.contains("cd \"Data/Clean\"\r\n"),
        "second relative cd after prior cd must remain untouched: {out}"
    );
    assert!(
        sub_cd_out.contains(&format!("cd \"{data_clean_s}\"\r\n")),
        "first literal multi-segment cd must resolve to data/clean: {sub_cd_out}"
    );
    // 4. 2-segment suffix disambiguation (`raw/panel.dta` vs `clean/panel.dta`) AND relaxed
    //    `$work`/`$clean` read-command macro prefix when shipped & not written.
    assert!(
        out.contains(&format!(
            "use \"{}\", clear\r\n",
            stage.join("raw/panel.dta").display()
        )),
        "raw/panel.dta must disambiguate via 2-segment suffix: {out}"
    );
    assert!(
        out.contains(&format!(
            "merge 1:1 id using \"{}\"\r\n",
            stage.join("clean/panel.dta").display()
        )),
        "$clean/panel.dta must relax temp/output prefix & disambiguate via 2-segment suffix: {out}"
    );
    assert!(
        out.contains(&format!(
            "use \"{}\", clear\r\n",
            stage.join("data/clean/final.dta").display()
        )),
        "$work/final.dta must rebind when shipped & not written: {out}"
    );
    // 5. Missing relative parent directories outside KNOWN_SUBDIRS auto-created.
    assert!(stage.join("analysis_logs").is_dir());
    assert!(stage.join("Appendix").is_dir());
    assert!(stage.join("WordOut").is_dir());
    assert!(
        tx.iter()
            .any(|t| matches!(t, MechanicalTransform::BindUsernameRoot { .. }))
    );
}

#[test]
fn crater_v2_nested_archives_security_and_multi_script_entrypoint() {
    let tmp = tempfile::tempdir().unwrap();

    // 1. Nested `.zip`, `.dta.gz`, and `.tar.gz` safe unpacking + zip-slip, symlink, and bomb guards.
    let dep = tmp.path().join("dep_arch");
    std::fs::create_dir_all(dep.join("sub")).unwrap();
    std::fs::write(dep.join("master.do"), "use \"inner.dta\", clear\n").unwrap();

    // Nested zip containing a valid file, a zip-slip traversal entry, and a symlink entry.
    let nested_zip = make_test_zip(&[
        ("inner.dta", b"valid-dta-payload", false),
        ("../../escaped.dta", b"EVIL", false),
        ("sym_link.dta", b"/etc/passwd", true),
    ]);
    std::fs::write(dep.join("sub/bundle.zip"), nested_zip).unwrap();

    // Plain `.dta.gz` file.
    let gz_bytes = make_test_gzip(b"gzipped-dta-bytes");
    std::fs::write(dep.join("sub/compressed.dta.gz"), gz_bytes).unwrap();

    // `.tar.gz` containing one regular file, one symlink (typeflag '2'), and one traversal path.
    let tar_raw = make_test_tar(&[
        ("tar_good.csv", b'0', b"a,b\n1,2\n"),
        ("tar_sym.csv", b'2', b"/etc/passwd"),
        ("../../tar_escape.csv", b'0', b"EVIL"),
    ]);
    std::fs::write(dep.join("sub/archive.tar.gz"), make_test_gzip(&tar_raw)).unwrap();

    // Decompression bomb `.gz` (12 MiB of zeros compressed to ~12 KiB, ratio > 200x).
    let bomb_zeros = vec![0u8; 12 * 1024 * 1024];
    std::fs::write(dep.join("sub/bomb.dta.gz"), make_test_gzip(&bomb_zeros)).unwrap();

    let stage = tmp.path().join("stage_arch");
    let tx = prepare_staged_deposit(&dep, &stage, std::path::Path::new("master.do"), None)
        .expect("prepare stage_arch");
    assert_eq!(
        std::fs::read(stage.join("sub/inner.dta")).unwrap(),
        b"valid-dta-payload"
    );
    assert_eq!(
        std::fs::read(stage.join("sub/compressed.dta")).unwrap(),
        b"gzipped-dta-bytes"
    );
    assert_eq!(
        std::fs::read(stage.join("sub/tar_good.csv")).unwrap(),
        b"a,b\n1,2\n"
    );
    // Zip-slip, symlinks, and bomb MUST NOT be written anywhere.
    assert!(!tmp.path().join("escaped.dta").exists());
    assert!(!stage.join("escaped.dta").exists());
    assert!(!stage.join("sub/sym_link.dta").exists());
    assert!(!stage.join("sub/tar_sym.csv").exists());
    assert!(!tmp.path().join("tar_escape.csv").exists());
    assert!(!stage.join("sub/bomb.dta").exists());
    // Extracted `inner.dta` was immediately indexed and bound in `master.do`!
    let master_after = std::fs::read_to_string(stage.join("master.do")).unwrap();
    assert!(
        master_after.contains(&stage.join("sub/inner.dta").display().to_string()),
        "extracted nested zip file should be rebound: {master_after}"
    );
    assert!(
        tx.iter()
            .any(|t| matches!(t, MechanicalTransform::UnpackNestedArchive { .. }))
    );

    // 2. Multi-script entrypoint detection: call-graph driver, producer-before-consumer, and role.
    let d_cg = tmp.path().join("dep_cg");
    std::fs::create_dir_all(&d_cg).unwrap();
    std::fs::write(d_cg.join("a_clean.do"), "di 1\n").unwrap();
    std::fs::write(d_cg.join("b_tables.do"), "di 2\n").unwrap();
    std::fs::write(
        d_cg.join("z_replicate.do"),
        "do \"a_clean.do\"\ndo \"b_tables.do\"\n",
    )
    .unwrap();
    assert_eq!(
        discover_entrypoint(&d_cg).as_deref(),
        Some(std::path::Path::new("z_replicate.do"))
    );

    let d_prod = tmp.path().join("dep_prod");
    std::fs::create_dir_all(&d_prod).unwrap();
    std::fs::write(
        d_prod.join("analysis.do"),
        "use \"built.dta\", clear\nreg y x\n",
    )
    .unwrap();
    std::fs::write(
        d_prod.join("make_panel.do"),
        "set obs 10\ngen x = _n\nsave \"built.dta\", replace\n",
    )
    .unwrap();
    assert_eq!(
        discover_entrypoint(&d_prod).as_deref(),
        Some(std::path::Path::new("make_panel.do"))
    );

    let d_role = tmp.path().join("dep_role");
    std::fs::create_dir_all(&d_role).unwrap();
    std::fs::write(d_role.join("analysis.do"), "reg y x\n").unwrap();
    std::fs::write(d_role.join("clean_data.do"), "gen x = 1\n").unwrap();
    assert_eq!(
        discover_entrypoint(&d_role).as_deref(),
        Some(std::path::Path::new("clean_data.do"))
    );
}

#[test]
fn crater_v2_cohort_versioning_and_zero_holdout_leak_firewall() {
    let dois_v1: Vec<String> = (0..40)
        .map(|i| format!("10.7910/dvn/cohort_v1_{i:03}"))
        .collect();
    let mut dois_v2 = dois_v1.clone();
    for i in 0..40 {
        dois_v2.push(format!("10.7910/dvn/cohort_v2_{i:03}"));
    }

    let p_v1 = LockedPartition::build(&dois_v1, TEST_SPLIT_SALT);
    let p_v2 = LockedPartition::build_with_cohort(&dois_v2, TEST_SPLIT_SALT, "v2", Some(&p_v1))
        .expect("build cohort v2");

    assert_eq!(p_v2.cohort_version, "v2");
    assert_eq!(p_v2.v1_dev_count, p_v1.dev_dois.len());
    assert_eq!(p_v2.v1_holdout_count, p_v1.holdout_dois.len());
    assert_eq!(
        p_v2.v1_holdout_count + p_v2.v2_fresh_holdout_count,
        p_v2.holdout_count
    );
    assert!(p_v2.v2_fresh_holdout_count > 0);
    // Every v1 Hold-Out DOI stays strictly inside v2 Hold-Out (never enters Dev).
    for h in &p_v1.holdout_dois {
        assert_eq!(p_v2.split_of(h), Some(Split::HoldOut));
        assert!(p_v2.v1_holdout_dois.contains(h));
        assert!(!p_v2.v2_fresh_holdout_dois.contains(h));
    }

    // Salt mismatch against v1 baseline MUST fail closed.
    let err = LockedPartition::build_with_cohort(&dois_v2, "wrong-salt", "v2", Some(&p_v1))
        .expect_err("salt mismatch must fail closed");
    assert!(err.contains("salt mismatch"));

    // Redacted report MUST scrub every v1 AND v2-fresh Hold-Out DOI while keeping counts.
    let report = CraterReport {
        schema_version: 1,
        threads: 1,
        tier_a: None,
        qualification: Some(QualificationReport {
            schema_version: 1,
            total_sampled: dois_v2.len(),
            qualified_count: dois_v2.len(),
            taxonomy_counts: BTreeMap::from([("pass".into(), dois_v2.len())]),
            licenses: BTreeMap::from([("CC0".into(), dois_v2.len())]),
            partition: p_v2.clone(),
            records: dois_v2
                .iter()
                .map(|d| QualificationRecord {
                    doi: d.clone(),
                    slug: doi_slug(d),
                    license: LicenseKind::Cc0,
                    entrypoint: Some("master.do".into()),
                    category: StataQualCategory::Pass,
                    stata_rc: 0,
                    stata_ms: 10,
                    output_files: 1,
                    ref_cache_key: Some(format!("key_{}", doi_slug(d))),
                    mechanical_transforms: Vec::new(),
                    missing_command_hint: Some(d.clone()), // adversarial poison check
                })
                .collect(),
        }),
        dev: None,
        blind_holdout: None,
    };
    let safe = report.redacted();
    let safe_json = serde_json::to_string(&safe).unwrap();
    let safe_md = render_crater_markdown(&safe);
    for h in &p_v2.holdout_dois {
        assert!(
            !safe_json.contains(h) && !safe_json.contains(&doi_slug(h)),
            "Hold-Out DOI {h} leaked in redacted JSON!"
        );
        assert!(
            !safe_md.contains(h) && !safe_md.contains(&doi_slug(h)),
            "Hold-Out DOI {h} leaked in redacted Markdown!"
        );
    }
    let red_part = &safe.qualification.as_ref().unwrap().partition;
    assert!(red_part.holdout_dois.is_empty());
    assert!(red_part.v1_holdout_dois.is_empty());
    assert!(red_part.v2_fresh_holdout_dois.is_empty());
    assert_eq!(red_part.v1_holdout_count, p_v2.v1_holdout_count);
    assert_eq!(red_part.v2_fresh_holdout_count, p_v2.v2_fresh_holdout_count);
    assert!(safe_md.contains("Cohort: `v2`"));
    assert!(safe_md.contains(&format!("v2-fresh={}", p_v2.v2_fresh_holdout_count)));
}

#[test]
fn crater_v2_round1_review_regressions() {
    use rustata_stata_test::crater::{
        is_valid_cohort_version,
        runner::{
            CraterRunOptions, extract_missing_command_hint, prepare_staged_deposit_with_native,
            qualify_tier_b_with_options, ref_cache_root_for_cohort,
        },
        ssc_stage::{
            ensure_disjoint_plus_dirs, harvest_dev_missing_ssc_packages, stage_stata_native_plus,
        },
    };

    let tmp = tempfile::tempdir().unwrap();

    // 1. Username binding strictness (non-path, mixed analysis, consistent author across chains,
    //    and `inlist(c(username), ...)` binding).
    let dep_u = tmp.path().join("dep_u");
    std::fs::create_dir_all(dep_u.join("data")).unwrap();
    std::fs::write(
        dep_u.join("master.do"),
        concat!(
            "if c(username) == \"coauthor\" {\n",
            "    local boot_reps 50\n",
            "    global sample_mode \"restricted\"\n",
            "}\n",
            "if c(username) == \"coauthor\" {\n",
            "    global root \"/Users/coauthor/proj\"\n",
            "    keep if year > 2010\n",
            "}\n",
            "if inlist(c(username), \"carol\", \"dave\") {\n",
            "    global base \"/Users/carol/proj\"\n",
            "}\n",
            "display \"between chains\"\n",
            "if c(username) == \"erin\" {\n",
            "    global sub \"/Users/erin/proj/data\"\n",
            "}\n",
            "if c(username) == \"carol\" {\n",
            "    global sub \"/Users/carol/proj/data\"\n",
            "}\n",
        ),
    )
    .unwrap();
    let stage_u = tmp.path().join("stage_u");
    prepare_staged_deposit(&dep_u, &stage_u, std::path::Path::new("master.do"), None).unwrap();
    let u_out = std::fs::read_to_string(stage_u.join("master.do")).unwrap();
    assert!(
        u_out.contains("if c(username) == \"coauthor\" {\n    local boot_reps 50"),
        "non-path username block must NOT bind: {u_out}"
    );
    assert!(
        u_out.contains("if c(username) == \"coauthor\" {\n    global root "),
        "mixed path+analysis username block must NOT bind: {u_out}"
    );
    assert!(
        u_out.contains("if 1 {\n    global base "),
        "inlist(c(username), ...) verified path block MUST bind: {u_out}"
    );
    assert!(
        u_out.contains("if c(username) == \"erin\" {"),
        "separate chain for different author MUST NOT bind: {u_out}"
    );
    assert!(
        u_out.contains("if 1 {\n    global sub "),
        "separate chain for SAME bound author MUST bind consistently: {u_out}"
    );

    // 2. Macro-prefixed read operands: dynamic basenames & macro-written prefixes stay untouched.
    let dep_m = tmp.path().join("dep_m");
    std::fs::create_dir_all(dep_m.join("archive")).unwrap();
    std::fs::write(dep_m.join("archive/_wide.dta"), b"wrong1").unwrap();
    std::fs::write(dep_m.join("archive/main.dta"), b"wrong2").unwrap();
    std::fs::write(dep_m.join("archive/census.dta"), b"wrong3").unwrap();
    std::fs::write(
        dep_m.join("master.do"),
        concat!(
            "use \"cohort_${yr}_wide.dta\", clear\n",
            "use \"$raw/`cty'main.dta\", clear\n",
            "save \"$scratch/`id'.dta\", replace\n",
            "use \"$scratch/census.dta\", clear\n",
        ),
    )
    .unwrap();
    let stage_m = tmp.path().join("stage_m");
    prepare_staged_deposit(&dep_m, &stage_m, std::path::Path::new("master.do"), None).unwrap();
    let m_out = std::fs::read_to_string(stage_m.join("master.do")).unwrap();
    assert!(
        m_out.contains("use \"cohort_${yr}_wide.dta\", clear"),
        "dynamic filename with embedded macro must NOT rebind: {m_out}"
    );
    assert!(
        m_out.contains("use \"$raw/`cty'main.dta\", clear"),
        "final segment with macro prefix must NOT rebind: {m_out}"
    );
    assert!(
        m_out.contains("use \"$scratch/census.dta\", clear"),
        "read from macro prefix written dynamically by script must NOT rebind: {m_out}"
    );

    // 3. `cd` recovery safety: no relative `cd` rewrite after prior `cd`, and no redirect for
    //    `mkdir`-created runtime directories.
    let dep_cd = tmp.path().join("dep_cd");
    std::fs::create_dir_all(dep_cd.join("scripts")).unwrap();
    std::fs::create_dir_all(dep_cd.join("stage_work/tables")).unwrap();
    std::fs::create_dir_all(dep_cd.join("tables")).unwrap();
    std::fs::create_dir_all(dep_cd.join("old/scratch_out")).unwrap();
    std::fs::write(
        dep_cd.join("scripts/run.do"),
        concat!(
            "cd \"../stage_work\"\n",
            "cd \"tables\"\n",
            "mkdir \"$proj/scratch_out\"\n",
            "cd \"$proj/scratch_out\"\n",
        ),
    )
    .unwrap();
    let stage_cd = tmp.path().join("stage_cd");
    prepare_staged_deposit(
        &dep_cd,
        &stage_cd,
        std::path::Path::new("scripts/run.do"),
        None,
    )
    .unwrap();
    let cd_out = std::fs::read_to_string(stage_cd.join("scripts/run.do")).unwrap();
    assert!(
        cd_out.contains("cd \"tables\"\n"),
        "relative cd after earlier cd must NOT be rewritten: {cd_out}"
    );
    assert!(
        cd_out.contains("cd \"$proj/scratch_out\"\n"),
        "macro cd into mkdir-created dir must NOT redirect to old/scratch_out: {cd_out}"
    );

    // 4. Entrypoint precedence: `01_*` beats helper-including `02_*`, un-numbered orchestrator
    //    calling >=2 numbered steps beats `01_*`, and `make_tables.do` does NOT beat `regressions.do`.
    let d_num = tmp.path().join("d_num");
    std::fs::create_dir_all(&d_num).unwrap();
    std::fs::write(d_num.join("01_ingest.do"), "di 1\n").unwrap();
    std::fs::write(
        d_num.join("02_estimate.do"),
        "include \"macros.do\"\ninclude \"funcs.do\"\n",
    )
    .unwrap();
    std::fs::write(d_num.join("macros.do"), "di 2\n").unwrap();
    std::fs::write(d_num.join("funcs.do"), "di 3\n").unwrap();
    assert_eq!(
        discover_entrypoint(&d_num).as_deref(),
        Some(std::path::Path::new("01_ingest.do"))
    );
    std::fs::write(
        d_num.join("orchestrate.do"),
        "do \"01_ingest.do\"\ndo \"02_estimate.do\"\n",
    )
    .unwrap();
    assert_eq!(
        discover_entrypoint(&d_num).as_deref(),
        Some(std::path::Path::new("orchestrate.do"))
    );

    let d_mk = tmp.path().join("d_mk");
    std::fs::create_dir_all(&d_mk).unwrap();
    std::fs::write(d_mk.join("estimation_main.do"), "reg y x\n").unwrap();
    std::fs::write(d_mk.join("make_tables.do"), "esttab\n").unwrap();
    assert_eq!(
        discover_entrypoint(&d_mk).as_deref(),
        Some(std::path::Path::new("estimation_main.do"))
    );

    // 5. Anchored `classify_stata_failure` and macro-filtered `extract_missing_command_hint`.
    assert_eq!(
        classify_stata_failure(601, "file ../data/micro.dta not found\nr(601);", false),
        StataQualCategory::MissingData
    );
    assert_eq!(
        classify_stata_failure(
            601,
            "file /tmp/crater-stage-xyz/project/micro.dta not found\nr(601);",
            false
        ),
        StataQualCategory::MissingData
    );
    assert_eq!(
        classify_stata_failure(601, "file /data/team/micro.dta not found\nr(601);", false),
        StataQualCategory::HardcodedPath
    );
    assert_eq!(
        extract_missing_command_hint(631, ". ssc install `p', replace\nr(631);"),
        None
    );

    // 6. Partial `foreach` purity (`if _rc == 0 gen ...`), sequential `local` scope, `#delimit ;`
    //    closing `}` followed by `#delimit cr`, and `// comment ///` non-continuation.
    let ssc_p = tmp.path().join("ssc_p");
    std::fs::create_dir_all(ssc_p.join("e")).unwrap();
    std::fs::write(ssc_p.join("e/estout.ado"), "program define estout\nend\n").unwrap();
    std::fs::write(ssc_p.join("stata.trk"), "N estout.pkg\nf e/estout.ado\ne\n").unwrap();
    let dep_fe = tmp.path().join("dep_fe_r1");
    std::fs::create_dir_all(&dep_fe).unwrap();
    std::fs::write(
        dep_fe.join("master.do"),
        concat!(
            "foreach pkg in estout unstaged_z {\n",
            "    capture which `pkg'\n",
            "    if _rc == 0 gen has_`pkg' = 1\n",
            "    if _rc ssc install `pkg'\n",
            "}\n",
            "local pkgs \"estout unstaged_z\"\n",
            "foreach p of local pkgs {\n",
            "    ssc install `p'\n",
            "}\n",
            "local pkgs \"estout\"\n",
            "#delimit ;\n",
            "foreach p in estout {\n",
            "    ssc install `p';\n",
            "}\n",
            "#delimit cr\n",
            "global after_semi \"/Users/alice/paper\"\n",
            "// comment ///\n",
            "global after_comment \"/Users/alice/paper\"\n",
        ),
    )
    .unwrap();
    let stage_fe = tmp.path().join("stage_fe_r1");
    prepare_staged_deposit_with_native(
        &dep_fe,
        &stage_fe,
        std::path::Path::new("master.do"),
        Some(&ssc_p),
        None,
    )
    .unwrap();
    let fe_out = std::fs::read_to_string(stage_fe.join("master.do")).unwrap();
    assert!(
        fe_out.contains("foreach pkg in estout unstaged_z {"),
        "if _rc == 0 gen ... MUST mark foreach non-pure and preserve all iterations: {fe_out}"
    );
    assert!(
        fe_out.contains("foreach p of local pkgs {\n    ssc install `p'\n}"),
        "earlier local foreach MUST NOT use later reassignment of `pkgs`: {fe_out}"
    );
    assert!(
        fe_out.contains(&format!("global after_semi \"{}\"", stage_fe.display())),
        "#delimit cr after closing brace MUST resume CR-mode path rewrites: {fe_out}"
    );
    assert!(
        fe_out.contains(&format!("global after_comment \"{}\"", stage_fe.display())),
        "// comment /// must NOT swallow the next line: {fe_out}"
    );

    // 7. Disjoint PLUS dirs, cohort label validation/redaction, baseline overwrite protection,
    //    default cohort ref-cache isolation, nested archive data filter, and exact salt hashing.
    let same_dir = tmp.path().join("shared_plus");
    let nested_dir = same_dir.join("nested");
    assert!(ensure_disjoint_plus_dirs(Some(&same_dir), Some(&same_dir)).is_err());
    assert!(ensure_disjoint_plus_dirs(Some(&same_dir), Some(&nested_dir)).is_err());
    assert!(stage_stata_native_plus(&same_dir, Some(&same_dir), &[], false).is_err());

    assert!(is_valid_cohort_version("v1"));
    assert!(is_valid_cohort_version("v2"));
    assert!(!is_valid_cohort_version("v0"));
    assert!(!is_valid_cohort_version("10.7910/dvn/secret"));

    let dois = vec!["10.7910/dvn/r1_test_001".to_string()];
    assert!(LockedPartition::build_with_cohort(&dois, TEST_SPLIT_SALT, "v2", None).is_err());
    let p_v1 = LockedPartition::build(&dois, TEST_SPLIT_SALT);
    let p_v2 =
        LockedPartition::build_with_cohort(&dois, TEST_SPLIT_SALT, "v2", Some(&p_v1)).unwrap();
    // Passing a v2 partition as the v1 baseline must fail closed.
    assert!(LockedPartition::build_with_cohort(&dois, TEST_SPLIT_SALT, "v2", Some(&p_v2)).is_err());
    // Poisoned `cohort_version` must be scrubbed by `redacted()`.
    let mut poisoned = p_v1.clone();
    poisoned.cohort_version = "10.7910/dvn/secret_holdout".into();
    let scrubbed = poisoned.redacted();
    assert_eq!(scrubbed.cohort_version, "redacted");
    assert!(
        !serde_json::to_string(&scrubbed)
            .unwrap()
            .contains("secret_holdout")
    );

    // Overlapping `--v1-partition` and `<tier_b_root>/partition.json` must fail closed.
    let tb_overlap = tmp.path().join("tb_overlap");
    std::fs::create_dir_all(&tb_overlap).unwrap();
    let overlap_part = tb_overlap.join("partition.json");
    std::fs::write(&overlap_part, serde_json::to_string(&p_v1).unwrap()).unwrap();
    let overlap_err = qualify_tier_b_with_options(
        &tb_overlap,
        &CraterRunOptions {
            cache_dir: &tmp.path().join("rc_ov"),
            ssc_plus_dir: None,
            stata_native_plus_dir: None,
            jobs: 1,
            threads: 1,
            timeout_secs: 10,
            salt: TEST_SPLIT_SALT,
            cohort_version: "v2",
            v1_partition_path: Some(&overlap_part),
            v2_partition_path: None,
            allow_baseline_drops: false,
        },
    )
    .expect_err("overlapping v1-partition and destination must fail closed");
    assert!(overlap_err.contains("ISOLATION VIOLATION"));

    // Default cohort ref-cache isolates `v2` from `v1` automatically.
    let rc_v1 = ref_cache_root_for_cohort(None, "v1");
    let rc_v2 = ref_cache_root_for_cohort(None, "v2");
    if std::env::var_os("RUSTATA_CRATER_REF_CACHE").is_none() {
        assert_ne!(rc_v1, rc_v2);
        assert!(rc_v2.ends_with("crater-v2"));
    }

    // Nested `.tar.gz` and nested subdir `.zip` pass the extracted-data filter.
    assert!(deposit_has_extracted_data_payload(&[
        "master.do".into(),
        "data.tar.gz".into()
    ]));
    assert!(deposit_has_extracted_data_payload(&[
        "master.do".into(),
        "sub/data.zip".into()
    ]));

    // Exact untrimmed salt hashing in `harvest_dev_missing_ssc_packages`.
    let padded_salt = " padded-salt-v2 ";
    let mut dev_doi = None;
    let mut ho_doi = None;
    for i in 0..100 {
        let d = format!("10.7910/dvn/salt_pad_{i:03}");
        match assign_split(&d, padded_salt) {
            Split::Dev if dev_doi.is_none() => dev_doi = Some(d),
            Split::HoldOut if ho_doi.is_none() => ho_doi = Some(d),
            _ => {}
        }
    }
    let (dev_doi, ho_doi) = (dev_doi.unwrap(), ho_doi.unwrap());
    let qual_pad = QualificationReport {
        schema_version: 1,
        total_sampled: 2,
        qualified_count: 0,
        taxonomy_counts: BTreeMap::new(),
        licenses: BTreeMap::new(),
        partition: LockedPartition::build(&[], padded_salt),
        records: vec![
            QualificationRecord {
                doi: dev_doi.clone(),
                slug: doi_slug(&dev_doi),
                license: LicenseKind::Cc0,
                entrypoint: Some("master.do".into()),
                category: StataQualCategory::MissingSscPackage,
                stata_rc: 199,
                stata_ms: 1,
                output_files: 0,
                ref_cache_key: None,
                mechanical_transforms: Vec::new(),
                missing_command_hint: Some("coefplot".into()),
            },
            QualificationRecord {
                doi: ho_doi.clone(),
                slug: doi_slug(&ho_doi),
                license: LicenseKind::Cc0,
                entrypoint: Some("master.do".into()),
                category: StataQualCategory::MissingSscPackage,
                stata_rc: 199,
                stata_ms: 1,
                output_files: 0,
                ref_cache_key: None,
                mechanical_transforms: Vec::new(),
                missing_command_hint: Some("secretpkg".into()),
            },
        ],
    };
    let q_pad_path = tmp.path().join("qual_pad.json");
    std::fs::write(&q_pad_path, serde_json::to_string(&qual_pad).unwrap()).unwrap();
    let harvested = harvest_dev_missing_ssc_packages(&q_pad_path).unwrap();
    assert_eq!(harvested, vec![("coefplot".to_string(), 1)]);
}

#[test]
fn crater_v2_round2_review_regressions() {
    use rustata_stata_test::crater::runner::prepare_staged_deposit_with_native;

    let tmp = tempfile::tempdir().unwrap();

    // 1. `CreateOutputDirs` MUST NOT pre-create directories created by un-captured `mkdir`
    //    (including parent/child chains and `KNOWN_SUBDIRS`), while `capture mkdir` and un-`mkdir`ed
    //    output dirs still get created cleanly.
    let dep_mk = tmp.path().join("dep_mk");
    std::fs::create_dir_all(&dep_mk).unwrap();
    std::fs::write(
        dep_mk.join("master.do"),
        concat!(
            "mkdir \"estimates\"\n",
            "save \"estimates/m1.dta\", replace\n",
            "mkdir \"work\"\n",
            "mkdir \"work/stage1\"\n",
            "save \"work/stage1/s1.dta\", replace\n",
            "qui mkdir \"output\"\n",
            "log using \"output/main.log\", replace\n",
            "capture mkdir \"cap_out\"\n",
            "save \"cap_out/c1.dta\", replace\n",
            "log using \"auto_logs/run.log\", replace\n",
        ),
    )
    .unwrap();
    let stage_mk = tmp.path().join("stage_mk");
    prepare_staged_deposit(&dep_mk, &stage_mk, std::path::Path::new("master.do"), None).unwrap();
    assert!(
        !stage_mk.join("estimates").exists(),
        "plain mkdir target must NOT be pre-created"
    );
    assert!(
        !stage_mk.join("work").exists(),
        "plain parent mkdir target must NOT be pre-created"
    );
    assert!(
        !stage_mk.join("work/stage1").exists(),
        "plain nested mkdir target must NOT be pre-created"
    );
    assert!(
        !stage_mk.join("output").exists(),
        "qui mkdir (un-captured) target must NOT be pre-created"
    );
    assert!(
        stage_mk.join("cap_out").is_dir(),
        "capture mkdir target may be pre-created safely"
    );
    assert!(
        stage_mk.join("auto_logs").is_dir(),
        "un-mkdir'd output parent dir MUST still be pre-created"
    );

    // 2. Tight `if(` emits valid `if 1 {`, arithmetic/date/expr `/`
    //    assignments are NOT treated as paths, chains with terminal `else` are untouched, and
    //    bound username author is consistent across multiple scripts in the same deposit.
    let dep_u2 = tmp.path().join("dep_u2");
    std::fs::create_dir_all(&dep_u2).unwrap();
    std::fs::write(
        dep_u2.join("a_paths.do"),
        concat!(
            "if(c(username)==\"dana\") {\n",
            "    global root \"/Users/dana/study\"\n",
            "}\n",
            "if c(username) == \"frank\" {\n",
            "    local ratio = 1/100\n",
            "}\n",
            "if c(username) == \"frank\" {\n",
            "    local cutoff \"12/31/2020\"\n",
            "}\n",
            "if c(username) == \"frank\" {\n",
            "    local spec \"ln(wage/hours)\"\n",
            "}\n",
            "if c(username) == \"grace\" {\n",
            "    global alt \"/Users/grace/study\"\n",
            "} else if c(username) == \"heidi\" {\n",
            "    global alt \"/Users/heidi/study\"\n",
            "} else {\n",
            "    global alt \".\"\n",
            "}\n",
        ),
    )
    .unwrap();
    std::fs::write(
        dep_u2.join("b_more.do"),
        concat!(
            "if c(username) == \"ivan\" {\n",
            "    global extra \"/Users/ivan/study\"\n",
            "}\n",
            "if c(username) == \"dana\" {\n",
            "    global extra \"/Users/dana/study\"\n",
            "}\n",
        ),
    )
    .unwrap();
    let stage_u2 = tmp.path().join("stage_u2");
    prepare_staged_deposit(&dep_u2, &stage_u2, std::path::Path::new("a_paths.do"), None).unwrap();
    let a_out = std::fs::read_to_string(stage_u2.join("a_paths.do")).unwrap();
    let b_out = std::fs::read_to_string(stage_u2.join("b_more.do")).unwrap();
    assert!(
        a_out.contains("if 1 {\n") && !a_out.contains("if1"),
        "tight if( spelling MUST emit separating space `if 1 {{`: {a_out}"
    );
    assert!(
        a_out.contains("if c(username) == \"frank\" {\n    local ratio = 1/100"),
        "arithmetic 1/100 must NOT bind username block: {a_out}"
    );
    assert!(
        a_out.contains("if c(username) == \"frank\" {\n    local cutoff \"12/31/2020\""),
        "date literal 12/31/2020 must NOT bind username block: {a_out}"
    );
    assert!(
        a_out.contains("if c(username) == \"frank\" {\n    local spec \"ln(wage/hours)\""),
        "formula literal ln(wage/hours) must NOT bind username block: {a_out}"
    );
    assert!(
        a_out.contains("if c(username) == \"grace\" {"),
        "if/else-if/else chain with terminal fallback MUST NOT bind: {a_out}"
    );
    assert!(
        b_out.contains("if c(username) == \"ivan\" {"),
        "second script MUST NOT bind a different author (ivan != dana): {b_out}"
    );
    assert!(
        b_out.contains("if 1 {\n    global extra "),
        "second script MUST consistently bind same author (dana): {b_out}"
    );

    // 3. POSIX-prefixed deposit-relative path fragments (`global raw "/data/raw"` used as
    //    `"$root$raw/panel.dta"`, `local sub "/work/stage1/"` used as `` "`root'`sub'x.dta" ``)
    //    MUST NOT be rebound as absolute author paths, even across separate `.do` files.
    let dep_frag = tmp.path().join("dep_frag");
    std::fs::create_dir_all(dep_frag.join("data/raw")).unwrap();
    std::fs::create_dir_all(dep_frag.join("work/stage1")).unwrap();
    std::fs::write(dep_frag.join("data/raw/p.dta"), b"raw").unwrap();
    std::fs::write(dep_frag.join("work/stage1/p.dta"), b"stage1").unwrap();
    std::fs::write(
        dep_frag.join("00_defs.do"),
        concat!(
            "global root \"/Users/alice/paper\"\n",
            "global raw \"/data/raw\"\n",
            "local sub \"/work/stage1/\"\n",
            "use \"$root`sub'p.dta\", clear\n",
            "do \"01_use.do\"\n",
        ),
    )
    .unwrap();
    std::fs::write(
        dep_frag.join("01_use.do"),
        "use \"$root$raw/p.dta\", clear\n",
    )
    .unwrap();
    let stage_frag = tmp.path().join("stage_frag");
    prepare_staged_deposit(
        &dep_frag,
        &stage_frag,
        std::path::Path::new("00_defs.do"),
        None,
    )
    .unwrap();
    let defs_out = std::fs::read_to_string(stage_frag.join("00_defs.do")).unwrap();
    assert!(
        defs_out.contains(&format!("global root \"{}\"", stage_frag.display())),
        "standalone root macro MUST bind: {defs_out}"
    );
    assert!(
        defs_out.contains("global raw \"/data/raw\""),
        "cross-file concatenated fragment global raw MUST NOT be rebound: {defs_out}"
    );
    assert!(
        defs_out.contains("local sub \"/work/stage1/\""),
        "concatenated fragment local sub MUST NOT be rebound: {defs_out}"
    );

    // 4. Cross-script `do` disables subsequent relative `cd` recovery.
    let dep_xcd = tmp.path().join("dep_xcd");
    std::fs::create_dir_all(dep_xcd.join("analysis/Data")).unwrap();
    std::fs::create_dir_all(dep_xcd.join("data")).unwrap();
    std::fs::write(dep_xcd.join("setup.do"), "cd \"analysis\"\n").unwrap();
    std::fs::write(dep_xcd.join("master.do"), "do \"setup.do\"\ncd \"Data\"\n").unwrap();
    let stage_xcd = tmp.path().join("stage_xcd");
    prepare_staged_deposit(
        &dep_xcd,
        &stage_xcd,
        std::path::Path::new("master.do"),
        None,
    )
    .unwrap();
    let xcd_out = std::fs::read_to_string(stage_xcd.join("master.do")).unwrap();
    assert!(
        xcd_out.contains("cd \"Data\"\n"),
        "relative cd after `do` must NOT redirect to root <stage>/data: {xcd_out}"
    );

    // 5. `local pkgs: list pkgs | extra` (no space before `:`) invalidates static list.
    let ssc_p = tmp.path().join("ssc_p2");
    std::fs::create_dir_all(ssc_p.join("e")).unwrap();
    std::fs::write(ssc_p.join("e/estout.ado"), "program define estout\nend\n").unwrap();
    std::fs::write(ssc_p.join("stata.trk"), "N estout.pkg\nf e/estout.ado\ne\n").unwrap();
    let dep_colon = tmp.path().join("dep_colon");
    std::fs::create_dir_all(&dep_colon).unwrap();
    std::fs::write(
        dep_colon.join("master.do"),
        concat!(
            "local pkgs \"estout\"\n",
            "local pkgs: list pkgs | unstaged_extra\n",
            "foreach p of local pkgs {\n",
            "    ssc install `p'\n",
            "}\n",
        ),
    )
    .unwrap();
    let stage_colon = tmp.path().join("stage_colon");
    prepare_staged_deposit_with_native(
        &dep_colon,
        &stage_colon,
        std::path::Path::new("master.do"),
        Some(&ssc_p),
        None,
    )
    .unwrap();
    let colon_out = std::fs::read_to_string(stage_colon.join("master.do")).unwrap();
    assert!(
        colon_out.contains("    ssc install `p'\n"),
        "local pkgs: list ... without space before colon MUST invalidate static list: {colon_out}"
    );

    // 6. Shared helper `include "globals.do"` tie defers to producer-before-consumer, and
    //    side script calling 1 helper does NOT beat standalone main in 3-script deposits.
    let d_tie = tmp.path().join("d_tie");
    std::fs::create_dir_all(&d_tie).unwrap();
    std::fs::write(d_tie.join("globals.do"), "global x 1\n").unwrap();
    std::fs::write(
        d_tie.join("analysis.do"),
        "include \"globals.do\"\nuse \"panel_built.dta\", clear\n",
    )
    .unwrap();
    std::fs::write(
        d_tie.join("build.do"),
        "include \"globals.do\"\nset obs 5\ngen y = _n\nsave \"panel_built.dta\", replace\n",
    )
    .unwrap();
    assert_eq!(
        discover_entrypoint(&d_tie).as_deref(),
        Some(std::path::Path::new("build.do"))
    );

    let d_side = tmp.path().join("d_side");
    std::fs::create_dir_all(&d_side).unwrap();
    std::fs::write(d_side.join("a_main.do"), "di 1\n").unwrap();
    std::fs::write(d_side.join("helper.do"), "di 2\n").unwrap();
    std::fs::write(d_side.join("z_appendix.do"), "include \"helper.do\"\n").unwrap();
    assert_eq!(
        discover_entrypoint(&d_side).as_deref(),
        Some(std::path::Path::new("a_main.do"))
    );

    // 7. Path-usage-verified placeholder root paths, canonical GitHub `net install`,
    //    shared numbered-step orchestrator/test-dir exclusion, and macro-`cd` prior-`cd` guard.
    let dep_ph = tmp.path().join("dep_ph");
    std::fs::create_dir_all(&dep_ph).unwrap();
    std::fs::write(
        dep_ph.join("master.do"),
        concat!(
            "cd \"ENTER PHYSICAL FOLDER HERE\"\n",
            "global root \"...\"\n",
            "use \"$root/panel.dta\", clear\n",
            "local code \"...\"\n",
            "keep if country == \"`code'\"\n",
            "local direct \"...\"\n",
            "local dir \"...\"\n",
            "keep if direction == \"`dir'\"\n",
            "local note \"...\"\n",
            "local title \"Your path to graduation\"\n",
            "local caption \"See folder here for details\"\n",
            "local author \"[Your name]\"\n",
            "net install estout, from(\"https://raw.githubusercontent.com/benjann/estout/master\") replace\n",
            "net install estout, from(\"https://raw.githubusercontent.com/randomfork/estout/main\") replace\n",
            "net install estout, from(\"https://raw.githubusercontent.com/benjann/estout/0000000000000000000000000000000000000000\") replace\n",
            "net install estout, from(\"https://github.com\") replace\n",
            "net install estout, from(\"./local_estout\") replace\n",
        ),
    )
    .unwrap();
    let stage_ph = tmp.path().join("stage_ph");
    prepare_staged_deposit_with_native(
        &dep_ph,
        &stage_ph,
        std::path::Path::new("master.do"),
        Some(&ssc_p),
        None,
    )
    .unwrap();
    let ph_out = std::fs::read_to_string(stage_ph.join("master.do")).unwrap();
    assert!(
        ph_out.contains(&format!("cd \"{}\"\n", stage_ph.display())),
        "placeholder cd must bind to stage root: {ph_out}"
    );
    assert!(
        ph_out.contains(&format!("global root \"{}\"\n", stage_ph.display())),
        "ellipsis placeholder root on path-named macro used as dir prefix must bind: {ph_out}"
    );
    assert!(
        ph_out.contains("local code \"...\"\n"),
        "ambiguous non-path macro (local code) must remain untouched: {ph_out}"
    );
    assert!(
        ph_out.contains("local direct \"...\"\n"),
        "macro merely containing 'dir' substring (local direct) must remain untouched: {ph_out}"
    );
    assert!(
        ph_out.contains("local dir \"...\"\n"),
        "path-named macro never dereferenced as a dir prefix must remain untouched: {ph_out}"
    );
    assert!(
        ph_out.contains("local note \"...\"\n"),
        "ellipsis on non-path macro (local note) must remain untouched: {ph_out}"
    );
    assert!(
        ph_out.contains("local title \"Your path to graduation\"\n"),
        "prose title macro must remain untouched: {ph_out}"
    );
    assert!(
        ph_out.contains("local caption \"See folder here for details\"\n"),
        "non-path caption macro must remain untouched: {ph_out}"
    );
    assert!(
        ph_out.contains("local author \"[Your name]\"\n"),
        "non-path [Your name] metadata must remain untouched: {ph_out}"
    );
    assert!(
        ph_out.contains("/* [crater: short-circuited already-staged SSC package estout] */"),
        "staged canonical upstream GitHub net install must short-circuit: {ph_out}"
    );
    assert!(
        ph_out.contains("net install estout, from(\"https://raw.githubusercontent.com/randomfork/estout/main\") replace\n"),
        "arbitrary non-canonical GitHub fork must NOT short-circuit: {ph_out}"
    );
    assert!(
        ph_out.contains("net install estout, from(\"https://raw.githubusercontent.com/benjann/estout/0000000000000000000000000000000000000000\") replace\n"),
        "unpinned commit SHA on canonical GitHub repo must NOT short-circuit: {ph_out}"
    );
    assert!(
        ph_out.contains("net install estout, from(\"https://github.com\") replace\n"),
        "bare github.com URL without repo path must NOT short-circuit: {ph_out}"
    );
    assert!(
        ph_out.contains("net install estout, from(\"./local_estout\") replace\n"),
        "local from() net install must NEVER short-circuit: {ph_out}"
    );

    // Macro-composed `cd` must honor `seen_cd_in_script` inside a nested wrapper root.
    let dep_mcd = tmp.path().join("dep_mcd");
    std::fs::create_dir_all(dep_mcd.join("WrapperPkg/sub/nested")).unwrap();
    std::fs::write(
        dep_mcd.join("WrapperPkg/master.do"),
        concat!("cd \"sub\"\n", "cd \"$rel/WrapperPkg\"\n",),
    )
    .unwrap();
    let stage_mcd = tmp.path().join("stage_mcd");
    prepare_staged_deposit_with_native(
        &dep_mcd,
        &stage_mcd,
        std::path::Path::new("WrapperPkg/master.do"),
        None,
        None,
    )
    .unwrap();
    let mcd_out = std::fs::read_to_string(stage_mcd.join("WrapperPkg/master.do")).unwrap();
    assert!(
        mcd_out.contains("cd \"$rel/WrapperPkg\"\n"),
        "macro-composed cd after an earlier cd must NOT be rewritten to wrapper root: {mcd_out}"
    );

    // Legitimate root orchestrator calling space/hyphen-numbered steps (`1 -`, `2 -`) MUST win,
    // while `test/testall.do` calling the exact same steps MUST be excluded so `1 - macros.do` wins.
    let d_orch = tmp.path().join("d_orch");
    std::fs::create_dir_all(&d_orch).unwrap();
    std::fs::write(d_orch.join("1 - macros.do"), "global x 1\n").unwrap();
    std::fs::write(d_orch.join("2 - clean.do"), "di 2\n").unwrap();
    std::fs::write(
        d_orch.join("run_pipeline.do"),
        "do \"1 - macros.do\"\ndo \"2 - clean.do\"\n",
    )
    .unwrap();
    assert_eq!(
        discover_entrypoint(&d_orch).as_deref(),
        Some(std::path::Path::new("run_pipeline.do"))
    );

    let d_ep2 = tmp.path().join("d_ep2");
    std::fs::create_dir_all(d_ep2.join("test")).unwrap();
    std::fs::write(d_ep2.join("1 - macros.do"), "global x 1\n").unwrap();
    std::fs::write(d_ep2.join("2 - clean.do"), "di 2\n").unwrap();
    std::fs::write(
        d_ep2.join("test/testall.do"),
        "do \"1 - macros.do\"\ndo \"2 - clean.do\"\n",
    )
    .unwrap();
    assert_eq!(
        discover_entrypoint(&d_ep2).as_deref(),
        Some(std::path::Path::new("1 - macros.do"))
    );

    let d_dotmain = tmp.path().join("d_dotmain");
    std::fs::create_dir_all(&d_dotmain).unwrap();
    std::fs::write(d_dotmain.join("00.main.do"), "di 0\n").unwrap();
    std::fs::write(d_dotmain.join("Figure1.do"), "di 1\n").unwrap();
    assert_eq!(
        discover_entrypoint(&d_dotmain).as_deref(),
        Some(std::path::Path::new("00.main.do"))
    );

    // `paper_master.do` must beat `01_main.do`, and `1.5_appendix.do` must not beat `1_clean.do`.
    let d_prio = tmp.path().join("d_prio");
    std::fs::create_dir_all(&d_prio).unwrap();
    std::fs::write(d_prio.join("01_main.do"), "di 1\n").unwrap();
    std::fs::write(d_prio.join("paper_master.do"), "di 0\n").unwrap();
    assert_eq!(
        discover_entrypoint(&d_prio).as_deref(),
        Some(std::path::Path::new("paper_master.do"))
    );
    let d_dec = tmp.path().join("d_dec");
    std::fs::create_dir_all(&d_dec).unwrap();
    std::fs::write(d_dec.join("1.5_appendix.do"), "di 15\n").unwrap();
    std::fs::write(d_dec.join("1_clean.do"), "di 1\n").unwrap();
    assert_eq!(
        discover_entrypoint(&d_dec).as_deref(),
        Some(std::path::Path::new("1_clean.do"))
    );
}

#[test]
fn split_salt_is_required_by_partition_subcommands_and_never_echoed() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("root");
    let tier_b = root.join("tier-b");
    let empty_home = tmp.path().join("empty_home");
    let src = tmp.path().join("src");
    for dir in [&tier_b, &empty_home, &src] {
        std::fs::create_dir_all(dir).unwrap();
    }
    std::fs::write(src.join("main.do"), "regress y x\n").unwrap();
    // Every run is isolated from the host's own salt: no variable, and an empty HOME.
    let crater = |args: &[&str]| {
        let mut cmd = std::process::Command::new(env!("CARGO_BIN_EXE_rustata-crater"));
        cmd.args(args)
            .arg("--root")
            .arg(&root)
            .env_remove(ENV_CRATER_SPLIT_SALT)
            .env_remove("XDG_CONFIG_HOME")
            .env("HOME", &empty_home);
        cmd
    };
    let failure = |mut cmd: std::process::Command| {
        let out = cmd.output().expect("run rustata-crater");
        assert!(!out.status.success(), "must fail closed: {cmd:?}");
        String::from_utf8_lossy(&out.stderr).into_owned()
    };

    // Without a salt, ingestion still works, and so does a report with no partition to validate.
    let seed = ["seed-local", "--doi", "10.9999/salt.1", "--scripts-only"];
    let seeded = crater(&seed).arg("--src").arg(&src).status().unwrap();
    assert!(seeded.success());
    assert!(crater(&["report"]).status().unwrap().success());
    std::fs::remove_dir_all(root.join("reports")).unwrap();

    // Partition subcommands stop with an actionable error before writing anything.
    for sub in ["census", "qualify", "retime-dev-stata", "run-dev"] {
        let err = failure(crater(&[sub]));
        assert!(
            err.contains("no crater split salt is configured")
                && err.contains(ENV_CRATER_SPLIT_SALT)
                && err.contains("$HOME/.config/rustata/crater-split-salt"),
            "{sub}: {err}"
        );
        let err = failure(crater(&[sub, "--salt", " "]));
        assert!(err.contains("--salt is empty"), "{sub}: {err}");
        let mut blank_env = crater(&[sub]);
        blank_env.env(ENV_CRATER_SPLIT_SALT, "");
        let err = failure(blank_env);
        assert!(err.contains("is set but empty"), "{sub}: {err}");
        let err = failure(crater(&[sub, &format!("--salt={TEST_SPLIT_SALT}")]));
        assert!(
            err.contains("unknown argument `--salt=...`"),
            "{sub}: {err}"
        );
        assert!(!err.contains(TEST_SPLIT_SALT), "{sub}: {err}");
    }
    assert!(!root.join("reports").exists());
    assert_eq!(std::fs::read_dir(&tier_b).unwrap().count(), 0);

    // The config file is picked up through HOME.
    let salt_file = empty_home.join(".config/rustata/crater-split-salt");
    std::fs::create_dir_all(salt_file.parent().unwrap()).unwrap();
    std::fs::write(&salt_file, format!("{TEST_SPLIT_SALT}\n")).unwrap();
    assert!(crater(&["census"]).status().unwrap().success());

    // Any salt other than the one a partition was built with is refused, and neither is echoed.
    let part = LockedPartition::build(&["10.9999/salt.1".into()], TEST_SPLIT_SALT);
    let qual = QualificationReport {
        schema_version: 1,
        total_sampled: 1,
        qualified_count: 1,
        taxonomy_counts: BTreeMap::new(),
        licenses: BTreeMap::new(),
        partition: part.clone(),
        records: Vec::new(),
    };
    let write_json = |name: &str, json: String| std::fs::write(tier_b.join(name), json).unwrap();
    write_json("partition.json", serde_json::to_string(&part).unwrap());
    write_json("qualification.json", serde_json::to_string(&qual).unwrap());
    let other_salt = "test-synthetic-other-salt";
    let mut errors: Vec<String> = ["qualify", "run-dev", "report"]
        .into_iter()
        .map(|sub| failure(crater(&[sub, "--salt", other_salt])))
        .collect();
    let fresh = tmp.path().join("fresh");
    let mut retime = crater(&["retime-dev-stata", "--salt", other_salt]);
    retime.arg("--out-ref-cache").arg(&fresh);
    errors.push(failure(retime));
    assert!(!fresh.exists());
    let cache = tmp.path().join("cache");
    let cli = std::path::Path::new("/bin/false");
    errors.push(
        eval_blind_holdout_with_cache(&tier_b, &cache, cli, None, "salt", 1, 10, other_salt)
            .unwrap_err(),
    );
    for err in errors {
        assert!(err.contains("salt mismatch"), "{err}");
        assert!(!err.contains("test-synthetic"), "{err}");
    }
}

/// Stands in for `bwrap` and plays both engines: writes the timing markers, one CSV and Stata's
/// log, and records every engine run. `CRATER_FAKE="<fault> <slug>"` breaks one paper.
#[cfg(unix)]
const FAKE_ENGINES: &str = r#"#!/bin/sh
case "$*" in *__crater_driver.do) ;; *) exit 0 ;; esac
case "$*" in *stata-se*) engine=stata ;; *) engine=rustata ;; esac
while [ "$1" != --chdir ]; do shift; done
cd "$2" || exit 1
paper=$(sed -n '1s/^\* paper //p' master.do)
echo "$engine $paper" >> "$CRATER_RUNS"
marker() { sed -n "s/.*\"\(\/[^\"]*$1\)\".*/\1/p" __crater_driver.do; }
[ "$CRATER_FAKE" = "hang $paper" ] && exec sleep 60
if [ "$CRATER_FAKE" != "untimed $paper" ]; then
  echo start > "$(marker paper_start.txt)"
  sleep "${CRATER_SLEEP:-0.02}"
  echo done > "$(marker paper_done.txt)"
fi
if grep -q nonexistent_file master.do || [ "$CRATER_FAKE" = "fail $paper" ]; then
  echo 'r(601);' > __crater_driver.log
  exit 0
fi
printf 'x\n1\n2\n' > out.csv
[ "$CRATER_FAKE" = "partial $paper" ] || printf 'x\n3\n' > more.csv
echo __CRATER_DONE_SENTINEL__ > __crater_driver.log
"#;

/// Runs the real sandbox and records every engine run in it.
#[cfg(unix)]
const RECORDING_BWRAP: &str = r#"#!/bin/sh
case "$*" in
  *stata-se*) engine=stata ;;
  *__crater_driver.do) engine=rustata ;;
  *) exec bwrap "$@" ;;
esac
stage=$(printf '%s\n' "$@" | sed -n '/^--chdir$/{n;p;}')
echo "$engine $(sed -n '1s/^\* paper //p' "$stage/master.do")" >> "$CRATER_RUNS"
exec bwrap "$@"
"#;

/// A qualified synthetic Tier B: two Dev and two Hold-Out papers that pass, one of each that fails.
#[cfg(unix)]
struct RetimeCorpus {
    tmp: tempfile::TempDir,
    cli: std::path::PathBuf,
    dev: Vec<String>,
    /// Every slug re-timing must never open.
    sealed: Vec<String>,
}

#[cfg(unix)]
impl RetimeCorpus {
    fn qualified(bwrap: &str, cli: std::path::PathBuf) -> Self {
        use std::os::unix::fs::PermissionsExt as _;
        let tmp = tempfile::tempdir().unwrap();
        let (mut dev, mut holdout) = (Vec::new(), Vec::new());
        for i in 0.. {
            let doi = format!("10.9999/retime.{i}");
            match assign_split(&doi, TEST_SPLIT_SALT) {
                Split::Dev => dev.push(doi),
                Split::HoldOut => holdout.push(doi),
            }
            if dev.len() >= 3 && holdout.len() >= 3 {
                break;
            }
        }
        dev.truncate(3);
        holdout.truncate(3);
        for list in [&dev, &holdout] {
            for (i, doi) in list.iter().enumerate() {
                let body = if i < 2 {
                    "clear\nset obs 2\ngen double x = _n\nexport delimited using \"out.csv\", replace\n"
                } else {
                    "use \"nonexistent_file.dta\", clear\n"
                };
                let slug = doi_slug(doi);
                let src = tmp.path().join("src").join(&slug);
                std::fs::create_dir_all(&src).unwrap();
                std::fs::write(src.join("master.do"), format!("* paper {slug}\n{body}")).unwrap();
                let tier_b = tmp.path().join("root/tier-b");
                let license = LicenseKind::Cc0;
                seed_local_deposit(&src, &tier_b, doi, "Test", Some(2026), license, false).unwrap();
            }
        }
        std::fs::remove_dir_all(tmp.path().join("src")).unwrap();
        let bin = tmp.path().join("bwrap.sh");
        std::fs::write(&bin, bwrap).unwrap();
        std::fs::set_permissions(&bin, std::fs::Permissions::from_mode(0o755)).unwrap();
        let slugs = |dois: &[String]| dois.iter().map(|d| doi_slug(d)).collect::<Vec<_>>();
        let corpus = Self {
            sealed: slugs(&[&dev[2..], &holdout[..]].concat()),
            dev: dev[..2].to_vec(),
            cli,
            tmp,
        };
        let out = corpus.crater("qualify", &["--ref-cache", "root/ref-cache"], &[]);
        assert!(out.status.success(), "{out:?}");
        assert_eq!(corpus.runs().len(), 6);
        corpus
    }

    fn path(&self, rel: &str) -> std::path::PathBuf {
        self.tmp.path().join(rel)
    }

    /// Runs `rustata-crater` in the corpus directory, away from the host's own salt and caches.
    fn crater(&self, sub: &str, args: &[&str], env: &[(&str, &str)]) -> std::process::Output {
        std::process::Command::new(env!("CARGO_BIN_EXE_rustata-crater"))
            .args([sub, "--root", "root", "--jobs", "2"])
            .args(args)
            .current_dir(self.tmp.path())
            .env(ENV_CRATER_SPLIT_SALT, TEST_SPLIT_SALT)
            .env("RUSTATA_BWRAP_BIN", self.path("bwrap.sh"))
            .env("RUSTATA_STATA_REF_CACHE", self.path("shared"))
            .env("CRATER_RUNS", self.path("runs.txt"))
            .env_remove("RUSTATA_CRATER_REF_CACHE")
            .env_remove("RUSTATA_REFRESH_STATA_CACHE")
            .envs(env.iter().copied())
            .output()
            .unwrap()
    }

    /// Re-times into `out-cache`: success, the counts line, and stderr.
    fn retime(&self, args: &[&str], env: &[(&str, &str)]) -> (bool, String, String) {
        let args = [&["--out-ref-cache", "out-cache"], args].concat();
        let out = self.crater("retime-dev-stata", &args, env);
        let text = |bytes: &[u8]| String::from_utf8_lossy(bytes).into_owned();
        (out.status.success(), text(&out.stdout), text(&out.stderr))
    }

    /// The engine runs since the last call, as sorted `"<engine> <slug>"` lines.
    fn runs(&self) -> Vec<String> {
        let log = self.path("runs.txt");
        let mut runs: Vec<String> = std::fs::read_to_string(&log)
            .unwrap_or_default()
            .lines()
            .map(String::from)
            .collect();
        runs.sort();
        let _ = std::fs::remove_file(&log);
        runs
    }

    fn records(&self) -> Vec<QualificationRecord> {
        let raw = std::fs::read_to_string(self.path("root/tier-b/qualification.json")).unwrap();
        let qual: QualificationReport = serde_json::from_str(&raw).unwrap();
        let mut records = qual.records;
        records.retain(|r| self.dev.contains(&r.doi));
        assert_eq!(records.len(), 2);
        records
    }

    /// The entries of `out-cache`, without its marker file.
    fn entries(&self) -> BTreeMap<std::path::PathBuf, Vec<u8>> {
        let dir = self.path("out-cache");
        let mut entries = tree_bytes(&dir);
        assert!(entries.remove(&dir.join(".retime-dev-stata")).is_some());
        entries
    }

    fn cached(&self, rec: &QualificationRecord) -> std::path::PathBuf {
        let key = rec.ref_cache_key.as_deref().unwrap();
        self.path("out-cache").join(format!("{key}.json"))
    }

    /// Hides (or restores) every Hold-Out and non-qualified deposit.
    fn seal(&self, sealed: bool) {
        for slug in &self.sealed {
            let (open, hidden) = (format!("root/tier-b/{slug}"), format!("sealed-{slug}"));
            let (from, to) = if sealed {
                (open, hidden)
            } else {
                (hidden, open)
            };
            std::fs::rename(self.path(&from), self.path(&to)).unwrap();
        }
    }
}

/// Every regular file below `dir` (symlinks are not followed), with its bytes.
fn tree_bytes(dir: &std::path::Path) -> BTreeMap<std::path::PathBuf, Vec<u8>> {
    let mut out = BTreeMap::new();
    for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let (path, kind) = (entry.path(), entry.file_type().unwrap());
        if kind.is_dir() {
            out.extend(tree_bytes(&path));
        } else if kind.is_file() {
            out.insert(path.clone(), std::fs::read(&path).unwrap());
        }
    }
    out
}

/// Re-timing captures exactly the Dev papers, touches nothing else, resumes, and gives `run-dev`
/// a paper-only basis.
#[cfg(unix)]
fn retime_dev_stata_scenario(corpus: &RetimeCorpus, env: &[(&str, &str)]) {
    let stata_runs: Vec<String> = corpus
        .dev
        .iter()
        .map(|d| format!("stata {}", doi_slug(d)))
        .collect();
    let before = tree_bytes(&corpus.path("root"));

    // The sealed deposits are not even there, so opening one would fail the run.
    corpus.seal(true);
    let (ok, counts, err) = corpus.retime(&["--ref-cache", "root/ref-cache"], env);
    assert!(ok, "{counts}{err}");
    assert!(
        counts.contains(
            "total_dev=2 reused_cached=0 retimed_ok=2 missing_paper_time=0 rc_mismatch_or_failed=0"
        ),
        "{counts}"
    );
    assert_eq!(corpus.runs(), stata_runs);

    // Only the two Dev captures exist, each with its own clocks, tied to its qualification record.
    let records = corpus.records();
    let entries = corpus.entries();
    assert_eq!(entries.len(), 2);
    for rec in &records {
        let cap: serde_json::Value = serde_json::from_slice(&entries[&corpus.cached(rec)]).unwrap();
        assert_eq!(cap["doi"], rec.doi.as_str());
        assert_eq!(cap["qualified_stata_ms"], rec.stata_ms);
        let paper_ms = cap["stata_paper"]["ms"].as_f64().unwrap();
        assert!(paper_ms > 0.0 && paper_ms <= cap["stata_ms"].as_f64().unwrap() + 5.0);
        assert!(cap["output_files"]["out.csv"].is_array());
    }

    // A second call runs no engine and rewrites nothing.
    let (ok, counts, err) = corpus.retime(&["--ref-cache", "root/ref-cache"], env);
    assert!(ok, "{counts}{err}");
    assert!(counts.contains("reused_cached=2 retimed_ok=0"), "{counts}");
    assert!(corpus.runs().is_empty());
    assert_eq!(corpus.entries(), entries);
    corpus.seal(false);

    // Locked state, source ref-cache and every deposit are byte-identical.
    assert_eq!(tree_bytes(&corpus.path("root")), before);

    // `run-dev` accepts the new cache, on paper-only times.
    let cli = corpus.cli.display().to_string();
    let out = corpus.crater("run-dev", &["--ref-cache", "out-cache", "--cli", &cli], env);
    assert!(out.status.success(), "{out:?}");
    let raw = std::fs::read_to_string(corpus.path("root/tier-b/dev-report.json")).unwrap();
    let dev: DevRunReport = serde_json::from_str(&raw).unwrap();
    assert_eq!((dev.passed, dev.total_dev), (2, 2), "{:?}", dev.outcomes);
    assert_eq!(dev.speedup.timing_basis, TimingBasis::PaperOnly);
    assert!(dev.speedup_paper_only_subset.is_none());
    for o in &dev.outcomes {
        assert_eq!(o.timing_basis, TimingBasis::PaperOnly, "{o:?}");
        let ratio = o.stata_paper.unwrap().ms / o.rustata_paper.unwrap().ms;
        assert_eq!(o.speedup, ratio);
    }
    corpus.runs();
}

#[cfg(unix)]
#[test]
fn live_retime_dev_stata_end_to_end() {
    if std::env::var("RUSTATA_STATA_MODE").as_deref() != Ok("live") {
        return;
    }
    let cli = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../target/release/rustata-cli")
        .canonicalize()
        .expect("live crater test requires release rustata-cli");
    retime_dev_stata_scenario(&RetimeCorpus::qualified(RECORDING_BWRAP, cli), &[]);
}

#[cfg(unix)]
#[test]
fn retime_dev_stata_is_dev_only_resumable_and_never_publishes_a_gap() {
    let corpus = RetimeCorpus::qualified(FAKE_ENGINES, "/bin/true".into());
    // Slower than the qualification run, so the two recorded process times always differ.
    let slow = ("CRATER_SLEEP", "0.4");
    retime_dev_stata_scenario(&corpus, &[slow]);

    let records = corpus.records();
    let (kept, broken) = (&records[0], &records[1]);
    let good = corpus.entries();
    let gap = |what: &str| format!("{} ({what})", broken.doi);

    // A cached capture without a paper-only time, or without all of its outputs, is not reused,
    // and a paper that then fails, hangs, loses an output or cannot be timed leaves nothing behind.
    let capture: serde_json::Value = serde_json::from_slice(&good[&corpus.cached(broken)]).unwrap();
    assert_ne!(capture["stata_ms"], broken.stata_ms, "its own run time");
    let without = |outer: &str, inner: Option<&str>| {
        let mut capture = capture.clone();
        let fields = match inner {
            Some(_) => &mut capture[outer],
            None => &mut capture,
        };
        let removed = fields
            .as_object_mut()
            .unwrap()
            .remove(inner.unwrap_or(outer));
        assert!(removed.is_some());
        capture.to_string()
    };
    let untimed = without("stata_paper", None);
    let partial = without("output_files", Some("more.csv"));
    for (fault, planted, reason, missing, failed) in [
        ("fail", &untimed, "missing_data", 0, 1),
        ("hang", &untimed, "timeout", 0, 1),
        (
            "partial",
            &partial,
            "1 output files, 2 at qualification",
            0,
            1,
        ),
        ("untimed", &partial, "missing_paper_time", 1, 0),
    ] {
        std::fs::write(corpus.cached(broken), planted).unwrap();
        let fake = format!("{fault} {}", broken.slug);
        let (ok, out, err) = corpus.retime(&["--timeout-secs", "3"], &[("CRATER_FAKE", &fake)]);
        assert!(!ok, "{fault}: {out}");
        let counts = format!(
            "reused_cached=1 retimed_ok=0 missing_paper_time={missing} rc_mismatch_or_failed={failed}"
        );
        assert!(out.contains(&counts), "{fault}: {out}");
        assert!(
            err.contains("INCOMPLETE") && err.contains(&gap(reason)),
            "{err}"
        );
        assert_eq!(corpus.runs(), [format!("stata {}", broken.slug)]);
        let left = corpus.entries();
        assert_eq!(left.keys().collect::<Vec<_>>(), [&corpus.cached(kept)]);
    }

    // The next clean run fills only the gap; a refresh runs every Dev paper again.
    let (ok, out, err) = corpus.retime(&[], &[]);
    assert!(
        ok && out.contains("reused_cached=1 retimed_ok=1"),
        "{out}{err}"
    );
    assert_eq!(corpus.runs(), [format!("stata {}", broken.slug)]);
    let (ok, out, err) = corpus.retime(&[], &[("RUSTATA_REFRESH_STATA_CACHE", "1"), slow]);
    assert!(
        ok && out.contains("reused_cached=0 retimed_ok=2"),
        "{out}{err}"
    );
    assert_eq!(corpus.runs().len(), 2);

    // Qualifying again from this cache reuses its Dev captures, and `run-dev` still accepts them.
    let out = corpus.crater("qualify", &["--ref-cache", "out-cache"], &[]);
    assert!(out.status.success(), "{out:?}");
    let runs = corpus.runs();
    for rec in [kept, broken] {
        assert!(!runs.contains(&format!("stata {}", rec.slug)), "{runs:?}");
    }
    assert_ne!(corpus.records()[0].stata_ms, kept.stata_ms);
    let args = ["--ref-cache", "out-cache", "--cli", "/bin/true"];
    let out = corpus.crater("run-dev", &args, &[]);
    let text = String::from_utf8_lossy(&out.stdout).into_owned();
    assert!(
        text.contains("pass=2/2") && text.contains("paper only"),
        "{text}"
    );
    corpus.runs();

    // A deposit that changed since qualification is refused before any engine runs.
    std::fs::write(
        corpus.path("root/tier-b").join(&broken.slug).join("new.do"),
        "x",
    )
    .unwrap();
    let (ok, _, err) = corpus.retime(&[], &[]);
    assert!(!ok && err.contains(&gap("stale_ref_cache_key")), "{err}");
    assert!(corpus.runs().is_empty());
    for slug in &corpus.sealed {
        assert!(!err.contains(slug.as_str()), "{err}");
    }
}

#[cfg(unix)]
#[test]
fn retime_dev_stata_refuses_every_alias_of_a_reference_cache_or_corpus_input() {
    use std::os::unix::fs::symlink;
    let corpus = RetimeCorpus::qualified(FAKE_ENGINES, "/bin/true".into());
    let source = corpus.path("root/ref-cache");
    std::fs::create_dir_all(corpus.path("other-cache")).unwrap();
    std::fs::create_dir_all(corpus.path("dir")).unwrap();
    symlink(&source, corpus.path("link")).unwrap();
    symlink(corpus.path("root"), corpus.path("root-link")).unwrap();
    symlink(corpus.path("shared/crater-v3"), corpus.path("dangling")).unwrap();
    // A corpus root whose `tier-b` lies in another root, and a cache no path check knows of.
    std::fs::create_dir_all(corpus.path("view")).unwrap();
    symlink(corpus.path("root/tier-b"), corpus.path("view/tier-b")).unwrap();
    std::fs::create_dir_all(corpus.path("unlisted")).unwrap();
    std::fs::write(corpus.path("unlisted/some_key.json"), "{}").unwrap();
    let before = tree_bytes(corpus.tmp.path());

    let refused = |sub: &str, args: &[&str], env: &[(&str, &str)], why: &str| {
        let run = corpus.crater(sub, args, env);
        let err = String::from_utf8_lossy(&run.stderr).into_owned();
        assert!(
            !run.status.success() && err.contains(why),
            "{args:?}: {err}"
        );
    };
    let absolute = source.display().to_string();
    let sealed = format!("root/tier-b/{}", corpus.sealed[0]);
    for (out, why) in [
        (absolute.as_str(), "overlaps"),
        ("root/ref-cache", "overlaps"),
        ("./dir/../root/ref-cache/", "overlaps"),
        ("link", "overlaps"),
        ("link/nested/new", "overlaps"),
        ("root-link/ref-cache", "overlaps"),
        ("root", "overlaps"),
        (sealed.as_str(), "overlaps"),
        ("other-cache", "overlaps"),
        // The default cohort caches, before they exist.
        ("shared/crater-v1", "overlaps"),
        ("shared/crater-v3", "overlaps"),
        ("dangling", "cannot resolve"),
        ("absent/../root/ref-cache", "cannot resolve"),
        ("", "cannot resolve"),
        ("unlisted", "is not empty"),
    ] {
        let args = ["--ref-cache", "other-cache", "--out-ref-cache", out];
        refused("retime-dev-stata", &args, &[], why);
    }
    for root in ["view", "root-link"] {
        let args = ["--root", root, "--out-ref-cache", "root/ref-cache"];
        refused("retime-dev-stata", &args, &[], "overlaps");
    }
    // The configured ref-cache itself, and the default one it hides.
    for (configured, out) in [("fresh", "fresh"), ("other-cache", "shared/crater-v2")] {
        let env = [("RUSTATA_CRATER_REF_CACHE", configured)];
        refused(
            "retime-dev-stata",
            &["--out-ref-cache", out],
            &env,
            "overlaps",
        );
    }
    // The flag is required, and no other subcommand silently ignores it.
    refused("retime-dev-stata", &[], &[], "--out-ref-cache");
    refused(
        "run-dev",
        &["--out-ref-cache", "fresh"],
        &[],
        "--out-ref-cache",
    );
    assert_eq!(tree_bytes(corpus.tmp.path()), before);
    assert!(!corpus.path("fresh").exists() && !corpus.path("shared").exists());
}
