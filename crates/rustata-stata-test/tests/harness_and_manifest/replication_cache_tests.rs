//! Offline proofs for the decoupled parity / benchmark replication run.
//!
//! - the fail-closed stata-se reference capture cache: every key component forces a miss and a
//!   fresh capture, `RUSTATA_REFRESH_STATA_CACHE=1` re-captures a warm entry, corrupt entries
//!   and blobs miss, captures round-trip exactly, and nothing log-derived is ever persisted;
//! - the explicit report schema: a parity-only report can never pass as a timed benchmark, and
//!   benchmark mode fails closed on missing timings;
//! - bounded parallel parity (workflows and their estimate probes share one `EngineSlots`
//!   budget) never exceeds the budget and returns the same canonical rows as serial parity;
//! - a `RUSTATA_WORKFLOW_FILTER` subset never claims a full-denominator release PASS.
//!
//! Every cache here lives in a `tempfile` directory removed when the test ends (the real
//! `$HOME/.cache/rustata-stata-ref-cache` is never touched offline).

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use rustata_stata_test::bundles::{
    self, BundleManifest, LockedWorkflow, ManifestAmendment, StagedWorkflow,
};
use rustata_stata_test::report::ref_cache::{
    CACHE_KEY_PREFIX_LEN, ReferenceCacheEntry, canonical_sha256, capture_driver_sha256,
    capture_driver_sha256_of, capture_driver_sources, stata_identity_case, stata_version_string,
    uncacheable_reason,
};
use rustata_stata_test::report::{
    BENCH_REPS, BENCH_WARMUPS, BenchmarkProtocol, CacheStatus, DEFAULT_PARITY_JOBS_CAP,
    ENGINE_THREADS_PER_CAPTURE, ENV_BENCH, ENV_PARITY_JOBS, ENV_REFRESH_STATA_CACHE,
    ENV_STATA_REF_CACHE, ENV_WORKFLOW_FILTER, ENV_WORKFLOW_JOBS, EngineSlots, EngineTiming,
    GitEvidence, ObservableCheck, REFERENCE_CAPTURE_SCHEMA_VERSION, REPORT_SCHEMA_VERSION,
    ReferenceCache, ReferenceCacheKey, ReferenceCacheKeyComponents, ReferenceEngineEvidence,
    ReferenceOverlay, ReleaseBinaryEvidence, ReplicationReport, ReplicationSettings, ReportMode,
    ReportSummary, STATA_REF_CACHE_DIR, StataSeIdentity, TimingBasis, WorkflowCacheProvenance,
    WorkflowFilter, WorkflowFilterEvidence, WorkflowReport, WorkflowTiming,
    evaluate_workflow_parity, execute_ordered, median, render_markdown, speedup,
};
use rustata_stata_test::{
    CapturedObservation, CapturedRun, DiffCase, DifferentialEngine, DifferentialError,
    ExecutionMode, LocalStataEngine, ScalarValue, scalar_key,
};

// ---------------------------------------------------------------------------------------------
// Fixtures
// ---------------------------------------------------------------------------------------------

const OUTPUT: &str = "out/table1.tex";
const LOG_TEXT: &str = "log-derived stdout that must never be cached";

/// A fake stata-se: counts every live capture and returns observables derived from the case.
#[derive(Default)]
struct FakeStata {
    calls: AtomicUsize,
}

impl FakeStata {
    fn calls(&self) -> usize {
        self.calls.load(Ordering::SeqCst)
    }
}

impl DifferentialEngine for FakeStata {
    fn name(&self) -> &str {
        "fake-stata-se"
    }

    fn execute(&self, _case: &DiffCase) -> Result<CapturedObservation, DifferentialError> {
        Err(DifferentialError::InvalidCase(
            "legacy runs are not used".to_string(),
        ))
    }

    fn execute_run(&self, case: &DiffCase) -> Result<CapturedRun, DifferentialError> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        let mut obs = CapturedObservation::empty_completed(0);
        obs.scalars.insert(
            "e(N)".to_string(),
            ScalarValue::Float(case.do_script.len() as f64),
        );
        obs.scalars.insert(
            "e(cmd)".to_string(),
            ScalarValue::String(case.case_id.clone()),
        );
        obs.stdout = LOG_TEXT.to_string();
        for output in &case.capture_output_files {
            obs.output_files.insert(
                output.clone(),
                format!("\\begin{{table}} {} \\end{{table}}\n", case.case_id).into_bytes(),
            );
        }
        Ok(CapturedRun::from_single(obs))
    }
}

fn manifest() -> BundleManifest {
    bundles::load_locked_manifest().expect("tracked manifest.json")
}

fn locked(manifest: &BundleManifest, slot: &str) -> LockedWorkflow {
    manifest
        .workflows
        .iter()
        .find(|w| w.slot == slot)
        .unwrap_or_else(|| panic!("manifest has no {slot}"))
        .clone()
}

fn harness() -> String {
    "do \"main.do\"\n* @OBSERVE\n".to_string()
}

fn staged(harness: &str, main_do: &[u8]) -> StagedWorkflow {
    let case = DiffCase::workflow("w3.cache_fixture", harness)
        .with_input_file("main.do", main_do.to_vec())
        .with_input_file("data/input.csv", b"x,y\n1,2\n".to_vec())
        .with_reference_ssc_packages(["ftools"])
        .capture_output_files([OUTPUT]);
    StagedWorkflow {
        case,
        harness_do_script: harness.to_string(),
        inputs: Vec::new(),
        root_normalization: None,
        option2_wrapper: None,
    }
}

/// A probe-like second case of the same workflow (different script, same inputs).
fn probe_case(staged: &StagedWorkflow, n: usize) -> DiffCase {
    let mut case = staged.case.clone();
    case.case_id = format!("w3.cache_fixture.probe{n}");
    case.do_script = format!("do \"main.do\"\nscalar probe = {n}\n* @OBSERVE\n");
    case.capture_output_files.clear();
    case
}

fn identity() -> StataSeIdentity {
    StataSeIdentity {
        path: "/usr/local/stata19/stata-se".to_string(),
        canonical_path: "/usr/local/stata19/stata-se".to_string(),
        byte_length: 94_570_728,
        modified_unix_secs: 1_762_098_000,
        modified_subsec_nanos: 0,
        sha256: "5".repeat(64),
        version: "stata_version=19.5; born_date=01 Nov 2026; edition=SE".to_string(),
    }
}

/// A host reference `PLUS` tree listing `ftools` (and an unrelated package).
fn fake_plus(root: &Path) -> PathBuf {
    let plus = root.join("plus");
    fs::create_dir_all(plus.join("f")).unwrap();
    fs::create_dir_all(plus.join("u")).unwrap();
    fs::write(
        plus.join("f/ftools.ado"),
        b"*! ftools 2.49.1\nprogram ftools\nend\n",
    )
    .unwrap();
    fs::write(
        plus.join("f/fcollapse.ado"),
        b"*! fcollapse\nprogram fcollapse\nend\n",
    )
    .unwrap();
    fs::write(plus.join("u/unrelated.ado"), b"program unrelated\nend\n").unwrap();
    fs::write(
        plus.join("stata.trk"),
        "* 00000000\n\
         S http://fmwww.bc.edu/repec/bocode/f\n\
         N ftools.pkg\n\
         d ftools\n\
         f f/ftools.ado\n\
         f f/fcollapse.ado\n\
         e\n\
         S http://fmwww.bc.edu/repec/bocode/u\n\
         N unrelated.pkg\n\
         f u/unrelated.ado\n\
         e\n",
    )
    .unwrap();
    plus
}

#[derive(Clone)]
struct Fixture {
    locked: LockedWorkflow,
    amendments: Vec<ManifestAmendment>,
    staged: StagedWorkflow,
    overlay: ReferenceOverlay,
    identity: StataSeIdentity,
}

impl Fixture {
    fn new(plus_root: &Path) -> Self {
        let manifest = manifest();
        let staged = staged(&harness(), b"display 1 + 1\n");
        let overlay = ReferenceOverlay::from_host_plus(
            &staged.case.effective_reference_ssc_packages(),
            Some(&fake_plus(plus_root)),
        )
        .unwrap();
        Self {
            locked: locked(&manifest, "W3-5"),
            amendments: manifest.manifest_amendments.clone(),
            staged,
            overlay,
            identity: identity(),
        }
    }

    fn components(&self) -> ReferenceCacheKeyComponents {
        ReferenceCacheKeyComponents::for_workflow(
            &self.locked,
            &self.amendments,
            &self.staged,
            self.overlay.clone(),
            self.identity.clone(),
        )
        .unwrap()
    }

    fn key(&self) -> ReferenceCacheKey {
        ReferenceCacheKey::new(self.components()).unwrap()
    }
}

/// One reference pass over the workflow's full run and `probes` probe cases; returns the runs
/// the parity comparison would see and the provenance.
fn pass(
    cache: &ReferenceCache,
    workflow_id: &str,
    key: Result<ReferenceCacheKey, String>,
    live: &FakeStata,
    staged: &StagedWorkflow,
    probes: usize,
) -> (Vec<CapturedRun>, WorkflowCacheProvenance) {
    let session = cache.session(workflow_id, key, live);
    let mut runs = vec![session.execute_run(&staged.case).expect("full run")];
    for n in 0..probes {
        runs.push(session.execute_run(&probe_case(staged, n)).expect("probe"));
    }
    (runs, session.finish())
}

// ---------------------------------------------------------------------------------------------
// Cache key: every component forces a miss and a fresh capture
// ---------------------------------------------------------------------------------------------

#[test]
fn cache_key_is_deterministic_and_covers_the_capture_schema() {
    let tmp = tempfile::tempdir().unwrap();
    let f = Fixture::new(tmp.path());
    let a = f.key();
    let b = f.key();
    assert_eq!(a, b, "the key is deterministic");
    assert_eq!(a.digest.len(), 64);
    assert_eq!(a.prefix().len(), CACHE_KEY_PREFIX_LEN);
    let c = &a.components;
    assert_eq!(c.capture_schema_version, REFERENCE_CAPTURE_SCHEMA_VERSION);
    assert_eq!(c.capture_driver_sha256, capture_driver_sha256());
    assert_eq!(c.workflow_id, f.locked.workflow_id);
    assert_eq!(
        c.harness_do_script_sha256,
        rustata_stata_test::sha256_hex(harness().as_bytes())
    );
    assert_eq!(
        c.staged_inputs
            .keys()
            .map(String::as_str)
            .collect::<Vec<_>>(),
        ["data/input.csv", "main.do"]
    );
    assert_eq!(c.reference_overlay.staged_packages, ["ftools"]);
    assert_eq!(
        c.reference_overlay
            .files
            .keys()
            .map(String::as_str)
            .collect::<Vec<_>>(),
        ["f/fcollapse.ado", "f/ftools.ado"],
        "only the requested package's files are keyed"
    );
    assert!(c.reference_overlay.stata_trk_sha256.is_some());
}

