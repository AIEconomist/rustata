//! Public, metadata-only projection. No engine execution or payload access.
use rustata_kernel::commands::pkg_mirror::*;
use rustata_stata_test::{bundles::BundleManifest, gauntlet_w2::*, report::*};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    process::Command,
};

// The website's repository runs this program to make the figures it shows; it needs that
// repository's data (`RUSTATA_SITE_DATA`).
type Result<T> = std::result::Result<T, &'static str>;
macro_rules! require {
    ($e:expr,$msg:literal) => {
        if !($e) {
            return Err($msg);
        }
    };
}
fn digest(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}
fn hex(s: &str, n: usize) -> bool {
    s.len() == n
        && s.bytes()
            .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
}
fn fingerprint(mut pairs: Vec<(&str, &str)>) -> Result<String> {
    pairs.sort_unstable();
    pairs.dedup();
    require!(
        !pairs.is_empty() && pairs.iter().all(|(_, h)| hex(h, 64)),
        "pin digest"
    );
    Ok(digest(&serde_json::to_vec(&pairs).unwrap()))
}
fn pin(p: &MirrorPackage) -> Result<Option<String>> {
    if p.members.iter().all(|m| m.sha256.is_none()) {
        return Ok(None);
    }
    let pairs = p
        .members
        .iter()
        .map(|m| {
            Ok((
                m.file.as_str(),
                m.sha256.as_deref().ok_or("partial digest")?,
            ))
        })
        .collect::<Result<_>>()?;
    fingerprint(pairs).map(Some)
}

// Reviewed case identity and expected pin are independent of the current mirror.
const PROOFS: &[(&str, &str, &str)] = &[
    (
        "binscatter2",
        "stepner_binscatter2",
        "7e1630affa643dc49f33963f58872df74123c02797fa8771abb573a2e335a5a4",
    ),
    (
        "binscatter",
        "stepner_binscatter",
        "440c81079ff25b17fc7cb649bc80ecb8ed1c2f6e78ee72470f32a19edf672f08",
    ),
    (
        "boottest",
        "community_11_boottest",
        "b9275aedf89c6609faa077b10b1b314eef89fe02f08dbd850f286759e4cd67d7",
    ),
    (
        "calipmatch",
        "stepner_calipmatch",
        "95d3b8903180bd369cf09569435756f1d5e4e498a35a47c2d20f400c05b6380f",
    ),
    (
        "csdid",
        "community_11_csdid_drdid",
        "92771cd7b627e067574f68c3cbbab1868d5baaefd7a357ae06afe347b6b8ec9c",
    ),
    (
        "did_imputation",
        "community_11_did_imputation",
        "8ea96a0a464e0a9ed521d27e5ebdd87d15c342911d5a4eba07bb062147dd1a44",
    ),
    (
        "did_multiplegt_dyn",
        "community_11_did_multiplegt_dyn",
        "9e56fba38b099d5fab60d9c191145de6f64a1310ca3bf7782cddaec42e70f37b",
    ),
    (
        "drdid",
        "community_11_csdid_drdid",
        "297dc98a02e5cc084fd98339007a7f043987eb57fc7583aeb454434c66eb2c80",
    ),
    (
        "eventstudyinteract",
        "community_11_eventstudyinteract",
        "96398d3bd7e0acdc96c5c841017f46b5b2a1c5f8472eeaad3a8582fba96642ef",
    ),
    (
        "fastxtile",
        "stepner_fastxtile",
        "6d43d551ed429c19b34fb48905b7cf99e9c6862f14ed3a87cf717bc8a7838d61",
    ),
    (
        "ivcrc",
        "community_11_ivcrc",
        "90eb79457d8397e4c21c8090f7c040a8404c8754ac9fb4da7204bf9f6238bf80",
    ),
    (
        "maptile",
        "stepner_maptile",
        "252056ab526fd9a11ad29b23212e7892869ceae2e5866c70d569cadff1aff61a",
    ),
    (
        "mergepoly",
        "stepner_mergepoly",
        "de8aab6b0a59bee9aa5cff1eb089e5e4c2539ab9c15a41eadda3ad393f432fbd",
    ),
    (
        "rdperm",
        "community_11_rdperm",
        "03bbab2accc27403ada2b5fced9ea297b9ebd9e4a25144309be148ede5249873",
    ),
    (
        "regsensitivity",
        "community_11_regsensitivity",
        "42761f1a3b996985407dc081996541496af08561f27472fd7efbe6a1a07abc7d",
    ),
    (
        "saven",
        "stepner_saven",
        "3b60206ddc721564fdcc37e97e82b09d6eaffa6108b82c01f38a4a64b4d268a2",
    ),
    (
        "sdid",
        "community_11_sdid",
        "223baa7994fb120a169958cd8094e6d6b2f026da645dd77110fc00123b4f9b60",
    ),
    (
        "sreg",
        "community_11_sreg",
        "b1f4bdf63dc4036bf20047a60d63be2cea005af663bcf96a3975391080c13d6f",
    ),
    (
        "vam",
        "stepner_vam",
        "756c742a2f2fbaddd566a5467f47adc619d31b12dda6663f1a70b4a1238d9807",
    ),
    (
        "weakivtest",
        "community_11_weakivtest",
        "0cd2c889e951cb0fbe1a026033c7782bd2e2eae7d739e1f9da9cde14ef7272cb",
    ),
];
const BUNDLES: &[(&str, &str, &str)] = &[
    (
        "cgmwildboot_2",
        "W3-4",
        "b37892b5ec94ee92dcf5cb92a85ca45874aa9e5526dd602468f370317f722c70",
    ),
    (
        "generateif",
        "W3-3",
        "72656a197bf3ec6e8148247a9207fafa009c174755b9cb6903f249d2ee53daa5",
    ),
    (
        "randcmd",
        "W3-5",
        "3ae33d23d032300915f7b504c4dc1c166016d6eb037cebd0d7397fedea216c1a",
    ),
    (
        "sigstar",
        "W3-2",
        "4b05dad307a9614b4038fe27352cf64e525991ce10064f8261aa26af97f187e5",
    ),
    (
        "sigstar",
        "W3-5",
        "8b4bd057279f62d237b9efe1160cd985835459ae9b62fc28c89ca09cdaa82b23",
    ),
    (
        "swindex",
        "W3-1",
        "c7ed18614f03791f02b6514685deca810c61e66ab4859d7560768625bf7ce1b5",
    ),
    (
        "unique",
        "W3-4",
        "1dac1bb8552530e86047c73d50040b07f59a010bda54bfd0d81e9996f4ecca5d",
    ),
];

