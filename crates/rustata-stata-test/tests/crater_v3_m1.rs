//! Offline unit & loopback integration tests:
//! - Additive `--cohort v3` dual-baseline partition preservation (`v1 + v2 -> v3`), baseline drop
//!   accounting, & Hold-Out firewall redaction
//! - Official zero-Cloudflare archive connectors (OSF v2, Dryad v2, World Bank Reproducibility,
//!   Dataverse atomic staging), completeness guarantees, OSF registration/fork exclusion, SSRF /
//!   StataCorp URL guards, and multi-pass quota spillover
//! - SSC `.pkg` hardening (bare-`\r` endings, canonical single-letter SSC sibling paths, `.mata`
//!   fallback without fetching `.mlib`, `*_source.sthlp` non-optionality, trailing-dot binary
//!   refusals, StataCorp author clean-room refusals, durable `stata.trk` origin rewriting).

use std::collections::{BTreeMap, BTreeSet};
use std::io::{Read as _, Write as _};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::process::Command;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use rustata_stata_test::crater::{
    ArchiveSource, CraterReport, DepositManifest, ENV_CRATER_SPLIT_SALT, LicenseKind,
    LockedPartition, Split, cohort_version_number, doi_slug,
    ingest::{
        HIGH_YIELD_OSF_QUERIES, IngestConfig, ingest_public_deposits, is_allowed_download_url,
    },
    render_crater_markdown,
    runner::{QualificationRecord, QualificationReport, StataQualCategory},
    ssc_stage::{
        EXTRA_PURE_SOURCE_PACKAGES, StageSscConfig, TOP_CURATED_SSC_PACKAGES,
        find_staged_blocked_official_shadow_ados, has_statacorp_author_description,
        is_allowed_stage_url, list_mata_fallback_ssc_packages, list_staged_ssc_origins,
        list_staged_ssc_packages, lookup_extra_pure_source_package,
        map_missing_command_to_ssc_package, normalize_pkg_line_endings,
        resolve_normalized_pkg_member, stage_normalized_remote_pkg, stage_ssc_packages,
    },
};

/// Synthetic partition salt: tests never read the host's real split salt.
const TEST_SPLIT_SALT: &str = "test-synthetic-split-salt-v0";

struct MockReply {
    status: &'static str,
    content_type: &'static str,
    location: Option<&'static str>,
    body: Vec<u8>,
}

impl MockReply {
    fn ok_json(body: impl Into<String>) -> Self {
        Self {
            status: "200 OK",
            content_type: "application/json",
            location: None,
            body: body.into().into_bytes(),
        }
    }

    fn ok_bytes(body: Vec<u8>) -> Self {
        Self {
            status: "200 OK",
            content_type: "application/octet-stream",
            location: None,
            body,
        }
    }

    fn ok_text(body: impl Into<Vec<u8>>) -> Self {
        Self {
            status: "200 OK",
            content_type: "text/plain",
            location: None,
            body: body.into(),
        }
    }

    fn status_json(status: &'static str, body: impl Into<String>) -> Self {
        Self {
            status,
            content_type: "application/json",
            location: None,
            body: body.into().into_bytes(),
        }
    }

    fn redirect(location: &'static str) -> Self {
        Self {
            status: "302 Found",
            content_type: "text/plain",
            location: Some(location),
            body: Vec::new(),
        }
    }
}

type RecordedRequests = Arc<Mutex<Vec<(String, String, Option<String>)>>>;

struct MockServer {
    addr: SocketAddr,
    stop: Arc<AtomicBool>,
    requests: RecordedRequests,
    handle: Option<std::thread::JoinHandle<()>>,
}

impl MockServer {
    fn start<F>(handler: F) -> Self
    where
        F: Fn(&str, &str, Option<&str>) -> MockReply + Send + Sync + 'static,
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
                let mut buf = [0u8; 8192];
                let Ok(n) = stream.read(&mut buf) else {
                    continue;
                };
                let req_text = String::from_utf8_lossy(&buf[..n]);
                let mut lines = req_text.lines();
                let first = lines.next().unwrap_or("");
                let mut parts = first.split_whitespace();
                let method = parts.next().unwrap_or("GET").to_string();
                let target = parts.next().unwrap_or("/").to_string();
                let mut auth = None;
                for line in lines {
                    if let Some((k, v)) = line.split_once(':')
                        && k.trim().eq_ignore_ascii_case("authorization")
                    {
                        auth = Some(v.trim().to_string());
                    }
                }
                reqs_c
                    .lock()
                    .unwrap()
                    .push((method.clone(), target.clone(), auth.clone()));
                let reply = handler(&method, &target, auth.as_deref());
                let loc_hdr = reply
                    .location
                    .map(|l| format!("Location: {l}\r\n"))
                    .unwrap_or_default();
                let head = format!(
                    "HTTP/1.1 {}\r\n{}Content-Type: {}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    reply.status,
                    loc_hdr,
                    reply.content_type,
                    reply.body.len()
                );
                let _ = stream.write_all(head.as_bytes());
                if method != "HEAD" {
                    let _ = stream.write_all(&reply.body);
                }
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

    fn recorded_paths(&self) -> Vec<String> {
        self.requests
            .lock()
            .unwrap()
            .iter()
            .map(|(_, p, _)| p.clone())
            .collect()
    }
}

impl Drop for MockServer {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        let _ = TcpStream::connect(self.addr);
        if let Some(h) = self.handle.take() {
            let _ = h.join();
        }
    }
}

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

