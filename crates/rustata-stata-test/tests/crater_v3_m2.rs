//! Offline unit & loopback tests for Crater v3 Milestones M2, M3 & M4:
//! - Cohort-scoped `StageProfile` (`v1`/`v2` frozen on `crater-driver-v11`, `v3` on `crater-driver-v15`)
//! - Symmetric `v3` mechanical recovery (per-member collision-safe depth-3 zip isolation, rooted
//!   hardcoded path markers, sound per-script macro/CWD scope tracking, case-insensitive
//!   multi-segment relative files, compound double quotes, 3-segment hardcoded dirs, `use13`/`joinby`)
//! - Dual-baseline `qualify --cohort v3` validation, `BASELINE LOSS` redacted diagnostic output,
//!   `v3` partition verification, and `v3_fresh` Hold-Out checkpoint aggregation
//! - Clean-room SSC authorship pre-flight fail-closed on transient HTTP 503 / 404-then-200 race
//!   and author-header precedence over comparative/thanks prose.

use std::collections::BTreeMap;
use std::io::{Read as _, Write as _};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use rustata_stata_test::crater::{
    CraterReport, HoldOutFirewall, LicenseKind, LockedPartition, doi_slug, render_crater_markdown,
    runner::{
        CRATER_DRIVER_VERSION, CRATER_DRIVER_VERSION_V3, CraterRunOptions, HoldOutRawOutcome,
        MechanicalTransform, QualificationRecord, QualificationReport, StageProfile,
        StataQualCategory, extract_missing_command_hint, load_and_validate_partition_for_run,
        prepare_staged_deposit_for_cohort, qualify_tier_b_with_options,
        should_retry_v3_qualify_attempt,
    },
    ssc_stage::{
        EXTRA_PURE_SOURCE_PACKAGES, StageSscConfig, TOP_CURATED_SSC_PACKAGES,
        has_statacorp_author_description, lookup_extra_pure_source_package,
        lookup_extra_pure_source_package_by_stem, map_missing_command_to_ssc_package,
        resolve_stage_package_list_with_truncated, stage_ssc_packages,
    },
};

/// Synthetic partition salt: tests never read the host's real split salt.
const TEST_SPLIT_SALT: &str = "test-synthetic-split-salt-v0";

fn make_zip_bytes(entries: &[(&str, &[u8])]) -> Vec<u8> {
    let mut cursor = std::io::Cursor::new(Vec::new());
    {
        let mut zw = zip::ZipWriter::new(&mut cursor);
        let opts = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Deflated);
        for &(name, data) in entries {
            zw.start_file(name, opts).unwrap();
            zw.write_all(data).unwrap();
        }
        zw.finish().unwrap();
    }
    cursor.into_inner()
}

struct MiniMockServer {
    addr: SocketAddr,
    stop: Arc<AtomicBool>,
    requests: Arc<Mutex<Vec<String>>>,
    handle: Option<std::thread::JoinHandle<()>>,
}

impl MiniMockServer {
    fn start<F>(handler: F) -> Self
    where
        F: Fn(&str) -> (&'static str, Vec<u8>) + Send + Sync + 'static,
    {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind loopback");
        let addr = listener.local_addr().unwrap();
        let stop = Arc::new(AtomicBool::new(false));
        let stop_c = Arc::clone(&stop);
        let requests = Arc::new(Mutex::new(Vec::new()));
        let reqs_c = Arc::clone(&requests);
        let handler = Arc::new(handler);

        let handle = std::thread::spawn(move || {
            for stream in listener.incoming() {
                if stop_c.load(Ordering::Acquire) {
                    break;
                }
                let Ok(mut stream) = stream else {
                    break;
                };
                let mut buf = [0u8; 4096];
                let Ok(n) = stream.read(&mut buf) else {
                    continue;
                };
                let req = String::from_utf8_lossy(&buf[..n]);
                let target = req
                    .lines()
                    .next()
                    .and_then(|l| l.split_whitespace().nth(1))
                    .unwrap_or("/")
                    .to_string();
                reqs_c.lock().unwrap().push(target.clone());
                let (status, body) = handler(&target);
                let head = format!(
                    "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    body.len()
                );
                let _ = stream.write_all(head.as_bytes());
                let _ = stream.write_all(&body);
            }
        });

        Self {
            addr,
            stop,
            requests,
            handle: Some(handle),
        }
    }

    fn base_url(&self) -> String {
        format!("http://{}", self.addr)
    }
}

impl Drop for MiniMockServer {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        let _ = TcpStream::connect(self.addr);
        if let Some(h) = self.handle.take() {
            let _ = h.join();
        }
    }
}

#[test]
fn stage_profile_preserves_frozen_v1_v2_driver_and_uses_v15_for_v3() {
    assert_eq!(StageProfile::for_cohort("v1"), StageProfile::V2);
    assert_eq!(StageProfile::for_cohort("v2"), StageProfile::V2);
    assert_eq!(StageProfile::for_cohort("v3"), StageProfile::V3);
    assert_eq!(
        StageProfile::for_cohort("v1").driver_version(),
        CRATER_DRIVER_VERSION
    );
    assert_eq!(
        StageProfile::for_cohort("v2").driver_version(),
        CRATER_DRIVER_VERSION
    );
    assert_eq!(
        StageProfile::for_cohort("v3").driver_version(),
        CRATER_DRIVER_VERSION_V3
    );
    assert_eq!(CRATER_DRIVER_VERSION, "crater-driver-v11");
    assert_eq!(CRATER_DRIVER_VERSION_V3, "crater-driver-v15");
}

#[test]
fn v3_symmetric_mechanical_case_compound_quote_hardcoded_and_depth3_nested_zip() {
    let tmp = tempfile::tempdir().unwrap();
    let dep = tmp.path().join("dep");
    std::fs::create_dir_all(dep.join("analysis/data/raw")).unwrap();
    std::fs::create_dir_all(dep.join("analysis/data/clean")).unwrap();
    std::fs::create_dir_all(dep.join("ado")).unwrap();

    // Two distinct files with the SAME basename (`panel.dta`) in different folders so 1-segment
    // basename lookup is ambiguous, exercising exact multi-segment case-insensitive resolution.
    std::fs::write(dep.join("analysis/data/raw/panel.dta"), b"RAW_PANEL").unwrap();
    std::fs::write(dep.join("analysis/data/clean/panel.dta"), b"CLEAN_PANEL").unwrap();
    std::fs::write(dep.join("analysis/data/raw/legacy.dta"), b"LEGACY_DTA").unwrap();
    std::fs::write(dep.join("analysis/data/raw/other.dta"), b"OTHER_DTA").unwrap();
    std::fs::write(dep.join("shared.do"), b"display \"original\"\n").unwrap();

    // Depth-3 nested zip (`outer.zip -> mid.zip -> inner.zip -> deep_nested.dta`) + colliding
    // sibling zip (`extra.zip` also containing `shared.do` + `bonus.dta`).
    let inner_zip = make_zip_bytes(&[("deep_nested.dta", b"DEPTH3_DTA")]);
    let mid_zip = make_zip_bytes(&[("inner.zip", &inner_zip)]);
    let outer_zip = make_zip_bytes(&[("mid.zip", &mid_zip)]);
    std::fs::write(dep.join("outer.zip"), &outer_zip).unwrap();

    let extra_zip = make_zip_bytes(&[
        ("shared.do", b"display \"from_extra\"\n"),
        ("bonus.dta", b"BONUS_DTA"),
    ]);
    std::fs::write(dep.join("extra.zip"), &extra_zip).unwrap();

    // Same-size different-content colliding zip MUST isolate into `__zip_samesize/`, while an
    // identical already-unpacked zip (`already.zip`) must NOT duplicate into `__zip_already/`.
    std::fs::write(dep.join("equal_len.txt"), b"AAAA").unwrap();
    let samesize_zip = make_zip_bytes(&[("equal_len.txt", b"BBBB")]);
    std::fs::write(dep.join("samesize.zip"), &samesize_zip).unwrap();
    let already_zip = make_zip_bytes(&[("equal_len.txt", b"AAAA")]);
    std::fs::write(dep.join("already.zip"), &already_zip).unwrap();

    // Ambiguous 2-segment `data/panel.dta` (`analysis/data/panel.dta` vs `scratch/data/panel.dta`)
    // plus root-macro 3-segment case-mismatched data path.
    std::fs::create_dir_all(dep.join("analysis/data")).unwrap();
    std::fs::create_dir_all(dep.join("scratch/data")).unwrap();
    std::fs::write(dep.join("analysis/data/panel.dta"), b"ANALYSIS_PANEL").unwrap();
    std::fs::write(dep.join("scratch/data/panel.dta"), b"SCRATCH_PANEL").unwrap();

    let script = concat!(
        "global root `\"/Library/CloudStorage/OneDrive-MIT/Paper\"'\n",
        "global raw \"$root/Analysis/Data/Raw\"\n",
        "adopath ++ `\"Ado\"'\n",
        "cd `\"/Users/alice/SharePoint/Paper/Analysis/Data/Raw\"'\n",
        "use \"Analysis/Data/Raw/Panel.DTA\", clear\n",
        "use \"$root/Analysis/Data/Panel.DTA\", clear\n",
        "use13 \"Analysis/Data/Raw/Legacy.DTA\", clear\n",
        "joinby id using \"Analysis/Data/Raw/Other.DTA\"\n",
        "use \"deep_nested.dta\", clear\n",
    );
    std::fs::write(dep.join("master.do"), script).unwrap();

    // Stage twice under `v3` into two separate temp dirs to verify determinism & engine symmetry.
    let s3_a = tmp.path().join("stage_v3_a");
    let s3_b = tmp.path().join("stage_v3_b");
    let t3_a =
        prepare_staged_deposit_for_cohort(&dep, &s3_a, Path::new("master.do"), None, None, "v3")
            .expect("stage v3 a");
    let t3_b =
        prepare_staged_deposit_for_cohort(&dep, &s3_b, Path::new("master.do"), None, None, "v3")
            .expect("stage v3 b");
    assert_eq!(
        t3_a, t3_b,
        "v3 mechanical transforms must be 100% deterministic across stata-se and rustata-cli"
    );

    // Depth-3 nested zip extracted `deep_nested.dta` AND colliding `extra.zip` isolated under
    // `__zip_extra/` without overwriting top-level `shared.do`.
    assert!(s3_a.join("deep_nested.dta").is_file());
    assert_eq!(
        std::fs::read_to_string(s3_a.join("shared.do")).unwrap(),
        "display \"original\"\n"
    );
    assert_eq!(
        std::fs::read_to_string(s3_a.join("__zip_extra/shared.do")).unwrap(),
        "display \"from_extra\"\n"
    );
    // Non-colliding `bonus.dta` from `extra.zip` stays in place at root (never displaced into
    // `__zip_extra/bonus.dta`), while only the differing colliding `shared.do` isolates.
    assert!(
        s3_a.join("bonus.dta").is_file(),
        "non-colliding member bonus.dta must extract in place at root"
    );
    assert!(
        !s3_a.join("__zip_extra/bonus.dta").exists(),
        "non-colliding member must not be displaced into __zip_extra/"
    );
    assert_eq!(
        std::fs::read_to_string(s3_a.join("equal_len.txt")).unwrap(),
        "AAAA"
    );
    assert_eq!(
        std::fs::read_to_string(s3_a.join("__zip_samesize/equal_len.txt")).unwrap(),
        "BBBB",
        "same-size different-content colliding zip must isolate instead of dropping"
    );
    assert!(
        !s3_a.join("__zip_already").exists(),
        "already-unpacked identical zip must not be duplicated"
    );

    let rewritten = std::fs::read_to_string(s3_a.join("master.do")).unwrap();
    let s3_str = s3_a.display().to_string();
    assert!(
        rewritten.contains(&format!("global root \"{s3_str}\"")),
        "compound-quoted CloudStorage root should bind to stage root:\n{rewritten}"
    );
    assert!(
        rewritten.contains("global raw \"$root/analysis/data/raw\""),
        "macro-prefixed relative subdir casing should normalize:\n{rewritten}"
    );
    assert!(
        rewritten.contains(&format!("adopath ++ \"{s3_str}/ado\"")),
        "case-insensitive compound-quoted adopath ++ should bind to stage ado dir:\n{rewritten}"
    );
    assert!(
        rewritten.contains(&format!("cd \"{s3_str}/analysis/data/raw\"")),
        "3-segment hardcoded SharePoint path should bind to analysis/data/raw:\n{rewritten}"
    );
    assert!(
        rewritten.contains(&format!(
            "use \"{s3_str}/analysis/data/raw/panel.dta\", clear"
        )),
        "multi-segment case-insensitive relative file should resolve to raw/panel.dta:\n{rewritten}"
    );
    assert!(
        rewritten.contains(&format!("use \"{s3_str}/analysis/data/panel.dta\", clear")),
        "root-macro 3-segment case-mismatched file should resolve to analysis/data/panel.dta:\n{rewritten}"
    );
    assert!(
        rewritten.contains(&format!(
            "use13 \"{s3_str}/analysis/data/raw/legacy.dta\", clear"
        )),
        "use13 should rebind case-insensitively:\n{rewritten}"
    );
    assert!(
        rewritten.contains(&format!(
            "joinby id using \"{s3_str}/analysis/data/raw/other.dta\""
        )),
        "joinby using should rebind case-insensitively:\n{rewritten}"
    );

    // Verify `v2` staging remains frozen (does NOT unpack depth-3 zip or rewrite compound quotes).
    let s2 = tmp.path().join("stage_v2");
    let _t2 =
        prepare_staged_deposit_for_cohort(&dep, &s2, Path::new("master.do"), None, None, "v2")
            .expect("stage v2");
    assert!(
        !s2.join("deep_nested.dta").exists(),
        "frozen v2 staging must preserve depth-2 behavior"
    );
    assert!(
        !s2.join("__zip_extra/shared.do").exists(),
        "frozen v2 staging must preserve v2 zip extraction behavior"
    );
    assert!(
        t3_a.iter()
            .any(|t| matches!(t, MechanicalTransform::UnpackNestedArchive { .. }))
    );

    // Security & semantic safety: `resolve_file_case_insensitive` must NEVER follow `..` escaping
    // `stage_dir`, and must NEVER redirect a basename written by a script in the deposit.
    let outside = tmp.path().join("secret.dta");
    std::fs::write(&outside, b"OUTSIDE").unwrap();
    let dep_safe = tmp.path().join("dep_safe");
    std::fs::create_dir_all(dep_safe.join("data")).unwrap();
    std::fs::write(dep_safe.join("data/out.dta"), b"OLD").unwrap();
    std::fs::write(
        dep_safe.join("run.do"),
        "save \"Data/out.dta\", replace\nuse \"Data/out.dta\", clear\nuse \"../SECRET.DTA\", clear\n",
    )
    .unwrap();
    let s_safe = tmp.path().join("stage_safe");
    prepare_staged_deposit_for_cohort(&dep_safe, &s_safe, Path::new("run.do"), None, None, "v3")
        .expect("stage safe");
    let safe_script = std::fs::read_to_string(s_safe.join("run.do")).unwrap();
    assert!(
        !safe_script.contains("secret.dta"),
        "case-insensitive resolver must never escape stage_dir via ..:\n{safe_script}"
    );
    assert!(
        safe_script.contains("use \"Data/out.dta\", clear"),
        "case-insensitive resolver must not redirect runtime-written basename out.dta:\n{safe_script}"
    );
}