// Reviewed table producers, estimate commands and pinned execution traces.
const COMMANDS: &[(&str, &[&str])] = &[
    (
        "core/e4guhx-teacher-content-knowledge-indian-secondary-schools",
        &["estout", "esttab", "reghdfe", "swindex"],
    ),
    (
        "core/y9tzqi-eviction-poverty-american-cities",
        &["eststo", "esttab"],
    ),
    (
        "core/yvr9wm-flexible-heterogeneous-treatment-effects-difference-differences",
        &["estpost", "eststo", "esttab"],
    ),
    (
        "core/0ftwnu-sex-power-adolescence-intimate-partner-violence",
        &["esttab"],
    ),
    (
        "core/rdtn4l-inflation-literacy-inflation-expectations-trust-central",
        &["estpost", "esttab"],
    ),
    (
        "core/xp63f9-exposure-covid-19-stock-market-crash",
        &["esttab", "sigstar"],
    ),
    (
        "core/28269-partial-identification-distributional-preferences-welfare-ranking",
        &["estpost", "esttab", "generateif"],
    ),
    (
        "core/26967-facial-attractiveness-lifetime-earnings-cohort-study",
        &[],
    ),
    (
        "core/oadrdm-fighting-learning-crisis-developing-countries-randomized",
        &["cgmwildboot_2"],
    ),
    (
        "core/2klnfx-party-competition-political-activism-randcmd-tables-1-2",
        &["esttab", "randcmd", "sigstar"],
    ),
];
const MANIFEST: &str = "tests/replication_bundles/manifest.json";
const ROSTER: &str = "crates/rustata-stata-test/gauntlet/papers_11_30_roster.json";