#[test]
fn v3_dual_baseline_partition_provenance_drops_and_firewall_redaction() {
    assert_eq!(cohort_version_number("v1"), Some(1));
    assert_eq!(cohort_version_number("v2"), Some(2));
    assert_eq!(cohort_version_number("v3"), Some(3));
    assert_eq!(cohort_version_number("v0"), None);
    assert_eq!(cohort_version_number("10.7910/dvn/evil"), None);

    // Construct v1 with enough papers to exercise v1->v2 drops (5 Dev + 7 Hold-Out) and
    // non-proportional v1/v2 Dev counts (exact set membership, zero `min()` guessing).
    let dois_v1: Vec<String> = (0..80)
        .map(|i| format!("10.7910/dvn/v3test_v1_{i:03}"))
        .collect();
    let p_v1 = LockedPartition::build(&dois_v1, TEST_SPLIT_SALT);
    assert!(p_v1.dev_dois.len() >= 40);
    assert!(p_v1.holdout_dois.len() >= 10);

    let dropped_v1_dev: BTreeSet<String> = p_v1.dev_dois.iter().take(5).cloned().collect();
    let dropped_v1_ho: BTreeSet<String> = p_v1.holdout_dois.iter().take(7).cloned().collect();

    let mut dois_v2: Vec<String> = dois_v1
        .iter()
        .filter(|d| !dropped_v1_dev.contains(*d) && !dropped_v1_ho.contains(*d))
        .cloned()
        .collect();
    for i in 0..50 {
        dois_v2.push(format!("10.7910/dvn/v3test_v2_{i:03}"));
    }

    let p_v2 = LockedPartition::build_with_cohort(&dois_v2, TEST_SPLIT_SALT, "v2", Some(&p_v1))
        .expect("build v2 from v1");
    assert_eq!(p_v2.baseline_missing_dev_count, 5);
    assert_eq!(p_v2.baseline_missing_holdout_count, 7);

    // Regression 1: building v3 from (v1 U v2) with ZERO genuinely new papers MUST classify
    // all 12 requalified v1 papers as `v1` and record 0 `v3_fresh` Dev and 0 `v3_fresh` Hold-Out.
    let mut dois_v1_union_v2 = dois_v2.clone();
    dois_v1_union_v2.extend(dropped_v1_dev.iter().cloned());
    dois_v1_union_v2.extend(dropped_v1_ho.iter().cloned());
    let p_v3_no_new = LockedPartition::build_v3_with_baselines(
        &dois_v1_union_v2,
        TEST_SPLIT_SALT,
        &p_v1,
        &p_v2,
        false,
    )
    .expect("build v3 from v1 U v2");
    assert_eq!(p_v3_no_new.v3_fresh_dev_count, 0);
    assert_eq!(p_v3_no_new.v3_fresh_holdout_count, 0);
    assert_eq!(p_v3_no_new.v1_dev_count, p_v1.dev_dois.len());
    assert_eq!(p_v3_no_new.v1_holdout_count, p_v1.holdout_dois.len());
    assert_eq!(p_v3_no_new.v2_fresh_dev_count, p_v2.v2_fresh_dev_count);
    assert_eq!(
        p_v3_no_new.v2_fresh_holdout_count,
        p_v2.v2_fresh_holdout_count
    );
    assert_eq!(p_v3_no_new.baseline_missing_dev_count, 0);
    assert_eq!(p_v3_no_new.baseline_missing_holdout_count, 0);

    // Regression 2: non-proportional v1/v2 subset (10 v1 Dev + 20 v2_fresh Dev) MUST record
    // exact counts (10 and 20, NOT min()-estimated counts) and fail closed when drops disallowed.
    let v1_dev_set: BTreeSet<String> = p_v1.dev_dois.iter().cloned().collect();
    let v2_fresh_dev_list: Vec<String> = p_v2
        .dev_dois
        .iter()
        .filter(|d| !v1_dev_set.contains(*d))
        .cloned()
        .collect();
    assert!(v2_fresh_dev_list.len() >= 20);
    let mut subset_dois: Vec<String> = p_v1.dev_dois.iter().take(10).cloned().collect();
    subset_dois.extend(v2_fresh_dev_list.iter().take(20).cloned());
    subset_dois.extend(p_v2.holdout_dois.iter().skip(3).cloned());

    let drop_err = LockedPartition::build_v3_with_baselines(
        &subset_dois,
        TEST_SPLIT_SALT,
        &p_v1,
        &p_v2,
        false,
    )
    .expect_err("baseline loss with allow_baseline_drops=false must fail closed");
    assert!(
        drop_err.contains("BASELINE LOSS"),
        "expected BASELINE LOSS error, got: {drop_err}"
    );

    let p_v3_drops =
        LockedPartition::build_v3_with_baselines(&subset_dois, TEST_SPLIT_SALT, &p_v1, &p_v2, true)
            .expect("allow_baseline_drops=true records exact loss counts");
    assert_eq!(p_v3_drops.v1_dev_count, 10);
    assert_eq!(p_v3_drops.v2_fresh_dev_count, 20);
    assert_eq!(p_v3_drops.v3_fresh_dev_count, 0);
    assert_eq!(p_v3_drops.baseline_missing_holdout_count, 3);
    assert_eq!(
        p_v3_drops.baseline_missing_dev_count,
        p_v2.dev_dois
            .iter()
            .filter(|d| !subset_dois.contains(*d))
            .count()
    );
    assert!(p_v3_drops.baseline_missing_dev_count > 0);
    let p_v3_drops_redacted = p_v3_drops.redacted();
    assert_eq!(
        p_v3_drops_redacted.baseline_missing_dev_count,
        p_v3_drops.baseline_missing_dev_count
    );
    assert_eq!(p_v3_drops_redacted.baseline_missing_holdout_count, 3);

    // Full additive v3 with 60 genuinely fresh papers.
    let mut dois_v3 = dois_v1_union_v2.clone();
    for i in 0..60 {
        dois_v3.push(format!("10.60572/wb-v3test_{i:03}"));
    }
    let p_v3 =
        LockedPartition::build_v3_with_baselines(&dois_v3, TEST_SPLIT_SALT, &p_v1, &p_v2, false)
            .expect("build full v3");
    assert_eq!(p_v3.cohort_version, "v3");
    assert_eq!(p_v3.v1_dev_count, p_v1.dev_dois.len());
    assert_eq!(p_v3.v2_fresh_dev_count, p_v2.v2_fresh_dev_count);
    assert!(p_v3.v3_fresh_dev_count > 0);
    assert_eq!(
        p_v3.v1_dev_count + p_v3.v2_fresh_dev_count + p_v3.v3_fresh_dev_count,
        p_v3.dev_dois.len()
    );
    assert_eq!(p_v3.v1_holdout_dois, p_v1.holdout_dois);
    assert_eq!(p_v3.v2_fresh_holdout_dois, p_v2.v2_fresh_holdout_dois);
    assert!(p_v3.v3_fresh_holdout_count > 0);
    assert_eq!(
        p_v3.v1_holdout_count + p_v3.v2_fresh_holdout_count + p_v3.v3_fresh_holdout_count,
        p_v3.holdout_dois.len()
    );
    p_v3.validate_cohort_provenance("p_v3")
        .expect("valid v3 provenance");

    for d in &p_v2.dev_dois {
        assert_eq!(p_v3.split_of(d), Some(Split::Dev));
    }
    for h in &p_v2.holdout_dois {
        assert_eq!(p_v3.split_of(h), Some(Split::HoldOut));
        assert!(!p_v3.v3_fresh_holdout_dois.contains(h));
    }

    // Fail-closed cohort & baseline guards (including P2-8: reject v4).
    assert!(
        LockedPartition::build_with_cohort(&dois_v3, TEST_SPLIT_SALT, "v3", Some(&p_v2)).is_err(),
        "build_with_cohort must direct v3 to build_v3_with_baselines"
    );
    assert!(
        LockedPartition::build_with_cohort(&dois_v3, TEST_SPLIT_SALT, "v4", Some(&p_v2)).is_err(),
        "v4 must fail closed"
    );
    let mut bad_v4 = p_v3.clone();
    bad_v4.cohort_version = "v4".to_string();
    assert!(bad_v4.validate_cohort_provenance("bad_v4").is_err());
    assert!(
        LockedPartition::build_v3_with_baselines(&dois_v3, "other-salt", &p_v1, &p_v2, false)
            .is_err(),
        "salt mismatch must fail closed"
    );
    assert!(
        LockedPartition::build_v3_with_baselines(
            &dois_v3,
            TEST_SPLIT_SALT,
            &p_v1.redacted(),
            &p_v2,
            false
        )
        .is_err(),
        "redacted v1 baseline must fail closed"
    );
    assert!(
        LockedPartition::build_v3_with_baselines(
            &dois_v3,
            TEST_SPLIT_SALT,
            &p_v1,
            &p_v2.redacted(),
            false
        )
        .is_err(),
        "redacted v2 baseline must fail closed"
    );
    assert!(
        LockedPartition::build_v3_with_baselines(&dois_v3, TEST_SPLIT_SALT, &p_v2, &p_v2, false)
            .is_err(),
        "wrong v1 baseline cohort must fail closed"
    );

    // v1 baseline missing 10 Dev papers must fail v1/v2 Dev overlap cross-check
    // instead of silently relabeling those 10 papers as `v2_fresh`.
    let partial_v1_dois: Vec<String> = p_v1
        .dev_dois
        .iter()
        .skip(10)
        .chain(p_v1.holdout_dois.iter())
        .cloned()
        .collect();
    let partial_v1 = LockedPartition::build(&partial_v1_dois, TEST_SPLIT_SALT);
    let dev_mismatch_err = LockedPartition::build_v3_with_baselines(
        &dois_v3,
        TEST_SPLIT_SALT,
        &partial_v1,
        &p_v2,
        false,
    )
    .expect_err("partial v1 Dev baseline must fail v1/v2 Dev overlap cross-check");
    assert!(
        dev_mismatch_err.contains("Dev baseline mismatch"),
        "expected Dev baseline mismatch error, got: {dev_mismatch_err}"
    );

    // Poisoned v2 baseline with Hold-Out DOI injected into dev_dois must fail closed.
    let mut poisoned_v2 = p_v2.clone();
    let sample_ho = p_v2.holdout_dois[0].clone();
    poisoned_v2.dev_dois.push(sample_ho);
    poisoned_v2.dev_dois.sort();
    poisoned_v2.qualified_total += 1;
    poisoned_v2.v2_fresh_dev_count += 1;
    assert!(
        LockedPartition::build_v3_with_baselines(
            &dois_v3,
            TEST_SPLIT_SALT,
            &p_v1,
            &poisoned_v2,
            false
        )
        .is_err(),
        "poisoned baseline with Hold-Out DOI in dev_dois must fail closed"
    );

    // Tampered v3 fields on a v2 partition must fail validate_cohort_provenance.
    let mut bad_v2 = p_v2.clone();
    bad_v2.v3_fresh_dev_count = 1;
    assert!(bad_v2.validate_cohort_provenance("bad_v2").is_err());

    // Redacted report MUST scrub EVERY v1, v2_fresh, AND v3_fresh Hold-Out DOI while rendering
    // aggregate counts and baseline-drop counts cleanly.
    let report = CraterReport {
        schema_version: 1,
        threads: 1,
        tier_a: None,
        qualification: Some(QualificationReport {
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
                    ref_cache_key: Some(format!("key_{}", doi_slug(d))),
                    mechanical_transforms: Vec::new(),
                    missing_command_hint: Some(d.clone()),
                })
                .collect(),
        }),
        dev: None,
        blind_holdout: None,
    };
    let safe = report.redacted();
    let safe_json = serde_json::to_string(&safe).unwrap();
    let safe_md = render_crater_markdown(&safe);
    for h in &p_v3.holdout_dois {
        assert!(
            !safe_json.contains(h) && !safe_json.contains(&doi_slug(h)),
            "Hold-Out DOI {h} leaked into redacted v3 JSON"
        );
        assert!(
            !safe_md.contains(h) && !safe_md.contains(&doi_slug(h)),
            "Hold-Out DOI {h} leaked into redacted v3 Markdown"
        );
    }
    let red_part = &safe.qualification.as_ref().unwrap().partition;
    assert!(red_part.holdout_dois.is_empty());
    assert!(red_part.v1_holdout_dois.is_empty());
    assert!(red_part.v2_fresh_holdout_dois.is_empty());
    assert!(red_part.v3_fresh_holdout_dois.is_empty());
    assert_eq!(red_part.v1_holdout_count, p_v3.v1_holdout_count);
    assert_eq!(red_part.v2_fresh_holdout_count, p_v3.v2_fresh_holdout_count);
    assert_eq!(red_part.v3_fresh_holdout_count, p_v3.v3_fresh_holdout_count);
    assert!(safe_md.contains("Cohort: `v3`"));
    assert!(safe_md.contains(&format!("v3-fresh={}", p_v3.v3_fresh_holdout_count)));

    // Markdown also renders non-zero baseline drops without leaking identifiers.
    let drop_report = CraterReport {
        schema_version: 1,
        threads: 1,
        tier_a: None,
        qualification: Some(QualificationReport {
            schema_version: 1,
            total_sampled: subset_dois.len(),
            qualified_count: subset_dois.len(),
            taxonomy_counts: BTreeMap::new(),
            licenses: BTreeMap::new(),
            partition: p_v3_drops.clone(),
            records: Vec::new(),
        }),
        dev: None,
        blind_holdout: None,
    };
    let drop_md = render_crater_markdown(&drop_report.redacted());
    assert!(
        drop_md.contains("baseline missing Dev=") && drop_md.contains("Hold-Out=3"),
        "expected baseline missing counts in markdown, got:\n{drop_md}"
    );

    // CLI `qualify --cohort v3` without BOTH read-only baselines MUST fail closed cleanly.
    let cli_out = Command::new(env!("CARGO_BIN_EXE_rustata-crater"))
        .env(ENV_CRATER_SPLIT_SALT, TEST_SPLIT_SALT)
        .args(["qualify", "--cohort", "v3"])
        .output()
        .expect("run rustata-crater binary");
    assert!(
        !cli_out.status.success(),
        "qualify --cohort v3 without baselines must fail closed"
    );
    let stderr = String::from_utf8_lossy(&cli_out.stderr);
    assert!(
        stderr.contains("--v1-partition") && stderr.contains("--v2-partition"),
        "unexpected stderr for qualify --cohort v3 without baselines: {stderr}"
    );
}

