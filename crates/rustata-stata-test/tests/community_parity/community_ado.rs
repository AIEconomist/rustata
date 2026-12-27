//! Unmodified, source-backed community and replication-bundle `.ado` / Mata
//! packages running non-natively in Rustata, verified against StataNow/SE 19.5.
//!
//! The locked replication manifest pins seven `.ado` files across the five W3 workflows:
//! `swindex` (W3-1), `sigstar` (W3-2), `generateIF` (W3-3), `cgmwildboot_2` + `unique` (W3-4),
//! and `randcmd` + a second, different `sigstar` (W3-5). Each live case below:
//!
//! 1. resolves its pins from the tracked `tests/replication_bundles/manifest.json`
//!    (`expected_disk_ados` plus the `.ado` files the declared `stata_dependency_packages` pin,
//!    joined with the workflow's `input_files`), reads the exact bytes
//!    from the corpus cache, and verifies their SHA-256 and byte length (never downloading);
//! 2. stages the unmodified files at their manifest staging paths inside the harness's
//!    disposable, `bwrap`-confined stage, prepends the workflow's `adopath_prepend` directories,
//!    and admits each file with its manifest pin policy (`with_pinned_source` for strict deposit
//!    files, `with_pinned_community_ado` for community packages);
//! 3. exercises the package on synthetic data in both engines and requires exact parity of
//!    `_rc`s, `r()` / `e()` results, matrices (with stripes), generated variables (full dataset
//!    snapshot), and seeded random-number streams;
//! 4. proves the package ran non-natively: Rustata's `execution_trace` must contain a
//!    `DiskAdo` entry for every exercised program, loaded from its staged path and carrying the
//!    pinned SHA-256, plus a `MataFn` entry for every function the manifest lists under
//!    `expected_mata_functions`, carrying the SHA-256 of the `.ado` file that runs it.
//!
//! Gating: the live cases run only under `RUSTATA_STATA_MODE=live RUSTATA_BUNDLES=1`
//! (`RUSTATA_CORPUS_CACHE` names a provisioned cache). With `RUSTATA_BUNDLES=1` a missing cache,
//! a missing pinned file, or corrupt bytes fail the run closed; without it the live cases skip.
//! The offline tests exercise the pin resolver, the fail-closed cache reads, and the trace
//! verifier on the tracked manifest and synthetic bytes only.
//!
//! Clean-room: no third-party `.ado` byte is tracked in git or embedded here. Only the synthetic
//! driver scripts below are authored in this file. The comparison observes only scalars,
//! matrices, datasets, and return codes. Two observables are deliberately normalised or left
//! out, and each is documented at its case: Stata's unstable `sort` tie order (which row of a
//! `by` group `unique` writes to) and `e(estat_cmd)` after `regress`.

use std::path::Path;
use std::sync::{Mutex, MutexGuard};

use rustata_stata_test::bundles::{
    self, BundleManifest, CorpusCache, LockedWorkflow, PinPolicy, StagedInput,
};
use rustata_stata_test::report::trace::{RequiredTrace, verify_trace};
use rustata_stata_test::{
    DiffCase, ExecutionMode, ExecutionTraceEntry, GoldenStore, LocalStataEngine, RustataEngine,
    TraceKind, live_engine_lock, run_differential_run, scalar_key, sha256_hex,
};

use crate::common::{counted, script_scalars};

/// The seven pinned `.ado` files this ticket verifies, as `(slot, program)`.
const EXPECTED_PINS: [(&str, &str); 7] = [
    ("W3-1", "swindex"),
    ("W3-2", "sigstar"),
    ("W3-3", "generateIF"),
    ("W3-4", "cgmwildboot_2"),
    ("W3-4", "unique"),
    ("W3-5", "randcmd"),
    ("W3-5", "sigstar"),
];

/// The pinned program whose embedded Mata runs each workflow's manifest
/// `expected_mata_functions` (every other W3 workflow declares none).
const MATA_OWNERS: [(&str, &str); 2] = [("W3-1", "swindex"), ("W3-5", "randcmd")];

/// Serializes the runs of a live Stata in this module.
static ENGINE_LOCK: Mutex<()> = Mutex::new(());

fn engine_lock() -> Option<MutexGuard<'static, ()>> {
    live_engine_lock(&ENGINE_LOCK)
}

// =============================================================================================
// Manifest pins, cache reads, and the fail-closed gate
// =============================================================================================

/// One pinned `.ado` file resolved from the locked manifest.
#[derive(Debug, Clone, PartialEq, Eq)]
struct AdoPin {
    slot: String,
    workflow_id: String,
    program: String,
    /// Manifest `relative_staging_path` (where the file is staged, relative to the stage root).
    staging_path: String,
    /// Corpus-cache-relative path of the pinned bytes.
    cache_path: String,
    sha256: String,
    byte_length: u64,
    policy: PinPolicy,
    /// The workflow's `adopath_prepend` directories (stage-root relative, manifest order).
    adopath_prepend: Vec<String>,
    timeout_secs: u64,
}

/// A pin together with its verified cache bytes.
#[derive(Debug, Clone)]
struct LoadedPin {
    pin: AdoPin,
    bytes: Vec<u8>,
}

fn manifest() -> BundleManifest {
    bundles::load_locked_manifest().expect("tracked tests/replication_bundles/manifest.json")
}

fn parent_dir(path: &str) -> &str {
    path.rsplit_once('/').map_or("", |(dir, _)| dir)
}

/// One declared `.ado` of a W3 workflow before it is checked against its staged input.
struct DeclaredAdo<'a> {
    program: String,
    relative_path: &'a str,
    sha256: &'a str,
    community_ado: bool,
}