#[test]
fn v3_dual_baseline_qualify_guards_partition_validation_and_holdout_subcohorts() {
    let tmp = tempfile::tempdir().unwrap();
    let tier_b = tmp.path().join("tier-b");
    let cache_dir = tmp.path().join("ref-cache");
    std::fs::create_dir_all(&tier_b).unwrap();

    let dois_v1: Vec<String> = (0..40)
        .map(|i| format!("10.7910/dvn/m2_v1_{i:03}"))
        .collect();
    let mut dois_v2 = dois_v1.clone();
    for i in 0..40 {
        dois_v2.push(format!("10.7910/dvn/m2_v2_{i:03}"));
    }
    let mut dois_v3 = dois_v2.clone();
    for i in 0..40 {
        dois_v3.push(format!("10.60572/m2_v3_{i:03}"));
    }

    let p_v1 = LockedPartition::build(&dois_v1, TEST_SPLIT_SALT);
    let p_v2 = LockedPartition::build_with_cohort(&dois_v2, TEST_SPLIT_SALT, "v2", Some(&p_v1))
        .expect("v2");
    let p_v3 =
        LockedPartition::build_v3_with_baselines(&dois_v3, TEST_SPLIT_SALT, &p_v1, &p_v2, false)
            .expect("v3");

    let v1_path = tmp.path().join("v1_partition.json");
    let v2_path = tmp.path().join("v2_partition.json");
    std::fs::write(&v1_path, serde_json::to_string_pretty(&p_v1).unwrap()).unwrap();
    std::fs::write(&v2_path, serde_json::to_string_pretty(&p_v2).unwrap()).unwrap();

    // 1. Fail-closed baseline argument guards in `qualify_tier_b_with_options`.
    let base_opts = CraterRunOptions {
        cache_dir: &cache_dir,
        ssc_plus_dir: None,
        stata_native_plus_dir: None,
        jobs: 1,
        threads: 1,
        timeout_secs: 30,
        salt: TEST_SPLIT_SALT,
        cohort_version: "v3",
        v1_partition_path: Some(&v1_path),
        v2_partition_path: None,
        allow_baseline_drops: false,
    };
    assert!(
        qualify_tier_b_with_options(&tier_b, &base_opts).is_err(),
        "v3 without v2_partition_path must fail closed"
    );
    // Nit 2: `--allow-baseline-drops` must fail closed for `v1` and `v2`.
    let drops_on_v2 = CraterRunOptions {
        cohort_version: "v2",
        v1_partition_path: Some(&v1_path),
        v2_partition_path: None,
        allow_baseline_drops: true,
        ..base_opts.clone()
    };
    let err_v2_drops = qualify_tier_b_with_options(&tier_b, &drops_on_v2).unwrap_err();
    assert!(
        err_v2_drops.contains("--allow-baseline-drops"),
        "expected explicit error for allow_baseline_drops on v2, got: {err_v2_drops}"
    );
    let drops_on_v1 = CraterRunOptions {
        cohort_version: "v1",
        v1_partition_path: None,
        v2_partition_path: None,
        allow_baseline_drops: true,
        ..base_opts.clone()
    };
    assert!(
        qualify_tier_b_with_options(&tier_b, &drops_on_v1).is_err(),
        "allow_baseline_drops on v1 must fail closed"
    );
    // `BASELINE LOSS` on an empty v3 tier-b writes firewall-redacted diagnostics without
    // writing `partition.json` or `qualification.json`, and never leaks Hold-Out DOIs.
    let loss_opts = CraterRunOptions {
        v2_partition_path: Some(&v2_path),
        allow_baseline_drops: false,
        ..base_opts.clone()
    };
    let loss_err = qualify_tier_b_with_options(&tier_b, &loss_opts).unwrap_err();
    assert!(
        loss_err.starts_with("BASELINE LOSS:"),
        "expected BASELINE LOSS error, got: {loss_err}"
    );
    assert!(
        loss_err.contains("qualification-failed-baseline.json"),
        "expected diagnostic artifact path in BASELINE LOSS error: {loss_err}"
    );
    assert!(!tier_b.join("partition.json").exists());
    assert!(!tier_b.join("qualification.json").exists());
    let diag_raw =
        std::fs::read_to_string(tier_b.join("qualification-failed-baseline.json")).unwrap();
    for ho in &p_v2.holdout_dois {
        assert!(!diag_raw.contains(ho), "Hold-Out DOI leaked in diagnostics");
        assert!(!loss_err.contains(ho), "Hold-Out DOI leaked in error");
    }
    let _ = std::fs::remove_file(tier_b.join("qualification-failed-baseline.json"));
    let same_file_opts = CraterRunOptions {
        v2_partition_path: Some(&v1_path),
        ..base_opts.clone()
    };
    assert!(
        qualify_tier_b_with_options(&tier_b, &same_file_opts).is_err(),
        "v3 with identical v1 and v2 baseline paths must fail closed"
    );
    let swapped_opts = CraterRunOptions {
        v1_partition_path: Some(&v2_path),
        v2_partition_path: Some(&v1_path),
        ..base_opts.clone()
    };
    assert!(
        qualify_tier_b_with_options(&tier_b, &swapped_opts).is_err(),
        "v3 with swapped v1/v2 cohorts must fail closed"
    );
    let v4_opts = CraterRunOptions {
        cohort_version: "v4",
        v2_partition_path: Some(&v2_path),
        ..base_opts.clone()
    };
    assert!(
        qualify_tier_b_with_options(&tier_b, &v4_opts).is_err(),
        "v4 must fail closed"
    );

    // 2. `load_and_validate_partition_for_run` accepts valid `v3` partition + qualification report.
    let qual = QualificationReport {
        schema_version: 1,
        total_sampled: dois_v3.len(),
        qualified_count: dois_v3.len(),
        taxonomy_counts: BTreeMap::from([("pass".into(), dois_v3.len())]),
        licenses: BTreeMap::from([("CC0".into(), dois_v3.len())]),
        partition: p_v3.clone(),
        records: dois_v3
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
                ref_cache_key: Some(format!("k_{}", doi_slug(d))),
                mechanical_transforms: Vec::new(),
                missing_command_hint: None,
            })
            .collect(),
    };
    std::fs::write(
        tier_b.join("partition.json"),
        serde_json::to_string_pretty(&p_v3).unwrap(),
    )
    .unwrap();
    load_and_validate_partition_for_run(&tier_b, &qual, TEST_SPLIT_SALT)
        .expect("valid v3 partition must pass load_and_validate_partition_for_run");

    // 3. `HoldOutFirewall::summarize_blind_holdout` tracks v1, v2_fresh, and v3_fresh cleanly.
    let raw = vec![
        HoldOutRawOutcome {
            pass: true,
            rustata_ms: 10,
            stata_ms: 40,
            rustata_paper: None,
            stata_paper: None,
            license: LicenseKind::Cc0,
            is_v2_fresh: Some(false),
            cohort_bucket: Some("v1".into()),
        },
        HoldOutRawOutcome {
            pass: false,
            rustata_ms: 20,
            stata_ms: 40,
            rustata_paper: None,
            stata_paper: None,
            license: LicenseKind::Cc0,
            is_v2_fresh: Some(true),
            cohort_bucket: Some("v2_fresh".into()),
        },
        HoldOutRawOutcome {
            pass: true,
            rustata_ms: 15,
            stata_ms: 60,
            rustata_paper: None,
            stata_paper: None,
            license: LicenseKind::CcBy,
            is_v2_fresh: Some(false),
            cohort_bucket: Some("v3_fresh".into()),
        },
    ];
    let cp = HoldOutFirewall::summarize_blind_holdout("v3-cp1", &raw);
    assert_eq!(cp.passed, 2);
    assert_eq!(cp.n_holdout, 3);
    assert_eq!(cp.v1_passed, Some(1));
    assert_eq!(cp.v1_n_holdout, Some(1));
    assert_eq!(cp.v2_fresh_passed, Some(0));
    assert_eq!(cp.v2_fresh_n_holdout, Some(1));
    assert_eq!(cp.v3_fresh_passed, Some(1));
    assert_eq!(cp.v3_fresh_n_holdout, Some(1));

    let rep = CraterReport {
        schema_version: 1,
        threads: 1,
        tier_a: None,
        qualification: None,
        dev: None,
        blind_holdout: Some(cp),
    };
    let md = render_crater_markdown(&rep.redacted());
    assert!(
        md.contains("v1 **1/1**, v2-fresh **0/1**, v3-fresh **1/1**"),
        "expected v1/v2-fresh/v3-fresh sub-cohort line in markdown:\n{md}"
    );
}