#[test]
fn mutating_any_cache_key_component_misses_and_recaptures() {
    let plus_tmp = tempfile::tempdir().unwrap();
    let base = Fixture::new(plus_tmp.path());
    let base_key = base.key();

    type Mutation = (&'static str, &'static str, Box<dyn Fn(&mut Fixture)>);
    let mutations: Vec<Mutation> = vec![
        (
            "workflow ID",
            "workflow_id",
            Box::new(|f: &mut Fixture| f.locked.workflow_id.push_str("-renamed")),
        ),
        (
            "locked manifest entry",
            "manifest_entry_sha256",
            Box::new(|f: &mut Fixture| f.locked.timeout_secs += 1),
        ),
        (
            "manifest amendment for this workflow",
            "manifest_amendments_sha256",
            Box::new(|f: &mut Fixture| {
                f.amendments.push(ManifestAmendment {
                    ticket: "AIE-122".to_string(),
                    date: "2026-12-10".to_string(),
                    workflow_id: f.locked.workflow_id.clone(),
                    field: "expected_estimates[x].row_order_invariant".to_string(),
                    before: serde_json::Value::Bool(false),
                    after: serde_json::Value::Bool(true),
                    reason: "test".to_string(),
                });
            }),
        ),
        (
            "staged harness script",
            "harness_do_script_sha256",
            Box::new(|f: &mut Fixture| {
                f.staged.harness_do_script = format!("* v2\n{}", harness());
            }),
        ),
        (
            "staged data input",
            "staged_inputs",
            Box::new(|f: &mut Fixture| {
                f.staged
                    .case
                    .input_files
                    .insert("data/input.csv".to_string(), b"x,y\n1,3\n".to_vec());
            }),
        ),
        (
            "pinned Stata dependency package",
            "dependency_packages_sha256",
            Box::new(|f: &mut Fixture| {
                let file = f
                    .locked
                    .stata_dependency_packages
                    .iter_mut()
                    .flat_map(|p| p.files.iter_mut().flatten())
                    .next()
                    .expect("W3-5 pins a dependency package file");
                file.sha256 = "0".repeat(64);
            }),
        ),
        (
            "reference ado overlay",
            "reference_overlay",
            Box::new(|f: &mut Fixture| {
                let plus = PathBuf::from(f.overlay.host_plus.clone().unwrap());
                fs::write(plus.join("f/ftools.ado"), b"*! ftools 2.50.0\n").unwrap();
                f.overlay =
                    ReferenceOverlay::from_host_plus(&f.overlay.packages, Some(&plus)).unwrap();
                // Restore the host file for the next mutation's fixture.
                fs::write(
                    plus.join("f/ftools.ado"),
                    b"*! ftools 2.49.1\nprogram ftools\nend\n",
                )
                .unwrap();
            }),
        ),
        (
            "stata-se executable",
            "stata_se",
            Box::new(|f: &mut Fixture| f.identity.sha256 = "6".repeat(64)),
        ),
        (
            "stata-se version string",
            "stata_se",
            Box::new(|f: &mut Fixture| {
                f.identity.version = f.identity.version.replace("19.5", "19.6");
            }),
        ),
    ];

    for (what, component, mutate) in mutations {
        let cache_dir = tempfile::tempdir().unwrap();
        let cache = ReferenceCache::at(cache_dir.path(), false);
        let live = FakeStata::default();
        // Seed, then prove the unmutated workflow is warm.
        let (_, seeded) = pass(
            &cache,
            &base.locked.workflow_id,
            Ok(base_key.clone()),
            &live,
            &base.staged,
            2,
        );
        assert_eq!(seeded.status, CacheStatus::Miss, "{what}: {seeded:?}");
        assert_eq!(live.calls(), 3);
        let (_, warm) = pass(
            &cache,
            &base.locked.workflow_id,
            Ok(base_key.clone()),
            &live,
            &base.staged,
            2,
        );
        assert_eq!(warm.status, CacheStatus::Hit, "{what}: {warm:?}");
        assert_eq!((warm.captures_cached, warm.captures_live), (3, 0));
        assert_eq!(live.calls(), 3, "{what}: a warm pass never runs stata-se");

        let mut mutated = base.clone();
        mutate(&mut mutated);
        let key = mutated.key();
        assert_ne!(key.digest, base_key.digest, "{what} must change the key");
        assert!(
            key.components
                .changed_components(&base_key.components)
                .iter()
                .any(|c| c == component),
            "{what}: {:?}",
            key.components.changed_components(&base_key.components)
        );
        let (_, missed) = pass(
            &cache,
            &mutated.locked.workflow_id,
            Ok(key.clone()),
            &live,
            &mutated.staged,
            2,
        );
        assert_eq!(missed.status, CacheStatus::Miss, "{what}: {missed:?}");
        assert_eq!(
            (missed.captures_cached, missed.captures_live),
            (0, 3),
            "{what}: every reference capture ran live again"
        );
        assert_eq!(live.calls(), 6, "{what}: fresh stata-se captures");
        if mutated.locked.workflow_id == base.locked.workflow_id {
            assert!(
                missed.detail.contains("stale entry: key changed in")
                    && missed.detail.contains(component),
                "{what}: {}",
                missed.detail
            );
        } else {
            assert!(
                missed.detail.contains("no cache entry"),
                "{}",
                missed.detail
            );
        }
        assert_eq!(missed.key_prefix.as_deref(), Some(key.prefix().as_str()));
        // The refreshed entry now serves the mutated key.
        let (_, rewarm) = pass(
            &cache,
            &mutated.locked.workflow_id,
            Ok(key),
            &live,
            &mutated.staged,
            2,
        );
        assert_eq!(rewarm.status, CacheStatus::Hit, "{what}: {rewarm:?}");
        assert_eq!(live.calls(), 6);
    }
}

#[test]
fn capture_schema_version_change_misses() {
    let plus_tmp = tempfile::tempdir().unwrap();
    let f = Fixture::new(plus_tmp.path());
    let cache_dir = tempfile::tempdir().unwrap();
    let cache = ReferenceCache::at(cache_dir.path(), false);
    let live = FakeStata::default();
    let key = f.key();
    pass(
        &cache,
        &f.locked.workflow_id,
        Ok(key.clone()),
        &live,
        &f.staged,
        1,
    );
    assert_eq!(live.calls(), 2);
    for mutate in [
        Box::new(|c: &mut ReferenceCacheKeyComponents| c.capture_schema_version += 1)
            as Box<dyn Fn(&mut ReferenceCacheKeyComponents)>,
        Box::new(|c: &mut ReferenceCacheKeyComponents| {
            c.capture_driver_sha256 = "d".repeat(64);
        }),
    ] {
        let mut components = key.components.clone();
        mutate(&mut components);
        let bumped = ReferenceCacheKey::new(components).unwrap();
        assert_ne!(bumped.digest, key.digest);
        let before = live.calls();
        let (_, p) = pass(
            &cache,
            &f.locked.workflow_id,
            Ok(bumped),
            &live,
            &f.staged,
            1,
        );
        assert_eq!(p.status, CacheStatus::Miss, "{p:?}");
        assert_eq!(live.calls(), before + 2);
    }
    // An entry written under another schema version is never served.
    let path = cache.entry_path(&f.locked.workflow_id).unwrap();
    assert!(
        path.to_string_lossy()
            .contains(&format!("/v{REFERENCE_CAPTURE_SCHEMA_VERSION}/")),
        "{}",
        path.display()
    );
    let mut entry: serde_json::Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    entry["schema_version"] = serde_json::json!(REFERENCE_CAPTURE_SCHEMA_VERSION + 1);
    fs::write(&path, serde_json::to_vec(&entry).unwrap()).unwrap();
    let key = {
        let components: ReferenceCacheKeyComponents =
            serde_json::from_value(entry["components"].clone()).unwrap();
        ReferenceCacheKey::new(components).unwrap()
    };
    let before = live.calls();
    let (_, p) = pass(&cache, &f.locked.workflow_id, Ok(key), &live, &f.staged, 1);
    assert_eq!(p.status, CacheStatus::Miss);
    assert!(
        p.detail.contains("stale entry: entry schema"),
        "{}",
        p.detail
    );
    assert_eq!(live.calls(), before + 2);
}

#[test]
fn amendments_of_other_workflows_do_not_change_the_key() {
    let plus_tmp = tempfile::tempdir().unwrap();
    let mut f = Fixture::new(plus_tmp.path());
    let before = f.key();
    f.amendments.push(ManifestAmendment {
        ticket: "AIE-122".to_string(),
        date: "2026-12-10".to_string(),
        workflow_id: "some-other-workflow".to_string(),
        field: "x".to_string(),
        before: serde_json::Value::Null,
        after: serde_json::Value::Null,
        reason: "unrelated".to_string(),
    });
    assert_eq!(f.key(), before);
}

// ---------------------------------------------------------------------------------------------
// Refresh, corruption, partial reuse, exact round trip, clean-room guards
// ---------------------------------------------------------------------------------------------

#[test]
fn refresh_forces_a_fresh_capture_on_a_warm_cache() {
    let plus_tmp = tempfile::tempdir().unwrap();
    let f = Fixture::new(plus_tmp.path());
    let cache_dir = tempfile::tempdir().unwrap();
    let live = FakeStata::default();
    let warm = ReferenceCache::at(cache_dir.path(), false);
    pass(
        &warm,
        &f.locked.workflow_id,
        Ok(f.key()),
        &live,
        &f.staged,
        2,
    );
    let (_, hit) = pass(
        &warm,
        &f.locked.workflow_id,
        Ok(f.key()),
        &live,
        &f.staged,
        2,
    );
    assert_eq!((hit.status, live.calls()), (CacheStatus::Hit, 3));

    let refresh = ReferenceCache::from_vars(|name| match name {
        ENV_STATA_REF_CACHE => Some(cache_dir.path().display().to_string()),
        ENV_REFRESH_STATA_CACHE => Some("1".to_string()),
        _ => None,
    })
    .unwrap();
    assert!(refresh.refresh());
    let (_, refreshed) = pass(
        &refresh,
        &f.locked.workflow_id,
        Ok(f.key()),
        &live,
        &f.staged,
        2,
    );
    assert_eq!(refreshed.status, CacheStatus::Refreshed, "{refreshed:?}");
    assert_eq!((refreshed.captures_cached, refreshed.captures_live), (0, 3));
    assert_eq!(live.calls(), 6, "refresh re-captures every reference live");
    assert!(
        refreshed.detail.contains(ENV_REFRESH_STATA_CACHE),
        "{}",
        refreshed.detail
    );
    // ... and the refreshed entry is warm again without the flag.
    let (_, hit) = pass(
        &warm,
        &f.locked.workflow_id,
        Ok(f.key()),
        &live,
        &f.staged,
        2,
    );
    assert_eq!((hit.status, live.calls()), (CacheStatus::Hit, 6));
}

#[test]
fn corrupt_entries_and_blobs_miss_and_are_rewritten() {
    let plus_tmp = tempfile::tempdir().unwrap();
    let f = Fixture::new(plus_tmp.path());
    let cache_dir = tempfile::tempdir().unwrap();
    let cache = ReferenceCache::at(cache_dir.path(), false);
    let live = FakeStata::default();
    let id = f.locked.workflow_id.clone();
    pass(&cache, &id, Ok(f.key()), &live, &f.staged, 1);
    let entry_path = cache.entry_path(&id).unwrap();
    let expect_miss = |what: &str, needle: &str| {
        let before = live.calls();
        let (_, p) = pass(&cache, &id, Ok(f.key()), &live, &f.staged, 1);
        assert_eq!(p.status, CacheStatus::Miss, "{what}: {p:?}");
        assert!(p.detail.contains(needle), "{what}: {}", p.detail);
        assert_eq!(live.calls(), before + 2, "{what}: live re-capture");
        let (_, p) = pass(&cache, &id, Ok(f.key()), &live, &f.staged, 1);
        assert_eq!(
            p.status,
            CacheStatus::Hit,
            "{what}: rewritten entry is warm: {p:?}"
        );
    };

    // A truncated (half-written) entry.
    let raw = fs::read(&entry_path).unwrap();
    fs::write(&entry_path, &raw[..raw.len() / 2]).unwrap();
    expect_miss("truncated entry", "corrupt entry: malformed entry");

    // A tampered capture (valid JSON, captures digest no longer matches).
    let mut entry: serde_json::Value =
        serde_json::from_slice(&fs::read(&entry_path).unwrap()).unwrap();
    let captures = entry["captures"].as_object_mut().unwrap();
    let first = captures.values_mut().next().unwrap();
    first["run"]["checkpoints"][0]["scalars"]["e(N)"] =
        serde_json::json!({"kind": "float", "value": 1.0});
    fs::write(&entry_path, serde_json::to_vec(&entry).unwrap()).unwrap();
    expect_miss("tampered capture", "corrupt entry: captures do not hash");

    // A forged key (the entry key no longer hashes its components).
    let mut entry: serde_json::Value =
        serde_json::from_slice(&fs::read(&entry_path).unwrap()).unwrap();
    entry["components"]["workflow_id"] = serde_json::json!("forged");
    fs::write(&entry_path, serde_json::to_vec(&entry).unwrap()).unwrap();
    expect_miss(
        "forged components",
        "corrupt entry: entry key does not hash",
    );

    // A corrupted output blob.
    let entry: ReferenceCacheEntry =
        serde_json::from_slice(&fs::read(&entry_path).unwrap()).unwrap();
    let blob = entry
        .captures
        .values()
        .flat_map(|c| &c.outputs)
        .next()
        .expect("the full run caches its declared output")
        .clone();
    let blob_path = cache_dir
        .path()
        .join(format!("v{REFERENCE_CAPTURE_SCHEMA_VERSION}"))
        .join("blobs")
        .join(&blob.sha256[..2])
        .join(&blob.sha256);
    fs::write(&blob_path, b"flipped").unwrap();
    expect_miss("corrupt blob", "does not hash to its recorded digest");
    // A missing blob.
    fs::remove_file(&blob_path).unwrap();
    expect_miss("missing blob", "corrupt entry: blob");

    // An unreadable entry path (a directory) misses and runs live; the write fails softly.
    fs::remove_file(&entry_path).unwrap();
    fs::create_dir_all(&entry_path).unwrap();
    let before = live.calls();
    let (runs, p) = pass(&cache, &id, Ok(f.key()), &live, &f.staged, 1);
    assert_eq!(p.status, CacheStatus::Miss, "{p:?}");
    assert_eq!(live.calls(), before + 2);
    assert_eq!(runs.len(), 2);
    assert!(
        p.detail.contains("could not write the entry"),
        "{}",
        p.detail
    );
}

#[test]
fn a_changed_probe_case_recaptures_only_that_case_and_prunes() {
    let plus_tmp = tempfile::tempdir().unwrap();
    let f = Fixture::new(plus_tmp.path());
    let cache_dir = tempfile::tempdir().unwrap();
    let cache = ReferenceCache::at(cache_dir.path(), false);
    let live = FakeStata::default();
    let id = f.locked.workflow_id.clone();
    pass(&cache, &id, Ok(f.key()), &live, &f.staged, 3);
    assert_eq!(live.calls(), 4);
    // Same workflow key, but the harness now instruments probe 2 differently (its case differs).
    let session = cache.session(&id, Ok(f.key()), &live);
    session.execute_run(&f.staged.case).unwrap();
    session.execute_run(&probe_case(&f.staged, 0)).unwrap();
    let mut changed = probe_case(&f.staged, 1);
    changed.do_script = "do \"main.do\"\nscalar probe = 99\n* @OBSERVE\n".to_string();
    session.execute_run(&changed).unwrap();
    let p = session.finish();
    assert_eq!(p.status, CacheStatus::Miss);
    assert_eq!((p.captures_cached, p.captures_live), (2, 1));
    assert_eq!(live.calls(), 5, "only the changed case ran live");
    // The rewritten entry holds exactly the captures this run used (probe 2 pruned).
    let entry: ReferenceCacheEntry =
        serde_json::from_slice(&fs::read(cache.entry_path(&id).unwrap()).unwrap()).unwrap();
    assert_eq!(entry.captures.len(), 3);
}