fn measured(sha: &str, file: &str) -> Result<Vec<u8>> {
    require!(hex(sha, 40), "commit");
    let result = Command::new("git")
        .args(["show", &format!("{sha}:{file}")])
        .output()
        .map_err(|_| "git")?;
    require!(result.status.success(), "measured metadata");
    Ok(result.stdout)
}
fn release(g: &GitEvidence, b: &ReleaseBinaryEvidence, after: &str) -> Result<()> {
    require!(
        g.clean && g.dirty_entries.is_empty() && hex(&g.sha, 40),
        "dirty capture"
    );
    require!(
        b.profile == "release"
            && b.fresh
            && b.byte_length > 0
            && b.inputs_checked > 0
            && b.stale_inputs.is_empty()
            && hex(&b.sha256, 64)
            && b.sha256 == after
            && hex(&b.embedded_source_sha256, 64)
            && b.embedded_source_sha256 == b.workspace_source_sha256,
        "binary provenance"
    );
    Ok(())
}
fn near(actual: Option<f64>, expected: f64) -> bool {
    expected.is_finite()
        && expected > 0.
        && actual.is_some_and(|x| x > 0. && (x - expected).abs() <= 1e-9 * expected.max(1.))
}
fn timing(e: &EngineTiming, name: &str, binary: &str) -> Result<f64> {
    require!(
        e.engine == name
            && e.binary == binary
            && e.reps_ms.len() == 3
            && e.reps_process_ms.len() == 3
            && e.reps_wall_ms.len() == 3
            && e.warmup_ms.len() == 1
            && e.failures.is_empty()
            && e.timeouts == 0
            && e.reps_ms
                .iter()
                .chain(&e.reps_process_ms)
                .chain(&e.reps_wall_ms)
                .chain(&e.warmup_ms)
                .all(|x| x.is_finite() && *x > 0.),
        "engine samples"
    );
    let value = median(&e.reps_ms).ok_or("median")?;
    require!(near(e.median_ms, value), "engine median");
    Ok(value)
}
fn core_rows(report: &mut ReplicationReport, manifest: &BundleManifest) -> Result<Vec<Value>> {
    require!(
        report.mode == ReportMode::Benchmark,
        "No benchmark timings. Run sync with --measure."
    );
    // v6 and older timed the whole engine process, Stata's Java start included. Only paper-only
    // times (v7) are published.
    require!(
        report.schema_version == 7 && report.benchmark_jobs == Some(1),
        "core protocol"
    );
    require!(
        report.schema == "rustata.replication_report"
            && report.scope == "W2+W3"
            && report.benchmarks_enabled
            && !report.filtered
            && report.workflow_filter.is_none()
            && report.parity_jobs > 0
            && report.engine_threads_per_capture == 1
            && report.workflows.len() == manifest.workflows.len()
            && report.problems().is_empty()
            && report.reference_engine.engine == "stata-se"
            && report.benchmarks_complete
            && report.denominator == 10
            && report.summary.all_passed
            && report.summary.selected_workflows_passed
            && report.benchmark_protocol == Some(BenchmarkProtocol::standard(1, 3)),
        "core admission"
    );
    let mut rows = vec![];
    for (w, locked) in report.workflows.iter_mut().zip(&manifest.workflows) {
        let expected = WorkflowReport::new(locked);
        require!(
            w.slot == locked.slot
                && w.workflow_id == locked.workflow_id
                && w.doi == locked.doi
                && w.title == locked.title
                && w.entrypoint == locked.entrypoint
                && w.declared_outputs == expected.declared_outputs
                && w.declared_estimates == expected.declared_estimates
                && w.expected_estimate_probes == expected.expected_estimate_probes,
            "core identity"
        );
        require!(
            w.parity_passed
                && w.failures.is_empty()
                && w.observables_total == w.observables.len()
                && w.observables_verified == w.observables_total,
            "core parity"
        );
        let mut outputs: BTreeSet<_> = locked
            .expected_outputs
            .iter()
            .map(|o| o.relative_staging_path.clone())
            .collect();
        let mut probes = BTreeSet::new();
        for decl in &locked.expected_estimates {
            for probe in probe_specs(decl).map_err(|_| "probe")? {
                require!(probes.insert(probe.name), "duplicate probe");
            }
        }
        let mut required =
            BTreeSet::from(["qualification", "terminal_estimation", "eof", "run_parity"]);
        if w.slot.starts_with("W3") {
            required.insert("trace");
        }
        for c in &w.observables {
            require!(
                c.passed
                    && match c.kind.as_str() {
                        "output" => outputs.remove(&c.name),
                        "estimate" => probes.remove(&c.name),
                        kind => required.remove(kind),
                    },
                "core evidence"
            );
        }
        require!(
            required.is_empty() && outputs.is_empty() && probes.is_empty(),
            "missing evidence"
        );
        let t = w.timing.as_mut().ok_or("missing timing")?;
        require!(
            t.warmups == 1
                && t.reps == 3
                && t.timeout_secs > 0
                && t.timing_basis == TimingBasis::PaperOnly,
            "timing protocol"
        );
        let s = timing(&t.stata_se, "stata-se", &report.reference_engine.binary)?;
        let r = timing(&t.rustata, "rustata", &report.release_binary.path)?;
        require!(near(t.speedup, s / r), "ratio");
        t.stata_se.median_ms = Some(s);
        t.rustata.median_ms = Some(r);
        t.speedup = Some(s / r);
        rows.push(json!({"key":format!("core/{}",w.workflow_id),"slot":w.slot,"stataMs":s,"rustataMs":r,"outputs":w.declared_outputs,"estimates":w.expected_estimate_probes}));
    }
    let supplied = json!(report.summary);
    report.summarize();
    let actual = json!(report.summary);
    for (field, v) in actual.as_object().unwrap() {
        require!(
            if v.is_f64() {
                near(supplied[field].as_f64(), v.as_f64().unwrap())
            } else {
                v == &supplied[field]
            },
            "core summary"
        );
    }
    Ok(rows)
}