#[test]
fn ssc_authorship_fails_closed_on_transient_503_and_expanded_wording() {
    // if the first `.pkg` request returns 503 (transient error) and a
    // second request would return 200 OK with a StataCorp author, `stage_ssc_packages` MUST fail
    // closed into `summary.failed` and NEVER fall through to `stage_live_ssc_package`.
    let pkg_hits = Arc::new(AtomicUsize::new(0));
    let hits_c = Arc::clone(&pkg_hits);
    let srv = MiniMockServer::start(move |target| match target {
        "/f/flakysc.pkg" => {
            let n = hits_c.fetch_add(1, Ordering::SeqCst);
            if n == 0 {
                ("503 Service Unavailable", b"busy".to_vec())
            } else {
                (
                    "200 OK",
                    b"v 3\nd 'FLAKYSC': StataCorp pkg\nd Author: David Drukker, StataCorp LP\nf flakysc.ado\ne\n"
                        .to_vec(),
                )
            }
        }
        "/f/flakysc.ado" => panic!("StataCorp member must NEVER be fetched after transient 503"),
        _ => ("404 Not Found", Vec::new()),
    });

    let tmp = tempfile::tempdir().unwrap();
    let plus = tmp.path().join("ssc-plus");
    let cfg = StageSscConfig {
        top_n: 5,
        explicit_packages: vec!["flakysc".into()],
        census_report: None,
        qualification_report: None,
        allow_mata_source_fallback: true,
        allow_extra_sources: false,
        replace: false,
        base_url_override: Some(srv.base_url()),
    };
    let s = stage_ssc_packages(&plus, &cfg).expect("stage_ssc_packages returns summary");
    assert!(
        s.installed.is_empty(),
        "503 must not fall through to install"
    );
    assert_eq!(
        s.failed.len(),
        1,
        "transient 503 must be recorded in failed"
    );
    assert_eq!(s.failed[0].0, "flakysc");
    assert_eq!(s.failed[0].1, 677);
    assert!(!plus.join("f/flakysc.ado").exists());
    assert!(
        !srv.requests
            .lock()
            .unwrap()
            .iter()
            .any(|p| p == "/f/flakysc.ado")
    );

    // 404-then-200 race regression: if pre-flight gets HTTP 404 (`r(601)`), `stage_live_ssc_package`
    // MUST be skipped so a flaky mirror returning 200 on request #2 can never bypass authorship.
    let race_hits = Arc::new(AtomicUsize::new(0));
    let race_c = Arc::clone(&race_hits);
    let srv_404 = MiniMockServer::start(move |target| match target {
        "/r/racesc.pkg" => {
            let n = race_c.fetch_add(1, Ordering::SeqCst);
            if n == 0 {
                ("404 Not Found", Vec::new())
            } else {
                (
                    "200 OK",
                    b"v 3\nd 'RACESC': StataCorp pkg\nd Author: StataCorp LLC\nf racesc.ado\ne\n"
                        .to_vec(),
                )
            }
        }
        "/r/racesc.ado" => panic!("stage_live_ssc_package must not run after 404 pre-flight"),
        _ => ("404 Not Found", Vec::new()),
    });
    let cfg_404 = StageSscConfig {
        top_n: 5,
        explicit_packages: vec!["racesc".into()],
        census_report: None,
        qualification_report: None,
        allow_mata_source_fallback: true,
        allow_extra_sources: false,
        replace: false,
        base_url_override: Some(srv_404.base_url()),
    };
    let s404 = stage_ssc_packages(&plus, &cfg_404).expect("stage_ssc_packages 404 summary");
    assert!(s404.installed.is_empty());
    assert_eq!(s404.not_found, vec!["racesc".to_string()]);
    assert_eq!(
        race_hits.load(Ordering::SeqCst),
        1,
        "404 pre-flight must skip second SSC fetch"
    );

    // Wording regressions:
    // - Explicit `Author:` / continuation lines NEVER get exempted by "thanks to" / comparative prose.
    // - Standalone `Thanks to ...` lines (after an external author or outside an author block) and
    //   manual citations remain allowed.
    for (label, lines) in [
        ("college station", vec!["StataCorp, College Station, TX"]),
        ("slash affiliation", vec!["Jane Doe / StataCorp"]),
        ("written by of", vec!["Written by X of StataCorp"]),
        (
            "author header with thanks",
            vec!["Author: David M. Drukker, StataCorp, with thanks to Jane Doe"],
        ),
        (
            "author block continuation with thanks",
            vec![
                "Author:",
                "David M. Drukker, StataCorp, with thanks to Jane Doe",
            ],
        ),
    ] {
        let owned: Vec<String> = lines.into_iter().map(str::to_string).collect();
        assert!(
            has_statacorp_author_description(&owned),
            "missed StataCorp author variant `{label}`"
        );
    }
    for (label, lines) in [
        (
            "thanks acknowledgement",
            vec!["Thanks to X of StataCorp for helpful comments"],
        ),
        (
            "thanks after external author",
            vec![
                "Author: Jane Doe, MIT",
                "Thanks to X of StataCorp for helpful comments",
            ],
        ),
        (
            "reference manual citation",
            vec!["StataCorp. 2023. Stata 18 Base Reference Manual."],
        ),
    ] {
        let owned: Vec<String> = lines.into_iter().map(str::to_string).collect();
        assert!(
            !has_statacorp_author_description(&owned),
            "false positive on harmless `{label}`"
        );
    }
}

#[test]
fn v3_round1_review_regressions_zip_isolation_rooted_markers_and_scope_tracking() {
    let tmp = tempfile::tempdir().unwrap();

    // P1-1a: v2-carryover layout with two sibling zips sharing README.txt + already unpacked files.
    // Zero duplication, zero displaced files, unique-basename rebinding still resolves cleanly.
    let run_p1 = b"use \"C:\\Users\\me\\proj\\raw\\panel.dta\", clear\nmerge 1:1 id using \"C:\\Users\\me\\proj\\raw\\other.dta\"\n";
    let zip_a = make_zip_bytes(&[
        ("README.txt", b"readme of a"),
        ("panel.dta", b"PANEL"),
        ("run.do", run_p1),
    ]);
    let zip_b = make_zip_bytes(&[
        ("README.txt", b"readme of b (longer)"),
        ("other.dta", b"OTHER"),
    ]);
    let dep1 = tmp.path().join("dep_p1");
    std::fs::create_dir_all(&dep1).unwrap();
    std::fs::write(dep1.join("a.zip"), &zip_a).unwrap();
    std::fs::write(dep1.join("b.zip"), &zip_b).unwrap();
    std::fs::write(dep1.join("README.txt"), b"readme of b (longer)").unwrap();
    std::fs::write(dep1.join("panel.dta"), b"PANEL").unwrap();
    std::fs::write(dep1.join("other.dta"), b"OTHER").unwrap();
    std::fs::write(dep1.join("run.do"), run_p1).unwrap();
    let s1 = tmp.path().join("stage_p1");
    prepare_staged_deposit_for_cohort(&dep1, &s1, Path::new("run.do"), None, None, "v3").unwrap();
    assert!(!s1.join("__zip_a").exists(), "a.zip must not duplicate");
    assert!(!s1.join("__zip_b").exists(), "b.zip must not duplicate");
    let s1_script = std::fs::read_to_string(s1.join("run.do")).unwrap();
    assert!(
        s1_script.contains(&format!("use \"{}/panel.dta\", clear", s1.display())),
        "panel.dta must still rebind uniquely:\n{s1_script}"
    );
    assert!(
        s1_script.contains(&format!("using \"{}/other.dta\"", s1.display())),
        "other.dta must still rebind uniquely:\n{s1_script}"
    );

    // P1-1b: M1-ingest layout where `b.zip` is already isolated in `__zip_b/` -> NO `__zip_b_2/`.
    let dep2 = tmp.path().join("dep_p2");
    std::fs::create_dir_all(dep2.join("__zip_b")).unwrap();
    std::fs::write(dep2.join("a.zip"), &zip_a).unwrap();
    std::fs::write(dep2.join("b.zip"), &zip_b).unwrap();
    std::fs::write(dep2.join("README.txt"), b"readme of a").unwrap();
    std::fs::write(dep2.join("panel.dta"), b"PANEL").unwrap();
    std::fs::write(dep2.join("__zip_b/README.txt"), b"readme of b (longer)").unwrap();
    std::fs::write(dep2.join("__zip_b/other.dta"), b"OTHER").unwrap();
    std::fs::write(dep2.join("run.do"), run_p1).unwrap();
    let s2 = tmp.path().join("stage_p2");
    prepare_staged_deposit_for_cohort(&dep2, &s2, Path::new("run.do"), None, None, "v3").unwrap();
    assert!(
        !s2.join("__zip_b_2").exists(),
        "already-isolated b.zip must never double-isolate into __zip_b_2"
    );
    let s2_script = std::fs::read_to_string(s2.join("run.do")).unwrap();
    assert!(
        s2_script.contains(&format!("using \"{}/__zip_b/other.dta\"", s2.display())),
        "other.dta in __zip_b must remain unique:\n{s2_script}"
    );

    // P1-1c: nested data zips sharing `.DS_Store` keep `wave_1.dta` & `wave_2.dta` in place under `data/`.
    let d1 = make_zip_bytes(&[(".DS_Store", b"1111"), ("wave_1.dta", b"W1")]);
    let d2 = make_zip_bytes(&[(".DS_Store", b"22222"), ("wave_2.dta", b"W2")]);
    let dep3 = tmp.path().join("dep_p3");
    std::fs::create_dir_all(dep3.join("data")).unwrap();
    std::fs::write(dep3.join("data/d1.zip"), &d1).unwrap();
    std::fs::write(dep3.join("data/d2.zip"), &d2).unwrap();
    std::fs::write(
        dep3.join("run.do"),
        "forvalues i = 1/2 {\n  use \"data/wave_`i'.dta\", clear\n}\n",
    )
    .unwrap();
    let s3 = tmp.path().join("stage_p3");
    prepare_staged_deposit_for_cohort(&dep3, &s3, Path::new("run.do"), None, None, "v3").unwrap();
    assert!(s3.join("data/wave_1.dta").is_file());
    assert!(
        s3.join("data/wave_2.dta").is_file(),
        "wave_2.dta must stay in data/ despite .DS_Store collision"
    );
    assert!(!s3.join("data/__zip_d2").exists());

    // P1-1d: byte-identical duplicate copies across directories stay resolvable under V3.
    let dep_dup = tmp.path().join("dep_dup");
    std::fs::create_dir_all(dep_dup.join("raw")).unwrap();
    std::fs::create_dir_all(dep_dup.join("backup")).unwrap();
    std::fs::write(dep_dup.join("raw/same.dta"), b"IDENTICAL_BYTES").unwrap();
    std::fs::write(dep_dup.join("backup/same.dta"), b"IDENTICAL_BYTES").unwrap();
    std::fs::write(
        dep_dup.join("run.do"),
        "use \"C:\\Users\\me\\proj\\same.dta\", clear\n",
    )
    .unwrap();
    let s_dup = tmp.path().join("stage_dup");
    prepare_staged_deposit_for_cohort(&dep_dup, &s_dup, Path::new("run.do"), None, None, "v3")
        .unwrap();
    let dup_script = std::fs::read_to_string(s_dup.join("run.do")).unwrap();
    assert!(
        dup_script.contains("same.dta") && dup_script.contains(&s_dup.display().to_string()),
        "byte-identical copies should resolve cleanly under V3:\n{dup_script}"
    );

    // Relative project dirs (`data/downloads`), URLs, and prose (`my driveway w/o parking`)
    // MUST remain untouched under V3, while rooted `/dfs/alice/Documents/Paper` still binds.
    let dep4 = tmp.path().join("dep_p4");
    std::fs::create_dir_all(dep4.join("tables")).unwrap();
    let script4 = concat!(
        "capture mkdir \"data\"\n",
        "capture mkdir \"data/downloads\"\n",
        "save \"data/downloads/p.dta\", replace\n",
        "use \"data/downloads/p.dta\", clear\n",
        "global dl \"./data/downloads/raw\"\n",
        "global src \"https://www.census.gov/documents/data\"\n",
        "local note \"Source: BLS, https://www.bls.gov/downloads/cpi\"\n",
        "local lab \"My Drive and/or walk\"\n",
        "local lab2 \"Commuters in my driveway w/o parking\"\n",
        "global rooted \"/dfs/alice/Documents/Paper\"\n",
    );
    std::fs::write(dep4.join("run.do"), script4).unwrap();
    let s4 = tmp.path().join("stage_p4");
    prepare_staged_deposit_for_cohort(&dep4, &s4, Path::new("run.do"), None, None, "v3").unwrap();
    let out4 = std::fs::read_to_string(s4.join("run.do")).unwrap();
    assert!(out4.contains("save \"data/downloads/p.dta\", replace"));
    assert!(out4.contains("global dl \"./data/downloads/raw\""));
    assert!(out4.contains("global src \"https://www.census.gov/documents/data\""));
    assert!(out4.contains("local note \"Source: BLS, https://www.bls.gov/downloads/cpi\""));
    assert!(out4.contains("local lab \"My Drive and/or walk\""));
    assert!(out4.contains("local lab2 \"Commuters in my driveway w/o parking\""));
    assert!(
        out4.contains(&format!("global rooted \"{}\"", s4.display())),
        "rooted /dfs/alice/Documents/Paper must still bind:\n{out4}"
    );

    // P2-2a (Probe P5): `$root` bound to `analysis/` must NEVER hijack `$root/Data/panel.dta` or
    // `$raw/panel.dta` to top-level `data/panel.dta`.
    let dep5 = tmp.path().join("dep_p5");
    std::fs::create_dir_all(dep5.join("analysis/Data")).unwrap();
    std::fs::create_dir_all(dep5.join("data")).unwrap();
    std::fs::write(dep5.join("analysis/Data/panel.dta"), b"RIGHT").unwrap();
    std::fs::write(dep5.join("data/panel.dta"), b"WRONG").unwrap();
    std::fs::write(
        dep5.join("run.do"),
        concat!(
            "global root \"/Users/me/Paper/analysis\"\n",
            "global raw \"$root/Data\"\n",
            "use \"$root/Data/panel.dta\", clear\n",
            "use \"$raw/panel.dta\", clear\n",
        ),
    )
    .unwrap();
    let s5 = tmp.path().join("stage_p5");
    prepare_staged_deposit_for_cohort(&dep5, &s5, Path::new("run.do"), None, None, "v3").unwrap();
    let out5 = std::fs::read_to_string(s5.join("run.do")).unwrap();
    assert!(
        out5.contains(&format!("global root \"{}/analysis\"", s5.display())),
        "root binds to analysis:\n{out5}"
    );
    assert!(
        out5.contains("global raw \"$root/Data\""),
        "valid $root/Data must not be lowercased to top-level data:\n{out5}"
    );
    assert!(
        out5.contains("use \"$root/Data/panel.dta\", clear")
            && out5.contains("use \"$raw/panel.dta\", clear"),
        "valid $root/Data/panel.dta and $raw/panel.dta must not hijack to data/panel.dta:\n{out5}"
    );

    // P2-2b (Probe P6): `cd analysis` followed by `adopath + "Ado"` and `use "Data/panel.dta"`.
    let dep6 = tmp.path().join("dep_p6");
    std::fs::create_dir_all(dep6.join("analysis/Data")).unwrap();
    std::fs::create_dir_all(dep6.join("analysis/Ado")).unwrap();
    std::fs::create_dir_all(dep6.join("data")).unwrap();
    std::fs::create_dir_all(dep6.join("ado")).unwrap();
    std::fs::write(dep6.join("analysis/Data/panel.dta"), b"RIGHT").unwrap();
    std::fs::write(dep6.join("data/panel.dta"), b"WRONG").unwrap();
    std::fs::write(dep6.join("analysis/Ado/foo.txt"), b"x").unwrap();
    std::fs::write(dep6.join("ado/foo.txt"), b"y").unwrap();
    std::fs::write(
        dep6.join("run.do"),
        "cd analysis\nadopath + \"Ado\"\nuse \"Data/panel.dta\", clear\n",
    )
    .unwrap();
    let s6 = tmp.path().join("stage_p6");
    prepare_staged_deposit_for_cohort(&dep6, &s6, Path::new("run.do"), None, None, "v3").unwrap();
    let out6 = std::fs::read_to_string(s6.join("run.do")).unwrap();
    assert!(
        out6.contains("adopath + \"Ado\"") && out6.contains("use \"Data/panel.dta\", clear"),
        "after `cd analysis`, valid analysis/Ado and analysis/Data/panel.dta must stay intact:\n{out6}"
    );

    // P2-2c (Probe P8): runtime `local path \`c(pwd)'` must NEVER hijack to top-level `data/panel.dta`.
    let dep8 = tmp.path().join("dep_p8");
    std::fs::create_dir_all(dep8.join("code/Data")).unwrap();
    std::fs::create_dir_all(dep8.join("data")).unwrap();
    std::fs::write(dep8.join("code/Data/panel.dta"), b"RIGHT").unwrap();
    std::fs::write(dep8.join("data/panel.dta"), b"WRONG").unwrap();
    std::fs::write(
        dep8.join("code/run.do"),
        "local path `c(pwd)'\nuse \"`path'/Data/panel.dta\", clear\n",
    )
    .unwrap();
    std::fs::write(dep8.join("master.do"), "do code/run.do\n").unwrap();
    let s8 = tmp.path().join("stage_p8");
    prepare_staged_deposit_for_cohort(&dep8, &s8, Path::new("master.do"), None, None, "v3")
        .unwrap();
    let out8 = std::fs::read_to_string(s8.join("code/run.do")).unwrap();
    assert!(
        out8.contains("use \"`path'/Data/panel.dta\", clear"),
        "dynamic c(pwd) macro must never hijack to top-level data/panel.dta:\n{out8}"
    );
}