#[test]
fn cached_captures_round_trip_exactly_and_never_persist_stdout() {
    let plus_tmp = tempfile::tempdir().unwrap();
    let f = Fixture::new(plus_tmp.path());
    let cache_dir = tempfile::tempdir().unwrap();
    let cache = ReferenceCache::at(cache_dir.path(), false);
    let live = FakeStata::default();
    let id = f.locked.workflow_id.clone();
    let (cold, _) = pass(&cache, &id, Ok(f.key()), &live, &f.staged, 2);
    let (warm, p) = pass(&cache, &id, Ok(f.key()), &live, &f.staged, 2);
    assert_eq!(p.status, CacheStatus::Hit);
    assert_eq!(
        cold, warm,
        "a cache hit is the exact capture a live miss returns"
    );
    assert!(
        cold.iter()
            .flat_map(|r| &r.checkpoints)
            .all(|o| o.stdout.is_empty()),
        "stdout is dropped whenever the case does not compare it"
    );
    assert_eq!(
        warm[0].checkpoints[0].output_files[OUTPUT],
        b"\\begin{table} w3.cache_fixture \\end{table}\n".to_vec(),
        "declared outputs come back byte for byte from their verified blobs"
    );
    // Nothing log-derived lands in the cache directory.
    for file in walk(cache_dir.path()) {
        let bytes = fs::read(&file).unwrap();
        assert!(
            !String::from_utf8_lossy(&bytes).contains(LOG_TEXT),
            "{} persists log-derived stdout",
            file.display()
        );
        let name = file.to_string_lossy().to_ascii_lowercase();
        assert!(
            !name.ends_with(".log") && !name.ends_with(".smcl"),
            "{name}"
        );
    }
}

fn walk(dir: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    for entry in fs::read_dir(dir).unwrap() {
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
fn log_outputs_and_compared_stdout_are_never_cached() {
    let plus_tmp = tempfile::tempdir().unwrap();
    let f = Fixture::new(plus_tmp.path());
    let cache_dir = tempfile::tempdir().unwrap();
    let cache = ReferenceCache::at(cache_dir.path(), false);
    let live = FakeStata::default();
    let id = f.locked.workflow_id.clone();

    // Layer 1: a case declaring a Stata log as an output is refused before any engine runs.
    let mut log_case = f.staged.case.clone();
    log_case.case_id = "w3.log_output".to_string();
    log_case.capture_output_files = vec!["results/run.LOG".to_string()];
    let session = cache.session(&id, Ok(f.key()), &live);
    let err = session.execute_run(&log_case).unwrap_err();
    assert!(
        err.to_string().contains("files must never be captured"),
        "{err}"
    );
    let _ = session.finish();
    assert_eq!(live.calls(), 0);

    // Layer 2: the cache itself refuses to persist a run carrying a log or a compared stdout.
    let mut obs = CapturedObservation::empty_completed(0);
    obs.output_files
        .insert("results/run.smcl".to_string(), b"log".to_vec());
    let run = CapturedRun::from_single(obs);
    assert!(
        uncacheable_reason(&f.staged.case, &run)
            .is_some_and(|r| r.contains("raw .log/.smcl files are never cached"))
    );
    let clean = CapturedRun::from_single(CapturedObservation::empty_completed(0));
    assert_eq!(uncacheable_reason(&f.staged.case, &clean), None);
    let stdout_case = f.staged.case.clone().compare_stdout(true);
    assert!(uncacheable_reason(&stdout_case, &clean).is_some());
    // A compared-stdout capture runs live every time and is never persisted.
    for _ in 0..2 {
        let session = cache.session(&id, Ok(f.key()), &live);
        let run = session.execute_run(&stdout_case).unwrap();
        assert_eq!(
            run.checkpoints[0].stdout, LOG_TEXT,
            "a compared stdout stays live"
        );
        let p = session.finish();
        assert_eq!(p.status, CacheStatus::Miss, "{p:?}");
        assert_eq!((p.captures_live, p.captures_uncacheable), (1, 1));
        assert!(p.detail.contains("not cached"), "{}", p.detail);
    }
    assert_eq!(live.calls(), 2, "uncacheable captures always run live");
    assert!(
        walk(cache_dir.path()).is_empty(),
        "nothing was persisted for uncacheable captures"
    );
}

#[test]
fn a_disabled_cache_or_missing_key_runs_live_without_persisting() {
    let plus_tmp = tempfile::tempdir().unwrap();
    let f = Fixture::new(plus_tmp.path());
    let live = FakeStata::default();
    let disabled = ReferenceCache::disabled("test");
    let (_, p) = pass(
        &disabled,
        &f.locked.workflow_id,
        Ok(f.key()),
        &live,
        &f.staged,
        1,
    );
    assert_eq!(
        (p.status, p.key_prefix.clone()),
        (CacheStatus::Disabled, None)
    );
    assert_eq!((p.captures_cached, p.captures_live), (0, 2));

    let cache_dir = tempfile::tempdir().unwrap();
    let cache = ReferenceCache::at(cache_dir.path(), false);
    let (_, p) = pass(
        &cache,
        &f.locked.workflow_id,
        Err("stata-se identity probe failed".to_string()),
        &live,
        &f.staged,
        1,
    );
    assert_eq!(p.status, CacheStatus::Disabled);
    assert!(
        p.detail.contains("cache key unavailable (fail closed)"),
        "{}",
        p.detail
    );
    assert_eq!(live.calls(), 4);
    assert!(walk(cache_dir.path()).is_empty());
}

#[test]
fn concurrent_sessions_never_observe_half_written_entries() {
    let plus_tmp = tempfile::tempdir().unwrap();
    let f = Fixture::new(plus_tmp.path());
    let cache_dir = tempfile::tempdir().unwrap();
    let cache = ReferenceCache::at(cache_dir.path(), false);
    let live = FakeStata::default();
    let id = f.locked.workflow_id.clone();
    std::thread::scope(|scope| {
        for _ in 0..6 {
            scope.spawn(|| {
                for _ in 0..5 {
                    let (_, p) = pass(&cache, &id, Ok(f.key()), &live, &f.staged, 2);
                    // Racing writers replace the entry atomically: a reader sees the old or the
                    // new complete entry, never a torn one.
                    assert!(!p.detail.contains("corrupt"), "{}", p.detail);
                }
            });
        }
    });
    let (_, p) = pass(&cache, &id, Ok(f.key()), &live, &f.staged, 2);
    assert_eq!(p.status, CacheStatus::Hit);
    // No temp files are left behind.
    assert!(walk(cache_dir.path()).iter().all(|p| {
        !p.file_name()
            .unwrap()
            .to_string_lossy()
            .starts_with(".partial-")
    }),);
}

// ---------------------------------------------------------------------------------------------
// An aborted reference capture is never cached nor served
// ---------------------------------------------------------------------------------------------

/// The P1 #17 synthetic workflow: a one-row dataset and one checkpoint, then an EOF suffix that
/// prints `24680+13579` and aborts with `r(111)` on an absent variable before end-of-file.
const ABORTED_WORKFLOW: &str =
    "clear\nset obs 1\ngen x = 1\n* @OBSERVE\ndisplay 24680+13579\nsummarize absent_var\n";
/// What `display 24680+13579` prints: console text that must never reach the cache.
const ABORTED_PRINTED: &str = "38259";

/// The aborted workflow, requesting the fixture's reference SSC packages so its capture is keyed
/// exactly like the fixture's (an overlay drift would otherwise hide the abort from the cache).
fn aborted_case() -> DiffCase {
    DiffCase::workflow("w2mid.p1_17.aborted_eof", ABORTED_WORKFLOW)
        .with_reference_ssc_packages(["ftools"])
}

/// A fake stata-se reproducing what live stata-se returns for [`ABORTED_WORKFLOW`]: checkpoint
/// 0 reached with `_rc 0`, then the EOF suffix aborts with `r(111)` (EOF incomplete) and the
/// harness records the abort window, which holds the printed `38259`, as `eof_diagnostic`.
/// Every other case runs cleanly.
#[derive(Default)]
struct AbortingStata {
    calls: AtomicUsize,
}

impl AbortingStata {
    fn calls(&self) -> usize {
        self.calls.load(Ordering::SeqCst)
    }
}

impl DifferentialEngine for AbortingStata {
    fn name(&self) -> &str {
        "fake-stata-se-aborting"
    }

    fn execute(&self, _case: &DiffCase) -> Result<CapturedObservation, DifferentialError> {
        Err(DifferentialError::InvalidCase(
            "legacy runs are not used".to_string(),
        ))
    }

    fn execute_run(&self, case: &DiffCase) -> Result<CapturedRun, DifferentialError> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        let mut obs = CapturedObservation::empty_completed(0);
        obs.scalars.insert(
            "e(cmd)".to_string(),
            ScalarValue::String(case.case_id.clone()),
        );
        obs.stdout = LOG_TEXT.to_string();
        let mut run = CapturedRun::from_single(obs);
        if case.do_script.contains("summarize absent_var") {
            run.eof_completed = false;
            run.eof_rc = 111;
            run.eof_diagnostic = Some(format!(
                ". display 24680+13579\n{ABORTED_PRINTED}\n. summarize absent_var\nr(111);\n"
            ));
        }
        Ok(run)
    }
}

/// Counts the live captures of any engine (the real stata-se under `RUSTATA_STATA_MODE=live`).
struct Counting<'a> {
    inner: &'a (dyn DifferentialEngine + Sync),
    calls: AtomicUsize,
}

impl DifferentialEngine for Counting<'_> {
    fn name(&self) -> &str {
        self.inner.name()
    }

    fn execute(&self, case: &DiffCase) -> Result<CapturedObservation, DifferentialError> {
        self.inner.execute(case)
    }

    fn execute_run(&self, case: &DiffCase) -> Result<CapturedRun, DifferentialError> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        self.inner.execute_run(case)
    }
}

/// Every file under `dir` that contains `needle`.
fn files_containing(dir: &Path, needle: &str) -> Vec<PathBuf> {
    walk(dir)
        .into_iter()
        .filter(|f| String::from_utf8_lossy(&fs::read(f).unwrap()).contains(needle))
        .collect()
}

/// Two reference sessions over the aborted workflow on a fresh cache: each reports `Miss`, runs
/// stata-se live (never a `Hit` serving the failed capture), and nothing at all is persisted.
fn assert_aborted_capture_is_never_cached(
    live: &(dyn DifferentialEngine + Sync),
    live_stata: bool,
) {
    let plus_tmp = tempfile::tempdir().unwrap();
    let f = Fixture::new(plus_tmp.path());
    let cache_dir = tempfile::tempdir().unwrap();
    let cache = ReferenceCache::at(cache_dir.path(), false);
    let engine = Counting {
        inner: live,
        calls: AtomicUsize::new(0),
    };
    let case = aborted_case();
    for session_no in 1..=2 {
        let session = cache.session(&f.locked.workflow_id, Ok(f.key()), &engine);
        let run = session
            .execute_run(&case)
            .expect("the aborted run is captured");
        assert!(
            !run.eof_completed && run.eof_rc == 111,
            "session {session_no}: stata-se aborts with r(111) before end-of-file \
             (eof_completed={}, eof_rc={})",
            run.eof_completed,
            run.eof_rc
        );
        if live_stata && session_no == 1 {
            assert!(
                run.eof_diagnostic
                    .as_deref()
                    .is_some_and(|d| d.contains(ABORTED_PRINTED)),
                "the live abort window holds the printed {ABORTED_PRINTED} (the P1 #17 leak)"
            );
        }
        let p = session.finish();
        assert_eq!(p.status, CacheStatus::Miss, "session {session_no}: {p:?}");
        assert_eq!(
            (p.captures_cached, p.captures_live, p.captures_uncacheable),
            (0, 1, 1),
            "session {session_no}: {p:?}"
        );
        assert_eq!(
            engine.calls.load(Ordering::SeqCst),
            session_no,
            "session {session_no} re-ran stata-se live"
        );
        assert!(p.detail.contains("no cache entry"), "{}", p.detail);
        assert!(
            p.detail.contains("not cached")
                && p.detail.contains("eof_rc=111")
                && p.detail.contains("an aborted capture is never cached"),
            "{}",
            p.detail
        );
        assert!(
            !p.detail.contains(ABORTED_PRINTED),
            "the provenance never quotes console text: {}",
            p.detail
        );
        assert!(
            walk(cache_dir.path()).is_empty(),
            "session {session_no}: nothing is persisted for an aborted capture: {:?}",
            walk(cache_dir.path())
        );
        assert!(files_containing(cache_dir.path(), ABORTED_PRINTED).is_empty());
    }
}

#[test]
fn an_aborted_reference_capture_is_never_cached_or_served() {
    let stata = AbortingStata::default();
    assert_aborted_capture_is_never_cached(&stata, false);
    assert_eq!(stata.calls(), 2);
}