/// Check `ado` against its staged input in `workflow` (unmodified, pinned with the matching
/// policy, cached, and on the workflow adopath) and build its pin.
fn checked_pin(workflow: &LockedWorkflow, ado: &DeclaredAdo<'_>) -> Result<AdoPin, String> {
    let input = workflow
        .input_files
        .iter()
        .find(|i| i.relative_staging_path == ado.relative_path)
        .ok_or_else(|| {
            format!(
                "{}: expected disk ado {} ({}) has no staged input",
                workflow.slot, ado.program, ado.relative_path
            )
        })?;
    if input.sha256 != ado.sha256 || input.staged_sha256 != ado.sha256 || input.normalized {
        return Err(format!(
            "{}: {} is not staged unmodified (expected_disk_ados sha {}, input sha {}, staged sha {}, normalized {})",
            workflow.slot,
            ado.relative_path,
            ado.sha256,
            input.sha256,
            input.staged_sha256,
            input.normalized
        ));
    }
    let policy = input
        .pin
        .ok_or_else(|| format!("{}: {} has no pin policy", workflow.slot, ado.program))?;
    if (policy == PinPolicy::CommunityAdo) != ado.community_ado {
        return Err(format!(
            "{}: {} pin policy {policy:?} disagrees with community_ado={}",
            workflow.slot, ado.program, ado.community_ado
        ));
    }
    let cache_path = input.cache_path.clone().ok_or_else(|| {
        format!(
            "{}: {} has no corpus cache path",
            workflow.slot, ado.program
        )
    })?;
    let dir = parent_dir(ado.relative_path);
    // A stage-root file is found through the working directory (`.` on the adopath).
    if !dir.is_empty() && !workflow.adopath_prepend.iter().any(|d| d == dir) {
        return Err(format!(
            "{}: {} lives in {dir:?}, which is not in adopath_prepend {:?}",
            workflow.slot, ado.program, workflow.adopath_prepend
        ));
    }
    Ok(AdoPin {
        slot: workflow.slot.clone(),
        workflow_id: workflow.workflow_id.clone(),
        program: ado.program.clone(),
        staging_path: ado.relative_path.to_string(),
        cache_path,
        sha256: ado.sha256.to_string(),
        byte_length: input.byte_length,
        policy,
        adopath_prepend: workflow.adopath_prepend.clone(),
        timeout_secs: workflow.timeout_secs,
    })
}

/// The pinned `.ado` files of a workflow's declared `stata_dependency_packages` (deposit files
/// by their declared path; an SSC package by the staged `.ado` input carrying its pinned
/// SHA-256), in package order.
fn dependency_ados(workflow: &LockedWorkflow) -> Vec<DeclaredAdo<'_>> {
    let mut out = Vec::new();
    for pkg in &workflow.stata_dependency_packages {
        let community_ado = pkg.community_ado.unwrap_or(false);
        let files: Vec<(&str, &str)> = match &pkg.files {
            Some(files) => files
                .iter()
                .map(|f| (f.relative_path.as_str(), f.sha256.as_str()))
                .collect(),
            None => pkg
                .sha256
                .as_deref()
                .and_then(|sha| {
                    workflow
                        .input_files
                        .iter()
                        .find(|i| i.sha256 == sha && i.relative_staging_path.ends_with(".ado"))
                        .map(|i| (i.relative_staging_path.as_str(), sha))
                })
                .into_iter()
                .collect(),
        };
        for (relative_path, sha256) in files {
            let Some(stem) = relative_path
                .rsplit('/')
                .next()
                .and_then(|name| name.strip_suffix(".ado"))
            else {
                continue;
            };
            out.push(DeclaredAdo {
                program: stem.to_string(),
                relative_path,
                sha256,
                community_ado,
            });
        }
    }
    out
}

/// Resolve every W3 pinned `.ado` file to its staged input: each `expected_disk_ados` entry
/// (manifest order), then every other `.ado` a declared dependency package pins (W3-4
/// keeps `unique` pinned for `cgmwildboot_2`'s `capture which unique` even though the reference
/// run never executes it, so it is no longer an expected disk ado). Fails closed on any
/// inconsistency (missing input, SHA drift between the two records, a normalized or rewritten
/// file, a missing pin policy, or a file outside the workflow's adopath). The result must be
/// exactly [`EXPECTED_PINS`].
fn resolve_pins(manifest: &BundleManifest) -> Result<Vec<AdoPin>, String> {
    let mut pins: Vec<AdoPin> = Vec::new();
    for workflow in manifest
        .workflows
        .iter()
        .filter(|w| w.slot.starts_with("W3"))
    {
        let disk_ados = workflow.expected_disk_ados.iter().map(|ado| DeclaredAdo {
            program: ado.program.clone(),
            relative_path: ado.relative_path.as_str(),
            sha256: ado.sha256.as_str(),
            community_ado: ado.community_ado,
        });
        let first = pins.len();
        for ado in disk_ados.chain(dependency_ados(workflow)) {
            if pins[first..]
                .iter()
                .any(|p| p.staging_path == ado.relative_path)
            {
                continue;
            }
            pins.push(checked_pin(workflow, &ado)?);
        }
    }
    let got: Vec<(&str, &str)> = pins
        .iter()
        .map(|p| (p.slot.as_str(), p.program.as_str()))
        .collect();
    if got != EXPECTED_PINS {
        return Err(format!(
            "manifest W3 disk ados {got:?} != expected pins {EXPECTED_PINS:?}"
        ));
    }
    Ok(pins)
}

/// Read every pin ONCE from `cache` and verify its SHA-256 and byte length (fail closed on an
/// absent cache, an absent file, or corrupt bytes; never downloads).
fn load_pins(cache: &CorpusCache, pins: &[AdoPin]) -> Result<Vec<LoadedPin>, String> {
    cache.require_present().map_err(|e| e.to_string())?;
    pins.iter()
        .map(|pin| {
            let bytes = cache
                .read_verified_rel(
                    &pin.cache_path,
                    &pin.sha256,
                    Some(pin.byte_length),
                    &pin.workflow_id,
                )
                .map_err(|e| e.to_string())?;
            Ok(LoadedPin {
                pin: pin.clone(),
                bytes,
            })
        })
        .collect()
}