fn extended_rows(report: &GauntletReport, roster: &GauntletRoster) -> Result<Vec<Value>> {
    require!(
        report.schema == "rustata.gauntlet_papers_11_30_report"
            && report.schema_version == 1
            && report.roster_schema_version == 1
            && report.frozen_roster_version == 6
            && report.frozen_roster_sha256 == roster.frozen_roster_sha256
            && report.full_denominator
            && !report.filtered
            && report.filter_tokens.is_empty()
            && report.slots.len() == 23
            && report.mode == "parity (fast 1-pass, no benchmark reps)"
            && report.engine_threads_per_capture == 1
            && report.rtol == DEFAULT_RTOL
            && report.atol == DEFAULT_ATOL
            && report.problems().is_empty()
            && report.scoreboard == Scoreboard::tally(&report.slots),
        "extended admission"
    );
    let mut rows = vec![];
    for (row, slot) in report.slots.iter().zip(&roster.slots) {
        require!(
            row.id == slot.id
                && row.role == slot.role
                && row.canary == slot.canary
                && row.title == slot.title
                && row.source == slot.source
                && row.pinned_version == slot.pinned_version
                && row.exclusions == slot.exclusion_handling,
            "extended identity"
        );
        let mut computed = row.clone();
        computed.finish();
        require!(
            computed.status == row.status
                && computed.tables_checked == row.tables_checked
                && computed.tables_passed == row.tables_passed
                && computed.figures_checked == row.figures_checked
                && computed.figures_passed == row.figures_passed
                && computed.observables_checked == row.observables_checked
                && computed.observables_passed == row.observables_passed,
            "extended accounting"
        );
        let mut counts = BTreeMap::new();
        for check in &row.checks {
            require!(
                // The newer roster declares an additional private witness on #20.
                // Older measured rosters must still reject this kind.
                (slot.sortseed_invariance.is_some() && check.kind == "sortseed_invariance")
                    || matches!(
                        check.kind.as_str(),
                        "completion"
                            | "entrypoint_rc"
                            | "required"
                            | "artifact"
                            | "table"
                            | "dataset"
                            | "figure"
                            | "observables"
                            | "checkpoint"
                    ),
                "extended kind"
            );
            let pair = counts
                .entry(check.kind.as_str())
                .or_insert((0usize, 0usize));
            pair.0 += usize::from(check.passed);
            pair.1 += 1;
        }
        let count = |kind: &str| counts.get(kind).copied().unwrap_or_default();
        let pair = |kind: &str| {
            let (passed, total) = count(kind);
            json!({"passed":passed,"total":total})
        };
        match row.status {
            SlotStatus::Blocked => require!(row.blocker.is_some(), "missing blocker"),
            SlotStatus::Fail => require!(
                !row.failures.is_empty() && row.blocker.is_none(),
                "missing failure"
            ),
            SlotStatus::Pass => {
                require!(
                    row.blocker.is_none()
                        && slot.blocker.is_none()
                        && row.failures.is_empty()
                        && row.checks.iter().all(|c| c.passed)
                        && count("entrypoint_rc").1 == slot.runs.len()
                        && count("completion").1 == 1
                        && count("observables").1 == slot.runs.len()
                        && count("checkpoint").1 == slot.checkpoints.len()
                        && count("sortseed_invariance").1
                            == usize::from(slot.sortseed_invariance.is_some())
                        && slot
                            .checkpoints
                            .iter()
                            .all(|ck| row.checks.iter().any(
                                |c| c.kind == "checkpoint" && c.path == checkpoint_file(&ck.id)
                            ))
                        && !slot.required_checks.is_empty()
                        && row
                            .checks
                            .iter()
                            .filter(|c| c.kind == "required")
                            .map(|c| c.path.clone())
                            .eq(slot
                                .required_checks
                                .iter()
                                .map(|r| format!("expected_outputs[{}]", r.expected_output))),
                    "extended pass"
                );
                for rule in &slot.required_checks {
                    require!(
                        rule.required_paths
                            .iter()
                            .all(|p| row.checks.iter().any(|c| c.path == *p
                                && match rule.kind {
                                    RequiredCheckKind::Table =>
                                        matches!(c.kind.as_str(), "dataset" | "table"),
                                    RequiredCheckKind::Figure => c.kind == "figure",
                                    RequiredCheckKind::Observable => false,
                                })),
                        "required file"
                    );
                }
                // The public descriptions in the three reviewed receipts are conditional
                // on these requirements. A changed definition needs editorial review.
                let measures: &[&str] = match row.id.as_str() {
                    "#19" => {
                        require!(
                            slot.required_checks
                                .iter()
                                .any(|rule| rule.exact_rows == Some(6))
                                && count("dataset").1 == 1,
                            "dataset receipt"
                        );
                        &[
                            "e(tau_cl)",
                            "e(tau_bc)",
                            "e(pv_rb)",
                            "e(ci_l_rb)",
                            "e(ci_r_rb)",
                            "e(h_l)",
                            "e(b_l)",
                        ]
                    }
                    "#24" => &["e(b)", "e(V)", "e(se)"],
                    "#25" => &["e(ATT)", "e(se)"],
                    _ => &[],
                };
                require!(
                    measures.iter().all(|prefix| slot
                        .required_checks
                        .iter()
                        .any(|rule| rule.prefix == *prefix && rule.checkpoints.is_empty())),
                    "result receipt"
                );
                for (e, engine) in [
                    (&row.reference, GauntletEngine::StataSe),
                    (&row.candidate, GauntletEngine::Rustata),
                ] {
                    let e = e.as_ref().ok_or("missing engine")?;
                    require!(
                        e.engine == engine
                            && e.completed
                            && !e.timed_out
                            && e.error.is_none()
                            && e.wall_secs.is_finite()
                            && e.wall_secs > 0.
                            && e.entry_rcs == vec![Some(0); slot.runs.len()],
                        "extended completion"
                    );
                }
            }
        }
        if row.role == SlotRole::Original {
            rows.push(json!({"key":format!("extended/{}",&slot.id[1..]),"status":row.status,"tables":pair("table"),"datasets":pair("dataset"),"figures":pair("figure"),"finalResults":pair("observables"),"intermediateResults":pair("checkpoint"),"patches":row.patches_applied.len(),"exclusions":row.exclusions.len()}));
        }
    }
    Ok(rows)
}
fn catalog(manifest: &BundleManifest) -> Result<Value> {
    let packages = &builtin_manifest().packages;
    let dispatch: BTreeSet<_> = NATIVE_DISPATCH_COMMANDS
        .iter()
        .map(|n| n.to_ascii_lowercase())
        .collect();
    let mut remaining = dispatch.clone();
    let mut native = vec![];
    for item in NATIVE_COMPANIONS {
        require!(
            packages.iter().any(|p| p.name == item.package
                && p.version == item.version
                && p.kind == PackageKind::NativeCompanion),
            "native version"
        );
        let names: BTreeSet<_> = item
            .commands
            .iter()
            .map(|s| s.to_ascii_lowercase())
            .collect();
        let mut commands = vec![];
        for name in names.intersection(&dispatch) {
            require!(remaining.remove(name), "duplicate command");
            commands.push(name);
        }
        native.push(json!({"package":item.package,"version":item.version,"commands":commands,"headersOnly":names.difference(&dispatch).collect::<Vec<_>>()}));
    }
    let mut source = vec![];
    for p in packages
        .iter()
        .filter(|p| p.kind == PackageKind::PureSource)
    {
        let name = p.name.to_ascii_lowercase();
        let hash = pin(p)?;
        let origin = match p.source.split_once(':').map(|x| x.0) {
            Some("github") => "github",
            Some("ssc") => "ssc",
            Some("doi") => "bundle",
            Some("net") => "net",
            _ => return Err("unknown origin"),
        };
        let fallback = GITHUB_PURE_SOURCE_PINS.iter().find(|f| f.package == name);
        if let Some(f) = fallback {
            require!(
                hex(f.full_sha, 40)
                    && hash.is_some()
                    && p.source.split_whitespace().next() == Some(&format!("github:{}", f.repo))
                    && p.git_sha
                        .as_ref()
                        .is_some_and(|sha| f.full_sha.starts_with(sha)),
                "fallback pin"
            );
        }
        let mut proofs = vec![];
        for &(pkg, case, expected) in PROOFS {
            if pkg != name {
                continue;
            }
            require!(hash.as_deref() == Some(expected), "changed proof");
            let suite = if case.starts_with("stepner_") {
                "stepner"
            } else {
                "community11"
            };
            let commands = if pkg == "saven" {
                vec!["save12", "save13"]
            } else {
                vec![pkg]
            };
            proofs.push(
                json!({"suite":suite,"caseId":case,"fingerprint":expected,"commands":commands}),
            );
        }
        let state = if hash.is_none() {
            "identity"
        } else if name == "maptile_geo" {
            "asset"
        } else if proofs.is_empty() {
            "pinned"
        } else {
            "verified"
        };
        let version = if hash.is_none() {
            "Identity only"
        } else if p.version.starts_with(|c: char| c.is_ascii_digit())
            || p.version == "November 22, 2023"
        {
            &p.version
        } else {
            "Pinned snapshot"
        };
        source.push(json!({"package":name,"version":version,"origin":origin,"revision":p.git_sha,"fingerprint":hash,"state":state,"proofs":proofs,"fallback":fallback.map(|f|json!({"repo":f.repo,"sha":f.full_sha}))}));
    }
    for required in REQUIRED_WAVE2_PACKAGES
        .iter()
        .copied()
        .chain(PROOFS.iter().map(|p| p.0))
        .chain(GITHUB_PURE_SOURCE_PINS.iter().map(|f| f.package))
    {
        require!(
            source.iter().any(|p| p["package"] == required),
            "missing source"
        );
    }
    let mut cases = vec![];
    for &(pkg, slot, expected) in BUNDLES {
        let w = manifest
            .workflows
            .iter()
            .find(|w| w.slot == slot)
            .ok_or("bundle slot")?;
        let dep = w
            .stata_dependency_packages
            .iter()
            .find(|p| p.name.eq_ignore_ascii_case(pkg))
            .ok_or("bundle package")?;
        let h = dep.sha256.as_deref().ok_or("bundle digest")?;
        let mut hashes = BTreeSet::from([h]);
        for file in dep.files.iter().flatten() {
            hashes.insert(&file.sha256);
        }
        for file in w
            .expected_disk_ados
            .iter()
            .filter(|a| a.program.eq_ignore_ascii_case(pkg))
        {
            hashes.insert(&file.sha256);
        }
        let mut pairs = vec![];
        for hash in hashes {
            let n = pairs.len();
            for input in &w.input_files {
                if input.staged_sha256 == hash && input.sha256 == hash {
                    pairs.push((input.relative_staging_path.as_str(), hash));
                }
            }
            require!(pairs.len() > n, "missing input pin");
        }
        require!(fingerprint(pairs)? == expected, "bundle proof");
        let test = if pkg == "generateif" {
            "generate_if"
        } else {
            pkg
        };
        let case = format!("community_ado_live_w3_{}_{}", &slot[3..], test);
        cases.push(json!({"package":pkg,"slot":slot,"proof":{"suite":"bundle","caseId":case,"fingerprint":expected,"commands":[pkg]}}));
    }
    for rows in [&mut native, &mut source] {
        rows.sort_by_key(|row| row["package"].to_string());
    }
    Ok(
        json!({"schemaVersion":1,"native":native,"source":source,"dispatchOnly":remaining,"bundleCases":cases,
 "docket":[{"kind":"package","name":"asdoc","reason":"coverage","scope":"Export results to Word documents"},
 {"kind":"package","name":"synth","reason":"coverage","scope":"Estimate synthetic controls for comparative case studies"}]}),
    )
}