/// The same reproduction against the real stata-se (live mode only; offline it is the fake
/// above that models the live capture).
#[test]
fn live_aborted_reference_capture_is_never_cached_or_served() {
    if ExecutionMode::from_env().expect("valid RUSTATA_STATA_MODE") != ExecutionMode::Live {
        eprintln!(
            "offline: the live stata-se reproduction of P1 #17 runs under RUSTATA_STATA_MODE=live"
        );
        return;
    }
    let stata = LocalStataEngine::from_env().expect("live stata-se engine");
    assert_aborted_capture_is_never_cached(&stata, true);
}

#[test]
fn a_mixed_session_persists_only_its_clean_captures_without_console_text() {
    let plus_tmp = tempfile::tempdir().unwrap();
    let f = Fixture::new(plus_tmp.path());
    let cache_dir = tempfile::tempdir().unwrap();
    let cache = ReferenceCache::at(cache_dir.path(), false);
    let live = AbortingStata::default();
    let id = f.locked.workflow_id.clone();
    let session = cache.session(&id, Ok(f.key()), &live);
    session.execute_run(&aborted_case()).unwrap();
    session.execute_run(&f.staged.case).unwrap();
    let p = session.finish();
    assert_eq!(p.status, CacheStatus::Miss);
    assert_eq!((p.captures_live, p.captures_uncacheable), (2, 1), "{p:?}");
    assert!(p.detail.contains("wrote 1 capture(s)"), "{}", p.detail);
    let raw = String::from_utf8(fs::read(cache.entry_path(&id).unwrap()).unwrap()).unwrap();
    for forbidden in [ABORTED_PRINTED, LOG_TEXT, "eof_diagnostic", "\"stdout\""] {
        assert!(
            !raw.contains(forbidden),
            "the persisted entry holds {forbidden:?}"
        );
    }
    assert!(files_containing(cache_dir.path(), ABORTED_PRINTED).is_empty());
    let entry: ReferenceCacheEntry = serde_json::from_str(&raw).unwrap();
    assert_eq!(entry.captures.len(), 1);
    assert!(
        entry
            .captures
            .values()
            .all(|c| c.case_id == f.staged.case.case_id),
        "only the clean capture is persisted"
    );

    // The clean capture is served; the aborted one runs live again.
    let session = cache.session(&id, Ok(f.key()), &live);
    let aborted = session.execute_run(&aborted_case()).unwrap();
    assert!(!aborted.eof_completed);
    session.execute_run(&f.staged.case).unwrap();
    let p = session.finish();
    assert_eq!(p.status, CacheStatus::Miss, "{p:?}");
    assert_eq!((p.captures_cached, p.captures_live), (1, 1), "{p:?}");
    assert_eq!(live.calls(), 3);
}

/// Rewrite the entry at `path` with `edit`, re-sealing its captures digest so only the
/// clean-capture guards (never the integrity check) can reject it.
fn reseal_entry(path: &Path, edit: impl FnOnce(&mut serde_json::Value)) {
    let mut entry: serde_json::Value = serde_json::from_slice(&fs::read(path).unwrap()).unwrap();
    edit(&mut entry);
    entry["captures_sha256"] = serde_json::json!(canonical_sha256(&entry["captures"]).unwrap());
    fs::write(path, serde_json::to_vec(&entry).unwrap()).unwrap();
}

#[test]
fn entries_holding_aborted_captures_or_console_text_are_never_served() {
    let plus_tmp = tempfile::tempdir().unwrap();
    let f = Fixture::new(plus_tmp.path());
    let cache_dir = tempfile::tempdir().unwrap();
    let cache = ReferenceCache::at(cache_dir.path(), false);
    let live = FakeStata::default();
    let id = f.locked.workflow_id.clone();
    pass(&cache, &id, Ok(f.key()), &live, &f.staged, 0);
    let path = cache.entry_path(&id).unwrap();
    let (_, p) = pass(&cache, &id, Ok(f.key()), &live, &f.staged, 0);
    assert_eq!(p.status, CacheStatus::Hit, "the clean entry is warm");
    let clean = fs::read(&path).unwrap();

    type Tamper = (&'static str, &'static str, fn(&mut serde_json::Value));
    let tampers: [Tamper; 5] = [
        (
            "an eof_diagnostic field",
            "corrupt entry: malformed entry",
            |run| run["eof_diagnostic"] = serde_json::json!(format!("{ABORTED_PRINTED}\nr(111);")),
        ),
        (
            "a checkpoint stdout field",
            "corrupt entry: malformed entry",
            |run| run["checkpoints"][0]["stdout"] = serde_json::json!(ABORTED_PRINTED),
        ),
        (
            "an incomplete end-of-file",
            "is not a clean capture: the run did not reach a clean end-of-file",
            |run| {
                run["eof_completed"] = serde_json::json!(false);
                run["eof_rc"] = serde_json::json!(111);
            },
        ),
        (
            "an unreached checkpoint",
            "is not a clean capture: checkpoint 0 was never reached",
            |run| run["checkpoints"][0]["completed"] = serde_json::json!(false),
        ),
        (
            "a failed checkpoint",
            "rejected (re-captured live): checkpoint 0 ended with _rc 111",
            |run| run["checkpoints"][0]["observed_rc"] = serde_json::json!(111),
        ),
    ];
    for (what, needle, tamper) in tampers {
        fs::write(&path, &clean).unwrap();
        reseal_entry(&path, |entry| {
            let capture = entry["captures"]
                .as_object_mut()
                .unwrap()
                .values_mut()
                .next()
                .unwrap();
            tamper(&mut capture["run"]);
        });
        let before = live.calls();
        let (runs, p) = pass(&cache, &id, Ok(f.key()), &live, &f.staged, 0);
        assert_eq!(p.status, CacheStatus::Miss, "{what}: {p:?}");
        assert_eq!(p.captures_cached, 0, "{what}: {p:?}");
        assert!(p.detail.contains(needle), "{what}: {}", p.detail);
        assert_eq!(live.calls(), before + 1, "{what}: re-captured live");
        assert!(
            runs[0].eof_completed && runs[0].checkpoints[0].observed_rc == 0,
            "{what}: the fresh live capture is returned"
        );
        assert!(
            files_containing(cache_dir.path(), ABORTED_PRINTED).is_empty(),
            "{what}: the rewritten entry is clean"
        );
    }
}

#[test]
fn pre_fix_v1_entries_are_never_read() {
    const {
        assert!(
            REFERENCE_CAPTURE_SCHEMA_VERSION >= 2,
            "P1 #17 bumped the capture schema so no pre-fix entry is ever served"
        );
    }
    let plus_tmp = tempfile::tempdir().unwrap();
    let f = Fixture::new(plus_tmp.path());
    let cache_dir = tempfile::tempdir().unwrap();
    let cache = ReferenceCache::at(cache_dir.path(), false);
    let live = AbortingStata::default();
    let id = f.locked.workflow_id.clone();
    let case = aborted_case();
    // A pre-fix (v1) entry that cached the aborted capture with its printed abort window, keyed
    // exactly as that harness keyed it.
    let mut components = f.components();
    components.capture_schema_version = 1;
    let v1_key = ReferenceCacheKey::new(components.clone()).unwrap();
    let run = live.execute_run(&case).unwrap();
    let snapshot = rustata_stata_test::VerifiedInputSnapshot::materialize(&case).unwrap();
    let fingerprint = rustata_stata_test::report::ref_cache::case_fingerprint(&snapshot).unwrap();
    let mut v1_run = serde_json::to_value(&run).unwrap();
    v1_run["checkpoints"][0]["stdout"] = serde_json::json!("");
    let mut captures = serde_json::Map::new();
    captures.insert(
        fingerprint,
        serde_json::json!({"case_id": case.case_id, "run": v1_run, "outputs": []}),
    );
    let captures = serde_json::Value::Object(captures);
    let v1_entry = serde_json::json!({
        "schema": "rustata.stata_reference_capture",
        "schema_version": 1,
        "workflow_id": id,
        "key": v1_key.digest,
        "components": components,
        "written_at_utc": "2026-12-09T00:00:00Z",
        "captures_sha256": canonical_sha256(&captures).unwrap(),
        "captures": captures,
    });
    let current = cache.entry_path(&id).unwrap();
    let file_name = current.file_name().unwrap().to_owned();
    let v1_path = cache_dir.path().join("v1/workflows").join(&file_name);
    fs::create_dir_all(v1_path.parent().unwrap()).unwrap();
    fs::write(&v1_path, serde_json::to_vec(&v1_entry).unwrap()).unwrap();
    assert!(
        current.starts_with(
            cache_dir
                .path()
                .join(format!("v{REFERENCE_CAPTURE_SCHEMA_VERSION}"))
        ),
        "{}",
        current.display()
    );

    let before = live.calls();
    let session = cache.session(&id, Ok(f.key()), &live);
    session.execute_run(&case).unwrap();
    let p = session.finish();
    assert_eq!(p.status, CacheStatus::Miss, "{p:?}");
    assert!(p.detail.contains("no cache entry"), "{}", p.detail);
    assert_eq!(live.calls(), before + 1);

    // Even planted at the current path the pre-fix entry is never served.
    fs::create_dir_all(current.parent().unwrap()).unwrap();
    fs::copy(&v1_path, &current).unwrap();
    let session = cache.session(&id, Ok(f.key()), &live);
    session.execute_run(&case).unwrap();
    let p = session.finish();
    assert_eq!(p.status, CacheStatus::Miss, "{p:?}");
    assert_eq!(p.captures_cached, 0);
    assert!(
        p.detail.contains("corrupt entry") || p.detail.contains("stale entry"),
        "{}",
        p.detail
    );
    assert_eq!(live.calls(), before + 2);
}

#[test]
fn only_clean_or_declared_sentinel_captures_are_cacheable() {
    let clean_obs = CapturedObservation::empty_completed(0);
    let workflow = DiffCase::workflow("w.clean", "gen x = 1\n* @OBSERVE\n");
    assert_eq!(
        uncacheable_reason(&workflow, &CapturedRun::from_single(clean_obs.clone())),
        None
    );

    // A declared-estimate probe reaches its observation through the harness sentinel _rc.
    let mut probe = DiffCase::new("w.probe", "scalar p = 1\n* @OBSERVE\n");
    probe.expected_rc = 7319;
    probe.observation_sentinel_rc = Some(7319);
    let sentinel = CapturedRun::from_single(CapturedObservation::empty_completed(7319));
    assert_eq!(uncacheable_reason(&probe, &sentinel), None);
    // ... but a probe whose hook never fired is a failed capture.
    let unfired = CapturedRun::from_single(clean_obs.clone());
    assert!(
        uncacheable_reason(&probe, &unfired).is_some_and(|r| r.contains("instead of its expected"))
    );

    let rejected = |what: &str, case: &DiffCase, run: CapturedRun, needle: &str| {
        let reason =
            uncacheable_reason(case, &run).unwrap_or_else(|| panic!("{what} must never be cached"));
        assert!(reason.contains(needle), "{what}: {reason}");
        assert!(!reason.contains(ABORTED_PRINTED), "{what}: {reason}");
    };
    let mut aborted = CapturedRun::from_single(clean_obs.clone());
    aborted.eof_completed = false;
    aborted.eof_rc = 111;
    aborted.eof_diagnostic = Some(ABORTED_PRINTED.to_string());
    rejected(
        "an aborted run",
        &workflow,
        aborted,
        "did not reach a clean end-of-file (eof_completed=false, eof_rc=111)",
    );
    let mut nonzero_eof = CapturedRun::from_single(clean_obs.clone());
    nonzero_eof.eof_rc = 198;
    rejected("a non-zero EOF _rc", &workflow, nonzero_eof, "eof_rc=198");
    let mut diagnostic = CapturedRun::from_single(clean_obs.clone());
    diagnostic.eof_diagnostic = Some(ABORTED_PRINTED.to_string());
    rejected(
        "a run carrying an abort diagnostic",
        &workflow,
        diagnostic,
        "abort diagnostic",
    );
    let mut unreached = CapturedRun::from_single(clean_obs.clone());
    unreached.checkpoints[0].completed = false;
    rejected(
        "an unreached checkpoint",
        &workflow,
        unreached,
        "checkpoint 0 was never reached",
    );
    rejected(
        "a failed checkpoint",
        &workflow,
        CapturedRun::from_single(CapturedObservation::empty_completed(111)),
        "checkpoint 0 ended with _rc 111",
    );
    let error_case =
        DiffCase::new("w.error", "summarize absent_var\n* @OBSERVE\n").expected_rc(111);
    rejected(
        "an expected command error",
        &error_case,
        CapturedRun::from_single(CapturedObservation::empty_completed(111)),
        "expects command error _rc 111",
    );
}

// ---------------------------------------------------------------------------------------------
// A capture must report exactly the case's declared checkpoints
// ---------------------------------------------------------------------------------------------

/// A two-checkpoint workflow keyed exactly like the fixture (same reference SSC packages).
fn two_checkpoint_case() -> DiffCase {
    DiffCase::workflow(
        "w2mid.r2.two_checkpoints",
        "clear\nset obs 1\ngen x = 1\n* @OBSERVE\ngen y = 2\n* @OBSERVE\n",
    )
    .with_reference_ssc_packages(["ftools"])
}