#[test]
fn osf_v2_connector_firewall_exclusions_incomplete_discard_and_ssrf_guard() {
    // OSF high-yield queries must never query `registrations`.
    assert!(
        !HIGH_YIELD_OSF_QUERIES
            .iter()
            .any(|(kind, _, _)| *kind == "registrations"),
        "OSF registrations must be excluded to prevent identical-content Hold-Out firewall straddling"
    );

    let base_holder: Arc<Mutex<String>> = Arc::new(Mutex::new(String::new()));
    let base_for_handler = Arc::clone(&base_holder);

    let srv = MockServer::start(move |_method, target, _auth| {
        let base = base_for_handler.lock().unwrap().clone();
        if target.starts_with("/nodes/?filter[description]=stata") {
            MockReply::ok_json(
                r#"{
                    "data": [
                        {
                            "id": "abcde",
                            "type": "nodes",
                            "attributes": {"title": "OSF Stata Econ Study", "date_created": "2025-04-12T10:00:00", "registration": false, "fork": false},
                            "embeds": {
                                "license": {"data": {"attributes": {"name": "CC-By Attribution 4.0 International"}}},
                                "identifiers": {"data": [{"attributes": {"category": "doi", "value": "10.17605/OSF.IO/ABCDE"}}]}
                            }
                        },
                        {
                            "id": "reg01",
                            "type": "nodes",
                            "attributes": {"title": "OSF Registration Copy", "registration": true, "fork": false},
                            "embeds": {
                                "identifiers": {"data": [{"attributes": {"category": "doi", "value": "10.17605/OSF.IO/REG01"}}]}
                            }
                        },
                        {
                            "id": "fork01",
                            "type": "nodes",
                            "attributes": {"title": "OSF Fork Copy", "registration": false, "fork": true},
                            "embeds": {
                                "identifiers": {"data": [{"attributes": {"category": "doi", "value": "10.17605/OSF.IO/FORK01"}}]}
                            }
                        },
                        {
                            "id": "comp01",
                            "type": "nodes",
                            "attributes": {"title": "OSF Component Child", "registration": false, "fork": false},
                            "relationships": {
                                "parent": {"data": {"id": "abcde", "type": "nodes"}},
                                "root": {"data": {"id": "abcde", "type": "nodes"}}
                            },
                            "embeds": {
                                "identifiers": {"data": [{"attributes": {"category": "doi", "value": "10.17605/OSF.IO/COMP01"}}]}
                            }
                        },
                        {
                            "id": "suberr",
                            "type": "nodes",
                            "attributes": {"title": "OSF Subfolder 403", "registration": false, "fork": false}
                        },
                        {
                            "id": "dl404",
                            "type": "nodes",
                            "attributes": {"title": "OSF Missing Data 404", "registration": false, "fork": false}
                        },
                        {
                            "id": "nodata1",
                            "type": "nodes",
                            "attributes": {"title": "Code only OSF", "date_created": "2024-01-01T00:00:00"}
                        }
                    ],
                    "links": {"next": "http://evil.example.org/ssrf-trap"}
                }"#,
            )
        } else if target.starts_with("/nodes/abcde/files/osfstorage/")
            && !target.contains("/folder_code/")
        {
            MockReply::ok_json(format!(
                r#"{{
                    "data": [
                        {{
                            "attributes": {{"kind": "folder", "name": "01_code"}},
                            "relationships": {{"files": {{"links": {{"related": {{"href": "{base}/nodes/abcde/files/osfstorage/folder_code/"}}}}}}}}
                        }},
                        {{
                            "attributes": {{"kind": "file", "name": "panel.dta", "size": 16}},
                            "links": {{"download": "{base}/dl/panel.dta"}}
                        }}
                    ]
                }}"#
            ))
        } else if target.starts_with("/nodes/abcde/files/osfstorage/folder_code/") {
            MockReply::ok_json(format!(
                r#"{{
                    "data": [
                        {{
                            "attributes": {{"kind": "file", "name": "main.do", "size": 24}},
                            "links": {{"download": "{base}/dl/main.do"}}
                        }}
                    ]
                }}"#
            ))
        } else if target.starts_with("/nodes/suberr/files/osfstorage/")
            && !target.contains("/private_dir/")
        {
            MockReply::ok_json(format!(
                r#"{{
                    "data": [
                        {{
                            "attributes": {{"kind": "folder", "name": "private_dir"}},
                            "relationships": {{"files": {{"links": {{"related": {{"href": "{base}/nodes/suberr/files/osfstorage/private_dir/"}}}}}}}}
                        }},
                        {{
                            "attributes": {{"kind": "file", "name": "main.do", "size": 10}},
                            "links": {{"download": "{base}/dl/main.do"}}
                        }},
                        {{
                            "attributes": {{"kind": "file", "name": "panel.dta", "size": 16}},
                            "links": {{"download": "{base}/dl/panel.dta"}}
                        }}
                    ]
                }}"#
            ))
        } else if target.starts_with("/nodes/suberr/files/osfstorage/private_dir/") {
            MockReply::status_json("403 Forbidden", r#"{"error":"forbidden"}"#)
        } else if target.starts_with("/nodes/dl404/files/osfstorage/") {
            MockReply::ok_json(format!(
                r#"{{
                    "data": [
                        {{
                            "attributes": {{"kind": "file", "name": "main.do", "size": 10}},
                            "links": {{"download": "{base}/dl/main.do"}}
                        }},
                        {{
                            "attributes": {{"kind": "file", "name": "missing.dta", "size": 16}},
                            "links": {{"download": "{base}/dl/missing.dta"}}
                        }}
                    ]
                }}"#
            ))
        } else if target.starts_with("/nodes/nodata1/files/osfstorage/") {
            MockReply::ok_json(format!(
                r#"{{
                    "data": [
                        {{
                            "attributes": {{"kind": "file", "name": "only.do", "size": 10}},
                            "links": {{"download": "{base}/dl/only.do"}}
                        }}
                    ]
                }}"#
            ))
        } else if target.starts_with("/nodes/reg01/")
            || target.starts_with("/nodes/fork01/")
            || target.starts_with("/nodes/comp01/")
        {
            panic!(
                "registration, fork, or sub-component OSF node must never have its files listed: {target}"
            );
        } else if target == "/dl/main.do" {
            MockReply::ok_text("use panel.dta, clear\n")
        } else if target == "/dl/panel.dta" {
            MockReply::ok_bytes(b"FAKE_DTA_PAYLOAD".to_vec())
        } else {
            MockReply::status_json("404 Not Found", r#"{"error":"not found"}"#)
        }
    });
    *base_holder.lock().unwrap() = srv.base_url();

    let tmp = tempfile::tempdir().unwrap();
    // A leftover manifest-less directory at the deposit target must be reclaimed
    // automatically instead of silently blocking re-ingestion forever.
    let stale_dep = tmp.path().join(doi_slug("10.17605/osf.io/abcde"));
    std::fs::create_dir_all(&stale_dep).unwrap();
    std::fs::write(stale_dep.join("stale.tmp"), b"leftover").unwrap();

    let cfg = IngestConfig {
        max_deposits: 5,
        delay_ms: 0,
        max_deposit_mb: 10,
        query: "stata".into(),
        include_dataverse: false,
        include_zenodo: false,
        include_osf: true,
        include_dryad: false,
        include_worldbank: false,
        osf_base_url: Some(srv.base_url()),
        ..Default::default()
    };

    let s1 = ingest_public_deposits(tmp.path(), true, &cfg).expect("osf ingest");
    assert_eq!(s1.deposits_fetched, 1);
    assert_eq!(s1.deposits_skipped_no_data, 1);
    assert_eq!(
        s1.deposits_skipped_incomplete, 2,
        "suberr (403 subfolder) and dl404 (404 file) must both be discarded as incomplete"
    );

    let dep = tmp.path().join(doi_slug("10.17605/osf.io/abcde"));
    let manifest: DepositManifest =
        serde_json::from_str(&std::fs::read_to_string(dep.join("manifest.json")).unwrap()).unwrap();
    assert_eq!(manifest.source, ArchiveSource::Osf);
    assert_eq!(manifest.license, LicenseKind::CcBy);
    assert_eq!(manifest.year, Some(2025));
    assert!(dep.join("01_code/main.do").is_file());
    assert!(dep.join("panel.dta").is_file());
    assert!(
        !dep.join("stale.tmp").exists(),
        "stale leftover files in reclaimed manifest-less dir must be replaced"
    );

    // Neither incomplete nor excluded nodes may publish a manifest.
    assert!(!tmp.path().join(doi_slug("10.17605/osf.io/suberr")).exists());
    assert!(!tmp.path().join(doi_slug("10.17605/osf.io/dl404")).exists());
    assert!(!tmp.path().join(doi_slug("10.17605/osf.io/reg01")).exists());
    assert!(!tmp.path().join(doi_slug("10.17605/osf.io/fork01")).exists());
    assert!(!tmp.path().join(doi_slug("10.17605/osf.io/comp01")).exists());

    // Staging dirs must live nested under `.staging/`, leaving zero leftover entries.
    let top_entries: Vec<String> = std::fs::read_dir(tmp.path())
        .unwrap()
        .filter_map(Result::ok)
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect();
    assert!(
        !top_entries.iter().any(|n| n.starts_with(".stage.")),
        "staging directories must not be top-level siblings in out_root: {top_entries:?}"
    );
    if tmp.path().join(".staging").is_dir() {
        assert_eq!(
            std::fs::read_dir(tmp.path().join(".staging"))
                .unwrap()
                .count(),
            0,
            "no leftover staging directories may remain after commit/discard"
        );
    }

    // Foreign-origin links.next must never be followed.
    assert!(
        !srv.recorded_paths().iter().any(|p| p.contains("ssrf-trap")),
        "SSRF trap URL was requested"
    );

    // Re-running skips existing cleanly.
    let s2 = ingest_public_deposits(tmp.path(), true, &cfg).expect("osf ingest 2");
    assert_eq!(s2.deposits_fetched, 0);
    assert!(s2.deposits_skipped_existing >= 1);
}