/// Gate decision for the live cases.
#[derive(Debug)]
enum Gate {
    /// Not opted in (`RUSTATA_BUNDLES` unset): skip without touching the cache.
    Skip,
    /// `RUSTATA_BUNDLES=1` without a live reference: every pin verified, engines not run.
    PinsVerified,
    /// `RUSTATA_STATA_MODE=live RUSTATA_BUNDLES=1`: every pin verified, run both engines.
    Run(Vec<LoadedPin>),
}

/// Fail-closed gate: once bundles are opted in, every one of the seven pins must resolve from
/// the manifest and verify from the cache, whatever subset a single case stages.
fn gate(
    mode: ExecutionMode,
    bundles_enabled: bool,
    manifest: &BundleManifest,
    cache: &CorpusCache,
) -> Result<Gate, String> {
    if !bundles_enabled {
        return Ok(Gate::Skip);
    }
    let pins = resolve_pins(manifest)?;
    let loaded = load_pins(cache, &pins)?;
    Ok(match mode {
        ExecutionMode::Live => Gate::Run(loaded),
        ExecutionMode::GoldenOnly => Gate::PinsVerified,
    })
}

/// The live gate from the environment: `None` skips the case; any cache or pin failure under
/// `RUSTATA_BUNDLES=1` panics (fails closed).
fn live_pins() -> Option<Vec<LoadedPin>> {
    let mode = ExecutionMode::from_env().expect("valid RUSTATA_STATA_MODE");
    match gate(
        mode,
        bundles::bundles_enabled(),
        &manifest(),
        &CorpusCache::default_location(),
    ) {
        Ok(Gate::Run(loaded)) => Some(loaded),
        Ok(Gate::Skip | Gate::PinsVerified) => None,
        Err(err) => panic!("AIE-73 community ado corpus pins failed closed: {err}"),
    }
}

// =============================================================================================
// Execution-trace verification
// =============================================================================================

/// The trace requirements of a case that exercises `programs` of `slot`: a `DiskAdo` entry per
/// program and, when the slot's Mata owner is exercised, a `MataFn` entry for every manifest
/// `expected_mata_functions` name carrying the owner's SHA-256.
fn required_trace(
    manifest: &BundleManifest,
    pins: &[AdoPin],
    slot: &str,
    programs: &[&str],
) -> Vec<RequiredTrace> {
    let mut required = Vec::new();
    for program in programs {
        let pin = pins
            .iter()
            .find(|p| p.slot == slot && p.program == *program)
            .unwrap_or_else(|| panic!("{slot} has no pinned program {program}"));
        required.push(RequiredTrace {
            kind: "disk_ado".to_string(),
            name: pin.program.clone(),
            sha256: pin.sha256.clone(),
            path_suffix: Some(pin.staging_path.clone()),
        });
    }
    let workflow = manifest
        .workflows
        .iter()
        .find(|w| w.slot == slot)
        .unwrap_or_else(|| panic!("manifest has no workflow {slot}"));
    if let Some((_, owner)) = MATA_OWNERS
        .iter()
        .find(|(s, o)| *s == slot && programs.contains(o))
    {
        let owner_pin = pins
            .iter()
            .find(|p| p.slot == slot && p.program == *owner)
            .expect("Mata owner is pinned");
        for name in &workflow.expected_mata_functions {
            required.push(RequiredTrace {
                kind: "mata_fn".to_string(),
                name: name.clone(),
                sha256: owner_pin.sha256.clone(),
                path_suffix: None,
            });
        }
    }
    required
}

// =============================================================================================
// Live case construction
// =============================================================================================

/// Build a workflow case staging every pin of `slot` unmodified at its manifest path, with the
/// workflow's adopath (`adopath ++` in reverse manifest order, exactly as the replication
/// harness writes it) ahead of the synthetic driver `body`.
fn pinned_case(case_id: &str, slot: &str, loaded: &[LoadedPin], body: &str) -> DiffCase {
    let slot_pins: Vec<&LoadedPin> = loaded.iter().filter(|p| p.pin.slot == slot).collect();
    assert!(!slot_pins.is_empty(), "{slot} has no loaded pins");
    let first = &slot_pins[0].pin;
    let mut script = String::new();
    for dir in first.adopath_prepend.iter().rev() {
        script.push_str(&format!("adopath ++ \"`c(pwd)'/{dir}\"\n"));
    }
    script.push_str(body.trim_start());
    let mut case = DiffCase::workflow(case_id, script)
        .corpus_workflow(true)
        .timeout_secs(first.timeout_secs);
    for loaded_pin in slot_pins {
        let pin = &loaded_pin.pin;
        assert_eq!(sha256_hex(&loaded_pin.bytes), pin.sha256, "{}", pin.program);
        let provenance = format!(
            "{} {} ({}; unmodified bytes from corpus cache {})",
            pin.workflow_id, pin.program, pin.slot, pin.cache_path
        );
        case = case.with_input_file(pin.staging_path.clone(), loaded_pin.bytes.clone());
        case = match pin.policy {
            PinPolicy::Strict => {
                case.with_pinned_source(pin.staging_path.clone(), pin.sha256.clone(), provenance)
            }
            PinPolicy::CommunityAdo => case.with_pinned_community_ado(
                pin.staging_path.clone(),
                pin.sha256.clone(),
                provenance,
            ),
        };
    }
    case
}

fn scalars(names: &[&str]) -> Vec<String> {
    names.iter().map(|n| scalar_key::scalar(n)).collect()
}

fn matrices(names: &[&str]) -> Vec<String> {
    names.iter().map(|n| (*n).to_string()).collect()
}