/// A clean run of `n` completed `_rc 0` checkpoints that reached end-of-file.
fn clean_run(n: usize) -> CapturedRun {
    let mut run = CapturedRun::from_single(CapturedObservation::empty_completed(0));
    run.checkpoints = (0..n)
        .map(|k| {
            let mut obs = CapturedObservation::empty_completed(0);
            obs.scalars
                .insert(scalar_key::scalar("k"), ScalarValue::Float(k as f64));
            obs
        })
        .collect();
    run
}

/// A fake stata-se returning a clean run that ends at end-of-file with `_rc 0`. While
/// `truncate` is set it reports only the first of the case's declared checkpoints (a capture
/// that lost a checkpoint), otherwise every declared one.
#[derive(Default)]
struct CheckpointStata {
    calls: AtomicUsize,
    truncate: std::sync::atomic::AtomicBool,
}

impl DifferentialEngine for CheckpointStata {
    fn name(&self) -> &str {
        "fake-stata-se-checkpoints"
    }

    fn execute(&self, _case: &DiffCase) -> Result<CapturedObservation, DifferentialError> {
        Err(DifferentialError::InvalidCase(
            "legacy runs are not used".to_string(),
        ))
    }

    fn execute_run(&self, case: &DiffCase) -> Result<CapturedRun, DifferentialError> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        let declared = case
            .expected_checkpoint_count()
            .map_err(DifferentialError::InvalidCase)?;
        let reported = if self.truncate.load(Ordering::SeqCst) {
            declared.min(1)
        } else {
            declared
        };
        Ok(clean_run(reported))
    }
}

#[test]
fn a_capture_missing_a_declared_checkpoint_is_never_cached_or_served() {
    let case = two_checkpoint_case();
    assert_eq!(case.expected_checkpoint_count(), Ok(2));

    // The admission check itself: 1 (or 3) of 2 declared checkpoints is uncacheable even though
    // every reported checkpoint completed with _rc 0 and the run reached end-of-file cleanly.
    let one = clean_run(1);
    assert!(one.eof_completed && one.eof_rc == 0 && one.eof_diagnostic.is_none());
    let reason = uncacheable_reason(&case, &one)
        .expect("a two-checkpoint case with one completed checkpoint must never be cached");
    assert!(
        reason.contains("reports 1 of the case's 2 declared checkpoint(s)"),
        "{reason}"
    );
    assert_eq!(uncacheable_reason(&case, &clean_run(2)), None);
    assert!(
        uncacheable_reason(&case, &clean_run(3))
            .is_some_and(|r| r.contains("reports 3 of the case's 2")),
        "a surplus checkpoint is not the declared capture either"
    );
    let single = DiffCase::new("w.single", "gen x = 1\n* @OBSERVE\n");
    assert_eq!(uncacheable_reason(&single, &clean_run(1)), None);
    assert!(uncacheable_reason(&single, &clean_run(0)).is_some());

    // Never persisted: a session capturing only one of the two checkpoints writes nothing and
    // the next session runs stata-se live again (never a hit on the truncated capture).
    let plus_tmp = tempfile::tempdir().unwrap();
    let f = Fixture::new(plus_tmp.path());
    let cache_dir = tempfile::tempdir().unwrap();
    let cache = ReferenceCache::at(cache_dir.path(), false);
    let live = CheckpointStata::default();
    live.truncate.store(true, Ordering::SeqCst);
    let id = f.locked.workflow_id.clone();
    for session_no in 1..=2 {
        let session = cache.session(&id, Ok(f.key()), &live);
        let run = session
            .execute_run(&case)
            .expect("the truncated run is captured");
        assert_eq!(run.checkpoints.len(), 1);
        let p = session.finish();
        assert_eq!(p.status, CacheStatus::Miss, "session {session_no}: {p:?}");
        assert_eq!(
            (p.captures_cached, p.captures_live, p.captures_uncacheable),
            (0, 1, 1),
            "session {session_no}: {p:?}"
        );
        assert!(
            p.detail
                .contains("reports 1 of the case's 2 declared checkpoint(s)"),
            "{}",
            p.detail
        );
        assert_eq!(live.calls.load(Ordering::SeqCst), session_no);
        assert!(
            walk(cache_dir.path()).is_empty(),
            "session {session_no}: nothing is persisted: {:?}",
            walk(cache_dir.path())
        );
    }

    // Never served: a complete capture is cached and hit; the same entry with its second
    // checkpoint dropped (re-sealed so only the admission check can reject it) is rejected and
    // re-captured live.
    live.truncate.store(false, Ordering::SeqCst);
    let session = cache.session(&id, Ok(f.key()), &live);
    assert_eq!(session.execute_run(&case).unwrap().checkpoints.len(), 2);
    let p = session.finish();
    assert!(p.detail.contains("wrote 1 capture(s)"), "{}", p.detail);
    let session = cache.session(&id, Ok(f.key()), &live);
    assert_eq!(session.execute_run(&case).unwrap().checkpoints.len(), 2);
    let p = session.finish();
    assert_eq!(
        p.status,
        CacheStatus::Hit,
        "the complete capture is warm: {p:?}"
    );
    let calls = live.calls.load(Ordering::SeqCst);
    let path = cache.entry_path(&id).unwrap();
    reseal_entry(&path, |entry| {
        let capture = entry["captures"]
            .as_object_mut()
            .unwrap()
            .values_mut()
            .next()
            .unwrap();
        let checkpoints = capture["run"]["checkpoints"].as_array_mut().unwrap();
        assert_eq!(checkpoints.len(), 2);
        checkpoints.pop();
    });
    let session = cache.session(&id, Ok(f.key()), &live);
    let run = session.execute_run(&case).unwrap();
    assert_eq!(
        run.checkpoints.len(),
        2,
        "the fresh live capture is returned"
    );
    let p = session.finish();
    assert_eq!(p.status, CacheStatus::Miss, "{p:?}");
    assert_eq!(p.captures_cached, 0, "{p:?}");
    assert!(
        p.detail.contains(
            "rejected (re-captured live): the run reports 1 of the case's 2 declared checkpoint(s)"
        ),
        "{}",
        p.detail
    );
    assert_eq!(live.calls.load(Ordering::SeqCst), calls + 1);
}

// ---------------------------------------------------------------------------------------------
// The `.dta` decoder keys every cached capture
// ---------------------------------------------------------------------------------------------

#[test]
fn dta_snapshot_decoder_participates_in_the_capture_driver_digest() {
    let sources = capture_driver_sources();
    assert_eq!(
        sources.iter().map(|(name, _)| *name).collect::<Vec<_>>(),
        ["driver.rs", "schema.rs", "dta_snapshot.rs"]
    );
    let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    for (name, bytes) in sources {
        assert!(
            *bytes == fs::read(src.join(name)).unwrap().as_slice(),
            "src/{name} is compiled into the digest byte for byte"
        );
    }
    assert_eq!(capture_driver_sha256(), capture_driver_sha256_of(sources));
    let without: Vec<(&str, &[u8])> = sources
        .iter()
        .copied()
        .filter(|(name, _)| *name != "dta_snapshot.rs")
        .collect();
    assert_ne!(
        capture_driver_sha256_of(&without),
        capture_driver_sha256(),
        "dta_snapshot.rs participates in the capture-driver digest"
    );

    // Any change to the decoder changes the digest, hence the cache key: a warm entry misses.
    let mut decoder = fs::read(src.join("dta_snapshot.rs")).unwrap();
    decoder.extend_from_slice(b"\n// a decoder change\n");
    let edited: Vec<(&str, &[u8])> = sources
        .iter()
        .map(|&(name, bytes)| {
            if name == "dta_snapshot.rs" {
                (name, decoder.as_slice())
            } else {
                (name, bytes)
            }
        })
        .collect();
    let edited_digest = capture_driver_sha256_of(&edited);
    assert_ne!(edited_digest, capture_driver_sha256());

    let plus_tmp = tempfile::tempdir().unwrap();
    let f = Fixture::new(plus_tmp.path());
    let key = f.key();
    assert_eq!(
        key.components.capture_driver_sha256,
        capture_driver_sha256()
    );
    let mut components = key.components.clone();
    components.capture_driver_sha256 = edited_digest;
    let edited_key = ReferenceCacheKey::new(components).unwrap();
    assert_ne!(edited_key.digest, key.digest);
    assert_eq!(
        edited_key.components.changed_components(&key.components),
        ["capture_driver_sha256"]
    );
    let cache_dir = tempfile::tempdir().unwrap();
    let cache = ReferenceCache::at(cache_dir.path(), false);
    let live = FakeStata::default();
    let id = f.locked.workflow_id.clone();
    pass(&cache, &id, Ok(key.clone()), &live, &f.staged, 1);
    let (_, warm) = pass(&cache, &id, Ok(key), &live, &f.staged, 1);
    assert_eq!(warm.status, CacheStatus::Hit);
    let (_, p) = pass(&cache, &id, Ok(edited_key), &live, &f.staged, 1);
    assert_eq!(p.status, CacheStatus::Miss, "{p:?}");
    assert!(
        p.detail
            .contains("stale entry: key changed in capture_driver_sha256"),
        "{}",
        p.detail
    );
    assert_eq!(live.calls(), 4);
}

// ---------------------------------------------------------------------------------------------
// Configuration
// ---------------------------------------------------------------------------------------------

fn vars<'a>(pairs: &'a [(&'a str, &'a str)]) -> impl Fn(&str) -> Option<String> + 'a {
    move |name| {
        pairs
            .iter()
            .find(|(k, _)| *k == name)
            .map(|(_, v)| (*v).to_string())
    }
}

#[test]
fn reference_cache_configuration_fails_closed() {
    let default = ReferenceCache::from_vars(vars(&[("HOME", "/home/u")])).unwrap();
    assert_eq!(
        default.root(),
        Some(
            Path::new("/home/u/.cache")
                .join(STATA_REF_CACHE_DIR)
                .as_path()
        )
    );
    assert!(default.enabled() && !default.refresh());
    let explicit = ReferenceCache::from_vars(vars(&[
        (ENV_STATA_REF_CACHE, "/var/cache/ref"),
        ("HOME", "/h"),
    ]))
    .unwrap();
    assert_eq!(explicit.root(), Some(Path::new("/var/cache/ref")));
    for off in ["off", "0", "DISABLED"] {
        let c = ReferenceCache::from_vars(vars(&[(ENV_STATA_REF_CACHE, off)])).unwrap();
        assert!(!c.enabled(), "{off}");
    }
    assert!(!ReferenceCache::from_vars(vars(&[])).unwrap().enabled());
    // Relative roots, roots inside the git workspace and bad refresh values are refused.
    assert!(ReferenceCache::from_vars(vars(&[(ENV_STATA_REF_CACHE, "rel/cache")])).is_err());
    let inside = bundles::workspace_root().join("target").join("ref-cache");
    assert!(
        ReferenceCache::from_vars(vars(&[(
            ENV_STATA_REF_CACHE,
            &inside.display().to_string()
        )]))
        .is_err()
    );
    assert!(
        ReferenceCache::from_vars(vars(&[("HOME", "/h"), (ENV_REFRESH_STATA_CACHE, "yes")]))
            .is_err()
    );
    assert!(
        ReferenceCache::from_vars(vars(&[("HOME", "/h"), (ENV_REFRESH_STATA_CACHE, "1")]))
            .unwrap()
            .refresh()
    );
}

#[test]
fn stata_identity_probe_parses_its_scalars_fail_closed() {
    let case = stata_identity_case();
    assert!(case.do_script.contains("c(stata_version)"));
    assert!(case.do_script.contains("c(born_date)"));
    let mut obs = CapturedObservation::empty_completed(0);
    obs.scalars
        .insert(scalar_key::scalar("__rsi_ver"), ScalarValue::Float(19.5));
    obs.scalars.insert(
        scalar_key::scalar("__rsi_born"),
        ScalarValue::String("01 Nov 2026".to_string()),
    );
    obs.scalars.insert(
        scalar_key::scalar("__rsi_ed"),
        ScalarValue::String("SE".to_string()),
    );
    assert_eq!(
        stata_version_string(&obs).unwrap(),
        "stata_version=19.5; born_date=01 Nov 2026; edition=SE"
    );
    let mut missing = obs.clone();
    missing.scalars.remove(&scalar_key::scalar("__rsi_born"));
    assert!(stata_version_string(&missing).is_err());
    let mut failed = obs;
    failed.observed_rc = 198;
    assert!(stata_version_string(&failed).is_err());

    // The executable identity hashes the binary's bytes.
    let tmp = tempfile::tempdir().unwrap();
    let bin = tmp.path().join("stata-se");
    fs::write(&bin, b"binary v1").unwrap();
    let a = StataSeIdentity::of_binary(&bin, "v").unwrap();
    assert_eq!(a.sha256, rustata_stata_test::sha256_hex(b"binary v1"));
    assert_eq!(a.byte_length, 9);
    fs::write(&bin, b"binary v2").unwrap();
    assert_ne!(
        StataSeIdentity::of_binary(&bin, "v").unwrap().sha256,
        a.sha256
    );
}