#[test]
fn v3_round2_review_regressions_subfolder_entry_zip_priority_and_sound_scope() {
    let tmp = tempfile::tempdir().unwrap();

    // R2 P1a: entry script in `code/run.do` reading root-relative `data/panel.dta` MUST rebind
    // (driver starts CWD at `entry_abs.parent()`, i.e. `code/`, NOT `project_root`).
    let dep_sub1 = tmp.path().join("dep_sub1");
    std::fs::create_dir_all(dep_sub1.join("code")).unwrap();
    std::fs::create_dir_all(dep_sub1.join("data")).unwrap();
    std::fs::write(dep_sub1.join("data/panel.dta"), b"PANEL").unwrap();
    std::fs::write(
        dep_sub1.join("code/run.do"),
        "use \"data/panel.dta\", clear\n",
    )
    .unwrap();
    let s_sub1 = tmp.path().join("stage_sub1");
    prepare_staged_deposit_for_cohort(
        &dep_sub1,
        &s_sub1,
        Path::new("code/run.do"),
        None,
        None,
        "v3",
    )
    .unwrap();
    let out_sub1 = std::fs::read_to_string(s_sub1.join("code/run.do")).unwrap();
    assert!(
        out_sub1.contains(&format!(
            "use \"{}/data/panel.dta\", clear",
            s_sub1.display()
        )),
        "code/run.do reading root-relative data/panel.dta must rebind under v3:\n{out_sub1}"
    );

    // R2 P1b: `code/master.do` -> `code/sub.do` reading `data/panel.dta` MUST also rebind.
    let dep_sub2 = tmp.path().join("dep_sub2");
    std::fs::create_dir_all(dep_sub2.join("code")).unwrap();
    std::fs::create_dir_all(dep_sub2.join("data")).unwrap();
    std::fs::write(dep_sub2.join("data/panel.dta"), b"PANEL").unwrap();
    std::fs::write(dep_sub2.join("code/master.do"), "do \"code/sub.do\"\n").unwrap();
    std::fs::write(
        dep_sub2.join("code/sub.do"),
        "use \"data/panel.dta\", clear\n",
    )
    .unwrap();
    let s_sub2 = tmp.path().join("stage_sub2");
    prepare_staged_deposit_for_cohort(
        &dep_sub2,
        &s_sub2,
        Path::new("code/master.do"),
        None,
        None,
        "v3",
    )
    .unwrap();
    let out_sub2 = std::fs::read_to_string(s_sub2.join("code/sub.do")).unwrap();
    assert!(
        out_sub2.contains(&format!(
            "use \"{}/data/panel.dta\", clear",
            s_sub2.display()
        )),
        "code/sub.do reading root-relative data/panel.dta must rebind under v3:\n{out_sub2}"
    );

    // R2 P2-1a: older `panel.dta` inside `a.zip` isolated into `__zip_a/panel.dta` must NOT break
    // primary `panel.dta` uniqueness, and Nit 1: `license.dta` / `readme.do` are NOT ignored.
    let zip_old = make_zip_bytes(&[
        ("panel.dta", b"OLD_PANEL"),
        ("license.dta", b"ZIP_LIC"),
        ("readme.do", b"display \"zip\"\n"),
    ]);
    let dep_zip1 = tmp.path().join("dep_zip1");
    std::fs::create_dir_all(&dep_zip1).unwrap();
    std::fs::write(dep_zip1.join("a.zip"), &zip_old).unwrap();
    std::fs::write(dep_zip1.join("panel.dta"), b"NEW_PANEL").unwrap();
    std::fs::write(dep_zip1.join("license.dta"), b"ROOT_LIC").unwrap();
    std::fs::write(dep_zip1.join("readme.do"), b"display \"root\"\n").unwrap();
    std::fs::write(
        dep_zip1.join("run.do"),
        "use \"C:\\Users\\me\\raw\\panel.dta\", clear\n",
    )
    .unwrap();
    let s_zip1 = tmp.path().join("stage_zip1");
    prepare_staged_deposit_for_cohort(&dep_zip1, &s_zip1, Path::new("run.do"), None, None, "v3")
        .unwrap();
    let out_zip1 = std::fs::read_to_string(s_zip1.join("run.do")).unwrap();
    assert!(
        out_zip1.contains(&format!("use \"{}/panel.dta\", clear", s_zip1.display())),
        "primary panel.dta must win uniqueness over __zip_a/panel.dta:\n{out_zip1}"
    );
    assert!(s_zip1.join("__zip_a/license.dta").is_file());
    assert!(s_zip1.join("__zip_a/readme.do").is_file());

    // R2 P2-1b: nested `paper/clean/` with an isolated twin in `__zip_b/paper/clean/` must NOT
    // break unique directory binding for `clean`.
    let zip_clean = make_zip_bytes(&[
        ("paper/clean/vars.do", b"display 2\n"),
        ("paper/clean/y.dta", b"Y"),
    ]);
    let dep_zip2 = tmp.path().join("dep_zip2");
    std::fs::create_dir_all(dep_zip2.join("paper/clean")).unwrap();
    std::fs::write(dep_zip2.join("b.zip"), &zip_clean).unwrap();
    std::fs::write(dep_zip2.join("paper/clean/vars.do"), b"display 1\n").unwrap();
    std::fs::write(dep_zip2.join("paper/clean/x.dta"), b"X").unwrap();
    std::fs::write(
        dep_zip2.join("run.do"),
        "cd \"C:\\Users\\me\\proj\\clean\"\n",
    )
    .unwrap();
    let s_zip2 = tmp.path().join("stage_zip2");
    prepare_staged_deposit_for_cohort(&dep_zip2, &s_zip2, Path::new("run.do"), None, None, "v3")
        .unwrap();
    let out_zip2 = std::fs::read_to_string(s_zip2.join("run.do")).unwrap();
    assert!(
        out_zip2.contains(&format!("cd \"{}/paper/clean\"", s_zip2.display())),
        "primary paper/clean must win unique subdir over __zip_b/paper/clean:\n{out_zip2}"
    );

    // Macro namespace + exact case, foreach variable invalidation, one-line `if`, and
    // `program define` isolation (unexecuted `cd work` inside program must not pollute outer CWD).
    let dep_scope = tmp.path().join("dep_scope");
    std::fs::create_dir_all(dep_scope.join("data")).unwrap();
    std::fs::create_dir_all(dep_scope.join("work/data")).unwrap();
    std::fs::create_dir_all(dep_scope.join("analysis/Data")).unwrap();
    std::fs::write(dep_scope.join("data/panel.dta"), b"ROOT_DATA").unwrap();
    std::fs::write(dep_scope.join("work/data/panel.dta"), b"WORK_DATA").unwrap();
    std::fs::write(dep_scope.join("analysis/Data/panel.dta"), b"ANALYSIS_DATA").unwrap();
    std::fs::write(
        dep_scope.join("run.do"),
        concat!(
            "program define gowork\n",
            "  cd work\n",
            "end\n",
            "use \"Data/panel.dta\", clear\n",
            "global Root \"/Users/me/Paper/analysis\"\n",
            "local root \"/Users/me/Paper\"\n",
            "use \"$Root/Data/panel.dta\", clear\n",
            "foreach root in analysis {\n",
            "  use \"`root'/Data/panel.dta\", clear\n",
            "}\n",
            "global gdir \"/Users/me/Paper\"\n",
            "if 1 == 1 global gdir \"/Users/me/Paper/analysis\"\n",
            "use \"$gdir/Data/panel.dta\", clear\n",
        ),
    )
    .unwrap();
    let s_scope = tmp.path().join("stage_scope");
    prepare_staged_deposit_for_cohort(&dep_scope, &s_scope, Path::new("run.do"), None, None, "v3")
        .unwrap();
    let out_scope = std::fs::read_to_string(s_scope.join("run.do")).unwrap();
    assert!(
        out_scope.contains(&format!(
            "use \"{}/data/panel.dta\", clear",
            s_scope.display()
        )),
        "cd inside program define must not redirect Data/panel.dta to work/data/panel.dta:\n{out_scope}"
    );
    assert!(
        !out_scope.contains("work/data/panel.dta"),
        "program define body must not pollute outer CWD into work/:\n{out_scope}"
    );
    assert!(
        out_scope.contains("use \"$Root/Data/panel.dta\", clear"),
        "exact-case global $Root (analysis/) must not collide with local `root':\n{out_scope}"
    );
    assert!(
        out_scope.contains("use \"`root'/Data/panel.dta\", clear"),
        "foreach loop variable `root' must invalidate prior local binding:\n{out_scope}"
    );
    assert!(
        out_scope.contains("use \"$gdir/Data/panel.dta\", clear"),
        "one-line conditional `if ... global gdir` must invalidate prior global binding:\n{out_scope}"
    );
}