/// Run `case` in live Stata and Rustata, require parity, then verify Rustata's execution trace.
fn run_live(case: &DiffCase, loaded: &[LoadedPin], slot: &str, programs: &[&str]) {
    let reference = LocalStataEngine::from_env().expect("live stata-se engine");
    let captured = run_differential_run(
        case,
        &RustataEngine::new(),
        Some(&reference),
        &GoldenStore::workspace_default(),
        ExecutionMode::Live,
        false,
    )
    .unwrap_or_else(|e| panic!("parity failed for {}: {e}", case.case_id));
    let pins: Vec<AdoPin> = loaded.iter().map(|p| p.pin.clone()).collect();
    let required = required_trace(&manifest(), &pins, slot, programs);
    verify_trace(&captured.execution_trace, &required).unwrap_or_else(|e| {
        panic!(
            "{}: execution trace does not prove non-native execution: {e}\ntrace: {:#?}",
            case.case_id, captured.execution_trace
        )
    });
}

// =============================================================================================
// Live parity cases (RUSTATA_STATA_MODE=live RUSTATA_BUNDLES=1)
// =============================================================================================

/// W3-1 `swindex` (SSC; embedded Mata): default, `if` + `flip()` + `numvars()` + `displayw`,
/// `normby()`, `norescale`, `replace fullrescale`, `nostd`, and the existing-variable `r(110)`.
#[test]
fn community_ado_live_w3_1_swindex() {
    let Some(loaded) = live_pins() else { return };
    let _guard = engine_lock();
    let body = r#"
clear all
set seed 731
set obs 40
gen id = _n
gen double y1 = mod(_n*7, 11) + 0.5*mod(_n,3)
gen double y2 = mod(_n*5, 13) - 0.25*_n/10
gen double y3 = mod(_n*3, 7) + mod(_n, 4)
replace y3 = . in 5
gen byte grp = mod(_n,2)
gen double y4 = y1 + 2*grp + mod(_n,5)
swindex y1 y2 y3, generate(idx)
matrix wt1 = r(wt)
matrix pw1 = r(pw)
swindex y1 y2 y3 if id > 4, generate(idx2) flip(y2) numvars(nv) displayw
matrix wt2 = r(wt)
swindex y1 y2 y4, generate(idx3) normby(grp)
matrix wt3 = r(wt)
swindex y1 y2 y3, generate(idx4) norescale
swindex y1 y2 y3, generate(idx4) replace fullrescale
swindex y1 y2 y3, generate(idx5) nostd
capture noisily swindex y1 y2 y3, generate(idx5)
scalar rc_exists = _rc
scalar u_after = runiform()
sort id
* @OBSERVE
"#;
    let case = pinned_case("community_ado_w3_1_swindex", "W3-1", &loaded, body)
        .require_scalars(scalars(&["rc_exists", "u_after"]))
        .require_matrices(matrices(&["wt1", "pw1", "wt2", "wt3"]))
        .compare_dataset(true);
    run_live(&case, &loaded, "W3-1", &["swindex"]);
}

/// W3-2 `sigstar` (deposit copy): coefficient lookups after `regress` (via `test`), explicit
/// `b()` / `se()` / `p()` with each star threshold, `prec()`, and the `se(0)` empty branch.
#[test]
fn community_ado_live_w3_2_sigstar() {
    let Some(loaded) = live_pins() else { return };
    let _guard = engine_lock();
    let body = r#"
clear all
set obs 30
gen id = _n
gen double x1 = mod(_n*7, 11)
gen double x2 = mod(_n*3, 5) + _n/10
gen double y = 1 + 0.3*x1 - 0.2*x2 + mod(_n*13, 7)/3
regress y x1 x2
sigstar x1, prec(3)
scalar b1 = "`r(bstar)'"
scalar s1 = "`r(sestar)'"
scalar p1 = "`r(pstar)'"
sigstar x2, prec(2)
scalar b2 = "`r(bstar)'"
scalar s2 = "`r(sestar)'"
scalar p2 = "`r(pstar)'"
sigstar _cons
scalar b3 = "`r(bstar)'"
scalar s3 = "`r(sestar)'"
scalar p3 = "`r(pstar)'"
sigstar, b(1.23456) se(0.5) p(0.03) prec(3)
scalar b4 = "`r(bstar)'"
scalar s4 = "`r(sestar)'"
scalar p4 = "`r(pstar)'"
sigstar, b(1.23456) se(0) p(0.03)
scalar b5 = "`r(bstar)'"
scalar s5 = "`r(sestar)'"
scalar p5 = "`r(pstar)'"
sigstar, b(-0.5) se(0.1) p(0.2) prec(4)
scalar b6 = "`r(bstar)'"
scalar s6 = "`r(sestar)'"
scalar p6 = "`r(pstar)'"
sigstar, b(2.5) se(0.2) p(0.004) prec(2)
scalar b7 = "`r(bstar)'"
scalar s7 = "`r(sestar)'"
scalar p7 = "`r(pstar)'"
sigstar, b(2.5) se(0.2) p(0.07) prec(1)
scalar b8 = "`r(bstar)'"
scalar s8 = "`r(sestar)'"
scalar p8 = "`r(pstar)'"
* @OBSERVE
"#;
    let mut names = Vec::new();
    for k in 1..=8 {
        for stem in ["b", "s", "p"] {
            names.push(format!("{stem}{k}"));
        }
    }
    let names: Vec<&str> = names.iter().map(String::as_str).collect();
    let case = pinned_case("community_ado_w3_2_sigstar", "W3-2", &loaded, body)
        .require_scalars(scalars(&names));
    run_live(&case, &loaded, "W3-2", &["sigstar"]);
}