#[test]
fn replication_settings_from_vars() {
    let parity = ReplicationSettings::from_vars(vars(&[]), 32).unwrap();
    assert_eq!(parity.mode, ReportMode::Parity);
    assert_eq!(parity.jobs, DEFAULT_PARITY_JOBS_CAP);
    assert_eq!(parity.filter, None);
    assert_eq!(
        ReplicationSettings::from_vars(vars(&[]), 2).unwrap().jobs,
        2
    );
    assert_eq!(
        ReplicationSettings::from_vars(vars(&[(ENV_PARITY_JOBS, "7")]), 2)
            .unwrap()
            .jobs,
        7
    );
    assert_eq!(
        ReplicationSettings::from_vars(vars(&[(ENV_WORKFLOW_JOBS, "3")]), 32)
            .unwrap()
            .jobs,
        3,
        "RUSTATA_WORKFLOW_JOBS is an alias"
    );
    for bad in [
        vec![(ENV_PARITY_JOBS, "0")],
        vec![(ENV_PARITY_JOBS, "many")],
        vec![(ENV_PARITY_JOBS, "99")],
        vec![(ENV_PARITY_JOBS, "2"), (ENV_WORKFLOW_JOBS, "3")],
        vec![(ENV_BENCH, "yes")],
    ] {
        assert!(
            ReplicationSettings::from_vars(vars(&bad), 32).is_err(),
            "{bad:?}"
        );
    }
    // Benchmark mode uses Phase 1 parity concurrency (RUSTATA_PARITY_JOBS) and drains before
    // running Phase 2 timed repetitions strictly serially (benchmark_jobs == Some(1)).
    let bench =
        ReplicationSettings::from_vars(vars(&[(ENV_BENCH, "1"), (ENV_PARITY_JOBS, "8")]), 32)
            .unwrap();
    assert_eq!(
        (
            bench.mode,
            bench.jobs,
            bench.requested_jobs,
            bench.benchmark_jobs()
        ),
        (ReportMode::Benchmark, 8, Some(8), Some(1))
    );
    let bench_default = ReplicationSettings::from_vars(vars(&[(ENV_BENCH, "1")]), 32).unwrap();
    assert_eq!(
        (
            bench_default.mode,
            bench_default.jobs,
            bench_default.benchmark_jobs()
        ),
        (ReportMode::Benchmark, DEFAULT_PARITY_JOBS_CAP, Some(1))
    );
    let filtered =
        ReplicationSettings::from_vars(vars(&[(ENV_WORKFLOW_FILTER, " W3-1, w3-2 W3-1 ")]), 32)
            .unwrap();
    assert_eq!(
        filtered.filter.unwrap().tokens,
        ["W3-1", "w3-2"],
        "tokens are trimmed and de-duplicated"
    );
    assert_eq!(
        ReplicationSettings::from_vars(vars(&[(ENV_WORKFLOW_FILTER, " , ")]), 32)
            .unwrap()
            .filter,
        None
    );
}

// ---------------------------------------------------------------------------------------------
// Report schema: parity-only vs benchmark mode
// ---------------------------------------------------------------------------------------------

const SLOTS: [&str; 10] = [
    "W3-1", "W2-1", "W2-2", "W2-3", "W2-4", "W3-2", "W3-3", "W2-5", "W3-4", "W3-5",
];

fn timing(k: usize) -> WorkflowTiming {
    let engine = |name: &str, base: f64| {
        let reps = [
            base * k as f64,
            0.9 * base * k as f64,
            1.1 * base * k as f64,
        ];
        EngineTiming {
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
        }
    };
    let s = engine("stata-se", 1000.0);
    let r = engine("rustata", 100.0);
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

fn workflow_report(slot: &str, k: usize, timed: bool) -> WorkflowReport {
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
            detail: "1 disk ado(s)".to_string(),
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
        timing: timed.then(|| timing(k)),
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

fn report(mode: ReportMode) -> ReplicationReport {
    let benchmark = mode == ReportMode::Benchmark;
    let mut report = ReplicationReport {
        schema: "rustata.replication_report".to_string(),
        schema_version: REPORT_SCHEMA_VERSION,
        scope: "W2+W3".to_string(),
        generated_at_utc: "2026-12-10T00:00:00Z".to_string(),
        mode,
        benchmarks_enabled: benchmark,
        benchmarks_complete: false,
        filtered: false,
        workflow_filter: None,
        parity_jobs: 4,
        benchmark_jobs: benchmark.then_some(1),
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
            inputs_checked: 104,
            stale_inputs: Vec::new(),
        },
        parity_binary: "/t/release/rustata-cli".to_string(),
        release_binary_sha256_after_run: "a".repeat(64),
        reference_engine: ReferenceEngineEvidence {
            engine: "stata-se".to_string(),
            binary: "/usr/local/stata19/stata-se".to_string(),
        },
        reference_cache: ReferenceCache::at("/home/u/.cache/rustata-stata-ref-cache", false)
            .evidence(&Ok(identity())),
        benchmark_protocol: benchmark
            .then(|| BenchmarkProtocol::standard(BENCH_WARMUPS, BENCH_REPS)),
        denominator: 10,
        manifest_amendments: Vec::new(),
        workflows: SLOTS
            .iter()
            .enumerate()
            .map(|(i, slot)| workflow_report(slot, i + 1, benchmark))
            .collect(),
        summary: ReportSummary::default(),
    };
    report.summarize();
    report
}

#[test]
fn parity_only_reports_can_never_pass_as_timed_benchmarks() {
    let parity = report(ReportMode::Parity);
    assert!(parity.summary.all_passed, "{:?}", parity.problems());
    assert_eq!(parity.mode, ReportMode::Parity);
    assert!(!parity.benchmarks_enabled && !parity.benchmarks_complete);
    assert_eq!(parity.summary.benchmarks_completed, 0);
    assert_eq!(parity.summary.median_speedup, None);
    assert_eq!(parity.summary.reference_cache_hits, 10);
    let json: serde_json::Value = serde_json::to_value(&parity).unwrap();
    assert_eq!(json["mode"], "parity");
    assert_eq!(json["benchmarks_enabled"], false);
    assert_eq!(json["benchmarks_complete"], false);
    assert_eq!(json["benchmark_protocol"], serde_json::Value::Null);
    assert_eq!(json["workflows"][0]["reference_cache"]["status"], "hit");
    let md = render_markdown(&parity);
    assert!(md.starts_with("# Replication parity (W2+W3)"), "{md}");
    assert!(
        md.contains("- Mode: **parity** — benchmarks NOT run"),
        "{md}"
    );
    assert!(md.contains("benchmarks not run (parity mode)"), "{md}");
    assert!(!md.contains("Speedup"), "{md}");
    assert!(
        md.contains(
            "| Slot | Workflow | Parity | Observables verified | Trace | Reference cache |"
        )
    );
    assert!(
        md.contains("| W3-2 | wf6 | PASS | 2/2 | ok | hit `0000000000000006` |"),
        "{md}"
    );
    assert!(md.contains("Not run: parity mode times nothing"), "{md}");

    // A parity report carrying timings is ambiguous: fail closed.
    let mut timed = parity.clone();
    timed.workflows[3].timing = Some(timing(4));
    timed.summarize();
    assert!(!timed.summary.all_passed);
    assert!(
        timed
            .problems()
            .iter()
            .any(|p| p.contains("a parity-only report carries benchmark timings"))
    );
    // ... as is a parity report recording a benchmark protocol, or claiming complete benchmarks.
    let mut protocol = parity.clone();
    protocol.benchmark_protocol = Some(BenchmarkProtocol::standard(1, 3));
    protocol.summarize();
    assert!(!protocol.summary.all_passed);
    let mut claimed = parity.clone();
    claimed.benchmarks_complete = true;
    assert!(
        claimed
            .problems()
            .iter()
            .any(|p| p.contains("benchmarks_complete=true contradicts")),
        "{:?}",
        claimed.problems()
    );
    let mut contradictory = parity;
    contradictory.benchmarks_enabled = true;
    assert!(
        contradictory
            .problems()
            .iter()
            .any(|p| p.contains("mode parity contradicts benchmarks_enabled=true"))
    );
}

#[test]
fn benchmark_reports_fail_closed_on_missing_timings() {
    let bench = report(ReportMode::Benchmark);
    assert!(bench.summary.all_passed, "{:?}", bench.problems());
    assert!(bench.benchmarks_enabled && bench.benchmarks_complete);
    assert_eq!(bench.summary.benchmarks_completed, 10);
    let md = render_markdown(&bench);
    assert!(
        md.starts_with("# Replication parity + release benchmark (W2+W3)"),
        "{md}"
    );
    assert!(md.contains("- Mode: **benchmark**"), "{md}");
    assert!(md.contains("timed release benchmark complete: yes"), "{md}");
    assert!(md.contains("10/10 benchmarks complete"), "{md}");

    // A missing timing in benchmark mode.
    let mut missing = bench.clone();
    missing.workflows[2].timing = None;
    missing.summarize();
    assert!(!missing.summary.all_passed && !missing.benchmarks_complete);
    assert!(
        missing
            .problems()
            .iter()
            .any(|p| p.contains("not benchmarked (benchmark mode fails closed on missing timings)"))
    );
    // A failed / timed-out repetition.
    let mut failed = bench.clone();
    {
        let t = failed.workflows[9].timing.as_mut().unwrap();
        t.rustata.reps_ms.pop();
        t.rustata.timeouts = 1;
        t.rustata.failures.push("rep 3: timed out".to_string());
    }
    failed.summarize();
    assert!(!failed.summary.all_passed && !failed.benchmarks_complete);
    assert_eq!(failed.summary.benchmark_timeouts, 1);
    // No recorded protocol, or concurrent Phase 2 timing.
    let mut no_protocol = bench.clone();
    no_protocol.benchmark_protocol = None;
    no_protocol.summarize();
    assert!(!no_protocol.summary.all_passed);
    let mut concurrent = bench.clone();
    concurrent.benchmark_jobs = Some(4);
    concurrent.summarize();
    assert!(
        concurrent
            .problems()
            .iter()
            .any(|p| p.contains("timing must be uncontended: benchmark_jobs = 1"))
    );
    let mut missing_bj = bench.clone();
    missing_bj.benchmark_jobs = None;
    missing_bj.summarize();
    assert!(!missing_bj.summary.all_passed);
    // A deserialized report claiming complete benchmarks it does not carry.
    let mut forged: ReplicationReport =
        serde_json::from_str(&serde_json::to_string(&missing).unwrap()).unwrap();
    forged.benchmarks_complete = true;
    assert!(
        forged
            .problems()
            .iter()
            .any(|p| p.contains("benchmarks_complete=true contradicts"))
    );
    // The engine-thread invariant.
    let mut threads = bench;
    threads.engine_threads_per_capture = 2;
    threads.summarize();
    assert!(!threads.summary.all_passed);
}

// ---------------------------------------------------------------------------------------------
// Parallel parity == serial parity
// ---------------------------------------------------------------------------------------------

#[test]
fn parallel_parity_is_order_invariant_and_matches_serial() {
    let manifest = manifest();
    let workflows: Vec<&LockedWorkflow> = manifest.workflows.iter().collect();
    // With several workers the first workflow waits until another one has finished, so the
    // completion order differs from the canonical order however busy the machine is.
    let run = |jobs: usize| {
        let finished = Mutex::new(Vec::new());
        let another_finished = std::sync::Condvar::new();
        let reports = execute_ordered(&workflows, jobs, |locked| {
            let mut done = finished.lock().unwrap();
            if jobs > 1 && locked.workflow_id == workflows[0].workflow_id {
                let limit = Duration::from_secs(60);
                let waited = another_finished.wait_timeout_while(done, limit, |d| d.is_empty());
                done = waited.unwrap().0;
            }
            done.push(locked.slot.clone());
            drop(done);
            another_finished.notify_all();
            let mut report = WorkflowReport::new(locked);
            report.observables.push(ObservableCheck {
                kind: "qualification".to_string(),
                name: "manifest".to_string(),
                passed: true,
                detail: locked.qualification_outcome.clone(),
            });
            report.finish();
            report
        });
        (reports, finished.into_inner().unwrap())
    };
    let (serial, serial_order) = run(1);
    let canonical: Vec<String> = workflows.iter().map(|w| w.slot.clone()).collect();
    assert_eq!(serial_order, canonical);
    for jobs in [2, 4, 16] {
        let (parallel, finished) = run(jobs);
        assert_ne!(
            finished, canonical,
            "jobs={jobs}: workers finished out of order"
        );
        assert_eq!(
            parallel, serial,
            "jobs={jobs}: identical rows in canonical order"
        );
        assert_eq!(
            serde_json::to_string(&parallel).unwrap(),
            serde_json::to_string(&serial).unwrap()
        );
        assert_eq!(
            parallel.iter().map(|r| r.slot.clone()).collect::<Vec<_>>(),
            canonical
        );
    }
    // Every item runs exactly once whatever the job count.
    let calls = AtomicUsize::new(0);
    let out = execute_ordered(&(0..37).collect::<Vec<usize>>(), 8, |n| {
        calls.fetch_add(1, Ordering::SeqCst);
        n * 2
    });
    assert_eq!(calls.load(Ordering::SeqCst), 37);
    assert_eq!(out, (0..37).map(|n| n * 2).collect::<Vec<_>>());
    assert!(execute_ordered(&Vec::<usize>::new(), 4, |n| *n).is_empty());
}

/// Tracks the peak number of captures executing at once.
#[derive(Default)]
struct Concurrency {
    in_flight: AtomicUsize,
    peak: AtomicUsize,
}

impl Concurrency {
    fn enter(&self) {
        let now = self.in_flight.fetch_add(1, Ordering::SeqCst) + 1;
        self.peak.fetch_max(now, Ordering::SeqCst);
    }

    fn exit(&self) {
        self.in_flight.fetch_sub(1, Ordering::SeqCst);
    }

    fn peak(&self) -> usize {
        self.peak.load(Ordering::SeqCst)
    }
}

#[test]
fn engine_slots_bound_nested_workflow_and_probe_concurrency() {
    // 10 workflows on 4 workers, each fanning 17 captures out over 4 threads: never more than
    // 4 captures execute at once, and the budget is actually used.
    for capacity in [1, 4] {
        let slots = EngineSlots::new(capacity);
        assert_eq!(slots.capacity(), capacity);
        let seen = Concurrency::default();
        let runs = AtomicUsize::new(0);
        let workflows: Vec<usize> = (0..10).collect();
        let out = execute_ordered(&workflows, capacity, |w| {
            let captures: Vec<usize> = (0..17).collect();
            execute_ordered(&captures, slots.capacity(), |c| {
                slots.run(|| {
                    seen.enter();
                    std::thread::sleep(Duration::from_millis(2));
                    runs.fetch_add(1, Ordering::SeqCst);
                    seen.exit();
                    w * 100 + c
                })
            })
        });
        assert_eq!(runs.load(Ordering::SeqCst), 170);
        assert_eq!(
            out,
            (0..10)
                .map(|w| (0..17).map(|c| w * 100 + c).collect::<Vec<_>>())
                .collect::<Vec<_>>()
        );
        assert!(
            seen.peak() <= capacity,
            "capacity {capacity}: peak {}",
            seen.peak()
        );
        if capacity > 1 {
            assert!(
                seen.peak() > 1,
                "the slot budget was never used in parallel"
            );
        }
    }
    // A capture that panics releases its slot (no deadlock for the next one).
    let slots = EngineSlots::new(1);
    let unwound = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        slots.run(|| panic!("engine capture panicked"))
    }));
    assert!(unwound.is_err());
    assert_eq!(slots.run(|| 7), 7);
    assert_eq!(EngineSlots::new(0).capacity(), 1, "at least one slot");
}