#[test]
fn v3_m3_zip_isolation_sites_pr_de_scope_and_delim_semi_regressions() {
    let tmp = tempfile::tempdir().unwrap();

    // 1. Flattened deposit with isolated `__zip_a/` subdir still binds
    //    `cd "data"` to `project_root` (ignoring `__zip_a` in `has_any_subdir_in_project_root`).
    let z_flat = make_zip_bytes(&[("panel.dta", b"OLD_PANEL")]);
    let dep_flat = tmp.path().join("dep_flat");
    std::fs::create_dir_all(&dep_flat).unwrap();
    std::fs::write(dep_flat.join("a.zip"), &z_flat).unwrap();
    std::fs::write(dep_flat.join("panel.dta"), b"NEW_PANEL").unwrap();
    std::fs::write(
        dep_flat.join("run.do"),
        "cd \"data\"\nuse \"panel.dta\", clear\n",
    )
    .unwrap();
    let s_flat = tmp.path().join("stage_flat");
    prepare_staged_deposit_for_cohort(&dep_flat, &s_flat, Path::new("run.do"), None, None, "v3")
        .unwrap();
    assert!(s_flat.join("__zip_a/panel.dta").is_file());
    let out_flat = std::fs::read_to_string(s_flat.join("run.do")).unwrap();
    assert!(
        out_flat.contains(&format!("cd \"{}\"", s_flat.display())),
        "flattened deposit with __zip_a must still bind `cd \"data\"` to stage root:\n{out_flat}"
    );

    // 2. Lone-`.dta` auto-preload still fires when a zip isolates an
    //    older twin `__zip_a/panel.dta` alongside the single primary `panel.dta`.
    let dep_lone = tmp.path().join("dep_lone");
    std::fs::create_dir_all(&dep_lone).unwrap();
    std::fs::write(dep_lone.join("a.zip"), &z_flat).unwrap();
    std::fs::write(dep_lone.join("panel.dta"), b"NEW_PANEL").unwrap();
    std::fs::write(dep_lone.join("run.do"), "summarize\n").unwrap();
    let s_lone = tmp.path().join("stage_lone");
    let t_lone = prepare_staged_deposit_for_cohort(
        &dep_lone,
        &s_lone,
        Path::new("run.do"),
        None,
        None,
        "v3",
    )
    .unwrap();
    assert!(
        t_lone.iter().any(|t| matches!(
            t,
            MechanicalTransform::AutoPreloadLoneDta { dta, .. } if dta == "panel.dta"
        )),
        "lone primary panel.dta must auto-preload despite __zip_a/panel.dta twin: {t_lone:?}"
    );

    // 3. P2-2 + Nits:
    //    - `pr de gowork`, `pr helper`, and `pr d` (program literally named `d`) isolate their
    //      bodies from outer scope;
    //    - transitive program-calling-program (`outer` -> `inner` -> `cd work` / `global gdir`)
    //      invalidates outer scope when `outer` is invoked;
    //    - `#delimit ;` trailing `cd work;` on the same line invalidates outer CWD;
    //    - single-line `if(1) cd work` sets `deposit_has_cd`.
    let dep_pr = tmp.path().join("dep_pr");
    std::fs::create_dir_all(dep_pr.join("code")).unwrap();
    std::fs::create_dir_all(dep_pr.join("data")).unwrap();
    std::fs::create_dir_all(dep_pr.join("work/Data")).unwrap();
    std::fs::create_dir_all(dep_pr.join("analysis/Data")).unwrap();
    std::fs::write(dep_pr.join("data/panel.dta"), b"ROOT").unwrap();
    std::fs::write(dep_pr.join("work/Data/panel.dta"), b"WORK").unwrap();
    std::fs::write(dep_pr.join("analysis/Data/panel.dta"), b"ANALYSIS").unwrap();
    std::fs::write(
        dep_pr.join("code/run.do"),
        concat!(
            "pr de gowork\n",
            "  cd ../work\n",
            "end\n",
            "pr d\n",
            "  cd ../work\n",
            "end\n",
            "pr outer\n",
            "  inner\n",
            "end\n",
            "pr de inner\n",
            "  global gdir \"/Users/me/Paper/analysis\"\n",
            "  cd ../work\n",
            "end\n",
            // Unexecuted `pr de gowork` & `pr d` must NOT pollute outer CWD; `data/panel.dta` rebinds.
            "use \"data/panel.dta\", clear\n",
            "global gdir \"/Users/me/Paper\"\n",
            // Calling `outer` transitively calls `inner` -> invalidates `$gdir` and `known_cwd`.
            "outer\n",
            "use \"$gdir/Data/panel.dta\", clear\n",
        ),
    )
    .unwrap();
    let s_pr = tmp.path().join("stage_pr");
    prepare_staged_deposit_for_cohort(&dep_pr, &s_pr, Path::new("code/run.do"), None, None, "v3")
        .unwrap();
    let out_pr = std::fs::read_to_string(s_pr.join("code/run.do")).unwrap();
    assert!(
        out_pr.contains(&format!("use \"{}/data/panel.dta\", clear", s_pr.display())),
        "unexecuted `pr de` / `pr d` must not block root-relative rebind:\n{out_pr}"
    );
    assert!(
        out_pr.contains("use \"$gdir/Data/panel.dta\", clear"),
        "transitive program call `outer` -> `inner` must invalidate `$gdir`:\n{out_pr}"
    );

    // 4. `#delimit ;` trailing `cd work;` on same line invalidates outer `known_cwd` so the
    //    subsequent `use "Data/panel.dta"` does NOT hijack to top-level `data/panel.dta`.
    let dep_semi = tmp.path().join("dep_semi");
    std::fs::create_dir_all(dep_semi.join("data")).unwrap();
    std::fs::create_dir_all(dep_semi.join("work/Data")).unwrap();
    std::fs::write(dep_semi.join("data/panel.dta"), b"ROOT").unwrap();
    std::fs::write(dep_semi.join("work/Data/panel.dta"), b"WORK").unwrap();
    std::fs::write(
        dep_semi.join("run.do"),
        "#delimit ;\nlocal x 1; cd work;\nuse \"Data/panel.dta\", clear;\n",
    )
    .unwrap();
    let s_semi = tmp.path().join("stage_semi");
    prepare_staged_deposit_for_cohort(&dep_semi, &s_semi, Path::new("run.do"), None, None, "v3")
        .unwrap();
    let out_semi = std::fs::read_to_string(s_semi.join("run.do")).unwrap();
    assert!(
        out_semi.contains("use \"Data/panel.dta\", clear;"),
        "trailing `#delimit ;` `cd work;` must invalidate CWD:\n{out_semi}"
    );
}

#[test]
fn v3_m3_gui_noop_and_verified_non_ssc_install_short_circuit_with_strict_guards() {
    let tmp = tempfile::tempdir().unwrap();
    let plus = tmp.path().join("ssc-plus");
    std::fs::create_dir_all(&plus).unwrap();
    // Minimal valid `stata.trk` + dummy member files declaring staged packages for tests.
    for (sub, fname) in [
        ("c", "scheme-cleanplots.scheme"),
        ("p", "pvar.ado"),
        ("c", "coefplot.ado"),
        ("s", "spost13.ado"),
        ("c", "collin.ado"),
        ("i", "ietoolkit.ado"),
    ] {
        std::fs::create_dir_all(plus.join(sub)).unwrap();
        std::fs::write(plus.join(sub).join(fname), b"* dummy\n").unwrap();
    }
    std::fs::write(
        plus.join("stata.trk"),
        concat!(
            "S https://tdmize.github.io/data/cleanplots\n",
            "N cleanplots.pkg\n",
            "f c/scheme-cleanplots.scheme\n",
            "e\n",
            "S https://www.stata-journal.com/software/sj16-3\n",
            "N pvar.pkg\n",
            "f p/pvar.ado\n",
            "e\n",
            "S http://fmwww.bc.edu/repec/bocode/c\n",
            "N coefplot.pkg\n",
            "f c/coefplot.ado\n",
            "e\n",
            "S https://spost.su.domains\n",
            "N spost13.pkg\n",
            "f s/spost13.ado\n",
            "e\n",
            "S https://stats.oarc.ucla.edu/stat/stata/ado/analysis\n",
            "N collin.pkg\n",
            "f c/collin.ado\n",
            "e\n",
            "S http://fmwww.bc.edu/repec/bocode/i\n",
            "N ietoolkit.pkg\n",
            "f i/ietoolkit.ado\n",
            "e\n",
        ),
    )
    .unwrap();

    let dep = tmp.path().join("dep");
    std::fs::create_dir_all(&dep).unwrap();
    // Deposit-local `edit.ado` must prevent short-circuiting `edit`, and cross-file `program
    // define cls_custom` won't interfere while cross-file `program define br` protects `br`!
    std::fs::write(dep.join("edit.ado"), b"program define edit\nend\n").unwrap();
    std::fs::write(
        dep.join("helpers.do"),
        "program define br\n  display \"custom br\"\nend\n",
    )
    .unwrap();

    let script = concat!(
        // GUI no-ops that MUST short-circuit under V3:
        "cls\n",
        "quietly browse x y if z == 1\n",
        "window manage close graph\n",
        // GUI lines that MUST NOT short-circuit:
        "capture cls\n",
        "cls extra_arg\n",
        "br x\n",                           // shadowed by cross-file `program define br`
        "edit x\n",                         // shadowed by deposit-local `edit.ado`
        "window fopen fn \"open\" \"*\"\n", // interactive dialog, not `window manage`
        "if 1 cls\n",
        "cls /* start\nstill comment */\n",
        // `#delimit ;` single-line GUI no-op preserving trailing statement:
        "#delimit ;\n",
        "cls; display \"after_cls\";\n",
        "#delimit cr\n",
        // Verified V3 non-SSC / SJ / academic / GitHub installs + `///` + `net from` + `adoupdate`:
        "net install cleanplots, from(\"https://tdmize.github.io/data/cleanplots\") replace\n",
        "net install st0455, from(\"https://www.stata-journal.com/software/sj16-3\") replace\n",
        "net install gr0059, from(\"https://www.stata-journal.com/software/sj14-4\")\n",
        "net install spost13_ado, from(\"https://jslsoc.sitehost.iu.edu/stata\")\n",
        "net install collin, from(\"https://stats.idre.ucla.edu/stat/stata/ado/analysis\")\n",
        "net install ietoolkit, from(\"https://raw.githubusercontent.com/worldbank/ietoolkit/master/src\")\n",
        "net install cleanplots, ///\n    from(\"https://tdmize.github.io/data/cleanplots\") replace\n",
        "if _rc == 199 net install cleanplots, from(\"https://tdmize.github.io/data/cleanplots\")\n",
        "net from \"https://tdmize.github.io/data/cleanplots\"\n",
        "net install cleanplots, replace\n",
        "adoupdate, update\n",
        "update query\n",
        // MUST NOT short-circuit (negative security/soundness checks):
        "capture adoupdate\n",
        "ssc install gr0059\n", // SJ stem is invalid on SSC
        "ssc install st0455\n", // SJ stem is invalid on SSC
        "net install cleanplots, from(\"https://evil-fork.example.org/cleanplots\")\n",
        "net install gr0059, from(\"https://www.stata-journal.com/software/sj16-3\")\n",
        "net install notstaged, from(\"https://tdmize.github.io/data/cleanplots\")\n",
        "net from \"https://www.stata-journal.com/software/sj14-4\"\n",
        "net install gr0059\n",
        "net get gr0059\n", // `net get` present -> `net from` MUST NOT short-circuit
    );
    std::fs::write(dep.join("master.do"), script).unwrap();

    let s3 = tmp.path().join("stage_v3");
    let t3 = prepare_staged_deposit_for_cohort(
        &dep,
        &s3,
        Path::new("master.do"),
        Some(&plus),
        None,
        "v3",
    )
    .unwrap();
    let out3 = std::fs::read_to_string(s3.join("master.do")).unwrap();

    // Positive assertions under V3:
    assert!(t3.iter().any(|t| matches!(
        t,
        MechanicalTransform::ShortCircuitGuiNoop { command, .. } if command == "cls"
    )));
    assert!(t3.iter().any(|t| matches!(
        t,
        MechanicalTransform::ShortCircuitGuiNoop { command, .. } if command == "browse"
    )));
    assert!(t3.iter().any(|t| matches!(
        t,
        MechanicalTransform::ShortCircuitGuiNoop { command, .. } if command == "window_manage"
    )));
    assert!(
        out3.contains(
            "quietly display \"\" /* [crater: short-circuited batch GUI no-op cls] */; display \"after_cls\";"
        ),
        "`#delimit ;` cls must emit executable no-op preserving `;` and trailing statement:\n{out3}"
    );
    assert!(out3.contains(
        "quietly display \"\" /* [crater: short-circuited already-staged SSC package cleanplots] */"
    ));
    assert!(out3.contains(
        "quietly display \"\" /* [crater: short-circuited already-staged SSC package pvar] */"
    ));
    assert!(out3.contains(
        "quietly display \"\" /* [crater: short-circuited already-staged SSC package coefplot] */"
    ));
    assert!(out3.contains(
        "quietly display \"\" /* [crater: short-circuited already-staged SSC package spost13] */"
    ));
    assert!(out3.contains(
        "quietly display \"\" /* [crater: short-circuited already-staged SSC package collin] */"
    ));
    assert!(out3.contains(
        "quietly display \"\" /* [crater: short-circuited already-staged SSC package ietoolkit] */"
    ));
    assert!(out3.contains(
        "quietly display \"\" /* [crater: short-circuited already-staged SSC package adoupdate] */"
    ));
    assert!(out3.contains(
        "quietly display \"\" /* [crater: short-circuited already-staged SSC package update_query] */"
    ));
    assert!(
        out3.contains("quietly display \"\" /* [crater: short-circuited offline SSC net from] */"),
        "verified cleanplots `net from` must short-circuit:\n{out3}"
    );

    // Negative assertions under V3 (must remain intact):
    for untouched in [
        "capture cls\n",
        "cls extra_arg\n",
        "br x\n",
        "edit x\n",
        "window fopen fn \"open\" \"*\"\n",
        "if 1 cls\n",
        "cls /* start\nstill comment */\n",
        "capture adoupdate\n",
        "ssc install gr0059\n",
        "ssc install st0455\n",
        "net install cleanplots, from(\"https://evil-fork.example.org/cleanplots\")\n",
        "net install gr0059, from(\"https://www.stata-journal.com/software/sj16-3\")\n",
        "net install notstaged, from(\"https://tdmize.github.io/data/cleanplots\")\n",
        "net from \"https://www.stata-journal.com/software/sj14-4\"\n",
        "net get gr0059\n",
    ] {
        assert!(
            out3.contains(untouched),
            "statement MUST stay untouched under V3: {untouched:?}\nfull output:\n{out3}"
        );
    }

    // Frozen V2 staging MUST NOT apply any V3 GUI no-op, adoupdate, or extra-URL short-circuits!
    let s2 = tmp.path().join("stage_v2");
    let t2 = prepare_staged_deposit_for_cohort(
        &dep,
        &s2,
        Path::new("master.do"),
        Some(&plus),
        None,
        "v2",
    )
    .unwrap();
    assert!(
        t2.is_empty(),
        "frozen V2 must not trigger any V3-only short-circuits: {t2:?}"
    );
    let out2 = std::fs::read_to_string(s2.join("master.do")).unwrap();
    assert_eq!(out2, script, "frozen V2 output must be byte-identical");
}