#[test]
fn dryad_v2_connector_auth_pagination_truncation_and_quota_spillover() {
    let srv = MockServer::start(move |_method, target, auth| {
        if target.starts_with("/api/v2/search?") {
            if auth == Some("Bearer expired-token") {
                return MockReply::status_json("401 Unauthorized", r#"{"error":"expired token"}"#);
            }
            MockReply::ok_json(
                r#"{
                    "_embedded": {
                        "stash:datasets": [
                            {
                                "identifier": "doi:10.5061/dryad.truncated",
                                "title": "Dryad Over-10-Pages Study",
                                "publicationDate": "2024-09-01",
                                "license": "https://spdx.org/licenses/CC0-1.0.html",
                                "_links": {"stash:version": {"href": "/api/v2/versions/99"}}
                            },
                            {
                                "identifier": "doi:10.5061/dryad.mock001",
                                "title": "Dryad Stata Study",
                                "publicationDate": "2024-09-01",
                                "license": "https://spdx.org/licenses/CC0-1.0.html",
                                "_links": {"stash:version": {"href": "/api/v2/versions/10"}}
                            }
                        ]
                    },
                    "_links": {}
                }"#,
            )
        } else if target == "/api/v2/versions/99" {
            MockReply::ok_json(
                r#"{"_links": {"stash:files": {"href": "/api/v2/versions/99/files?page=1"}}}"#,
            )
        } else if let Some(pg_str) = target.strip_prefix("/api/v2/versions/99/files?page=") {
            let pg: usize = pg_str.parse().unwrap_or(1);
            // 11 pages of 20 files = 220 files; page 10 still has a `next` link to page 11.
            let files: Vec<String> = (0..20)
                .map(|i| {
                    let idx = (pg - 1) * 20 + i;
                    let name = if idx == 0 {
                        "main.do".to_string()
                    } else {
                        format!("part_{idx:03}.dta")
                    };
                    format!(
                        r#"{{"path": "{name}", "size": 10, "_links": {{"stash:download": {{"href": "/api/v2/files/999/download"}}}}}}"#
                    )
                })
                .collect();
            let next_link = if pg < 11 {
                format!(
                    r#""next": {{"href": "/api/v2/versions/99/files?page={}"}}"#,
                    pg + 1
                )
            } else {
                String::new()
            };
            MockReply::ok_json(format!(
                r#"{{"_embedded": {{"stash:files": [{}]}}, "_links": {{{next_link}}}}}"#,
                files.join(",")
            ))
        } else if target == "/api/v2/versions/10" {
            MockReply::ok_json(
                r#"{"_links": {"stash:files": {"href": "/api/v2/versions/10/files"}}}"#,
            )
        } else if target == "/api/v2/versions/10/files" {
            MockReply::ok_json(
                r#"{
                    "_embedded": {
                        "stash:files": [
                            {"path": "analysis.do", "size": 18, "_links": {"stash:download": {"href": "/api/v2/files/1/download"}}},
                            {"path": "data.csv", "size": 12, "_links": {"stash:download": {"href": "/api/v2/files/2/download"}}}
                        ]
                    },
                    "_links": {}
                }"#,
            )
        } else if target == "/api/v2/files/1/download" {
            if auth == Some("Bearer dryad-test-token") {
                MockReply::ok_text("import delimited data.csv\n")
            } else {
                MockReply::status_json(
                    "401 Unauthorized",
                    r#"{"error":"Unauthorized, must have current bearer token"}"#,
                )
            }
        } else if target == "/api/v2/files/2/download" {
            if auth == Some("Bearer dryad-test-token") {
                MockReply::ok_text("x,y\n1,2\n")
            } else {
                MockReply::status_json(
                    "401 Unauthorized",
                    r#"{"error":"Unauthorized, must have current bearer token"}"#,
                )
            }
        } else {
            MockReply::status_json("404 Not Found", r#"{"error":"not found"}"#)
        }
    });

    // 1. Missing or empty explicit `--dryad-token-file` MUST fail with an explicit error.
    let tmp_bad = tempfile::tempdir().unwrap();
    let cfg_missing_tok = IngestConfig {
        max_deposits: 3,
        delay_ms: 0,
        include_dataverse: false,
        include_zenodo: false,
        include_osf: false,
        include_dryad: true,
        include_worldbank: false,
        dryad_token_file: Some(tmp_bad.path().join("does-not-exist.tok")),
        dryad_base_url: Some(srv.base_url()),
        ..Default::default()
    };
    assert!(
        ingest_public_deposits(tmp_bad.path(), true, &cfg_missing_tok).is_err(),
        "unreadable --dryad-token-file must return Err"
    );
    let empty_tok = tmp_bad.path().join("empty.tok");
    std::fs::write(&empty_tok, "   \n").unwrap();
    let cfg_empty_tok = IngestConfig {
        dryad_token_file: Some(empty_tok),
        ..cfg_missing_tok
    };
    assert!(
        ingest_public_deposits(tmp_bad.path(), true, &cfg_empty_tok).is_err(),
        "empty --dryad-token-file must return Err"
    );

    // 2. Without token: gracefully skips on 401 and leaves zero committed deposits.
    let tmp_unauth = tempfile::tempdir().unwrap();
    let cfg_unauth = IngestConfig {
        max_deposits: 3,
        delay_ms: 0,
        max_deposit_mb: 10,
        include_dataverse: false,
        include_zenodo: false,
        include_osf: false,
        include_dryad: true,
        include_worldbank: false,
        dryad_base_url: Some(srv.base_url()),
        ..Default::default()
    };
    let s_unauth = ingest_public_deposits(tmp_unauth.path(), true, &cfg_unauth).expect("401 skip");
    assert_eq!(s_unauth.deposits_fetched, 0);
    assert!(
        !tmp_unauth
            .path()
            .join(doi_slug("10.5061/dryad.mock001"))
            .exists()
    );

    // 3. With valid bearer token: P1-2 truncated 11-page dataset MUST be discarded (never
    //    published!), while the complete dataset downloads cleanly.
    let tmp_auth = tempfile::tempdir().unwrap();
    let tok_file = tmp_auth.path().join("dryad.tok");
    std::fs::write(&tok_file, "dryad-test-token\n").unwrap();
    let out_dir = tmp_auth.path().join("tier-b");
    let cfg_auth = IngestConfig {
        max_deposits: 3,
        delay_ms: 0,
        max_deposit_mb: 10,
        include_dataverse: false,
        include_zenodo: false,
        include_osf: false,
        include_dryad: true,
        include_worldbank: false,
        dryad_token_file: Some(tok_file),
        dryad_base_url: Some(srv.base_url()),
        ..Default::default()
    };
    let s_auth = ingest_public_deposits(&out_dir, true, &cfg_auth).expect("dryad auth ingest");
    assert_eq!(s_auth.deposits_fetched, 1);
    assert_eq!(
        s_auth.deposits_skipped_too_large, 1,
        "11-page Dryad dataset must be skipped as truncated/too_large"
    );
    assert!(!out_dir.join(doi_slug("10.5061/dryad.truncated")).exists());
    let dep = out_dir.join(doi_slug("10.5061/dryad.mock001"));
    let manifest: DepositManifest =
        serde_json::from_str(&std::fs::read_to_string(dep.join("manifest.json")).unwrap()).unwrap();
    assert_eq!(manifest.source, ArchiveSource::Dryad);
    assert_eq!(manifest.license, LicenseKind::Cc0);
    assert_eq!(manifest.year, Some(2024));
    assert!(dep.join("analysis.do").is_file());
    assert!(dep.join("data.csv").is_file());

    // 4. Multi-pass quota spillover when Dryad returns 401 on search & OSF returns
    //    0 deposits, while World Bank holds 4 deposits and max_deposits == 4.
    let wb_zip = make_zip_bytes(&[
        ("master.do", b"use d.dta, clear\n"),
        ("d.dta", b"WB_SPILLOVER_DTA"),
    ]);
    let wb_base_holder: Arc<Mutex<String>> = Arc::new(Mutex::new(String::new()));
    let wb_base_c = Arc::clone(&wb_base_holder);
    let wb_zip_c = wb_zip.clone();
    let wb_srv = MockServer::start(move |_method, target, _auth| {
        let base = wb_base_c.lock().unwrap().clone();
        if target.starts_with("/index.php/api/catalog/search") {
            let rows: Vec<String> = (1..=4)
                .map(|i| {
                    format!(
                        r#"{{"id": "{i}", "idno": "RR_SPILL_{i}", "doi": "https://doi.org/10.60572/wb-spill-{i}", "title": "Spill {i}", "year_start": "2024"}}"#
                    )
                })
                .collect();
            MockReply::ok_json(format!(
                r#"{{"result": {{"found": "4", "rows": [{}]}}}}"#,
                rows.join(",")
            ))
        } else if let Some(idno) = target.strip_prefix("/index.php/api/catalog/resources/") {
            MockReply::ok_json(format!(
                r#"{{"status": "success", "resources": [{{"filename": "pkg.zip", "is_url": "0", "url": "{base}/dl/{idno}.zip"}}]}}"#
            ))
        } else if target.starts_with("/dl/RR_SPILL_") {
            MockReply::ok_bytes(wb_zip_c.clone())
        } else if target.starts_with("/index.php/api/catalog/RR_SPILL_") {
            MockReply::ok_json(r#"{"dataset": {"metadata": {"project_desc": {}}}}"#)
        } else {
            MockReply::status_json("404 Not Found", r#"{}"#)
        }
    });
    *wb_base_holder.lock().unwrap() = wb_srv.base_url();

    let empty_osf_srv = MockServer::start(|_m, _t, _a| MockReply::ok_json(r#"{"data": []}"#));

    let tmp_spill = tempfile::tempdir().unwrap();
    let exp_tok = tmp_spill.path().join("expired.tok");
    std::fs::write(&exp_tok, "expired-token\n").unwrap();
    let spill_out = tmp_spill.path().join("tier-b");
    let cfg_spill = IngestConfig {
        max_deposits: 4,
        delay_ms: 0,
        max_deposit_mb: 10,
        include_dataverse: false,
        include_zenodo: false,
        include_worldbank: true,
        include_dryad: true,
        include_osf: true,
        worldbank_base_url: Some(wb_srv.base_url()),
        dryad_base_url: Some(srv.base_url()),
        dryad_token_file: Some(exp_tok),
        osf_base_url: Some(empty_osf_srv.base_url()),
        ..Default::default()
    };
    let s_spill = ingest_public_deposits(&spill_out, true, &cfg_spill).expect("spillover ingest");
    assert_eq!(
        s_spill.deposits_fetched, 4,
        "unmet quota from empty OSF + 401 Dryad must spill back to World Bank"
    );
}

#[test]
fn worldbank_connector_head_cap_zip_budget_incomplete_and_url_guards() {
    // SSRF and StataCorp URL guard regressions (mapped IPv6, Tailscale/CGNAT, trailing dots,
    // userinfo, non-HTTPS).
    for bad in [
        "https://[::ffff:127.0.0.1]/a",
        "https://[::ffff:10.0.0.1]/a",
        "https://[2002:7f00:0001::1]/a",
        "https://[64:ff9b::127.0.0.1]/a",
        "https://[64:ff9b:1::1]/a",
        "https://[fec0::1]/a",
        "https://192.0.0.1/a",
        "https://100.64.0.1/a",
        "https://100.127.255.254/a",
        "https://localhost./a",
        "https://sub.localhost./a",
        "https://127.0.0.1/a",
        "https://169.254.169.254/latest/meta-data",
        "https://user:pass@example.org/a",
        "http://example.org/a",
    ] {
        assert!(
            !is_allowed_download_url(bad, false),
            "is_allowed_download_url must reject {bad}"
        );
        assert!(
            !is_allowed_stage_url(bad, false),
            "is_allowed_stage_url must reject {bad}"
        );
    }
    for bad_stage in [
        "https://www.stata.com./updates/a.ado",
        "https://www.stata.com/users/vwiggins/a.pkg",
        "https://www.stata-press.com./data/r19/auto.dta",
        "https://stata.com./foo",
    ] {
        assert!(
            !is_allowed_stage_url(bad_stage, false),
            "is_allowed_stage_url must reject StataCorp host {bad_stage}"
        );
    }
    assert!(is_allowed_download_url(
        "https://reproducibility.worldbank.org/index.php/catalog/1",
        false
    ));
    assert!(is_allowed_stage_url(
        "https://www.stata-journal.com/software/sj5-4/dm88_1.pkg",
        false
    ));

    let zip_ok = make_zip_bytes(&[
        ("code/master.do", b"use data/sample.dta, clear\n"),
        ("data/sample.dta", b"WB_DTA_BYTES"),
    ]);
    // A second zip in the same deposit also containing `code/master.do` must NOT
    // overwrite the first copy; it must unpack into a collision-free `__zip_appendix/` subdirectory.
    let zip_appendix = make_zip_bytes(&[
        ("code/master.do", b"display \"appendix copy\"\n"),
        ("data/extra.dta", b"APPENDIX_DTA"),
    ]);
    // Tiny compressed zip whose uncompressed payload (7 MiB) exceeds max_deposit_mb=1 * 6 = 6 MiB.
    let big_zeros = vec![0u8; 7 * 1024 * 1024];
    let zip_over_unpack = make_zip_bytes(&[
        ("code/master.do", b"use data/huge.dta, clear\n"),
        ("data/huge.dta", &big_zeros),
    ]);
    assert!(
        zip_over_unpack.len() < 50_000,
        "test zip should be small compressed so it passes download cap and hits unpack budget"
    );

    let zip_ok_c = zip_ok.clone();
    let zip_app_c = zip_appendix.clone();
    let zip_over_c = zip_over_unpack.clone();
    let base_holder: Arc<Mutex<String>> = Arc::new(Mutex::new(String::new()));
    let base_for_handler = Arc::clone(&base_holder);

    let srv = MockServer::start(move |method, target, _auth| {
        let base = base_for_handler.lock().unwrap().clone();
        if target.starts_with("/index.php/api/catalog/search") {
            MockReply::ok_json(
                r#"{
                    "result": {
                        "found": "4",
                        "rows": [
                            {"id": "7", "idno": "RR_WLD_2024_TEST_v01", "doi": "https://doi.org/10.60572/wb-test-1", "title": "WB Stata Package", "year_start": "2024"},
                            {"id": "8", "idno": "RR_WLD_2024_BIG_v01", "doi": "https://doi.org/10.60572/wb-big-2", "title": "Oversized WB Package", "year_start": "2024"},
                            {"id": "9", "idno": "RR_WLD_2024_BOMB_v01", "doi": "https://doi.org/10.60572/wb-bomb-3", "title": "Over-Unpack WB Zip", "year_start": "2024"},
                            {"id": "10", "idno": "RR_WLD_2024_MISS_v01", "doi": "https://doi.org/10.60572/wb-miss-4", "title": "Partial 404 WB Package", "year_start": "2024"}
                        ]
                    }
                }"#,
            )
        } else if target == "/index.php/api/catalog/resources/RR_WLD_2024_TEST_v01" {
            MockReply::ok_json(format!(
                r#"{{
                    "status": "success",
                    "resources": [
                        {{"filename": "README.pdf", "is_url": "0", "url": "{base}/catalog/7/download/1/README.pdf"}},
                        {{"filename": "external.zip", "is_url": "1", "url": "{base}/catalog/7/download/2/external.zip"}},
                        {{"filename": "bundle.zip", "is_url": "0", "url": "{base}/catalog/7/download/3/bundle.zip"}},
                        {{"filename": "appendix.zip", "is_url": "0", "url": "{base}/catalog/7/download/4/appendix.zip"}}
                    ]
                }}"#
            ))
        } else if target == "/index.php/api/catalog/resources/RR_WLD_2024_BIG_v01" {
            MockReply::ok_json(format!(
                r#"{{
                    "status": "success",
                    "resources": [
                        {{"filename": "huge.zip", "is_url": "0", "url": "{base}/catalog/8/download/9/huge.zip"}}
                    ]
                }}"#
            ))
        } else if target == "/index.php/api/catalog/resources/RR_WLD_2024_BOMB_v01" {
            MockReply::ok_json(format!(
                r#"{{
                    "status": "success",
                    "resources": [
                        {{"filename": "unpack_over.zip", "is_url": "0", "url": "{base}/catalog/9/download/1/unpack_over.zip"}}
                    ]
                }}"#
            ))
        } else if target == "/index.php/api/catalog/resources/RR_WLD_2024_MISS_v01" {
            MockReply::ok_json(format!(
                r#"{{
                    "status": "success",
                    "resources": [
                        {{"filename": "ok.do", "is_url": "0", "url": "{base}/catalog/10/download/1/ok.do"}},
                        {{"filename": "missing.dta", "is_url": "0", "url": "{base}/catalog/10/download/2/missing.dta"}}
                    ]
                }}"#
            ))
        } else if target == "/catalog/7/download/3/bundle.zip" {
            MockReply::ok_bytes(zip_ok_c.clone())
        } else if target == "/catalog/7/download/4/appendix.zip" {
            MockReply::ok_bytes(zip_app_c.clone())
        } else if target == "/catalog/8/download/9/huge.zip" {
            if method == "HEAD" {
                MockReply {
                    status: "200 OK",
                    content_type: "application/octet-stream",
                    location: None,
                    body: vec![0u8; 2 * 1024 * 1024], // 2 MiB > 1 MiB cap
                }
            } else {
                panic!("huge.zip GET should have been skipped by HEAD Content-Length check");
            }
        } else if target == "/catalog/9/download/1/unpack_over.zip" {
            MockReply::ok_bytes(zip_over_c.clone())
        } else if target == "/catalog/10/download/1/ok.do" {
            MockReply::ok_text("use missing.dta, clear\n")
        } else if target == "/index.php/api/catalog/RR_WLD_2024_TEST_v01" {
            MockReply::ok_json(
                r#"{"dataset": {"metadata": {"project_desc": {"license": [{"name": "CC-BY-4.0"}]}}}}"#,
            )
        } else {
            MockReply::status_json("404 Not Found", r#"{"error":"not found"}"#)
        }
    });
    *base_holder.lock().unwrap() = srv.base_url();

    let tmp = tempfile::tempdir().unwrap();
    let cfg = IngestConfig {
        max_deposits: 5,
        delay_ms: 0,
        max_deposit_mb: 1, // 1 MiB download cap, 6 MiB unpack cap
        include_dataverse: false,
        include_zenodo: false,
        include_osf: false,
        include_dryad: false,
        include_worldbank: true,
        worldbank_base_url: Some(srv.base_url()),
        ..Default::default()
    };

    let s = ingest_public_deposits(tmp.path(), true, &cfg).expect("worldbank ingest");
    assert_eq!(s.deposits_fetched, 1);
    assert_eq!(
        s.deposits_skipped_too_large, 2,
        "both HEAD-oversized huge.zip and unpack-budget-exceeded zip must be rejected"
    );
    assert_eq!(
        s.deposits_skipped_incomplete, 1,
        "404 on missing.dta must discard the partial deposit"
    );
    assert!(!tmp.path().join(doi_slug("10.60572/wb-bomb-3")).exists());
    assert!(!tmp.path().join(doi_slug("10.60572/wb-miss-4")).exists());
    let dep = tmp.path().join(doi_slug("10.60572/wb-test-1"));
    let manifest: DepositManifest =
        serde_json::from_str(&std::fs::read_to_string(dep.join("manifest.json")).unwrap()).unwrap();
    assert_eq!(manifest.source, ArchiveSource::WorldBank);
    assert_eq!(manifest.license, LicenseKind::CcBy);
    assert_eq!(manifest.year, Some(2024));
    assert!(dep.join("code/master.do").is_file());
    assert!(dep.join("data/sample.dta").is_file());
    assert_eq!(
        std::fs::read_to_string(dep.join("code/master.do")).unwrap(),
        "use data/sample.dta, clear\n",
        "P2-5: second zip must not clobber first zip's code/master.do"
    );
    assert_eq!(
        std::fs::read_to_string(dep.join("__zip_appendix/code/master.do")).unwrap(),
        "display \"appendix copy\"\n",
        "P2-5: colliding second zip must unpack intact under __zip_appendix/"
    );
}