/// W3-3 `generateIF` (deposit copy): mean, variance, and quantile influence functions (the
/// quantile path runs `_pctile` and `kdensity, at() gen()`), the default `quantile(.5)` branch,
/// an existing-variable `r(110)`, and a too-many-variables `r(103)`.
#[test]
fn community_ado_live_w3_3_generate_if() {
    let Some(loaded) = live_pins() else { return };
    let _guard = engine_lock();
    let body = r#"
clear all
set obs 50
gen id = _n
gen double Y = mod(_n*7, 11) + mod(_n*3, 5)/4
replace Y = . in 7
generateIF Y, mean
rename IF IFm
rename IFlower IFlm
rename IFupper IFum
generateIF Y, variance
rename IF IFv
rename IFlower IFlv
rename IFupper IFuv
generateIF Y, quantile(.5)
rename IF IFq5
rename IFlower IFlq5
rename IFupper IFuq5
generateIF Y, quantile(.25)
rename IF IFq25
rename IFlower IFlq25
rename IFupper IFuq25
generateIF Y
rename IF IFd
rename IFlower IFld
rename IFupper IFud
capture noisily generateIF Y, mean
scalar rc_first = _rc
capture noisily generateIF Y, variance
scalar rc_exists = _rc
capture noisily generateIF id Y, mean
scalar rc_two = _rc
sort id
* @OBSERVE
"#;
    let case = pinned_case("community_ado_w3_3_generate_if", "W3-3", &loaded, body)
        .require_scalars(scalars(&["rc_first", "rc_exists", "rc_two"]))
        .compare_dataset(true);
    run_live(&case, &loaded, "W3-3", &["generateIF"]);
}