#[test]
fn v3_m3_curated_ssc_and_extra_packages_clean_room_invariants() {
    assert!(
        StageSscConfig::default().top_n >= TOP_CURATED_SSC_PACKAGES.len(),
        "default top_n ({}) must cover full curated list ({})",
        StageSscConfig::default().top_n,
        TOP_CURATED_SSC_PACKAGES.len()
    );
    for forbidden in [
        "xtserial", "nnmatch", "overid", "shp2dta", "grc1leg", "spmat",
    ] {
        assert!(
            !TOP_CURATED_SSC_PACKAGES.contains(&forbidden),
            "StataCorp-authored `{forbidden}` must not appear in TOP_CURATED_SSC_PACKAGES"
        );
        assert!(
            lookup_extra_pure_source_package(forbidden).is_none(),
            "StataCorp-authored `{forbidden}` must not appear in EXTRA_PURE_SOURCE_PACKAGES"
        );
        assert_eq!(
            map_missing_command_to_ssc_package(forbidden),
            None,
            "StataCorp-authored `{forbidden}` must map to None"
        );
    }
    assert_eq!(map_missing_command_to_ssc_package("window"), None);
    assert_eq!(
        map_missing_command_to_ssc_package("iebaltab").as_deref(),
        Some("ietoolkit")
    );
    assert_eq!(
        map_missing_command_to_ssc_package("gr0059").as_deref(),
        Some("coefplot")
    );
    assert_eq!(
        map_missing_command_to_ssc_package("st0455").as_deref(),
        Some("pvar")
    );
    assert_eq!(
        map_missing_command_to_ssc_package("polychoricpca").as_deref(),
        Some("polychoric")
    );

    // Canonical lookup vs stem lookup separation: `st0455` does not match canonical lookup,
    // preventing duplicate `stata.trk` entries, while stem lookup resolves it to `pvar`.
    assert!(lookup_extra_pure_source_package("pvar").is_some());
    assert!(lookup_extra_pure_source_package("st0455").is_none());
    assert_eq!(
        lookup_extra_pure_source_package_by_stem("st0455").map(|e| e.package),
        Some("pvar")
    );
    assert_eq!(
        lookup_extra_pure_source_package_by_stem("gr0002_3").map(|e| e.package),
        Some("lean")
    );
    for pkg in [
        "cleanplots",
        "polychoric",
        "collin",
        "xi3",
        "fapara",
        "pvar",
        "mcartest",
        "xfill",
    ] {
        let e = lookup_extra_pure_source_package(pkg)
            .unwrap_or_else(|| panic!("missing M3 extra package `{pkg}`"));
        assert!(
            e.base_url.starts_with("https://"),
            "extra package `{pkg}` must use HTTPS: {}",
            e.base_url
        );
        assert!(
            !e.base_url.contains("stata.com"),
            "extra package `{pkg}` must never point to stata.com: {}",
            e.base_url
        );
    }
    assert!(EXTRA_PURE_SOURCE_PACKAGES.len() >= 20);

    // `resolve_stage_package_list_with_truncated` reports any candidates cut off by `top_n`.
    let (sel, trunc) = resolve_stage_package_list_with_truncated(&StageSscConfig {
        top_n: 5,
        ..Default::default()
    });
    assert_eq!(sel.len(), 5);
    assert!(
        !trunc.is_empty() && sel.len() + trunc.len() == TOP_CURATED_SSC_PACKAGES.len(),
        "truncated candidates must account for all omitted curated packages"
    );
}

#[test]
fn v3_m3_round1_review_regressions_continuations_empty_program_braced_prog_and_v2_freeze() {
    let tmp = tempfile::tempdir().unwrap();
    let plus = tmp.path().join("ssc-plus");
    std::fs::create_dir_all(plus.join("c")).unwrap();
    std::fs::write(plus.join("c/coefplot.ado"), b"* dummy\n").unwrap();
    std::fs::write(
        plus.join("stata.trk"),
        "S http://fmwww.bc.edu/repec/bocode/c\nN coefplot.pkg\nf c/coefplot.ado\ne\n",
    )
    .unwrap();

    // P1: ALL six continuation-line traps (including `///` on non-path commands, >8-line global,
    // `if 0 ///`, `#delimit ;` `stmt; open`, and `#delimit ;` `* comment` without `;`) MUST stay
    // 100% untouched under V3!
    let dep_p1 = tmp.path().join("dep_p1");
    std::fs::create_dir_all(&dep_p1).unwrap();
    let p1_script = concat!(
        "xtreg y x ///\n",
        "    br ca, fe\n",
        "regress y x ///\n",
        "    edit\n",
        "collapse (mean) y x ///\n",
        "    br cls, by(id)\n",
        "global ctry ar ///\n",
        "    au ///\n",
        "    be ///\n",
        "    bg ///\n",
        "    ch ///\n",
        "    cl ///\n",
        "    cn ///\n",
        "    co ///\n",
        "    cz ///\n",
        "    de ///\n",
        "    br ca\n",
        "if 0 ///\n",
        "    browse y\n",
        "* star comment ///\n",
        "    cls\n",
        "#delimit ;\n",
        "* look at the data\n",
        "browse y x;\n",
        "gen z = 7;\n",
        "local a = 1; reg y x\n",
        "    br ca;\n",
        "gen w = 8;\n",
        "#delimit cr\n",
    );
    std::fs::write(dep_p1.join("run.do"), p1_script).unwrap();
    let s_p1 = tmp.path().join("stage_p1");
    let t_p1 = prepare_staged_deposit_for_cohort(
        &dep_p1,
        &s_p1,
        Path::new("run.do"),
        Some(&plus),
        None,
        "v3",
    )
    .unwrap();
    assert!(
        t_p1.is_empty(),
        "NO continuation line in P1 table may be rewritten under V3: {t_p1:?}"
    );
    assert_eq!(
        std::fs::read_to_string(s_p1.join("run.do")).unwrap(),
        p1_script,
        "P1 continuation script must be byte-for-byte preserved under V3"
    );

    // P2-1 (GUI-only program emits executable `quietly display ""`),
    // P2-4 (`quietly { program define br ... end }` prevents short-circuiting `br`),
    // Nit 1 (short-circuited `cls` between two `c(username)` blocks does NOT chain them),
    // Nit 2 (`net from <ssc>` followed by `capture net get x` still short-circuits in V3).
    let dep_p2 = tmp.path().join("dep_p2");
    std::fs::create_dir_all(&dep_p2).unwrap();
    let p2_script = concat!(
        "program define only_gui\n",
        "    cls\n",
        "end\n",
        "quietly {\n",
        "    program define br\n",
        "        display \"custom_br\"\n",
        "    end\n",
        "}\n",
        "br\n",
        "if c(username) == \"alice\" {\n",
        "    global root \"/Users/alice/paper\"\n",
        "}\n",
        "cls\n",
        "if c(username) == \"alice\" {\n",
        "    global data \"/Users/alice/paper\"\n",
        "}\n",
        "net from \"http://fmwww.bc.edu/repec/bocode/c\"\n",
        "net install coefplot\n",
        "capture net get coefplot\n",
    );
    std::fs::write(dep_p2.join("run.do"), p2_script).unwrap();
    let s_p2 = tmp.path().join("stage_p2");
    let t_p2 = prepare_staged_deposit_for_cohort(
        &dep_p2,
        &s_p2,
        Path::new("run.do"),
        Some(&plus),
        None,
        "v3",
    )
    .unwrap();
    let out_p2 = std::fs::read_to_string(s_p2.join("run.do")).unwrap();
    assert!(
        out_p2.contains(
            "program define only_gui\n    quietly display \"\" /* [crater: short-circuited batch GUI no-op cls] */\nend"
        ),
        "GUI-only program body must emit executable `quietly display \"\"`:\n{out_p2}"
    );
    assert!(
        out_p2.contains("\nbr\n"),
        "program define br inside `quietly {{ ... }}` must protect `br` call:\n{out_p2}"
    );
    let bind_count = t_p2
        .iter()
        .filter(|t| matches!(t, MechanicalTransform::BindUsernameRoot { .. }))
        .count();
    assert_eq!(
        bind_count, 2,
        "short-circuited cls between two c(username) blocks must not chain them:\n{out_p2}"
    );
    assert!(
        out_p2
            .contains("quietly display \"\" /* [crater: short-circuited offline SSC net from] */"),
        "net from <ssc> followed by `capture net get` must still short-circuit:\n{out_p2}"
    );

    // V2 trailing-state handling after `mata;` in `#delimit ;` remains bit-identical to V2.
    let dep_v2 = tmp.path().join("dep_v2_freeze");
    std::fs::create_dir_all(&dep_v2).unwrap();
    let v2_script = concat!(
        "#delimit ;\n",
        "gen a = 1; mata; net from \"http://fmwww.bc.edu/repec/bocode/c\";\n",
        "end\n",
        "net install coefplot;\n",
    );
    std::fs::write(dep_v2.join("run.do"), v2_script).unwrap();
    let s_v2 = tmp.path().join("stage_v2_freeze");
    let t_v2 = prepare_staged_deposit_for_cohort(
        &dep_v2,
        &s_v2,
        Path::new("run.do"),
        Some(&plus),
        None,
        "v2",
    )
    .unwrap();
    assert!(
        t_v2.iter().any(|t| matches!(
            t,
            MechanicalTransform::ShortCircuitStagedSsc { package, .. } if package == "coefplot"
        )),
        "frozen V2 must preserve pre-M3 trailing-state behavior on `#delimit ;` mata line: {t_v2:?}"
    );
}