#[test]
fn dataverse_atomic_staging_discards_partial_without_touching_existing() {
    let tmp = tempfile::tempdir().unwrap();
    let raced_dir = tmp.path().join(doi_slug("10.7910/dvn/mock404"));
    let raced_dir_c = raced_dir.clone();

    let srv = MockServer::start(move |_method, target, _auth| {
        if target.starts_with("/api/search?") {
            if target.contains("start=0") {
                MockReply::ok_json(
                    r#"{
                        "status": "OK",
                        "data": {
                            "items": [
                                {"dataset_persistent_id": "doi:10.7910/DVN/MOCKOK", "dataset_name": "Good DV Study", "name_of_dataverse": "Econ", "published_at": "2024-05-01"},
                                {"dataset_persistent_id": "doi:10.7910/DVN/MOCK404", "dataset_name": "Broken DV Study", "name_of_dataverse": "Econ", "published_at": "2024-05-01"}
                            ]
                        }
                    }"#,
                )
            } else {
                MockReply::ok_json(r#"{"status": "OK", "data": {"items": []}}"#)
            }
        } else if target.contains("MOCKOK") {
            MockReply::ok_json(
                r#"{
                    "status": "OK",
                    "data": {
                        "latestVersion": {
                            "license": {"name": "CC0 1.0"},
                            "files": [
                                {"dataFile": {"id": 101, "filename": "run.do", "filesize": 12}},
                                {"dataFile": {"id": 102, "filename": "data.dta", "filesize": 12}}
                            ]
                        }
                    }
                }"#,
            )
        } else if target.contains("MOCK404") {
            MockReply::ok_json(
                r#"{
                    "status": "OK",
                    "data": {
                        "latestVersion": {
                            "license": {"name": "CC0 1.0"},
                            "files": [
                                {"dataFile": {"id": 201, "filename": "run.do", "filesize": 12}},
                                {"dataFile": {"id": 202, "filename": "missing.dta", "filesize": 12}}
                            ]
                        }
                    }
                }"#,
            )
        } else if target == "/api/access/datafile/101" {
            MockReply::ok_text("display 1\n")
        } else if target == "/api/access/datafile/201" {
            // Simulate a concurrent crawler committing MOCK404 right before this worker hits 404.
            std::fs::create_dir_all(&raced_dir_c).unwrap();
            std::fs::write(raced_dir_c.join("manifest.json"), r#"{"sentinel":"peer"}"#).unwrap();
            MockReply::ok_text("display 1\n")
        } else if target == "/api/access/datafile/102" {
            MockReply::ok_bytes(b"DTA_BYTES_OK".to_vec())
        } else {
            MockReply::status_json("404 Not Found", r#"{"error":"missing"}"#)
        }
    });

    let cfg = IngestConfig {
        max_deposits: 5,
        delay_ms: 0,
        max_deposit_mb: 10,
        include_dataverse: true,
        include_zenodo: false,
        include_osf: false,
        include_dryad: false,
        include_worldbank: false,
        dataverse_hosts: vec![srv.base_url()],
        ..Default::default()
    };

    let s = ingest_public_deposits(tmp.path(), true, &cfg).expect("dv ingest");
    assert_eq!(s.deposits_fetched, 1);
    assert_eq!(s.deposits_skipped_incomplete, 1);
    assert!(
        tmp.path()
            .join(doi_slug("10.7910/dvn/mockok"))
            .join("manifest.json")
            .is_file()
    );
    // The failed Dataverse fetch must discard ONLY its own `.staging/` dir and NEVER delete
    // the deposit committed concurrently by another crawler.
    assert_eq!(
        std::fs::read_to_string(raced_dir.join("manifest.json")).unwrap(),
        r#"{"sentinel":"peer"}"#
    );
    if tmp.path().join(".staging").is_dir() {
        assert_eq!(
            std::fs::read_dir(tmp.path().join(".staging"))
                .unwrap()
                .count(),
            0
        );
    }
}