/// A fake engine that holds the first capture until a second one overlaps it, and records peak
/// concurrent captures. The wait only runs out when captures never overlap.
struct GatedEngine {
    inner: FakeStata,
    seen: Concurrency,
    target_overlap: usize,
    gate: (std::sync::Mutex<usize>, std::sync::Condvar),
}

impl GatedEngine {
    fn new(target_overlap: usize) -> Self {
        Self {
            inner: FakeStata::default(),
            seen: Concurrency::default(),
            target_overlap,
            gate: (std::sync::Mutex::new(0), std::sync::Condvar::new()),
        }
    }
}

impl DifferentialEngine for GatedEngine {
    fn name(&self) -> &str {
        "gated-fake-engine"
    }

    fn execute(&self, case: &DiffCase) -> Result<CapturedObservation, DifferentialError> {
        self.inner.execute(case)
    }

    fn execute_run(&self, case: &DiffCase) -> Result<CapturedRun, DifferentialError> {
        self.seen.enter();
        if self.target_overlap > 1 {
            let (lock, cv) = &self.gate;
            let mut active = lock.lock().unwrap();
            *active += 1;
            if *active >= self.target_overlap {
                cv.notify_all();
            } else {
                let (guard, _) = cv
                    .wait_timeout_while(active, Duration::from_secs(30), |_| {
                        self.seen.peak() < self.target_overlap
                    })
                    .unwrap();
                active = guard;
            }
            *active = active.saturating_sub(1);
        }
        let run = self.inner.execute_run(case);
        self.seen.exit();
        run
    }
}

/// A synthetic staging of `locked` whose scripts carry every declared estimate's command at its
/// declared line, so each declared estimate builds a real probe case.
fn probed_workflow(locked: &LockedWorkflow) -> StagedWorkflow {
    let mut sources: std::collections::BTreeMap<String, Vec<String>> =
        std::collections::BTreeMap::new();
    for e in &locked.expected_estimates {
        let lines = sources
            .entry(e.source_relative_staging_path.clone())
            .or_default();
        if lines.len() < e.source_line_start {
            lines.resize(e.source_line_start, "* filler".to_string());
        }
        lines[e.source_line_start - 1].clone_from(&e.estimate.command);
    }
    let harness: String = sources
        .keys()
        .map(|path| format!("do \"{path}\"\n"))
        .chain(std::iter::once("* @OBSERVE\n".to_string()))
        .collect();
    let mut case =
        DiffCase::workflow("w3.probe_fanout_fixture", &harness).capture_output_files([OUTPUT]);
    for (path, lines) in sources {
        case = case.with_input_file(path, format!("{}\n", lines.join("\n")).into_bytes());
    }
    StagedWorkflow {
        case,
        harness_do_script: harness,
        inputs: Vec::new(),
        root_normalization: None,
        option2_wrapper: None,
    }
}

#[test]
fn workflow_probe_fan_out_matches_serial_parity_within_the_slot_budget() {
    let manifest = manifest();
    let locked = locked(&manifest, "W3-1");
    let frozen = bundles::load_frozen().expect("tracked frozen candidates");
    let candidate = frozen
        .candidate(&locked.workflow_id)
        .expect("W3-1 is a frozen candidate");
    let staged = probed_workflow(&locked);
    let evaluate = |capacity: usize| {
        let engine = GatedEngine::new(capacity.min(2));
        let slots = EngineSlots::new(capacity);
        let mut report = WorkflowReport::new(&locked);
        evaluate_workflow_parity(
            candidate,
            &locked,
            &staged,
            &manifest.manifest_amendments,
            &engine,
            &engine,
            &slots,
            &mut report,
        );
        report.finish();
        (report, engine.inner.calls(), engine.seen.peak())
    };
    let (serial, serial_calls, serial_peak) = evaluate(1);
    let probes = serial
        .observables
        .iter()
        .filter(|c| c.kind == "estimate")
        .count();
    assert_eq!(probes, locked.expected_estimates.len());
    // All 8 W3-1 probes batch into ONE single-pass capture: 1 full run + 1 batched probe run,
    // executed on both engines (4 captures total instead of 18), still verifying all 8 estimates.
    assert_eq!(serial_calls, 2 * 2);
    assert_eq!(serial_peak, 1, "one slot runs one capture at a time");
    for capacity in [2, 4, 16] {
        let (parallel, calls, peak) = evaluate(capacity);
        assert_eq!(
            calls, serial_calls,
            "capacity {capacity}: every capture once"
        );
        assert!(peak <= capacity, "capacity {capacity}: peak {peak}");
        assert!(
            peak > 1,
            "capacity {capacity}: full run and batched probe fanned out"
        );
        assert_eq!(
            serde_json::to_string(&parallel).unwrap(),
            serde_json::to_string(&serial).unwrap(),
            "capacity {capacity}: identical checks in the canonical order"
        );
    }
}

// ---------------------------------------------------------------------------------------------
// RUSTATA_WORKFLOW_FILTER never masquerades as a full-denominator release pass
// ---------------------------------------------------------------------------------------------

#[test]
fn workflow_filter_selects_canonically_and_fails_closed_on_unknown_tokens() {
    let manifest = manifest();
    let in_scope: Vec<&LockedWorkflow> = manifest.workflows.iter().collect();
    let filter = WorkflowFilter::parse("w3-2, W3-1").unwrap();
    let selected = filter.select(&in_scope).unwrap();
    // Canonical manifest order, not request order.
    assert_eq!(
        selected.iter().map(|w| w.slot.as_str()).collect::<Vec<_>>(),
        ["W3-1", "W3-2"]
    );
    // Workflow IDs select too.
    let by_id = WorkflowFilter::parse(&in_scope[9].workflow_id).unwrap();
    assert_eq!(by_id.select(&in_scope).unwrap()[0].slot, in_scope[9].slot);
    // An unknown token fails closed (a typo never silently shrinks the run).
    let err = WorkflowFilter::parse("W3-1,W9-9")
        .unwrap()
        .select(&in_scope)
        .unwrap_err();
    assert!(err.to_string().contains("W9-9"), "{err}");
    assert!(err.to_string().contains(ENV_WORKFLOW_FILTER), "{err}");
    assert_eq!(WorkflowFilter::parse(""), None);
}

#[test]
fn a_filtered_run_never_claims_a_full_denominator_release_pass() {
    for mode in [ReportMode::Parity, ReportMode::Benchmark] {
        // A subset that passes.
        let mut subset = report(mode);
        subset
            .workflows
            .retain(|w| w.slot == "W3-1" || w.slot == "W3-2");
        subset.filtered = true;
        subset.workflow_filter = Some(WorkflowFilterEvidence {
            env: ENV_WORKFLOW_FILTER.to_string(),
            tokens: vec!["W3-1".to_string(), "W3-2".to_string()],
            selected_slots: vec!["W3-1".to_string(), "W3-2".to_string()],
            in_scope: 10,
        });
        subset.summarize();
        assert!(
            subset.summary.selected_workflows_passed,
            "{:?}",
            subset.selection_problems()
        );
        assert!(
            !subset.summary.all_passed,
            "{mode:?}: a filtered subset is never a release PASS"
        );
        assert!(!subset.benchmarks_complete);
        assert_eq!(subset.summary.missing_workflows, 8);
        assert!(
            subset
                .problems()
                .iter()
                .any(|p| p.contains("a filtered run is never a full-denominator release result"))
        );
        let md = render_markdown(&subset);
        assert!(
            md.contains("**SUBSET PASS (filtered — NOT a release result)**"),
            "{md}"
        );
        assert!(
            md.contains("- Workflow filter: **FILTERED** `RUSTATA_WORKFLOW_FILTER=W3-1,W3-2`"),
            "{md}"
        );
        assert!(!md.contains("**PASS**"), "{md}");

        // Even a filter that happens to select the whole denominator is not a release result.
        let mut everything = report(mode);
        everything.filtered = true;
        everything.workflow_filter = Some(WorkflowFilterEvidence {
            env: ENV_WORKFLOW_FILTER.to_string(),
            tokens: SLOTS.iter().map(ToString::to_string).collect(),
            selected_slots: SLOTS.iter().map(ToString::to_string).collect(),
            in_scope: 10,
        });
        everything.summarize();
        assert!(everything.summary.selected_workflows_passed);
        assert!(!everything.summary.all_passed && !everything.benchmarks_complete);

        // A filtered subset that fails is FAIL, not SUBSET PASS.
        let mut failing = subset.clone();
        failing.workflows[0].parity_passed = false;
        failing.summarize();
        assert!(!failing.summary.selected_workflows_passed);
        assert!(render_markdown(&failing).contains("- Result: **FAIL**"));

        // The filter flag cannot be dropped while the evidence remains.
        let mut stripped = subset.clone();
        stripped.filtered = false;
        stripped.summarize();
        assert!(!stripped.summary.all_passed);
    }
}

// ---------------------------------------------------------------------------------------------
// Canonical filtered stata.trk in ReferenceOverlay cache key
// ---------------------------------------------------------------------------------------------