#[test]
fn v3_m3_round2_review_regressions_banners_continued_cd_macro_brace_and_star_comments() {
    let tmp = tempfile::tempdir().unwrap();
    let plus = tmp.path().join("ssc-plus");
    std::fs::create_dir_all(plus.join("c")).unwrap();
    std::fs::write(plus.join("c/coefplot.ado"), b"* dummy\n").unwrap();
    std::fs::write(
        plus.join("stata.trk"),
        "S http://fmwww.bc.edu/repec/bocode/c\nN coefplot.pkg\nf c/coefplot.ado\ne\n",
    )
    .unwrap();

    // P1-1: `//////////`, `/// note`, and `/* c */ ///` banners directly above code MUST NOT mark
    // the following statement as a continuation (recovering `cd`, `use`, `ssc install`, `cd work`
    // tracking, and `program define br`).
    let dep_banner = tmp.path().join("dep_banner");
    std::fs::create_dir_all(dep_banner.join("data")).unwrap();
    std::fs::create_dir_all(dep_banner.join("work/Data")).unwrap();
    std::fs::write(dep_banner.join("data/panel.dta"), b"ROOT").unwrap();
    std::fs::write(dep_banner.join("work/Data/panel.dta"), b"WORK").unwrap();
    std::fs::write(
        dep_banner.join("run.do"),
        concat!(
            "//////////\n",
            "cd \"C:/Users/alice/paper\"\n",
            "/// note banner\n",
            "ssc install coefplot\n",
            "/* c */ ///\n",
            "program define br\n",
            "    display \"custom\"\n",
            "end\n",
            "br\n",
            "//////////\n",
            "cd work\n",
            "use \"Data/panel.dta\", clear\n",
        ),
    )
    .unwrap();
    let s_banner = tmp.path().join("stage_banner");
    prepare_staged_deposit_for_cohort(
        &dep_banner,
        &s_banner,
        Path::new("run.do"),
        Some(&plus),
        None,
        "v3",
    )
    .unwrap();
    let out_banner = std::fs::read_to_string(s_banner.join("run.do")).unwrap();
    assert!(
        out_banner.contains(&format!("cd \"{}\"", s_banner.display())),
        "cd after ////////// banner must bind:\n{out_banner}"
    );
    assert!(
        out_banner.contains(
            "quietly display \"\" /* [crater: short-circuited already-staged SSC package coefplot] */"
        ),
        "ssc install after /// note banner must short-circuit:\n{out_banner}"
    );
    assert!(
        out_banner.contains("\nbr\n"),
        "program define br after /* c */ /// banner must protect br call:\n{out_banner}"
    );
    assert!(
        out_banner.contains("use \"Data/panel.dta\", clear"),
        "cd work after ////////// banner must update tracked CWD (no hijack to data/panel.dta):\n{out_banner}"
    );

    // Real continuation lines carrying `cd work`, `do setwd.do`, or a program call that
    // changes directory (`if 1 ///\n cd work`, `quietly ///\n cd work`, `#delimit ;` `if 1\n cd work;`)
    // MUST invalidate `known_cwd` so a following `use "Data/panel.dta"` does NOT hijack to root.
    for (label, script) in [
        (
            "if 1 /// cd work",
            "if 1 ///\n    cd work\nuse \"Data/panel.dta\", clear\n",
        ),
        (
            "quietly /// cd work",
            "quietly ///\n    cd work\nuse \"Data/panel.dta\", clear\n",
        ),
        (
            "if 1 /// do setwd.do",
            "if 1 ///\n    do setwd.do\nuse \"Data/panel.dta\", clear\n",
        ),
        (
            "if 1 /// gowork",
            "program define gowork\n    cd work\nend\nif 1 ///\n    gowork\nuse \"Data/panel.dta\", clear\n",
        ),
        (
            "delimit semi if 1 / cd work;",
            "#delimit ;\nif 1\n    cd work;\nuse \"Data/panel.dta\", clear;\n#delimit cr\n",
        ),
    ] {
        let dep_c = tmp
            .path()
            .join(format!("dep_c_{}", label.replace([' ', '/', ';'], "_")));
        std::fs::create_dir_all(dep_c.join("data")).unwrap();
        std::fs::create_dir_all(dep_c.join("work/Data")).unwrap();
        std::fs::write(dep_c.join("data/panel.dta"), b"ROOT").unwrap();
        std::fs::write(dep_c.join("work/Data/panel.dta"), b"WORK").unwrap();
        std::fs::write(dep_c.join("setwd.do"), "cd work\n").unwrap();
        std::fs::write(dep_c.join("run.do"), script).unwrap();
        let s_c = tmp
            .path()
            .join(format!("stage_c_{}", label.replace([' ', '/', ';'], "_")));
        prepare_staged_deposit_for_cohort(&dep_c, &s_c, Path::new("run.do"), None, None, "v3")
            .unwrap();
        let out_c = std::fs::read_to_string(s_c.join("run.do")).unwrap();
        assert!(
            out_c.contains("use \"Data/panel.dta\", clear"),
            "continuation `{label}` must invalidate CWD and avoid hijacking Data/panel.dta:\n{out_c}"
        );
    }

    // P2-1 (`${macro}` at end of line in `#delimit ;` mode is NOT a closing brace),
    // P2-2 (`* don"t ///` and `* a // b ///` do NOT continue),
    // Nit (`* note "a; b"` in `#delimit ;` mode does NOT close at quoted `;`).
    let dep_p2 = tmp.path().join("dep_r2_p2");
    std::fs::create_dir_all(&dep_p2).unwrap();
    let p2_script = concat!(
        "#delimit ;\n",
        "regress y ${ctl}\n",
        "    edit;\n",
        "* note \"a; b\"\n",
        "browse y;\n",
        "#delimit cr\n",
        "* don\"t ///\n",
        "cd \"C:/Users/alice/paper\"\n",
        "* a // b ///\n",
        "ssc install coefplot\n",
    );
    std::fs::write(dep_p2.join("run.do"), p2_script).unwrap();
    let s_p2 = tmp.path().join("stage_r2_p2");
    prepare_staged_deposit_for_cohort(&dep_p2, &s_p2, Path::new("run.do"), Some(&plus), None, "v3")
        .unwrap();
    let out_p2 = std::fs::read_to_string(s_p2.join("run.do")).unwrap();
    assert!(
        out_p2.contains("regress y ${ctl}\n    edit;\n"),
        "${{ctl}} at end of line must not end statement before `edit;`:\n{out_p2}"
    );
    assert!(
        out_p2.contains("* note \"a; b\"\nbrowse y;\n"),
        "quoted `;` inside `*` comment must not terminate comment before `browse y;`:\n{out_p2}"
    );
    assert!(
        out_p2.contains(&format!("cd \"{}\"", s_p2.display())),
        "`* don\"t ///` does not continue in Stata, so following cd must bind:\n{out_p2}"
    );
    assert!(
        out_p2.contains(
            "quietly display \"\" /* [crater: short-circuited already-staged SSC package coefplot] */"
        ),
        "`* a // b ///` does not continue in Stata, so following ssc install must short-circuit:\n{out_p2}"
    );
}

#[test]
fn v3_m4_fable_r3_p2_scope_fixes_grc1leg_clarify_sj_and_hint_extraction() {
    let tmp = tempfile::tempdir().unwrap();

    // 1. `cd` / `global` / program call on the closing line of a block comment
    //    (`*/ cd work` and `if 1 /*\n*/ cd work`) must invalidate V3 scope so `use "Data/panel.dta"`
    //    does NOT hijack to root `data/panel.dta`.
    for (label, script) in [
        (
            "block_close_cd",
            "/* comment\n*/ cd work\nuse \"Data/panel.dta\", clear\n",
        ),
        (
            "if_block_close_cd",
            "if 1 /* comment\n*/ cd work\nuse \"Data/panel.dta\", clear\n",
        ),
        (
            "block_close_global",
            "global gdir \"/Users/me/Paper\"\n/* comment\n*/ global gdir \"/Users/me/Paper/work\"\nuse \"$gdir/Data/panel.dta\", clear\n",
        ),
        (
            "semi_block_close_cd",
            "#delimit ;\n/* comment\n*/ cd work; use \"Data/panel.dta\", clear;\n#delimit cr\n",
        ),
    ] {
        let dep = tmp.path().join(format!("dep_m4_p21_{label}"));
        std::fs::create_dir_all(dep.join("data")).unwrap();
        std::fs::create_dir_all(dep.join("work/Data")).unwrap();
        std::fs::write(dep.join("data/panel.dta"), b"ROOT").unwrap();
        std::fs::write(dep.join("work/Data/panel.dta"), b"WORK").unwrap();
        std::fs::write(dep.join("run.do"), script).unwrap();
        let stage = tmp.path().join(format!("stage_m4_p21_{label}"));
        prepare_staged_deposit_for_cohort(&dep, &stage, Path::new("run.do"), None, None, "v3")
            .unwrap();
        let out = std::fs::read_to_string(stage.join("run.do")).unwrap();
        assert!(
            out.contains("Data/panel.dta"),
            "M4 P2-1 `{label}` must preserve work/Data/panel.dta and never hijack to root data/:\n{out}"
        );
        assert!(
            !out.contains("/data/panel.dta"),
            "M4 P2-1 `{label}` falsely hijacked to root /data/panel.dta:\n{out}"
        );
    }

    // 2. Single-line `if 1 gowork` (including when `gowork` is defined inside
    //    `quietly { program define gowork ... end }`) must invalidate `known_cwd` and globals.
    for (label, script) in [
        (
            "if_1_gowork_plain",
            "program define gowork\n    cd work\nend\nif 1 gowork\nuse \"Data/panel.dta\", clear\n",
        ),
        (
            "if_1_gowork_braced",
            "quietly {\n    program define gowork\n        cd work\n    end\n}\nif 1 gowork\nuse \"Data/panel.dta\", clear\n",
        ),
        (
            "if_1_setg_global",
            "program define setg\n    global gdir \"/Users/me/Paper/work\"\nend\nglobal gdir \"/Users/me/Paper\"\nif 1 setg\nuse \"$gdir/Data/panel.dta\", clear\n",
        ),
    ] {
        let dep = tmp.path().join(format!("dep_m4_p22_{label}"));
        std::fs::create_dir_all(dep.join("data")).unwrap();
        std::fs::create_dir_all(dep.join("work/Data")).unwrap();
        std::fs::write(dep.join("data/panel.dta"), b"ROOT").unwrap();
        std::fs::write(dep.join("work/Data/panel.dta"), b"WORK").unwrap();
        std::fs::write(dep.join("run.do"), script).unwrap();
        let stage = tmp.path().join(format!("stage_m4_p22_{label}"));
        prepare_staged_deposit_for_cohort(&dep, &stage, Path::new("run.do"), None, None, "v3")
            .unwrap();
        let out = std::fs::read_to_string(stage.join("run.do")).unwrap();
        assert!(
            !out.contains("/data/panel.dta"),
            "M4 P2-2 `{label}` must not hijack Data/panel.dta to root /data/:\n{out}"
        );
    }

    // 3. program calling another program on a continued line (`quietly ///\n gowork`
    //    or `#delimit ;` `quietly\n gowork;`) inside `outer` must transitively mark `outer`.
    for (label, script) in [
        (
            "cr_cont_call",
            "program define gowork\n    cd work\nend\nprogram define outer\n    quietly ///\n        gowork\nend\nouter\nuse \"Data/panel.dta\", clear\n",
        ),
        (
            "semi_cont_call",
            "#delimit ;\nprogram define gowork;\n    cd work;\nend;\nprogram define outer;\n    quietly\n        gowork;\nend;\nouter;\nuse \"Data/panel.dta\", clear;\n#delimit cr\n",
        ),
    ] {
        let dep = tmp.path().join(format!("dep_m4_p23_{label}"));
        std::fs::create_dir_all(dep.join("data")).unwrap();
        std::fs::create_dir_all(dep.join("work/Data")).unwrap();
        std::fs::write(dep.join("data/panel.dta"), b"ROOT").unwrap();
        std::fs::write(dep.join("work/Data/panel.dta"), b"WORK").unwrap();
        std::fs::write(dep.join("run.do"), script).unwrap();
        let stage = tmp.path().join(format!("stage_m4_p23_{label}"));
        prepare_staged_deposit_for_cohort(&dep, &stage, Path::new("run.do"), None, None, "v3")
            .unwrap();
        let out = std::fs::read_to_string(stage.join("run.do")).unwrap();
        assert!(
            !out.contains("/data/panel.dta"),
            "M4 P2-3 `{label}` transitive continuation call must not hijack Data/panel.dta:\n{out}"
        );
    }

    // 4. V3 verified URL short-circuiting for `grc1leg` (via stata-native-plus), `clarify`,
    //    `cdsimeq` (`st0038`), `mcp` (`gr0056`), and `mvprobit` (`st0045_2`):
    //    short-circuits ONLY when staged, NEVER when unstaged, and V2 stays 100% frozen.
    let plus = tmp.path().join("ssc_plus");
    let native = tmp.path().join("stata_native_plus");
    for (dir, pkg, sub, file) in [
        (&plus, "clarify", "c", "clarify.ado"),
        (&plus, "cdsimeq", "c", "cdsimeq.ado"),
        (&plus, "mcp", "m", "mcp.ado"),
        (&plus, "mvprobit", "m", "mvprobit.ado"),
        (&native, "grc1leg", "g", "grc1leg.ado"),
    ] {
        std::fs::create_dir_all(dir.join(sub)).unwrap();
        std::fs::write(
            dir.join(sub).join(file),
            format!("program define {pkg}\nend\n"),
        )
        .unwrap();
    }
    std::fs::write(
        plus.join("stata.trk"),
        concat!(
            "S http://fmwww.bc.edu/repec/bocode/c\nN clarify.pkg\nf c/clarify.ado\ne\n",
            "S https://www.stata-journal.com/software/sj3-2\nN cdsimeq.pkg\nf c/cdsimeq.ado\ne\n",
            "S https://www.stata-journal.com/software/sj13-3\nN mcp.pkg\nf m/mcp.ado\ne\n",
            "S https://www.stata-journal.com/software/sj6-2\nN mvprobit.pkg\nf m/mvprobit.ado\ne\n",
        ),
    )
    .unwrap();
    std::fs::write(
        native.join("stata.trk"),
        "S https://www.stata.com/users/vwiggins\nN grc1leg.pkg\nf g/grc1leg.ado\ne\n",
    )
    .unwrap();

    let dep_net = tmp.path().join("dep_m4_net");
    std::fs::create_dir_all(&dep_net).unwrap();
    let net_script = concat!(
        "net install grc1leg, from(\"http://www.stata.com/users/vwiggins\") replace\n",
        "net from http://www.stata.com/users/vwiggins\n",
        "net install grc1leg\n",
        "net install clarify, from(\"https://gking.harvard.edu/clarify\")\n",
        "net install st0038, from(\"https://www.stata-journal.com/software/sj3-2\")\n",
        "net install gr0056, from(\"https://www.stata-journal.com/software/sj13-3\")\n",
        "net install st0045_2, from(\"https://www.stata-journal.com/software/sj6-2\")\n",
    );
    std::fs::write(dep_net.join("run.do"), net_script).unwrap();

    let s_staged = tmp.path().join("stage_m4_net_staged");
    prepare_staged_deposit_for_cohort(
        &dep_net,
        &s_staged,
        Path::new("run.do"),
        Some(&plus),
        Some(&native),
        "v3",
    )
    .unwrap();
    let out_staged = std::fs::read_to_string(s_staged.join("run.do")).unwrap();
    let staged_lines: Vec<&str> = out_staged.lines().collect();
    assert_eq!(
        staged_lines.len(),
        7,
        "expected 7 short-circuited lines:\n{out_staged}"
    );
    assert!(
        staged_lines
            .iter()
            .all(|l| l.starts_with("quietly display \"\" /* [crater: short-circuited ")),
        "all 7 verified & staged V3 net lines must short-circuit:\n{out_staged}"
    );

    // Unstaged: NONE of them may short-circuit.
    let s_unstaged = tmp.path().join("stage_m4_net_unstaged");
    prepare_staged_deposit_for_cohort(&dep_net, &s_unstaged, Path::new("run.do"), None, None, "v3")
        .unwrap();
    let out_unstaged = std::fs::read_to_string(s_unstaged.join("run.do")).unwrap();
    assert_eq!(
        out_unstaged, net_script,
        "unstaged packages must never short-circuit under V3"
    );

    // V2 freeze: NONE of these non-SSC net installs may short-circuit under V2.
    let s_v2 = tmp.path().join("stage_m4_net_v2");
    prepare_staged_deposit_for_cohort(
        &dep_net,
        &s_v2,
        Path::new("run.do"),
        Some(&plus),
        Some(&native),
        "v2",
    )
    .unwrap();
    let out_v2 = std::fs::read_to_string(s_v2.join("run.do")).unwrap();
    assert_eq!(
        out_v2, net_script,
        "V2 profile must stay strictly frozen on M4 non-SSC net installs"
    );

    // 5. M4 Dev-only `extract_missing_command_hint` coverage for `net sj`, `net get`, `ssc describe`.
    assert_eq!(
        extract_missing_command_hint(631, ". net sj 13-3 gr0056\nhost not found\nr(631);")
            .as_deref(),
        Some("gr0056")
    );
    assert_eq!(
        extract_missing_command_hint(631, ". net get st0038\nhost not found\nr(631);").as_deref(),
        Some("st0038")
    );
    assert_eq!(
        extract_missing_command_hint(631, ". ssc describe cltest\nhost not found\nr(631);")
            .as_deref(),
        Some("cltest")
    );

    // 6. M4 curated pure-source catalog invariants.
    let mut uniq = std::collections::BTreeSet::new();
    for &p in TOP_CURATED_SSC_PACKAGES {
        assert!(
            uniq.insert(p.to_ascii_lowercase()),
            "duplicate curated SSC package `{p}`"
        );
    }
    assert!(StageSscConfig::default().top_n >= 700);
    for expected_extra in ["cdsimeq", "mcp", "mvprobit", "mcartest"] {
        assert!(
            lookup_extra_pure_source_package(expected_extra).is_some(),
            "missing M4 extra pure-source package `{expected_extra}`"
        );
    }
    assert_eq!(
        lookup_extra_pure_source_package_by_stem("st0038").map(|e| e.package),
        Some("cdsimeq")
    );
    assert_eq!(
        lookup_extra_pure_source_package_by_stem("gr0056").map(|e| e.package),
        Some("mcp")
    );
    assert_eq!(
        lookup_extra_pure_source_package_by_stem("st0045_2").map(|e| e.package),
        Some("mvprobit")
    );
}