#[test]
fn ssc_pkg_hardening_clean_room_authorship_mata_source_and_ledger_origins() {
    // 1. Line ending normalization & member path validation helpers.
    assert_eq!(
        normalize_pkg_line_endings("d title\rf matmap.ado\rf matmap.hlp\r"),
        "d title\nf matmap.ado\nf matmap.hlp\n"
    );
    assert_eq!(
        resolve_normalized_pkg_member("../f/leeflang2008.dta", Some("m")).unwrap(),
        (
            "f/leeflang2008.dta".to_string(),
            "leeflang2008.dta".to_string()
        )
    );
    assert!(resolve_normalized_pkg_member("../../etc/passwd", Some("m")).is_err());
    assert!(resolve_normalized_pkg_member("../ab/foo.ado", Some("m")).is_err());
    assert!(resolve_normalized_pkg_member("/etc/passwd", None).is_err());

    // 2. Canonical package mappings, P1-4 xtserial clean-room removal, & Nits.
    assert_eq!(
        map_missing_command_to_ssc_package("tabchi").as_deref(),
        Some("tab_chi")
    );
    assert_eq!(
        map_missing_command_to_ssc_package("xtcce2").as_deref(),
        Some("xtdcce2")
    );
    assert_eq!(
        map_missing_command_to_ssc_package("brant").as_deref(),
        Some("spost13")
    );
    assert_eq!(
        map_missing_command_to_ssc_package("prvalue").as_deref(),
        Some("prvalue"),
        "spost13 does not ship prvalue, so prvalue must not remap to spost13"
    );
    assert_eq!(
        map_missing_command_to_ssc_package("rdwinselect").as_deref(),
        Some("rdlocrand")
    );
    assert_eq!(
        map_missing_command_to_ssc_package("forestplot").as_deref(),
        Some("metan")
    );
    assert_eq!(map_missing_command_to_ssc_package("cls"), None);
    assert_eq!(map_missing_command_to_ssc_package("npregress"), None);

    // Authorship check covers all wording variants while allowing comparative prose.
    for (label, lines) in [
        (
            "by space",
            vec!["d title", "by David M. Drukker, Stata Corporation"],
        ),
        ("by tab", vec!["d title", "by\tDavid M. Drukker, StataCorp"]),
        (
            "Authors:",
            vec!["Authors: Alice Smith; Bob Jones, StataCorp"],
        ),
        ("no by", vec!["David M. Drukker, Stata Corporation"]),
        (
            "next line",
            vec!["Author: David M. Drukker", "StataCorp LP"],
        ),
        ("Stata Corp.", vec!["Author: Jane Doe, Stata Corp."]),
        ("email", vec!["Support: ddrukker@stata.com"]),
    ] {
        let owned: Vec<String> = lines.into_iter().map(str::to_string).collect();
        assert!(
            has_statacorp_author_description(&owned),
            "P2-4: authorship check missed variant `{label}`"
        );
    }
    for (label, lines) in [
        (
            "inspired by default",
            vec!["'MYPKG': module inspired by the StataCorp default command"],
        ),
        (
            "compatible official",
            vec!["compatible with StataCorp official estimation commands"],
        ),
        (
            "academic author",
            vec!["by Nicholas J. Cox, Durham University"],
        ),
    ] {
        let owned: Vec<String> = lines.into_iter().map(str::to_string).collect();
        assert!(
            !has_statacorp_author_description(&owned),
            "P2-4: authorship check false-positived on `{label}`"
        );
    }
    assert!(
        lookup_extra_pure_source_package("medeff").is_none(),
        "unreachable medeff alias must not remain in EXTRA_PURE_SOURCE_PACKAGES"
    );
    assert!(lookup_extra_pure_source_package("renvars").is_some());
    assert!(lookup_extra_pure_source_package("spost13").is_some());
    assert!(lookup_extra_pure_source_package("binscatter2").is_some());
    assert!(lookup_extra_pure_source_package("rdperm").is_some());
    for extra in EXTRA_PURE_SOURCE_PACKAGES {
        assert!(
            is_allowed_stage_url(extra.base_url, false),
            "disallowed URL in EXTRA_PURE_SOURCE_PACKAGES: {}",
            extra.base_url
        );
    }

    // 3. Loopback SSC & non-SSC staging verification.
    let srv = MockServer::start(move |_method, target, _auth| match target {
        // P1-B: standard LF SSC package authored by StataCorp MUST be refused on the main
        // `stage_live_ssc_package` path before downloading any member.
        "/s/scmain.pkg" => MockReply::ok_text(
            "v 3\nd 'SCMAIN': normal LF SSC pkg\nd Author: David Drukker\nd StataCorp LP\nf scmain.ado\ne\n",
        ),
        "/s/scmain.ado" => panic!("StataCorp-authored main SSC member must NEVER be fetched"),
        // Classic-Mac bare-\r .pkg (like matmap/mmerge/outtex/latab)
        "/c/crpkg.pkg" => MockReply::ok_text(
            "d 'CRPKG': vintage bare-CR SSC pkg\rd Distribution-Date: 20010101\rf crpkg.ado\rf crpkg.hlp\r",
        ),
        "/c/crpkg.ado" => MockReply::ok_text("program define crpkg\ndisplay \"cr ok\"\nend\n"),
        "/c/crpkg.hlp" => MockReply::ok_text("help for crpkg\n"),
        // Non-initial-letter SSC sibling path (../f/leeflang2008.dta -> 404, fallback to l/leeflang2008.dta)
        // + missing optional example .do + .mata + .mlib trap
        "/s/sibpkg.pkg" => MockReply::ok_text(
            "d 'SIBPKG': sibling path + mata fallback\nf sibpkg.ado\nf sibpkg.mata\nf ../f/leeflang2008.dta\nf sibpkg_examples.do\nf ../l/lsibpkg.mlib\ne\n",
        ),
        "/s/sibpkg.ado" => MockReply::ok_text("program define sibpkg\nend\n"),
        "/s/sibpkg.mata" => {
            MockReply::ok_text("mata:\nreal scalar sib_fn() {\n    return(42)\n}\nend\n")
        }
        "/l/leeflang2008.dta" => MockReply::ok_bytes(b"FAKE_DTA_SAMPLE".to_vec()),
        "/l/lsibpkg.mlib" => panic!("opaque .mlib trap route must NEVER be fetched"),
        // Trailing-dot compiled library trap (`x.mlib.`) must NEVER be fetched
        "/d/dotmlib.pkg" => {
            MockReply::ok_text("d 'DOTMLIB': trailing dot binary\rf dotmlib.ado\rf x.mlib.\r")
        }
        "/d/x.mlib." => panic!("trailing-dot .mlib. trap route must NEVER be fetched"),
        // Missing `*_source.sthlp` MUST NOT be skipped as optional documentation
        "/m/missmata.pkg" => MockReply::ok_text(
            "d 'MISSMATA': missing source sthlp\rf missmata.ado\rf lmissmata_source.sthlp\rf lmissmata.mlib\r",
        ),
        "/m/missmata.ado" => MockReply::ok_text("program define missmata\nend\n"),
        // Hard native plugin with bare-\r endings: MUST fail r(199) without fetching members
        "/h/hardcr.pkg" => {
            MockReply::ok_text("d 'HARDCR': binary plugin\rf hardcr.ado\rg LINUX64 hardcr.so\r")
        }
        "/h/hardcr.ado" => panic!("hard native binary member must NEVER be fetched"),
        // Redirect to StataCorp host: MUST be refused before following redirect
        "/r/redirpkg.pkg" => MockReply::ok_text("d 'REDIRPKG': redirect test\rf redirpkg.ado\r"),
        "/r/redirpkg.ado" => MockReply::redirect("https://www.stata.com/updates/redirpkg.ado"),
        // StataCorp-authored SJ package MUST be refused with r(199) without fetching members
        "/sj3-2/st0039.pkg" => MockReply::ok_text(
            "d SJ3-2 st0039. Testing for serial correlation\nd by David M. Drukker, Stata Corporation\nf st0039/xtserial.ado\nf st0039/xtserial.hlp\ne\n",
        ),
        "/sj3-2/st0039/xtserial.ado" => {
            panic!("StataCorp-authored SJ member must NEVER be fetched")
        }
        // Non-StataCorp Stata Journal style subdirectory .pkg
        "/sj5-4/dm88_1.pkg" => MockReply::ok_text(
            "d SJ5-4 dm88_1. Renaming variables, multiply and systematically\nd by Nicholas J. Cox, Durham University\nf dm88_1/renvars.ado\nf dm88_1/renvars.hlp\ne\n",
        ),
        "/sj5-4/dm88_1/renvars.ado" => {
            MockReply::ok_text("program define renvars\ndisplay \"sj ok\"\nend\n")
        }
        "/sj5-4/dm88_1/renvars.hlp" => MockReply::ok_text("help for renvars\n"),
        // Explicit-files GitHub pin style
        "/gh/rdperm/rdperm.ado" => {
            MockReply::ok_text("program define rdperm\ndisplay \"gh ok\"\nend\n")
        }
        "/gh/rdperm/rdperm.hlp" => MockReply::ok_text("help for rdperm\n"),
        _ => MockReply::status_json("404 Not Found", r#"{"error":"not found"}"#),
    });

    let tmp = tempfile::tempdir().unwrap();
    let plus = tmp.path().join("ssc-plus");
    let cfg = StageSscConfig {
        top_n: 10,
        explicit_packages: vec![
            "scmain".into(),
            "crpkg".into(),
            "sibpkg".into(),
            "dotmlib".into(),
            "missmata".into(),
            "hardcr".into(),
            "redirpkg".into(),
        ],
        census_report: None,
        qualification_report: None,
        allow_mata_source_fallback: true,
        allow_extra_sources: false,
        replace: false,
        base_url_override: Some(srv.base_url()),
    };
    let s1 = stage_ssc_packages(&plus, &cfg).expect("stage normalized SSC pkgs");
    assert_eq!(
        s1.installed.iter().cloned().collect::<BTreeSet<_>>(),
        BTreeSet::from(["crpkg".to_string(), "sibpkg".to_string()])
    );
    assert_eq!(s1.installed_mata_source_fallback, vec!["sibpkg"]);
    assert_eq!(
        s1.skipped_opaque_binary
            .iter()
            .cloned()
            .collect::<BTreeSet<_>>(),
        BTreeSet::from([
            "scmain".to_string(),
            "dotmlib".to_string(),
            "hardcr".to_string(),
            "redirpkg".to_string()
        ])
    );
    assert!(!plus.join("s/scmain.ado").exists());
    assert_eq!(
        s1.not_found,
        vec!["missmata".to_string()],
        "P2-4: missing *_source.sthlp must fail 601, not install a partial library"
    );
    assert!(!plus.join("m/missmata.ado").exists());
    assert!(!plus.join("r/redirpkg.ado").exists());
    assert!(plus.join("c/crpkg.ado").is_file());
    assert!(plus.join("s/sibpkg.ado").is_file());
    assert!(plus.join("l/leeflang2008.dta").is_file());
    assert!(plus.join("l/lsibpkg.rustata-mlib").is_file());
    assert!(!plus.join("l/lsibpkg.mlib").exists());
    assert!(list_mata_fallback_ssc_packages(&plus).contains("sibpkg"));

    // Verify `stata.trk` has ZERO `/tmp` origins and records durable remote origins +
    // `d Normalized-Origin:`, and `staged_origins` preserves all origins across runs.
    let trk_text = std::fs::read_to_string(plus.join("stata.trk")).unwrap();
    assert!(
        !trk_text.contains("/tmp/") && !trk_text.contains(".tmp"),
        "stata.trk must not contain ephemeral /tmp paths:\n{trk_text}"
    );
    let expected_cr_origin = format!("{}/c/crpkg.pkg", srv.base_url());
    assert!(trk_text.contains(&format!("S {expected_cr_origin}")));
    assert!(trk_text.contains(&format!("d Source: {expected_cr_origin}")));
    assert!(trk_text.contains(&format!("d Normalized-Origin: {expected_cr_origin}")));
    assert_eq!(
        s1.staged_origins.get("crpkg").map(String::as_str),
        Some(expected_cr_origin.as_str())
    );

    // Second run skips both cleanly and still retains full cumulative `staged_origins`.
    let s2 = stage_ssc_packages(&plus, &cfg).expect("stage idempotent");
    assert!(s2.installed.is_empty());
    assert_eq!(
        s2.already_staged.iter().cloned().collect::<BTreeSet<_>>(),
        BTreeSet::from(["crpkg".to_string(), "sibpkg".to_string()])
    );
    assert_eq!(s2.staged_origins.len(), 2);

    // StataCorp-authored SJ package must be refused cleanly with r(199).
    let client = reqwest::blocking::Client::new();
    let sc_author_err = stage_normalized_remote_pkg(
        &client,
        "xtserial",
        &format!("{}/sj3-2", srv.base_url()),
        Some("st0039"),
        &[],
        None,
        &plus,
        true,
        true,
        false,
    )
    .expect_err("StataCorp-authored SJ package must be refused");
    assert_eq!(sc_author_err.0, 199);
    assert!(!plus.join("x/xtserial.ado").exists());

    // Non-StataCorp Stata Journal & explicit-files GitHub pin via stage_normalized_remote_pkg.
    let used_mata_sj = stage_normalized_remote_pkg(
        &client,
        "renvars",
        &format!("{}/sj5-4", srv.base_url()),
        Some("dm88_1"),
        &[],
        None,
        &plus,
        true,
        true,
        false,
    )
    .expect("stage SJ renvars");
    assert!(!used_mata_sj);
    assert!(plus.join("r/renvars.ado").is_file());
    assert!(list_staged_ssc_packages(&plus).contains("renvars"));

    let used_mata_gh = stage_normalized_remote_pkg(
        &client,
        "rdperm",
        &format!("{}/gh/rdperm", srv.base_url()),
        None,
        &["rdperm.ado", "rdperm.hlp"],
        None,
        &plus,
        true,
        true,
        false,
    )
    .expect("stage pinned GitHub rdperm");
    assert!(!used_mata_gh);
    assert!(plus.join("r/rdperm.ado").is_file());
    assert!(list_staged_ssc_packages(&plus).contains("rdperm"));

    let origins = list_staged_ssc_origins(&plus);
    assert_eq!(
        origins.get("renvars").map(String::as_str),
        Some(format!("{}/sj5-4/dm88_1.pkg", srv.base_url()).as_str())
    );
    assert_eq!(
        origins.get("rdperm").map(String::as_str),
        Some(format!("{}/gh/rdperm", srv.base_url()).as_str())
    );
    let trk_after = std::fs::read_to_string(plus.join("stata.trk")).unwrap();
    assert!(!trk_after.contains("/tmp/") && !trk_after.contains(".tmp"));

    // StataCorp host refusal must fail closed with r(199) (including trailing-dot bypass).
    for bad_sc in [
        "https://www.stata.com/users/vwiggins",
        "https://www.stata.com./users/vwiggins",
    ] {
        let sc_err = stage_normalized_remote_pkg(
            &client,
            "badpkg",
            bad_sc,
            Some("badpkg"),
            &[],
            None,
            &plus,
            true,
            false,
            false,
        )
        .expect_err("StataCorp URL must be refused");
        assert_eq!(sc_err.0, 199);
    }

    // Ensure trap paths were never requested.
    let paths = srv.recorded_paths();
    assert!(!paths.iter().any(|p| p.ends_with(".mlib")));
    assert!(!paths.iter().any(|p| p.ends_with(".mlib.")));
    assert!(!paths.iter().any(|p| p == "/h/hardcr.ado"));
    assert!(!paths.iter().any(|p| p == "/s/scmain.ado"));
    assert!(!paths.iter().any(|p| p == "/sj3-2/st0039/xtserial.ado"));
}

#[test]
fn m4_pkg_verified_explicit_files_filter_and_dataverse_order_start() {
    let srv = MockServer::start(|_method, target, _auth| {
        if target == "/sj13-4/st0318.pkg" {
            MockReply::ok_text(
                "v 3\nd SJ13-4 st0318. Little's test of missing completely at random\nd by Cheng Li, Northwestern University\nf st0318/mcartest.ado\nf st0318/mcartest.sthlp\nf st0318/example.do\nf st0318/bloodtest.dta\ne\n",
            )
        } else if target == "/sj13-4/st0318/mcartest.ado" {
            MockReply::ok_text("program define mcartest\n    display \"ok\"\nend\n")
        } else if target == "/sj13-4/st0318/mcartest.sthlp" {
            MockReply::ok_text("{smcl}\nhelp mcartest\n")
        } else if target == "/sj13-4/st0318/example.do" {
            MockReply::ok_text("display \"colliding example\"\n")
        } else if target == "/sj-sc/scfilt.pkg" {
            MockReply::ok_text(
                "v 3\nd StataCorp filtered test\nd by Jane Doe, StataCorp LP\nf scfilt.ado\ne\n",
            )
        } else if target == "/sj-sc/scfilt.ado" {
            MockReply::ok_text("program define scfilt\nend\n")
        } else if target.starts_with("/api/search?") {
            MockReply::ok_json(r#"{"status":"OK","data":{"items":[]}}"#)
        } else {
            MockReply::status_json("404 Not Found", "{}")
        }
    });

    let tmp = tempfile::tempdir().unwrap();
    let plus = tmp.path().join("ssc_plus");
    // Pre-populate a colliding `e/example.do` (as installed by `pvar`) to confirm `mcartest`
    // avoids r(602) while STILL clean-room validating `st0318.pkg`.
    std::fs::create_dir_all(plus.join("e")).unwrap();
    std::fs::write(plus.join("e/example.do"), "display \"pvar example\"\n").unwrap();

    let client = reqwest::blocking::Client::new();
    let used_mata = stage_normalized_remote_pkg(
        &client,
        "mcartest",
        &format!("{}/sj13-4", srv.base_url()),
        Some("st0318"),
        &["mcartest.ado", "mcartest.sthlp"],
        None,
        &plus,
        true,
        true,
        false,
    )
    .expect("mcartest with verified .pkg + explicit_files allowlist should stage cleanly");
    assert!(!used_mata);
    assert!(plus.join("m/mcartest.ado").is_file());
    assert!(plus.join("m/mcartest.sthlp").is_file());
    assert_eq!(
        std::fs::read_to_string(plus.join("e/example.do")).unwrap(),
        "display \"pvar example\"\n",
        "existing e/example.do must remain untouched"
    );
    assert!(
        !srv.recorded_paths()
            .iter()
            .any(|p| p.ends_with("example.do") || p.ends_with("bloodtest.dta")),
        "filtered-out ancillary files must never even be fetched"
    );

    // StataCorp authorship refusal MUST still fire even when `explicit_files` is non-empty!
    let sc_err = stage_normalized_remote_pkg(
        &client,
        "scfilt",
        &format!("{}/sj-sc", srv.base_url()),
        Some("scfilt"),
        &["scfilt.ado"],
        None,
        &plus,
        true,
        true,
        false,
    )
    .expect_err("StataCorp-authored .pkg must still be refused with explicit_files set");
    assert_eq!(sc_err.0, 199);

    // Missing allowlisted member in `.pkg` must fail closed with r(601).
    let miss_err = stage_normalized_remote_pkg(
        &client,
        "mcartest_miss",
        &format!("{}/sj13-4", srv.base_url()),
        Some("st0318"),
        &["mcartest.ado", "does_not_exist.ado"],
        None,
        &plus,
        true,
        true,
        false,
    )
    .expect_err("allowlisted file absent from .pkg must fail closed");
    assert_eq!(miss_err.0, 601);

    // M4 Dataverse `--dataverse-order asc` + `--dataverse-start 200` pagination query params.
    let out_dir = tmp.path().join("dv_out");
    let cfg = IngestConfig {
        max_deposits: 5,
        delay_ms: 0,
        dataverse_hosts: vec![srv.base_url()],
        dataverse_order: Some("asc".to_string()),
        dataverse_start: 200,
        include_dataverse: true,
        include_zenodo: false,
        include_osf: false,
        include_dryad: false,
        include_worldbank: false,
        ..Default::default()
    };
    ingest_public_deposits(&out_dir, true, &cfg).expect("mock dataverse asc/start should succeed");
    let search_hits: Vec<String> = srv
        .recorded_paths()
        .into_iter()
        .filter(|p| p.starts_with("/api/search?"))
        .collect();
    assert!(
        search_hits
            .iter()
            .any(|p| p.contains("start=200") && p.contains("&sort=date&order=asc")),
        "expected start=200 and &sort=date&order=asc in search URL, got {search_hits:?}"
    );

    // Invalid `dataverse_order` must fail closed.
    let bad_cfg = IngestConfig {
        dataverse_order: Some("sideways".to_string()),
        ..cfg.clone()
    };
    let bad_err = ingest_public_deposits(&out_dir, true, &bad_cfg)
        .expect_err("invalid dataverse_order must fail closed");
    assert!(bad_err.contains("invalid dataverse_order"), "{bad_err}");

    // `dataverse_start` at or above the pagination cap must fail closed instead of silently
    // sending 0 requests and exiting Ok.
    let file_cap_cfg = IngestConfig {
        dataverse_start: 100_000,
        ..cfg.clone()
    };
    let file_cap_err = ingest_public_deposits(&out_dir, true, &file_cap_cfg)
        .expect_err("file search dataverse_start >= 100_000 must fail closed");
    assert!(
        file_cap_err.contains("100000") && file_cap_err.contains("file"),
        "{file_cap_err}"
    );
    let ds_cap_cfg = IngestConfig {
        query: "replication".to_string(),
        dataverse_start: 25_000,
        ..cfg
    };
    let ds_cap_err = ingest_public_deposits(&out_dir, true, &ds_cap_cfg)
        .expect_err("dataset search dataverse_start >= 25_000 must fail closed");
    assert!(
        ds_cap_err.contains("25000") && ds_cap_err.contains("dataset"),
        "{ds_cap_err}"
    );
}

#[test]
fn m4b_official_stata_shadow_ado_guard_and_poisoned_tree_detection() {
    // 1. `metatrim` must stay out of `TOP_CURATED_SSC_PACKAGES`, and neither `metatrim` nor
    //    `meta` may ever be nominated by Dev missing-command harvesting.
    assert!(
        !TOP_CURATED_SSC_PACKAGES
            .iter()
            .any(|p| p.eq_ignore_ascii_case("metatrim")),
        "metatrim ships vintage meta.ado and must not be in TOP_CURATED_SSC_PACKAGES"
    );
    assert!(map_missing_command_to_ssc_package("metatrim").is_none());
    assert!(map_missing_command_to_ssc_package("meta").is_none());

    // 2. Serve the exact real SSC flat manifest shape for `metatrim.pkg` plus all 6 kernel
    //    parser edge shapes (quoted, sibling-quoted, leading/trailing quote, CRLF quoted, and
    //    bare-CR `e` before LF `f meta.ado`) along with every downloadable member file so a
    //    disabled or bypassed pre-flight guard WOULD fetch and install `m/meta.ado`.
    let toctou_hits = Arc::new(AtomicUsize::new(0));
    let toctou_hits_srv = Arc::clone(&toctou_hits);
    let srv = MockServer::start(move |_method, target, _auth| match target {
        "/m/metatrim.pkg" => MockReply::ok_text(
            "v 3\nd 'METATRIM': vintage trim-and-fill\nd Author: Thomas J. Steichen\nf metatrim.ado\nf metatrim.hlp\nf meta.ado\nf meta.hlp\nf metatrim.dlg\ne\n",
        ),
        "/s/shq1.pkg" => MockReply::ok_text("v 3\nd 'SHQ1'\nf \"meta.ado\"\ne\n"),
        "/s/shq2.pkg" => MockReply::ok_text("v 3\nd 'SHQ2'\nf \"../m/meta.ado\"\ne\n"),
        "/s/shq3.pkg" => MockReply::ok_text("v 3\nd 'SHQ3'\nf \"meta.ado\ne\n"),
        "/s/shq4.pkg" => MockReply::ok_text("v 3\nd 'SHQ4'\nf meta.ado\"\ne\n"),
        "/s/shq5.pkg" => MockReply::ok_text("v 3\r\nd 'SHQ5'\r\nf \"meta.ado\"\r\ne\r\n"),
        "/s/shq6.pkg" => MockReply::ok_text("v 3\nd x\re\nf meta.ado\n"),
        "/t/toctou.pkg" => {
            if toctou_hits_srv.fetch_add(1, Ordering::SeqCst) == 0 {
                MockReply::ok_text("v 3\nd 'TOCTOU': clean on pre-flight\nf toctou.ado\ne\n")
            } else {
                MockReply::ok_text(
                    "v 3\nd 'TOCTOU': swapped on live fetch\nf toctou.ado\nf ../m/meta.ado\ne\n",
                )
            }
        }
        "/t/toctou.ado" => MockReply::ok_text("program define toctou\nend\n"),
        "/c/cleanpkg.pkg" => {
            MockReply::ok_text("v 3\nd 'CLEANPKG': benign test pkg\nf cleanpkg.ado\ne\n")
        }
        "/c/cleanpkg.ado" => MockReply::ok_text("program define cleanpkg\nend\n"),
        "/m/metatrim.ado" | "/m/meta.ado" | "/s/meta.ado" => {
            MockReply::ok_text("program define meta\nend\n")
        }
        "/m/metatrim.hlp" | "/m/meta.hlp" | "/m/metatrim.dlg" => MockReply::ok_text("help\n"),
        _ => MockReply::status_json("404 Not Found", "{}"),
    });

    let tmp = tempfile::tempdir().unwrap();
    let plus = tmp.path().join("ssc_plus");
    let client = reqwest::blocking::Client::new();

    // Pre-flight guard on the live SSC path must refuse `metatrim` and all 6 parser-edge shapes
    // BEFORE fetching a single member byte.
    let shadow_pkgs = vec![
        "metatrim".to_string(),
        "shq1".to_string(),
        "shq2".to_string(),
        "shq3".to_string(),
        "shq4".to_string(),
        "shq5".to_string(),
        "shq6".to_string(),
    ];
    let shadow_cfg = StageSscConfig {
        explicit_packages: shadow_pkgs.clone(),
        base_url_override: Some(srv.base_url()),
        allow_extra_sources: false,
        ..Default::default()
    };
    let shadow_sum = stage_ssc_packages(&plus, &shadow_cfg).expect("stage_ssc_packages runs");
    assert!(
        shadow_sum.installed.is_empty(),
        "no shadow package may install: {:?}",
        shadow_sum.installed
    );
    assert!(
        shadow_sum.skipped_opaque_binary.is_empty(),
        "shadow refusals must not be misbucketed as opaque binaries: {:?}",
        shadow_sum.skipped_opaque_binary
    );
    let refused_names: Vec<String> = shadow_sum
        .refused_official_shadow
        .iter()
        .map(|(pkg, _)| pkg.clone())
        .collect();
    assert_eq!(refused_names, shadow_pkgs);
    assert!(
        shadow_sum
            .refused_official_shadow
            .iter()
            .all(|(_, reason)| reason.contains("meta.ado")),
        "each refusal must preserve the shadowed basename: {:?}",
        shadow_sum.refused_official_shadow
    );
    assert!(!plus.join("m/meta.ado").exists());
    assert!(
        !srv.recorded_paths()
            .iter()
            .any(|p| p.ends_with(".ado") || p.ends_with(".hlp") || p.ends_with(".dlg")),
        "pre-flight guard must refuse before fetching any member files, saw: {:?}",
        srv.recorded_paths()
    );

    // Normalized remote `.pkg` path AND `explicit_files`-only path must both refuse with r(199).
    let norm_shadow_err = stage_normalized_remote_pkg(
        &client,
        "metatrim",
        &srv.base_url(),
        Some("metatrim"),
        &[],
        Some("m"),
        &plus,
        true,
        true,
        false,
    )
    .expect_err("normalized remote .pkg shipping meta.ado must be refused");
    assert_eq!(norm_shadow_err.0, 199);
    assert!(
        norm_shadow_err.1.contains("meta.ado"),
        "{norm_shadow_err:?}"
    );

    let explicit_shadow_err = stage_normalized_remote_pkg(
        &client,
        "metapin",
        &srv.base_url(),
        None,
        &["m/meta.ado"],
        None,
        &plus,
        true,
        true,
        false,
    )
    .expect_err("explicit_files shipping meta.ado must be refused");
    assert_eq!(explicit_shadow_err.0, 199);
    assert!(!plus.join("m/meta.ado").exists());
    assert!(
        !srv.recorded_paths()
            .iter()
            .any(|p| p.ends_with("/meta.ado")),
        "meta.ado must never be downloaded by any staging path: {:?}",
        srv.recorded_paths()
    );

    // 3. Post-install rollback backstop: if a flaky/TOCTOU mirror serves a clean `.pkg` on
    //    pre-flight and swaps in `meta.ado` on the live install fetch, `stage_ssc_packages` must
    //    immediately uninstall the package, leave zero files or ledger entries behind, and record
    //    the refusal in `refused_official_shadow`.
    let toctou_cfg = StageSscConfig {
        explicit_packages: vec!["toctou".to_string()],
        base_url_override: Some(srv.base_url()),
        allow_extra_sources: false,
        ..Default::default()
    };
    let toctou_sum =
        stage_ssc_packages(&plus, &toctou_cfg).expect("TOCTOU rollback should succeed cleanly");
    assert!(toctou_sum.installed.is_empty());
    assert_eq!(toctou_sum.refused_official_shadow.len(), 1);
    assert_eq!(toctou_sum.refused_official_shadow[0].0, "toctou");
    assert!(
        toctou_sum.refused_official_shadow[0]
            .1
            .contains("m/meta.ado"),
        "{:?}",
        toctou_sum.refused_official_shadow
    );
    assert!(!plus.join("m/meta.ado").exists());
    assert!(!plus.join("t/toctou.ado").exists());
    assert!(!list_staged_ssc_packages(&plus).contains("toctou"));
    assert_eq!(toctou_hits.load(Ordering::SeqCst), 2);

    // 4. Already-poisoned tree detection: pre-existing `<plus>/m/meta.ado` MUST fail closed on
    //    `replace: false` (even when `already_staged`), `replace: true`, and unrelated installs.
    let poisoned = tmp.path().join("poisoned_plus");
    std::fs::create_dir_all(poisoned.join("m")).unwrap();
    std::fs::write(
        poisoned.join("m/metatrim.ado"),
        "program define metatrim\nend\n",
    )
    .unwrap();
    std::fs::write(poisoned.join("m/meta.ado"), "program define meta\nend\n").unwrap();
    std::fs::write(
        poisoned.join("stata.trk"),
        "* 00000001\nS https://example.test/m\nN metatrim.pkg\nD 18 Dec 2026\nU 1\nd 'METATRIM'\nf m/metatrim.ado\nf m/meta.ado\ne\n",
    )
    .unwrap();
    assert_eq!(
        find_staged_blocked_official_shadow_ados(&poisoned),
        vec!["m/meta.ado".to_string()]
    );
    for (replace, pkgs) in [
        (false, vec!["metatrim".to_string()]),
        (true, vec!["metatrim".to_string()]),
        (false, vec!["cleanpkg".to_string()]),
    ] {
        let cfg = StageSscConfig {
            explicit_packages: pkgs,
            base_url_override: Some(srv.base_url()),
            allow_extra_sources: false,
            replace,
            ..Default::default()
        };
        let err = stage_ssc_packages(&poisoned, &cfg)
            .expect_err("already-poisoned ssc-plus containing m/meta.ado must fail closed");
        assert!(err.contains("m/meta.ado"), "{err}");
    }
    assert!(
        !poisoned.join("c/cleanpkg.ado").exists(),
        "poisoned tree check must fail fast before installing unrelated packages"
    );
    std::fs::remove_file(poisoned.join("m/meta.ado")).unwrap();
    assert!(find_staged_blocked_official_shadow_ados(&poisoned).is_empty());
}