/// W3-4 `cgmwildboot_2` (deposit copy; calls the pinned SSC `unique`). The package estimates
/// through a user-supplied `cgmreg`, which the deposit does not ship: first the missing-`cgmreg`
/// path (the package reports and exits with `_rc` 0, leaving the earlier `regress` results in
/// `e()`), then a seeded wild cluster bootstrap through a synthetic inline `cgmreg` that wraps
/// `regress, vce(cluster)`. `e(estat_cmd)` is copied from that inner `regress` and is not
/// compared: Rustata's `regress` does not set it (a gap in `estimation/`, outside this ticket's
/// owned paths).
#[test]
fn community_ado_live_w3_4_cgmwildboot_2() {
    let Some(loaded) = live_pins() else { return };
    let _guard = engine_lock();
    let body = r#"
clear all
set seed 20240611
set obs 60
gen id = _n
gen school = ceil(_n/5)
gen byte treat = mod(school, 2)
gen double x = mod(_n*7, 11)/3
gen double y = 1 + 0.5*treat + 0.2*x + mod(_n*13, 7)/3 + mod(school*5, 3)
regress y treat x
cgmwildboot_2 y treat x, cluster(school) bootcluster(school) null(0 .) reps(9) seed(3)
scalar rc_nocgm = _rc
scalar cmd_nocgm = "`e(cmd)'"
scalar N_nocgm = e(N)
program define cgmreg, eclass
    syntax varlist [if] [in], Cluster(varlist) [*]
    regress `varlist' `if' `in', vce(cluster `cluster')
end
cgmwildboot_2 y treat x, cluster(school) bootcluster(school) null(0 .) reps(49) seed(1)
scalar rc = _rc
scalar eN = e(N)
scalar edfm = e(df_m)
scalar edfr = e(df_r)
scalar enreps = e(nreps)
scalar er2 = e(r2)
scalar er2a = e(r2_a)
scalar eNC = e(NC)
scalar eNs = e(N_school)
scalar ecmd = "`e(cmd)'"
scalar etitle = "`e(title)'"
scalar emodel = "`e(model)'"
scalar edep = "`e(depvar)'"
scalar evce = "`e(vcetype)'"
scalar eclust = "`e(clustvar)'"
scalar ebc = "`e(bootclust)'"
scalar b1 = _b[treat]
scalar se1 = _se[treat]
qui count if e(sample)
scalar nsamp = r(N)
scalar post_k = c(k)
scalar post_N = _N
matrix br = e(bootresults)
matrix pv = e(Pvals)
matrix eV = e(V)
matrix eb = e(b)
scalar u_after = runiform()
sort id
* @OBSERVE
"#;
    let case = pinned_case("community_ado_w3_4_cgmwildboot_2", "W3-4", &loaded, body)
        .require_scalars(counted(25, script_scalars(body)))
        .require_matrices(matrices(&["br", "pv", "eV", "eb"]))
        .compare_dataset(true);
    run_live(&case, &loaded, "W3-4", &["cgmwildboot_2", "unique"]);
}

/// W3-4 `unique` (SSC): numeric and string variables, `if` / `in`, `by()` with the default
/// `_Unique` and `gen()`, `detail`, and the duplicate-`gen()` / unknown-variable errors.
/// `unique, by()` writes each group's count on the group's first row after an unstable
/// `sort`, so which row holds it depends on Stata's tie order. The driver spreads each group's
/// count to all its rows before the dataset snapshot.
#[test]
fn community_ado_live_w3_4_unique() {
    let Some(loaded) = live_pins() else { return };
    let _guard = engine_lock();
    let body = r#"
clear all
set obs 60
gen id = _n
gen int school = mod(_n*7, 9)
gen int cls = mod(_n, 4)
gen str3 tag = cond(mod(_n,3)==0, "a", cond(mod(_n,3)==1, "bb", "ccc"))
replace school = . in 5
unique school
scalar u1 = r(unique)
scalar s1 = r(sum)
scalar n1 = r(N)
unique school cls if id > 10
scalar u2 = r(unique)
scalar n2 = r(N)
unique tag in 1/20
scalar u3 = r(unique)
scalar n3 = r(N)
unique school, by(cls)
scalar u4 = r(unique)
unique school, by(cls) gen(nschool)
scalar u5 = r(unique)
unique school, detail
scalar u6 = r(unique)
unique cls, by(tag) detail
scalar u7 = r(unique)
capture noisily unique school, by(cls) gen(nschool)
scalar rc_dup = _rc
capture noisily unique nosuchvar
scalar rc_miss = _rc
bysort cls (nschool): replace nschool = nschool[1]
bysort tag (_Unique): replace _Unique = _Unique[1]
sort id
* @OBSERVE
"#;
    let case = pinned_case("community_ado_w3_4_unique", "W3-4", &loaded, body)
        .require_scalars(counted(13, script_scalars(body)))
        .compare_dataset(true);
    run_live(&case, &loaded, "W3-4", &["unique"]);
}

/// W3-5 `randcmd` (deposit copy; embedded Mata): seeded randomization inference for a robust
/// regression, comparing the coefficient, equation, and omnibus result matrices, the RNG stream
/// around the call, and the restored treatment order.
#[test]
fn community_ado_live_w3_5_randcmd() {
    let Some(loaded) = live_pins() else { return };
    let _guard = engine_lock();
    let body = r#"
clear all
set seed 20170713
set obs 40
gen id = _n
gen byte treatment = mod(_n, 2)
gen double x = mod(_n*7, 11)/3
gen double y = 1 + 0.4*treatment + 0.2*x + runiform()
scalar pre = runiform()
randcmd ((treatment) reg y treatment x, robust), treatvars(treatment) reps(40) seed(7)
scalar rc = _rc
scalar post = runiform()
matrix RC = e(RCoef)
matrix RE = e(REqn)
matrix RO = e(ROmni)
scalar post_N = _N
sort id
* @OBSERVE
"#;
    let case = pinned_case("community_ado_w3_5_randcmd", "W3-5", &loaded, body)
        .require_scalars(scalars(&["pre", "rc", "post", "post_N"]))
        .require_matrices(matrices(&["RC", "RE", "RO"]))
        .compare_dataset(true);
    run_live(&case, &loaded, "W3-5", &["randcmd"]);
}

/// W3-5 `sigstar` (a different deposit copy with `pbrackets` / `sebrackets` and a starred
/// p-value): coefficient lookups, bracket options, the `p(.)` blank branch, and star thresholds.
#[test]
fn community_ado_live_w3_5_sigstar() {
    let Some(loaded) = live_pins() else { return };
    let _guard = engine_lock();
    let body = r#"
clear all
set obs 30
gen id = _n
gen double x1 = mod(_n*7, 11)
gen double x2 = mod(_n*3, 5) + _n/10
gen double y = 1 + 0.3*x1 - 0.2*x2 + mod(_n*13, 7)/3
regress y x1 x2
sigstar x1, prec(3)
scalar b1 = "`r(bstar)'"
scalar s1 = "`r(sestar)'"
scalar p1 = "`r(pstar)'"
sigstar x2, prec(2) pbrackets sebrackets
scalar b2 = "`r(bstar)'"
scalar s2 = "`r(sestar)'"
scalar p2 = "`r(pstar)'"
sigstar, b(1.23456) se(0.5) p(0.03) prec(3) pstar
scalar b3 = "`r(bstar)'"
scalar s3 = "`r(sestar)'"
scalar p3 = "`r(pstar)'"
sigstar, b(1.23456) se(0.5) p(.)
scalar b4 = "`r(bstar)'"
scalar s4 = "`r(sestar)'"
scalar p4 = "`r(pstar)'"
sigstar, b(-0.5) se(0.1) p(0.004) prec(4) sebrackets
scalar b5 = "`r(bstar)'"
scalar s5 = "`r(sestar)'"
scalar p5 = "`r(pstar)'"
sigstar _cons, prec(2) pbrackets
scalar b6 = "`r(bstar)'"
scalar s6 = "`r(sestar)'"
scalar p6 = "`r(pstar)'"
sigstar, b(3) se(1) p(0.08)
scalar b7 = "`r(bstar)'"
scalar s7 = "`r(sestar)'"
scalar p7 = "`r(pstar)'"
* @OBSERVE
"#;
    let mut names = Vec::new();
    for k in 1..=7 {
        for stem in ["b", "s", "p"] {
            names.push(format!("{stem}{k}"));
        }
    }
    let names: Vec<&str> = names.iter().map(String::as_str).collect();
    let case = pinned_case("community_ado_w3_5_sigstar", "W3-5", &loaded, body)
        .require_scalars(scalars(&names));
    run_live(&case, &loaded, "W3-5", &["sigstar"]);
}

// =============================================================================================
// Offline tests: pin resolution, fail-closed cache reads, trace verifier
// =============================================================================================

#[test]
fn community_ado_manifest_resolves_exactly_the_seven_pins() {
    let manifest = manifest();
    let pins = resolve_pins(&manifest).expect("W3 pins resolve");
    let got: Vec<(&str, &str)> = pins
        .iter()
        .map(|p| (p.slot.as_str(), p.program.as_str()))
        .collect();
    assert_eq!(got, EXPECTED_PINS);
    for pin in &pins {
        assert!(bundles::is_sha256_hex(&pin.sha256), "{pin:?}");
        assert!(pin.byte_length > 0, "{pin:?}");
        let community = matches!(pin.program.as_str(), "swindex" | "cgmwildboot_2" | "unique");
        assert_eq!(
            pin.policy == PinPolicy::CommunityAdo,
            community,
            "pin policy of {pin:?}"
        );
    }
    // The two `sigstar` copies are different files.
    let sigstars: Vec<&AdoPin> = pins.iter().filter(|p| p.program == "sigstar").collect();
    assert_eq!(sigstars.len(), 2);
    assert_ne!(sigstars[0].sha256, sigstars[1].sha256);
    // Every W3 workflow that declares Mata functions has a pinned owner; the rest declare none.
    for workflow in manifest
        .workflows
        .iter()
        .filter(|w| w.slot.starts_with("W3"))
    {
        match MATA_OWNERS.iter().find(|(slot, _)| *slot == workflow.slot) {
            Some((slot, owner)) => {
                assert!(
                    !workflow.expected_mata_functions.is_empty(),
                    "{slot} declares no Mata functions"
                );
                assert!(
                    pins.iter().any(|p| p.slot == *slot && p.program == *owner),
                    "{slot} Mata owner {owner} is not pinned"
                );
            }
            None => assert!(
                workflow.expected_mata_functions.is_empty(),
                "{} declares Mata functions without an owner: {:?}",
                workflow.slot,
                workflow.expected_mata_functions
            ),
        }
    }
}

/// `base` with workflow W3-1 edited by `edit`.
fn with_w3_1(base: &BundleManifest, edit: impl FnOnce(&mut LockedWorkflow)) -> BundleManifest {
    with_slot(base, "W3-1", edit)
}

/// `base` with workflow `slot` edited by `edit`.
fn with_slot(
    base: &BundleManifest,
    slot: &str,
    edit: impl FnOnce(&mut LockedWorkflow),
) -> BundleManifest {
    let mut m = base.clone();
    edit(
        m.workflows
            .iter_mut()
            .find(|w| w.slot == slot)
            .unwrap_or_else(|| panic!("{slot}")),
    );
    m
}

fn swindex_input(w: &mut LockedWorkflow) -> &mut StagedInput {
    w.input_files
        .iter_mut()
        .find(|i| i.relative_staging_path == "ado/ssc/swindex.ado")
        .expect("swindex input")
}

#[test]
fn community_ado_resolver_rejects_manifest_drift() {
    let base = manifest();
    let cases: [(&str, BundleManifest); 8] = [
        // The disk ado's SHA disagrees with its staged input.
        (
            "not staged unmodified",
            with_w3_1(&base, |w| w.expected_disk_ados[0].sha256 = "0".repeat(64)),
        ),
        // The staged input was normalized (rewritten) before staging.
        (
            "not staged unmodified",
            with_w3_1(&base, |w| swindex_input(w).normalized = true),
        ),
        // The pin policy disagrees with the community flag, or is missing.
        (
            "pin policy",
            with_w3_1(&base, |w| swindex_input(w).pin = Some(PinPolicy::Strict)),
        ),
        (
            "no pin policy",
            with_w3_1(&base, |w| swindex_input(w).pin = None),
        ),
        // The file's directory is not on the workflow adopath.
        (
            "adopath_prepend",
            with_w3_1(&base, |w| w.adopath_prepend.clear()),
        ),
        // A dropped disk ado (and its dependency package) no longer yields exactly the seven
        // pins.
        (
            "expected pins",
            with_w3_1(&base, |w| {
                w.expected_disk_ados.clear();
                w.stata_dependency_packages.retain(|p| p.name != "swindex");
            }),
        ),
        // W3-4 `unique` is pinned only through its dependency package: dropping the
        // package loses the pin, and a dependency pin is checked like a disk ado.
        (
            "expected pins",
            with_slot(&base, "W3-4", |w| {
                w.stata_dependency_packages.retain(|p| p.name != "unique");
            }),
        ),
        (
            "pin policy",
            with_slot(&base, "W3-4", |w| {
                for p in &mut w.stata_dependency_packages {
                    if p.name == "unique" {
                        p.community_ado = Some(false);
                    }
                }
            }),
        ),
    ];
    for (needle, drifted) in cases {
        let err = resolve_pins(&drifted).unwrap_err();
        assert!(err.contains(needle), "expected {needle:?} in {err}");
    }
}

#[test]
fn community_ado_missing_cache_fails_closed() {
    let manifest = manifest();
    let pins = resolve_pins(&manifest).expect("W3 pins resolve");
    let dir = tempfile::tempdir().expect("tempdir");

    // An absent cache root fails closed (and the live gate refuses to run or verify).
    let absent = CorpusCache::new(dir.path().join("no-such-cache"));
    let err = load_pins(&absent, &pins).unwrap_err();
    assert!(err.contains("missing"), "{err}");
    for mode in [ExecutionMode::Live, ExecutionMode::GoldenOnly] {
        let err = gate(mode, true, &manifest, &absent).unwrap_err();
        assert!(err.contains("missing"), "{err}");
    }
    // Not opted in: skip without touching the cache.
    assert!(matches!(
        gate(ExecutionMode::Live, false, &manifest, &absent),
        Ok(Gate::Skip)
    ));

    // A present but unprovisioned cache (no pinned file) fails closed too.
    let empty = CorpusCache::new(dir.path());
    let err = load_pins(&empty, &pins).unwrap_err();
    assert!(err.contains("missing"), "{err}");
    let err = gate(ExecutionMode::Live, true, &manifest, &empty).unwrap_err();
    assert!(err.contains("missing"), "{err}");
}

/// Write synthetic stand-in bytes at every pin's cache path and re-pin to them (no third-party
/// byte is involved), so the same `load_pins` path the live cases use can be tampered with.
fn synthetic_cache(root: &Path, pins: &[AdoPin]) -> Vec<AdoPin> {
    pins.iter()
        .enumerate()
        .map(|(k, pin)| {
            let bytes =
                format!("* synthetic AIE-73 stand-in {k} for {}\n", pin.program).into_bytes();
            let path = root.join(&pin.cache_path);
            std::fs::create_dir_all(path.parent().expect("cache file parent")).expect("mkdir");
            std::fs::write(&path, &bytes).expect("write stand-in");
            AdoPin {
                sha256: sha256_hex(&bytes),
                byte_length: bytes.len() as u64,
                ..pin.clone()
            }
        })
        .collect()
}

#[test]
fn community_ado_tampered_pins_fail_closed() {
    let pins = resolve_pins(&manifest()).expect("W3 pins resolve");
    let dir = tempfile::tempdir().expect("tempdir");
    let cache = CorpusCache::new(dir.path());
    let repinned = synthetic_cache(dir.path(), &pins);

    // Untampered stand-ins verify.
    let loaded = load_pins(&cache, &repinned).expect("untampered stand-ins verify");
    assert_eq!(loaded.len(), EXPECTED_PINS.len());

    // A pin whose recorded SHA-256 no longer matches the bytes fails closed.
    let mut wrong_sha = repinned.clone();
    wrong_sha[3].sha256 = sha256_hex(b"some other file");
    let err = load_pins(&cache, &wrong_sha).unwrap_err();
    assert!(err.contains("corrupt") && err.contains("SHA-256"), "{err}");

    // Tampered bytes of the same length fail closed.
    let target = dir.path().join(&repinned[5].cache_path);
    let mut bytes = std::fs::read(&target).expect("read stand-in");
    bytes[0] ^= 0x20;
    std::fs::write(&target, &bytes).expect("tamper");
    let err = load_pins(&cache, &repinned).unwrap_err();
    assert!(err.contains("corrupt") && err.contains("SHA-256"), "{err}");

    // A truncated file fails on its pinned byte length.
    bytes.truncate(4);
    std::fs::write(&target, &bytes).expect("truncate");
    let err = load_pins(&cache, &repinned).unwrap_err();
    assert!(
        err.contains("corrupt") && err.contains("byte length"),
        "{err}"
    );

    // The real pins never verify against stand-in bytes.
    let err = load_pins(&cache, &pins).unwrap_err();
    assert!(err.contains("corrupt"), "{err}");
}

/// A complete synthetic trace satisfying `required` (one entry per requirement).
fn satisfying_trace(required: &[RequiredTrace]) -> Vec<ExecutionTraceEntry> {
    required
        .iter()
        .map(|r| ExecutionTraceEntry {
            kind: match r.kind.as_str() {
                "disk_ado" => TraceKind::DiskAdo,
                _ => TraceKind::MataFn,
            },
            name: r.name.clone(),
            source_path: r
                .path_suffix
                .as_ref()
                .map(|s| Path::new("/stage/root").join(s)),
            source_sha256: r.sha256.clone(),
        })
        .collect()
}

#[test]
fn community_ado_trace_verifier_fails_closed() {
    let manifest = manifest();
    let pins = resolve_pins(&manifest).expect("W3 pins resolve");

    // W3-5 randcmd: a DiskAdo entry plus every manifest Mata function, all with randcmd's SHA.
    let required = required_trace(&manifest, &pins, "W3-5", &["randcmd"]);
    let randcmd_sha = pins
        .iter()
        .find(|p| p.program == "randcmd")
        .expect("randcmd pin")
        .sha256
        .clone();
    let w3_5 = manifest
        .workflows
        .iter()
        .find(|w| w.slot == "W3-5")
        .expect("W3-5");
    assert_eq!(required.len(), 1 + w3_5.expected_mata_functions.len());
    assert!(required.iter().all(|r| r.sha256 == randcmd_sha));
    let full = satisfying_trace(&required);
    verify_trace(&full, &required).expect("complete trace verifies");

    let disk = full
        .iter()
        .position(|e| e.kind == TraceKind::DiskAdo)
        .expect("DiskAdo entry");
    let mata = full
        .iter()
        .position(|e| e.kind == TraceKind::MataFn)
        .expect("MataFn entry");

    // Absent DiskAdo entry.
    let mut t = full.clone();
    t.remove(disk);
    let err = verify_trace(&t, &required).unwrap_err();
    assert!(err.contains("disk_ado randcmd is absent"), "{err}");

    // DiskAdo entry with the wrong SHA (e.g. a different `randcmd.ado` was loaded).
    let mut t = full.clone();
    t[disk].source_sha256 = sha256_hex(b"another randcmd");
    let err = verify_trace(&t, &required).unwrap_err();
    assert!(err.contains("disk_ado randcmd carries SHA-256"), "{err}");

    // DiskAdo entry loaded from somewhere other than the staged path.
    let mut t = full.clone();
    t[disk].source_path = Some("/home/user/ado/plus/r/randcmd.ado".into());
    let err = verify_trace(&t, &required).unwrap_err();
    assert!(err.contains("was loaded from"), "{err}");
    let mut t = full.clone();
    t[disk].source_path = None;
    assert!(verify_trace(&t, &required).is_err());

    // A conflicting second DiskAdo entry with another SHA fails even beside a correct one.
    let mut t = full.clone();
    let mut conflict = t[disk].clone();
    conflict.source_sha256 = "f".repeat(64);
    t.push(conflict);
    assert!(verify_trace(&t, &required).is_err());

    // Absent MataFn entry.
    let mut t = full.clone();
    let name = t[mata].name.clone();
    t.remove(mata);
    let err = verify_trace(&t, &required).unwrap_err();
    assert!(err.contains(&format!("mata_fn {name} is absent")), "{err}");

    // MataFn entry carrying another file's SHA (e.g. a native builtin or another ado).
    let mut t = full.clone();
    t[mata].source_sha256 = String::new();
    let err = verify_trace(&t, &required).unwrap_err();
    assert!(
        err.contains(&format!("mata_fn {name} carries SHA-256")),
        "{err}"
    );

    // A MataFn entry does not satisfy a DiskAdo requirement of the same name (and vice versa).
    let mut t = full.clone();
    t[disk].kind = TraceKind::MataFn;
    assert!(verify_trace(&t, &required).is_err());

    // An empty trace fails every requirement.
    let err = verify_trace(&[], &required).unwrap_err();
    assert_eq!(err.matches("is absent").count(), required.len(), "{err}");

    // Cases without a Mata owner require DiskAdo entries only.
    let cgm = required_trace(&manifest, &pins, "W3-4", &["cgmwildboot_2", "unique"]);
    assert_eq!(cgm.len(), 2);
    assert!(cgm.iter().all(|r| r.kind == "disk_ado"));
    let sigstar = required_trace(&manifest, &pins, "W3-5", &["sigstar"]);
    assert_eq!(sigstar.len(), 1);
    assert_ne!(sigstar[0].sha256, randcmd_sha);
    // swindex requires its nine manifest Mata functions with its own SHA.
    let sw = required_trace(&manifest, &pins, "W3-1", &["swindex"]);
    let sw_sha = &pins[0].sha256;
    assert_eq!(sw.len(), 10);
    assert!(sw.iter().all(|r| &r.sha256 == sw_sha));
}