#[test]
fn v3_m4_r1_review_regressions_mid_stmt_tail_delimit_and_signal_retry() {
    let tmp = tempfile::tempdir().unwrap();

    // P1 Reproducer A: `regress y /* covariates\n*/ program age` must NOT open a program on
    // `program age`, so the following `cd exp` updates scope and `use "Data/panel.dta"` loads
    // `exp/Data/panel.dta` instead of hijacking to root `data/panel.dta`.
    let dep_a = tmp.path().join("dep_r1_p1a");
    std::fs::create_dir_all(dep_a.join("data")).unwrap();
    std::fs::create_dir_all(dep_a.join("exp/Data")).unwrap();
    std::fs::write(dep_a.join("data/panel.dta"), b"ROOT").unwrap();
    std::fs::write(dep_a.join("exp/Data/panel.dta"), b"EXP").unwrap();
    std::fs::write(
        dep_a.join("run.do"),
        concat!(
            "regress y /* covariates\n",
            "*/ program age\n",
            "cd exp\n",
            "program define show\n",
            "    display \"hi\"\n",
            "end\n",
            "use \"Data/panel.dta\", clear\n",
        ),
    )
    .unwrap();
    let stage_a = tmp.path().join("stage_r1_p1a");
    prepare_staged_deposit_for_cohort(&dep_a, &stage_a, Path::new("run.do"), None, None, "v3")
        .unwrap();
    let out_a = std::fs::read_to_string(stage_a.join("run.do")).unwrap();
    assert!(
        out_a.contains("use \"Data/panel.dta\", clear") && !out_a.contains("/data/panel.dta"),
        "P1-A: mid-statement `*/ program age` must not hide `cd exp`:\n{out_a}"
    );

    // P1 Reproducer A2: mid-statement `regress y /*\n*/ program br` must NOT register `br` as a
    // user-defined program (so a later real `br` GUI no-op still short-circuits cleanly).
    let dep_a2 = tmp.path().join("dep_r1_p1a2");
    std::fs::create_dir_all(&dep_a2).unwrap();
    std::fs::write(
        dep_a2.join("run.do"),
        "regress y /* covariates\n*/ program br\nbr\n",
    )
    .unwrap();
    let stage_a2 = tmp.path().join("stage_r1_p1a2");
    prepare_staged_deposit_for_cohort(&dep_a2, &stage_a2, Path::new("run.do"), None, None, "v3")
        .unwrap();
    let out_a2 = std::fs::read_to_string(stage_a2.join("run.do")).unwrap();
    assert!(
        out_a2.contains(
            "quietly display \"\" /* [crater: short-circuited batch GUI no-op browse] */"
        ),
        "P1-A2: mid-statement `*/ program br` must not pollute defined_programs_lower:\n{out_a2}"
    );

    // P1 Reproducer B: `keep id start /* spell dates\n*/ end` inside `program define prep` must
    // NOT close `prep` early, so `cd work` stays inside unexecuted `prep` and outer
    // `use "Data/panel.dta", clear` binds to root `data/panel.dta`.
    let dep_b = tmp.path().join("dep_r1_p1b");
    std::fs::create_dir_all(dep_b.join("data")).unwrap();
    std::fs::create_dir_all(dep_b.join("work/data")).unwrap();
    std::fs::write(dep_b.join("data/panel.dta"), b"ROOT").unwrap();
    std::fs::write(dep_b.join("work/data/panel.dta"), b"WORK").unwrap();
    std::fs::write(
        dep_b.join("run.do"),
        concat!(
            "program define prep\n",
            "    keep id start /* spell dates\n",
            "    */ end\n",
            "    cd work\n",
            "end\n",
            "capture noisily use \"Data/panel.dta\", clear\n",
        ),
    )
    .unwrap();
    let stage_b = tmp.path().join("stage_r1_p1b");
    prepare_staged_deposit_for_cohort(&dep_b, &stage_b, Path::new("run.do"), None, None, "v3")
        .unwrap();
    let out_b = std::fs::read_to_string(stage_b.join("run.do")).unwrap();
    assert!(
        out_b.contains(&format!(
            "capture noisily use \"{}/data/panel.dta\", clear",
            stage_b.display()
        )),
        "P1-B: mid-statement `*/ end` must not close `prep` early before `cd work`:\n{out_b}"
    );
    assert!(
        !out_b.contains("work/data/panel.dta"),
        "P1-B: unexecuted `prep` must never redirect outer read to work/data/panel.dta:\n{out_b}"
    );

    // Reproducer: `/* header\n*/ #delimit ;` MUST enter `;` mode so `display 1 ; cd exp ;`
    // invalidates outer `known_cwd` and `use "Data/panel.dta", clear ;` loads `exp/Data/panel.dta`.
    let dep_del = tmp.path().join("dep_r1_p21");
    std::fs::create_dir_all(dep_del.join("data")).unwrap();
    std::fs::create_dir_all(dep_del.join("exp/Data")).unwrap();
    std::fs::write(dep_del.join("data/panel.dta"), b"ROOT").unwrap();
    std::fs::write(dep_del.join("exp/Data/panel.dta"), b"EXP").unwrap();
    std::fs::write(
        dep_del.join("run.do"),
        concat!(
            "/* header\n",
            "*/ #delimit ;\n",
            "display 1 ; cd exp ;\n",
            "use \"Data/panel.dta\", clear ;\n",
        ),
    )
    .unwrap();
    let stage_del = tmp.path().join("stage_r1_p21");
    prepare_staged_deposit_for_cohort(&dep_del, &stage_del, Path::new("run.do"), None, None, "v3")
        .unwrap();
    let out_del = std::fs::read_to_string(stage_del.join("run.do")).unwrap();
    assert!(
        out_del.contains("use \"Data/panel.dta\", clear ;") && !out_del.contains("/data/panel.dta"),
        "P2-1: `/* header\\n*/ #delimit ;` must activate `;` mode so `cd exp ;` invalidates CWD:\n{out_del}"
    );

    // V3 qualification retry fires ONLY on transient `r(692)` or genuine OS process signal
    // termination (`proc_rc` in 129..=160) — NEVER on ordinary Stata r(132)/r(133)/r(134) exits.
    assert!(
        !should_retry_v3_qualify_attempt(1, 2, 132, 0, false, false),
        "ordinary Stata r(132) with proc_rc=0 must NOT retry"
    );
    assert!(
        !should_retry_v3_qualify_attempt(1, 2, 133, 0, false, false),
        "ordinary Stata r(133) with proc_rc=0 must NOT retry"
    );
    assert!(
        !should_retry_v3_qualify_attempt(1, 2, 134, 0, false, false),
        "ordinary Stata r(134) (tabulate too many values) with proc_rc=0 must NOT retry"
    );
    assert!(
        should_retry_v3_qualify_attempt(1, 2, 134, 134, false, false),
        "genuine SIGABRT (proc_rc=134) must retry once"
    );
    assert!(
        should_retry_v3_qualify_attempt(1, 2, 111, 134, false, false),
        "genuine SIGABRT (proc_rc=134) after an earlier captured r(111); must still retry once"
    );
    assert!(
        should_retry_v3_qualify_attempt(1, 2, 692, 0, false, false),
        "transient r(692) file I/O contention must retry once"
    );
    assert!(
        !should_retry_v3_qualify_attempt(2, 2, 134, 134, false, false),
        "second attempt must not retry past max_attempts"
    );
    assert!(
        !should_retry_v3_qualify_attempt(1, 1, 134, 134, false, false),
        "V1/V2 (max_attempts=1) must never retry"
    );
    assert!(
        !should_retry_v3_qualify_attempt(1, 2, 124, 137, true, false),
        "timed-out process killed by SIGKILL must never retry"
    );
    assert!(
        !should_retry_v3_qualify_attempt(1, 2, 134, 134, false, true),
        "infrastructure error must never retry"
    );
}