/// A data file of rustata.org, whose repository runs this program with `RUSTATA_SITE_DATA` set.
fn site_data(name: &str) -> Result<String> {
    let folder = std::env::var("RUSTATA_SITE_DATA").map_err(|_| "RUSTATA_SITE_DATA")?;
    Ok(format!("{folder}/{name}"))
}
fn identities(m: &BundleManifest, r: &GauntletRoster) -> Result<()> {
    require!(
        m.schema == "rustata.replication_manifest"
            && m.schema_version == 1
            && m.workflows.len() == 10
            && r.slots.len() == 23
            && r.schema_version == 1
            && r.frozen_roster_version == 6
            && r.problems().is_empty(),
        "manifest"
    );
    let data: Value = serde_json::from_slice(
        &fs::read(site_data("paper-metadata.json")?).map_err(|_| "metadata")?,
    )
    .map_err(|_| "metadata")?;
    let mut rows = data["entries"].as_array().ok_or("identities")?.iter();
    for w in &m.workflows {
        let row = rows.next().ok_or("missing core")?;
        let title = w
            .title
            .split_once(": ")
            .filter(|(s, _)| s.eq_ignore_ascii_case("Replication data for"))
            .map_or(w.title.as_str(), |(_, t)| t);
        let title = title
            .strip_prefix('\'')
            .and_then(|s| s.strip_suffix('\''))
            .unwrap_or(title);
        let packages: BTreeSet<_> = w
            .stata_dependency_packages
            .iter()
            .filter(|p| !(w.slot == "W3-2" && p.name == "lean2 scheme"))
            .map(|p| p.name.to_ascii_lowercase())
            .collect();
        let key = format!("core/{}", w.workflow_id);
        let commands = COMMANDS
            .iter()
            .find(|c| c.0 == key)
            .ok_or("unreviewed commands")?
            .1;
        require!(
            row["key"] == key
                && row["commands"] == json!(commands)
                && row["packages"] == json!(packages)
                && row["title"] == title
                && row["sources"] == json!([{"type":"doi","id":w.doi.strip_prefix("doi:")}])
                && row["category"] == "paper",
            "core metadata"
        );
    }
    for slot in r.slots.iter().filter(|s| s.role == SlotRole::Original) {
        let row = rows.next().ok_or("missing extended")?;
        let (kind, source) = slot.source.split_once(':').ok_or("source")?;
        let subjects: &[&str] = match slot.id.as_str() {
            "#14" => &["csdid", "did_imputation", "drdid", "eventstudyinteract"],
            "#19" => &["rdrobust"],
            "#20" => &["rdperm"],
            "#21" => &["boottest"],
            "#23" => &["regsensitivity"],
            "#24" => &["ivcrc"],
            "#25" => &["sdid"],
            "#27" => &["sreg"],
            _ => &[],
        };
        let packages: BTreeSet<_> = slot
            .dependencies
            .iter()
            .map(String::as_str)
            .filter(|p| !(slot.id == "#17" && *p == "jop17-bundled-mlib"))
            .chain(subjects.iter().copied())
            .collect();
        let sources: Vec<_> = source
            .split(" + ")
            .map(|id| json!({"type":kind,"id":id}))
            .collect();
        require!(
            row["key"] == format!("extended/{}", &slot.id[1..])
                && row["title"] == slot.title
                && row["sources"] == json!(sources)
                && row["commands"] == json!(subjects)
                && row["packages"] == json!(packages)
                && row["category"]
                    == if slot.id == "#14" {
                        "collection"
                    } else if kind == "doi" {
                        "paper"
                    } else {
                        "software"
                    },
            "extended metadata"
        );
    }
    require!(rows.next().is_none(), "extra identity");
    Ok(())
}
fn read(path: &str) -> Result<Vec<u8>> {
    fs::read(path).map_err(|_| "missing input")
}
fn metadata(m: &[u8], r: &[u8]) -> Result<(BundleManifest, GauntletRoster)> {
    let manifest = serde_json::from_slice(m).map_err(|_| "manifest schema")?;
    let roster = serde_json::from_slice(r).map_err(|_| "roster schema")?;
    identities(&manifest, &roster)?;
    Ok((manifest, roster))
}
// Check the public joins against the same typed declarations as the live harness.
// The measured commit can precede this checkout, including in an offline shallow clone.
fn published_counts(manifest: &BundleManifest, current: &Value) -> Result<()> {
    let rows = current["core"].as_array().ok_or("timed rows")?;
    require!(rows.len() == manifest.workflows.len(), "timed row count");
    for (row, locked) in rows.iter().zip(&manifest.workflows) {
        let expected = WorkflowReport::new(locked);
        require!(
            row["key"] == format!("core/{}", locked.workflow_id)
                && row["slot"] == locked.slot
                && row["outputs"] == expected.declared_outputs
                && row["estimates"] == expected.expected_estimate_probes,
            "published evidence"
        );
    }
    Ok(())
}
fn run() -> Result<Value> {
    let (manifest, _) = metadata(&read(MANIFEST)?, &read(ROSTER)?)?;
    let packages = catalog(&manifest)?;
    let args: Vec<_> = std::env::args().skip(1).collect();
    if args.is_empty() {
        let data: Value = serde_json::from_slice(&read(&site_data("benchmarks.generated.json")?)?)
            .map_err(|_| "public snapshot")?;
        published_counts(&manifest, &data["current"])?;
        return Ok(json!({"packages":packages}));
    }
    require!(args.len() == 2, "report pair");
    let a = read(&args[0])?;
    let b = read(&args[1])?;
    let mut c: ReplicationReport = serde_json::from_slice(&a).map_err(|_| "core schema")?;
    require!(
        c.mode == ReportMode::Benchmark,
        "No benchmark timings. Run sync with --measure."
    );
    let e: GauntletReport = serde_json::from_slice(&b).map_err(|_| "extended schema")?;
    release(
        &c.git,
        &c.release_binary,
        &c.release_binary_sha256_after_run,
    )?;
    release(
        &e.git,
        &e.release_binary,
        &e.release_binary_sha256_after_run,
    )?;
    require!(
        c.git.sha == e.git.sha
            && c.release_binary == e.release_binary
            && c.reference_cache.stata_se == e.stata_se,
        "mismatched pair"
    );
    let identity = e.stata_se.as_ref().ok_or("reference")?;
    let version = identity
        .version
        .strip_prefix("stata_version=")
        .and_then(|v| v.split_once(';'))
        .ok_or("version")?
        .0;
    require!(
        identity.version.ends_with("; edition=SE")
            && identity.byte_length > 0
            && identity.path == c.reference_engine.binary,
        "reference identity"
    );
    let m = measured(&c.git.sha, MANIFEST)?;
    let r = measured(&c.git.sha, ROSTER)?;
    let (manifest, roster) = metadata(&m, &r)?;
    require!(packages == catalog(&manifest)?, "changed bundle pins");
    let core = core_rows(&mut c, &manifest)?;
    let extended = extended_rows(&e, &roster)?;
    Ok(
        json!({"packages":packages,"current":{"protocol":1,"rustataThreads":1,"referenceThreads":1,"coreAt":c.generated_at_utc,"extendedAt":e.generated_at_utc,"commit":c.git.sha,"binarySha256":c.release_binary.sha256,"reference":{"edition":"SE","version":version,"binarySha256":identity.sha256},"manifestSha256":digest(&m),"rosterSha256":digest(&r),"frozenRosterSha256":e.frozen_roster_sha256,"coreReportSha256":digest(&a),"extendedReportSha256":digest(&b),"warmups":1,"reps":3,"core":core,"extended":extended}}),
    )
}
fn main() {
    match run() {
        Ok(projection) => println!("{projection}"),
        Err(field) => {
            eprintln!("export: {field}");
            std::process::exit(1)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    #[ignore = "needs RUSTATA_SITE_DATA, the data folder of the website"]
    fn published_catalog_tracks_kernel_and_checked_proofs() {
        std::env::set_current_dir(concat!(env!("CARGO_MANIFEST_DIR"), "/../..")).unwrap();
        let (m, _) = metadata(&read(MANIFEST).unwrap(), &read(ROSTER).unwrap()).unwrap();
        let mut data: Value = serde_json::from_slice(
            &read(&site_data("benchmarks.generated.json").unwrap()).unwrap(),
        )
        .unwrap();
        published_counts(&m, &data["current"]).unwrap();
        data["current"]["core"][0]["estimates"] = json!(null);
        assert!(published_counts(&m, &data["current"]).is_err());
        let tracked: Value =
            serde_json::from_slice(&read(&site_data("packages.generated.json").unwrap()).unwrap())
                .unwrap();
        assert_eq!(catalog(&m).unwrap(), tracked);
        let families = tracked["native"].as_array().unwrap();
        assert_eq!(families.len(), NATIVE_COMPANIONS.len());
        let commands: BTreeSet<_> = families
            .iter()
            .flat_map(|p| p["commands"].as_array().unwrap())
            .chain(tracked["dispatchOnly"].as_array().unwrap())
            .map(|n| n.as_str().unwrap())
            .collect();
        assert_eq!(commands, NATIVE_DISPATCH_COMMANDS.iter().copied().collect());
        assert_eq!(
            tracked["source"].as_array().unwrap().len(),
            builtin_manifest()
                .packages
                .iter()
                .filter(|p| p.kind == PackageKind::PureSource)
                .count()
        );
        for (_, case, _) in PROOFS {
            assert!(
                std::path::Path::new(&format!("tests/differential/golden/{case}.run.json"))
                    .is_file()
            );
        }
    }
    #[test]
    fn sample_validation_recomputes_median() {
        let mut e = EngineTiming {
            engine: "test".into(),
            binary: "test".into(),
            warmup_ms: vec![10.],
            reps_ms: vec![2., 1., 3.],
            reps_process_ms: vec![3.5; 3],
            reps_wall_ms: vec![4.; 3],
            median_ms: Some(2.),
            ..Default::default()
        };
        assert_eq!(timing(&e, "test", "test"), Ok(2.));
        e.median_ms = Some(3.);
        assert!(timing(&e, "test", "test").is_err());
        e.median_ms = Some(2.);
        e.reps_wall_ms.pop();
        assert!(timing(&e, "test", "test").is_err());
        e.reps_wall_ms.push(4.);
        e.reps_process_ms.pop();
        assert!(timing(&e, "test", "test").is_err());
    }
}