#[test]
fn reference_overlay_ignores_unrelated_packages_header_comments_and_u_indices() {
    use rustata_stata_test::driver::filter_stata_trk;
    use std::collections::BTreeSet;

    let tmp_a = tempfile::tempdir().unwrap();
    let plus_a = tmp_a.path().join("plus");
    fs::create_dir_all(plus_a.join("f")).unwrap();
    fs::create_dir_all(plus_a.join("r")).unwrap();
    fs::create_dir_all(plus_a.join("u")).unwrap();
    fs::write(plus_a.join("f/ftools.ado"), b"*! ftools 2.49.1\n").unwrap();
    fs::write(plus_a.join("r/reghdfe.ado"), b"*! reghdfe 6.12.3\n").unwrap();
    fs::write(plus_a.join("u/unrelated.ado"), b"*! unrelated\n").unwrap();

    let trk_a = "\
* 00000003
*! version 1.0.0
* Do not erase or edit this file
S http://fmwww.bc.edu/repec/bocode/r
N reghdfe.pkg
D  7 Dec 2026
U 1
d 'REGHDFE': linear regressions
f r/reghdfe.ado
e
S http://fmwww.bc.edu/repec/bocode/u
N unrelated.pkg
D  7 Dec 2026
U 2
d unrelated
f u/unrelated.ado
e
S http://fmwww.bc.edu/repec/bocode/f
N ftools.pkg
D  7 Dec 2026
U 3
d 'FTOOLS': fast tools
f f/ftools.ado
e
";
    fs::write(plus_a.join("stata.trk"), trk_a).unwrap();

    let pkgs = vec!["reghdfe".to_string(), "ftools".to_string()];
    let pkg_set: BTreeSet<String> = pkgs.iter().cloned().collect();
    let filtered_a = filter_stata_trk(trk_a, &pkg_set);
    assert_eq!(
        filtered_a,
        "\
* 00000002
*! version 1.0.0
S http://fmwww.bc.edu/repec/bocode/f
N ftools.pkg
D  7 Dec 2026
U 1
d 'FTOOLS': fast tools
f f/ftools.ado
e
S http://fmwww.bc.edu/repec/bocode/r
N reghdfe.pkg
D  7 Dec 2026
U 2
d 'REGHDFE': linear regressions
f r/reghdfe.ado
e
"
    );

    let overlay_a = ReferenceOverlay::from_host_plus(&pkgs, Some(&plus_a)).unwrap();

    // Now install an unrelated package, change header count & comments, reorder blocks, and
    // shift every U <n> index in the SAME plus_a tree: overlay and cache key must be identical.
    fs::create_dir_all(plus_a.join("z")).unwrap();
    fs::write(plus_a.join("z/zextra.ado"), b"*! extra\n").unwrap();
    let trk_b = "\
* 00000009
*! version 1.0.0
* Rustata package ledger: completely different header banner
* Extra comment line
S http://fmwww.bc.edu/repec/bocode/z
N zextra.pkg
D 12 Dec 2026
U 1
f z/zextra.ado
e
S http://fmwww.bc.edu/repec/bocode/f
N ftools.pkg
D  7 Dec 2026
U 42
d 'FTOOLS': fast tools
f f/ftools.ado
e
S http://fmwww.bc.edu/repec/bocode/r
N reghdfe.pkg
D  7 Dec 2026
U 99
d 'REGHDFE': linear regressions
f r/reghdfe.ado
e
";
    fs::write(plus_a.join("stata.trk"), trk_b).unwrap();
    let overlay_b = ReferenceOverlay::from_host_plus(&pkgs, Some(&plus_a)).unwrap();
    assert_eq!(
        overlay_a, overlay_b,
        "unrelated packages, top-level comments, block ordering, and U indices must not change ReferenceOverlay"
    );

    // Modifying a requested package's stata.trk metadata (S/N/D/d/f) or file bytes MUST still
    // invalidate ReferenceOverlay.
    for (label, mutated_trk) in [
        ("S line", trk_b.replace("repec/bocode/f", "repec/bocode/f2")),
        (
            "D line",
            trk_b.replace("D  7 Dec 2026\nU 42", "D  8 Dec 2026\nU 42"),
        ),
        ("d line", trk_b.replace("fast tools", "faster tools")),
    ] {
        fs::write(plus_a.join("stata.trk"), &mutated_trk).unwrap();
        let mutated = ReferenceOverlay::from_host_plus(&pkgs, Some(&plus_a)).unwrap();
        assert_ne!(
            overlay_a.stata_trk_sha256, mutated.stata_trk_sha256,
            "{label} change in requested package must invalidate stata_trk_sha256"
        );
    }
    // Restore trk_b and mutate a staged file's bytes.
    fs::write(plus_a.join("stata.trk"), trk_b).unwrap();
    fs::write(plus_a.join("f/ftools.ado"), b"*! ftools 2.50.0\n").unwrap();
    let mutated_file = ReferenceOverlay::from_host_plus(&pkgs, Some(&plus_a)).unwrap();
    assert_ne!(
        overlay_a.files, mutated_file.files,
        "modifying staged file bytes must still invalidate ReferenceOverlay"
    );
}

// ---------------------------------------------------------------------------------------------
// Two-phase barrier serialization & single-pass batched estimate probes
// ---------------------------------------------------------------------------------------------

#[test]
fn two_phase_barrier_drains_all_parallel_parity_workers_before_serial_timing() {
    use rustata_stata_test::report::run_two_phase_ordered;

    let items: Vec<usize> = (0..10).collect();
    let p1_in_flight = AtomicUsize::new(0);
    let p1_peak = AtomicUsize::new(0);
    let p1_completed = AtomicUsize::new(0);
    let p2_in_flight = AtomicUsize::new(0);
    let p2_peak = AtomicUsize::new(0);
    let p2_order = Mutex::new(Vec::new());
    let slots = EngineSlots::new(4);

    let results = run_two_phase_ordered(
        &items,
        4,
        |&idx| {
            slots.run(|| {
                let now = p1_in_flight.fetch_add(1, Ordering::SeqCst) + 1;
                p1_peak.fetch_max(now, Ordering::SeqCst);
                std::thread::sleep(Duration::from_millis(5 * (10 - idx as u64)));
                p1_in_flight.fetch_sub(1, Ordering::SeqCst);
                p1_completed.fetch_add(1, Ordering::SeqCst);
                idx * 10
            })
        },
        |&idx, p1_val| {
            // Strict barrier proof: every Phase 1 worker has exited and all EngineSlots are free.
            assert_eq!(p1_in_flight.load(Ordering::SeqCst), 0);
            assert_eq!(slots.in_flight(), 0);
            assert_eq!(p1_completed.load(Ordering::SeqCst), items.len());
            let now = p2_in_flight.fetch_add(1, Ordering::SeqCst) + 1;
            p2_peak.fetch_max(now, Ordering::SeqCst);
            p2_order.lock().unwrap().push(idx);
            std::thread::sleep(Duration::from_millis(2));
            p2_in_flight.fetch_sub(1, Ordering::SeqCst);
            p1_val + 1
        },
    );

    assert!(
        p1_peak.load(Ordering::SeqCst) > 1 && p1_peak.load(Ordering::SeqCst) <= 4,
        "Phase 1 must execute concurrently within parity_jobs (peak={})",
        p1_peak.load(Ordering::SeqCst)
    );
    assert_eq!(
        p2_peak.load(Ordering::SeqCst),
        1,
        "Phase 2 must execute strictly serially (benchmark_jobs = 1)"
    );
    assert_eq!(p2_order.into_inner().unwrap(), items);
    assert_eq!(
        results,
        items.iter().map(|i| i * 10 + 1).collect::<Vec<_>>()
    );
}

#[test]
fn batched_probe_fails_closed_on_missing_double_fired_corrupt_and_mismatched_snapshots() {
    use rustata_stata_test::report::{
        EstimateProbeSpec, PROBE_SENTINEL_RC, ResultFamily, batched_probe_output_file,
        evaluate_batched_probes, parse_batched_probe_snapshot,
    };

    let spec = EstimateProbeSpec {
        name: "m1".to_string(),
        source_relative_staging_path: "main.do".to_string(),
        start_line: 3,
        end_line: 3,
        depvar_filter: Some("y".to_string()),
        ordinal: 1,
        restore: None,
        stripe: vec!["x".to_string(), "_cons".to_string()],
        command: "reg y x".to_string(),
        family: ResultFamily::Coefficients,
        all_hits: None,
        identity_macro: None,
        extra_e_matrices: Vec::new(),
        row_order_invariant: false,
    };

    // 1. Double-fired error marker fails closed.
    let err = parse_batched_probe_snapshot(br#"{"error":"double_fired"}"#, &spec).unwrap_err();
    assert!(err.contains("double_fired"), "{err}");

    // 2. Wrong sentinel rc fails closed.
    let err =
        parse_batched_probe_snapshot(br#"{"probe_sentinel_rc":0,"hit":1}"#, &spec).unwrap_err();
    assert!(err.contains("sentinel_rc"), "{err}");

    // 3. Wrong hit ordinal fails closed.
    let err = parse_batched_probe_snapshot(
        format!(r#"{{"probe_sentinel_rc":{PROBE_SENTINEL_RC},"hit":2}}"#).as_bytes(),
        &spec,
    )
    .unwrap_err();
    assert!(err.contains("recorded hit"), "{err}");

    // 4. Malformed sample_bits fails closed.
    let err = parse_batched_probe_snapshot(
        format!(r#"{{"probe_sentinel_rc":{PROBE_SENTINEL_RC},"hit":1,"sample_bits":"10x1"}}"#)
            .as_bytes(),
        &spec,
    )
    .unwrap_err();
    assert!(err.contains("sample_bits"), "{err}");

    // 5. Corrupt / empty JSON fails closed.
    assert!(parse_batched_probe_snapshot(b"", &spec).is_err());
    assert!(parse_batched_probe_snapshot(b"{truncated", &spec).is_err());

    // 6. Unfired probe (missing output file) fails closed in evaluate_batched_probes.
    let staged = staged(
        &harness(),
        b"set obs 10\ngen x = _n\ngen y = 2*x\nreg y x\n",
    );
    let empty_clean = CapturedRun::from_single(CapturedObservation::empty_completed(0));
    let outcomes = evaluate_batched_probes(
        &staged,
        std::slice::from_ref(&spec),
        &empty_clean,
        &empty_clean,
    );
    assert_eq!(outcomes.len(), 1);
    assert!(!outcomes[0].passed());
    assert!(
        outcomes[0]
            .failures
            .iter()
            .any(|f| f.contains(&batched_probe_output_file(1)) && f.contains("did not fire")),
        "{:?}",
        outcomes[0].failures
    );

    // 7. Non-zero EOF _rc fails closed across all slots.
    let mut failed_run = empty_clean.clone();
    failed_run.eof_rc = 111;
    let outcomes = evaluate_batched_probes(&staged, &[spec], &empty_clean, &failed_run);
    assert!(!outcomes[0].passed());
    assert!(
        outcomes[0]
            .failures
            .iter()
            .any(|f| f.contains("eof_rc=111")),
        "{:?}",
        outcomes[0].failures
    );
}

#[test]
fn batched_probe_matches_single_hit_probe_end_to_end_on_rustata() {
    use rustata_stata_test::RustataEngine;
    use rustata_stata_test::report::{
        EstimateProbeSpec, ResultFamily, build_batched_probe_case, build_probe_case,
        evaluate_batched_probes, evaluate_probe,
    };

    let main_do = b"\
clear
set obs 20
gen double x = _n
gen double y1 = 1.5 + 2.0 * x + mod(_n, 3)
gen double y2 = -0.5 + 0.75 * x + mod(_n, 5)
foreach dv in y1 y2 {
    reg `dv' x
}
clear all
set obs 15
gen double x = _n
gen double z = 3.0 - 0.5 * x + mod(_n, 4)
reg z x
";
    let harness_str = "do \"main.do\"\n* @OBSERVE\n";
    let staged = staged(harness_str, main_do);
    let specs = vec![
        EstimateProbeSpec {
            name: "loop_y1".to_string(),
            source_relative_staging_path: "main.do".to_string(),
            start_line: 7,
            end_line: 7,
            depvar_filter: Some("y1".to_string()),
            ordinal: 1,
            restore: None,
            stripe: vec!["x".to_string(), "_cons".to_string()],
            command: "reg `dv' x".to_string(),
            family: ResultFamily::Coefficients,
            all_hits: None,
            identity_macro: Some("dv".to_string()),
            extra_e_matrices: Vec::new(),
            row_order_invariant: false,
        },
        EstimateProbeSpec {
            name: "loop_y2".to_string(),
            source_relative_staging_path: "main.do".to_string(),
            start_line: 7,
            end_line: 7,
            depvar_filter: Some("y2".to_string()),
            ordinal: 1,
            restore: None,
            stripe: vec!["x".to_string(), "_cons".to_string()],
            command: "reg `dv' x".to_string(),
            family: ResultFamily::Coefficients,
            all_hits: None,
            identity_macro: Some("dv".to_string()),
            extra_e_matrices: Vec::new(),
            row_order_invariant: false,
        },
        EstimateProbeSpec {
            name: "post_clear_all_z".to_string(),
            source_relative_staging_path: "main.do".to_string(),
            start_line: 13,
            end_line: 13,
            depvar_filter: Some("z".to_string()),
            ordinal: 1,
            restore: None,
            stripe: vec!["x".to_string(), "_cons".to_string()],
            command: "reg z x".to_string(),
            family: ResultFamily::Coefficients,
            all_hits: None,
            identity_macro: None,
            extra_e_matrices: Vec::new(),
            row_order_invariant: false,
        },
    ];

    let rustata = RustataEngine::new();
    let batched_case = build_batched_probe_case(&staged, &specs).expect("build batched probe case");
    let batched_run = rustata
        .execute_run(&batched_case)
        .expect("run batched probe case in Rustata");
    let batched_outcomes = evaluate_batched_probes(&staged, &specs, &batched_run, &batched_run);
    assert_eq!(batched_outcomes.len(), 3);
    for (spec, outcome) in specs.iter().zip(&batched_outcomes) {
        assert!(
            outcome.passed(),
            "batched probe {} failed: {:?}",
            spec.name,
            outcome.failures
        );
    }

    // Verify exact parity between the batched snapshot and an independent single-hit probe for
    // EVERY slot (including across `clear all`!).
    for (idx, spec) in specs.iter().enumerate() {
        let single_case = build_probe_case(&staged, spec).expect("build single probe");
        let single_run = rustata
            .execute_run(&single_case)
            .expect("run single probe in Rustata");
        let bytes = batched_run.checkpoints[0]
            .output_files
            .get(&rustata_stata_test::report::batched_probe_output_file(
                idx + 1,
            ))
            .expect("batched snapshot file present");
        let batched_obs = rustata_stata_test::report::parse_batched_probe_snapshot(bytes, spec)
            .expect("parse batched snapshot");
        let cross = evaluate_probe(
            spec,
            &single_case,
            &single_run,
            &CapturedRun::from_single(batched_obs),
        );
        assert!(
            cross.passed(),
            "slot {} ({}) single-hit vs batched probe diverged: {:?}",
            idx + 1,
            spec.name,
            cross.failures
        );
    }
}
