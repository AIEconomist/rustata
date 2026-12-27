//! The 11-package unmodified community econometrics parity suite.
//!
//! Eleven pure-source community econometrics packages run UNMODIFIED from their exact census
//! bytes in both StataNow/SE 19.5 (`stata-se`) and Rustata, and their estimation results must
//! agree:
//!
//! | # | package | upstream pin |
//! |---|---------|--------------|
//! | 1 | `rdperm` | Canay & Kamat `@bca5cc6e523e` |
//! | 2 | `sreg` | Tabord-Meehan et al. `@0fe56fbf6cf4` |
//! | 3 | `regsensitivity` | Masten & Poirier `@0ee0fef8d433` |
//! | 4 | `ivcrc` | Masten & Torgovitsky `@19c781e60627` (frozen `ivcrc_canonical.do`) |
//! | 5 | `sdid` | Clarke et al. `@ed9410ee0d7f` |
//! | 6 | `did_imputation` | Borusyak, Jaravel & Spiess `@767c8d6670a7` (+ live `ms_get_version`) |
//! | 7 | `eventstudyinteract` | Sun & Abraham `@87d16affd23f` |
//! | 8 | `csdid` / `drdid` | Callaway & Sant'Anna / Rios-Avila `@e368c107bbb8` |
//! | 9 | `boottest` | Roodman `@13182315c896` |
//! | 10 | `weakivtest` | Pflueger & Wang (copy in Makarin, DVN/81NHTH V1.0) |
//! | 11 | `did_multiplegt_dyn` | de Chaisemartin & D'Haultfoeuille (copy in DVN/SQFG9J V1.1) |
//!
//! **Sources.** The package files are third-party code that is NEVER committed: each case
//! reads them from the census directory (`RUSTATA_CENSUS_SOURCES`, else
//! `~/.cache/rustata-census-sources`) and requires every file's SHA-256 to be the digest Rustata's built-in package catalog pins for it
//! (`pkg_mirror::builtin_manifest`). The bytes are staged unmodified as SHA-256-pinned
//! inputs (`.ado` as community ados, `.mata` as pinned sources), which the harness clean-room
//! scanner admits under its catalog-pinned community allowance. `weakivtest` and
//! `eventstudyinteract` also need SSC `avar` in Stata: its unmodified `avar.ado` (and, for
//! `weakivtest`'s `version 10` caller, `avar9.ado`) is read from `RUSTATA_AVAR_ADO`, which
//! must name that exact pinned `avar.ado` file (`avar9.ado` is then its sibling), else from
//! `~/.cache/rustata-wave2-ado/aie110/avar/`, pinned by SHA-256 here, with the reference
//! `ivreg2` package providing its `livreg2.mlib`.
//!
//! **Skip contract (fail closed).** A case may skip (with a note) ONLY offline
//! (`RUSTATA_STATA_MODE` is not `live`) when a required input is absent from its DEFAULT
//! location (a foreign host without the census directory). Everything else fails closed:
//! - an explicit override (`RUSTATA_CENSUS_SOURCES`, `RUSTATA_IVCRC_FIXTURE`,
//!   `RUSTATA_AVAR_ADO`) naming a missing, unreadable or unpinned path fails EVERY case in EVERY
//!   mode: all three are validated before a case resolves anything else, so before any offline
//!   skip, and an override never falls back to a default (`RUSTATA_AVAR_ADO` naming
//!   `absent.ado` beside a pinned `avar.ado` fails; it is never swapped for its sibling);
//! - under `RUSTATA_STATA_MODE=live` a missing census directory, frozen `ivcrc_canonical.do`
//!   fixture, pinned SSC `avar` file or reference SSC package (absent from the host reference
//!   `stata.trk`) fails: a live verification run never reports a case it did not run as passed;
//! - an input that is present but not its pinned bytes, or unreadable for any reason other than
//!   being absent, fails in every mode.
//!
//! **Non-native proof.** After each run Rustata's execution trace must show every exercised
//! package program as a `DiskAdo` entry loaded from its staged path with the pinned SHA-256, and
//! every exercised package Mata function as a `MataFn` entry carrying the SHA-256 of the file
//! that defines it: no package is replaced by a native Rust shortcut.
//!
//! **Determinism.** Cases run one at a time (one engine process at a time; the Rustata kernel
//! and `stata-se` both execute single-threaded), with fixed `set seed` values wherever a package
//! draws random numbers.
//!
//! **Goldens.** Live runs record `tests/differential/golden/community_11_*.run.json`: the
//! observed scalars, matrices and return codes plus the harness-captured reference stdout
//! (drivers run quietly where the packages allow it); never a `.log` or package bytes.

use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard};

use rustata_stata_test::clean_room::{is_catalog_pinned_digest, validate_fixture_bytes};
use rustata_stata_test::driver::host_reference_plus_dir;
use rustata_stata_test::{
    DiffCase, DifferentialEngine, ENV_STATA_MODE, ENV_UPDATE_GOLDEN, ExecutionMode,
    ExecutionTraceEntry, GoldenStore, LocalStataEngine, RustataEngine, TraceKind, live_engine_lock,
    parse_stata_trk, run_differential_run, safe_fs, scalar_key, sha256_hex, should_update_golden,
};

/// Override of the census directory.
const ENV_CENSUS_SOURCES: &str = "RUSTATA_CENSUS_SOURCES";
/// Override of the frozen `ivcrc_canonical.do` fixture.
const ENV_IVCRC_FIXTURE: &str = "RUSTATA_IVCRC_FIXTURE";
/// Override of the pinned SSC `avar.ado` (its directory also holds `avar9.ado`).
const ENV_AVAR_ADO: &str = "RUSTATA_AVAR_ADO";

/// Serializes the runs of a live Stata in this module (one at a time).
static ENGINE_LOCK: Mutex<()> = Mutex::new(());

fn engine_lock() -> Option<MutexGuard<'static, ()>> {
    live_engine_lock(&ENGINE_LOCK)
}

// =============================================================================================
// Skip contract: required inputs resolve, skip offline only from a default location, or fail
// =============================================================================================

/// `RUSTATA_STATA_MODE=live`: the live verification mode, in which every required input must
/// be present (fails closed on an invalid mode).
fn live_mode() -> bool {
    ExecutionMode::from_env().expect("valid RUSTATA_STATA_MODE") == ExecutionMode::Live
}

/// The explicit (non-empty) value of the override variable `var`.
fn env_override(var: &str) -> Option<PathBuf> {
    std::env::var_os(var)
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
}

/// `HOME`, when set and non-empty.
fn home_dir() -> Option<PathBuf> {
    env_override("HOME")
}

/// Read the required input `what` at `path` under the skip contract: `Ok(Some(bytes))` when
/// read; `Ok(None)` (skip) only offline for a DEFAULT location that does not exist; `Err` (fail
/// closed) for an explicit override (`explicit_var`) that cannot be read, for any missing input
/// in live mode, and for any read error other than absence.
fn read_required_input(
    what: &str,
    path: &Path,
    explicit_var: Option<&str>,
    live: bool,
) -> Result<Option<Vec<u8>>, String> {
    match std::fs::read(path) {
        Ok(bytes) => Ok(Some(bytes)),
        Err(err) => {
            if let Some(var) = explicit_var {
                Err(format!(
                    "{var}={} cannot be read ({err}): an explicit override never skips (fail \
                     closed)",
                    path.display()
                ))
            } else if live {
                Err(format!(
                    "{ENV_STATA_MODE}=live requires {what} at {} ({err}) (fail closed)",
                    path.display()
                ))
            } else if err.kind() == ErrorKind::NotFound {
                Ok(None)
            } else {
                Err(format!(
                    "{what} at {} cannot be read ({err}) (fail closed)",
                    path.display()
                ))
            }
        }
    }
}

/// The default census location: `~/.cache/rustata-census-sources`.
fn default_census_roots() -> Vec<PathBuf> {
    home_dir()
        .map(|home| home.join(".cache/rustata-census-sources"))
        .into_iter()
        .collect()
}

/// The census directory under the skip contract: the explicit `RUSTATA_CENSUS_SOURCES`
/// (`explicit`, which must be a directory and never falls back), else the first existing
/// default; `Ok(None)` (skip) only offline.
fn resolve_census_root(
    live: bool,
    explicit: Option<PathBuf>,
    defaults: &[PathBuf],
) -> Result<Option<PathBuf>, String> {
    if let Some(dir) = explicit {
        return if dir.is_dir() {
            Ok(Some(dir))
        } else {
            Err(format!(
                "{ENV_CENSUS_SOURCES}={} is not a directory: an explicit override never falls \
                 back or skips (fail closed)",
                dir.display()
            ))
        };
    }
    match defaults.iter().find(|dir| dir.is_dir()) {
        Some(dir) => Ok(Some(dir.clone())),
        None if live => Err(format!(
            "{ENV_STATA_MODE}=live requires the census sources, but none of {defaults:?} is a \
             directory (set {ENV_CENSUS_SOURCES}) (fail closed)"
        )),
        None => Ok(None),
    }
}

/// Every reference SSC package in `packages` is listed by the host reference `stata.trk` under
/// `host_plus` (the driver stages only listed packages, so a missing one would leave stata-se
/// without it); `Err` (fail closed) otherwise.
fn require_reference_packages(packages: &[String], host_plus: Option<&Path>) -> Result<(), String> {
    if packages.is_empty() {
        return Ok(());
    }
    let Some(plus) = host_plus else {
        return Err(format!(
            "no host reference PLUS directory with a stata.trk: the required reference SSC \
             packages {packages:?} are missing (fail closed)"
        ));
    };
    let trk = safe_fs::read_beneath(plus, "stata.trk").map_err(|err| {
        format!(
            "cannot read the host reference {}/stata.trk ({err}) (fail closed)",
            plus.display()
        )
    })?;
    let listed = parse_stata_trk(&String::from_utf8_lossy(&trk));
    let missing: Vec<&String> = packages
        .iter()
        .filter(|p| !listed.contains_key(&p.to_ascii_lowercase()))
        .collect();
    if missing.is_empty() {
        Ok(())
    } else {
        Err(format!(
            "the required reference SSC package(s) {missing:?} are not installed in the host \
             reference {} (fail closed)",
            plus.display()
        ))
    }
}

// =============================================================================================
// Census sources
// =============================================================================================

/// One unmodified package file: where it lives in the census and where it is staged.
#[derive(Debug, Clone, Copy)]
struct PkgFile {
    /// Census-relative path.
    census: &'static str,
    /// Stage-relative path (its directory is put on the adopath).
    stage: &'static str,
}

/// A staged package file with its verified bytes.
#[derive(Debug, Clone)]
struct Staged {
    stage: String,
    sha256: String,
    bytes: Vec<u8>,
}

fn read_census(root: &Path, file: &PkgFile) -> Staged {
    read_census_at(root, file.census, file.stage)
}

fn read_census_at(root: &Path, census: &str, stage: &str) -> Staged {
    let path = root.join(census);
    let bytes =
        std::fs::read(&path).unwrap_or_else(|e| panic!("census file {}: {e}", path.display()));
    let sha256 = sha256_hex(&bytes);
    assert!(
        is_catalog_pinned_digest(&sha256),
        "census file {} (sha256 {sha256}) is not the exact catalog-pinned member: the census \
         snapshot drifted from rustata_kernel::commands::pkg_mirror::builtin_manifest",
        census
    );
    Staged {
        stage: stage.to_string(),
        sha256,
        bytes,
    }
}

/// `avar.ado` (SSC, Baum & Schaffer 1.0.07, 28July2015), needed by `weakivtest` and
/// `eventstudyinteract` in Stata (Rustata runs its native `avar`); never committed.
const AVAR_SHA256: &str = "4ae4a50e90ca94916d54fa130946dab74a9840f2a0a126ffd786e542c1ccc626";
/// `avar9.ado` (the same SSC distribution, 1.0.06), which `avar` forks to when its caller runs
/// under `version` < 11 (as `weakivtest` does); never committed.
const AVAR9_SHA256: &str = "59bc135cc557989c78f77388a49cb77ccde9c40b15e315b2f933f356fc99c403";

/// The bytes of the explicit `RUSTATA_AVAR_ADO` (`ado`), which must itself be the pinned SSC
/// `avar.ado`: a readable regular file named `avar.ado` with [`AVAR_SHA256`]. Its directory is
/// trusted for the sibling `avar9.ado` only after this passes; `Err` (fail closed) otherwise,
/// never a fallback to another file of that directory.
fn read_explicit_avar_ado(ado: &Path) -> Result<Vec<u8>, String> {
    let shown = ado.display();
    let meta = std::fs::metadata(ado).map_err(|err| {
        format!(
            "{ENV_AVAR_ADO}={shown} cannot be read ({err}): an explicit override never falls back \
             to another file or skips (fail closed)"
        )
    })?;
    if !meta.is_file() {
        return Err(format!(
            "{ENV_AVAR_ADO}={shown} is not a regular file: it must name the pinned SSC avar.ado \
             (fail closed)"
        ));
    }
    if ado.file_name().and_then(|n| n.to_str()) != Some("avar.ado") {
        return Err(format!(
            "{ENV_AVAR_ADO}={shown} must name the pinned SSC avar.ado itself, never another file \
             (fail closed)"
        ));
    }
    let bytes = std::fs::read(ado).map_err(|err| {
        format!("{ENV_AVAR_ADO}={shown} cannot be read ({err}): an explicit override never skips (fail closed)")
    })?;
    let sha256 = sha256_hex(&bytes);
    if sha256 != AVAR_SHA256 {
        return Err(format!(
            "{ENV_AVAR_ADO}={shown} (sha256 {sha256}) is not the pinned SSC avar package file \
             avar.ado {AVAR_SHA256} (fail closed)"
        ));
    }
    Ok(bytes)
}

/// The pinned SSC `avar` package file `name` (`avar.ado` / `avar9.ado`) under the skip contract:
/// the explicit `RUSTATA_AVAR_ADO` (`explicit_ado`), validated as the exact pinned `avar.ado`
/// ([`read_explicit_avar_ado`]) before its sibling `avar9.ado` is derived, never falling back;
/// else `<home>/.cache/rustata-wave2-ado/aie110/avar`; `Ok(None)` (skip) only offline.
fn resolve_avar_file(
    live: bool,
    explicit_ado: Option<PathBuf>,
    home: Option<PathBuf>,
    name: &str,
    sha: &str,
) -> Result<Option<Staged>, String> {
    let what = format!("the pinned SSC avar package file {name}");
    let (path, explicit_var) = match (explicit_ado, home) {
        (Some(ado), _) => {
            let avar = read_explicit_avar_ado(&ado)?;
            if name == "avar.ado" {
                return Ok(Some(Staged {
                    stage: format!("pkg/avar/{name}"),
                    sha256: AVAR_SHA256.to_string(),
                    bytes: avar,
                }));
            }
            (ado.with_file_name(name), Some(ENV_AVAR_ADO))
        }
        (None, Some(home)) => (
            home.join(".cache/rustata-wave2-ado/aie110/avar").join(name),
            None,
        ),
        (None, None) if live => {
            return Err(format!(
                "{ENV_STATA_MODE}=live requires {what}, but neither {ENV_AVAR_ADO} nor HOME \
                 locates it (fail closed)"
            ));
        }
        (None, None) => return Ok(None),
    };
    let Some(bytes) = read_required_input(&what, &path, explicit_var, live)? else {
        return Ok(None);
    };
    let sha256 = sha256_hex(&bytes);
    if sha256 != sha {
        return Err(format!(
            "{} (sha256 {sha256}) is not the pinned SSC avar package file {sha} (fail closed)",
            path.display()
        ));
    }
    Ok(Some(Staged {
        stage: format!("pkg/avar/{name}"),
        sha256,
        bytes,
    }))
}

/// [`resolve_avar_file`] from the process environment (panics when it fails closed).
fn read_avar_file(case: &str, name: &str, sha: &str) -> Option<Staged> {
    resolve_avar_file(
        live_mode(),
        env_override(ENV_AVAR_ADO),
        home_dir(),
        name,
        sha,
    )
    .unwrap_or_else(|err| panic!("{case}: {err}"))
}

fn read_avar(case: &str) -> Option<Staged> {
    read_avar_file(case, "avar.ado", AVAR_SHA256)
}

fn stage_dir(stage: &str) -> &str {
    stage.rsplit_once('/').map_or("", |(dir, _)| dir)
}

/// A workflow case staging `files` unmodified and prepending their directories to the adopath
/// ahead of the synthetic driver `body`.
fn package_case(case_id: &str, package: &str, files: &[Staged], body: &str) -> DiffCase {
    let mut dirs: Vec<&str> = Vec::new();
    for file in files {
        let dir = stage_dir(&file.stage);
        if !dirs.contains(&dir) {
            dirs.push(dir);
        }
    }
    let mut script = String::from("set more off\n");
    for dir in dirs.iter().rev() {
        script.push_str(&format!("quietly adopath ++ \"`c(pwd)'/{dir}\"\n"));
    }
    script.push_str(body.trim_start());
    let mut case = DiffCase::workflow(case_id, script)
        .timeout_secs(1200)
        .tolerances(1e-7, 1e-7);
    for file in files {
        let provenance = format!(
            "AIE-110 {package}: unmodified third-party community package file (census \
             snapshot, catalog-pinned; never committed)"
        );
        case = case.with_input_file(file.stage.clone(), file.bytes.clone());
        case = if file.stage.ends_with(".ado") {
            case.with_pinned_community_ado(file.stage.clone(), file.sha256.clone(), provenance)
        } else {
            case.with_pinned_source(file.stage.clone(), file.sha256.clone(), provenance)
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

// =============================================================================================
// Execution-trace verification
// =============================================================================================

/// One trace entry a case must observe.
#[derive(Debug, Clone)]
struct RequiredTrace {
    kind: TraceKind,
    name: String,
    sha256: String,
    /// For `DiskAdo`: the stage-relative path the program must have been loaded from.
    path_suffix: Option<String>,
}

fn disk_ado(name: &str, file: &Staged) -> RequiredTrace {
    RequiredTrace {
        kind: TraceKind::DiskAdo,
        name: name.to_string(),
        sha256: file.sha256.clone(),
        path_suffix: Some(file.stage.clone()),
    }
}

fn mata_fn(name: &str, file: &Staged) -> RequiredTrace {
    RequiredTrace {
        kind: TraceKind::MataFn,
        name: name.to_string(),
        sha256: file.sha256.clone(),
        path_suffix: None,
    }
}

/// Fail unless every requirement is met: at least one entry of the same kind and name exists,
/// and EVERY such entry carries the pinned SHA-256 (and, for `DiskAdo`, was loaded from the
/// staged path).
fn verify_trace(trace: &[ExecutionTraceEntry], required: &[RequiredTrace]) -> Result<(), String> {
    let mut failures = Vec::new();
    for req in required {
        let hits: Vec<&ExecutionTraceEntry> = trace
            .iter()
            .filter(|e| e.kind == req.kind && e.name == req.name)
            .collect();
        if hits.is_empty() {
            failures.push(format!(
                "{} {} is absent from the execution trace",
                req.kind.as_str(),
                req.name
            ));
            continue;
        }
        for hit in hits {
            if hit.source_sha256 != req.sha256 {
                failures.push(format!(
                    "{} {} carries SHA-256 {} instead of the pinned {}",
                    req.kind.as_str(),
                    req.name,
                    hit.source_sha256,
                    req.sha256
                ));
            }
            if let Some(suffix) = &req.path_suffix
                && !hit
                    .source_path
                    .as_deref()
                    .is_some_and(|p| p.ends_with(Path::new(suffix)))
            {
                failures.push(format!(
                    "{} {} was loaded from {:?}, not the staged {suffix}",
                    req.kind.as_str(),
                    req.name,
                    hit.source_path
                ));
            }
        }
    }
    if failures.is_empty() {
        Ok(())
    } else {
        Err(failures.join("; "))
    }
}

/// Run `case` (live against `stata-se` under `RUSTATA_STATA_MODE=live`, else against its
/// checked-in golden), require parity, then require the non-native execution trace.
fn run_parity(case: &DiffCase, required: &[RequiredTrace]) {
    let mode = ExecutionMode::from_env().expect("valid RUSTATA_STATA_MODE");
    // Serialize live `stata-se` runs; offline golden runs spawn isolated bwrap `rustata-cli`
    // subprocesses in fresh `Stage` tempdirs with zero shared state and run safely in parallel.
    let _guard = (mode == ExecutionMode::Live).then(engine_lock);
    let reference = match mode {
        ExecutionMode::Live => {
            require_reference_packages(
                &case.effective_reference_ssc_packages(),
                host_reference_plus_dir().as_deref(),
            )
            .unwrap_or_else(|err| panic!("{}: {err}", case.case_id));
            Some(LocalStataEngine::from_env().expect("live stata-se engine"))
        }
        ExecutionMode::GoldenOnly => None,
    };
    let captured = run_differential_run(
        case,
        &RustataEngine::new(),
        reference.as_ref().map(|r| r as &dyn DifferentialEngine),
        &GoldenStore::workspace_default(),
        mode,
        mode == ExecutionMode::Live && should_update_golden(),
    )
    .unwrap_or_else(|e| panic!("parity failed for {}: {e}", case.case_id));
    verify_trace(&captured.execution_trace, required).unwrap_or_else(|e| {
        let names: Vec<String> = captured
            .execution_trace
            .iter()
            .map(|t| format!("{}:{}", t.kind.as_str(), t.name))
            .collect();
        panic!(
            "{}: execution trace does not prove unmodified non-native execution: {e}\ntrace: {names:?}",
            case.case_id
        )
    });
}

/// Every explicit override that is set (`census` = `RUSTATA_CENSUS_SOURCES`, `ivcrc` =
/// `RUSTATA_IVCRC_FIXTURE`, `avar` = `RUSTATA_AVAR_ADO`) names its exact pinned input: `Err`
/// (fail closed, every problem listed) otherwise. Checked by every case before anything else, so
/// a broken override fails even where a missing default census would skip the case offline.
fn validate_explicit_overrides(
    live: bool,
    census: Option<PathBuf>,
    ivcrc: Option<PathBuf>,
    avar: Option<PathBuf>,
) -> Result<(), String> {
    let mut problems = Vec::new();
    if let Some(dir) = census
        && let Err(err) = resolve_census_root(live, Some(dir), &[])
    {
        problems.push(err);
    }
    if let Some(fixture) = ivcrc
        && let Err(err) = resolve_ivcrc_fixture(live, Some(fixture), None)
    {
        problems.push(err);
    }
    if let Some(ado) = avar
        && let Err(err) = read_explicit_avar_ado(&ado)
    {
        problems.push(err);
    }
    if problems.is_empty() {
        Ok(())
    } else {
        Err(problems.join("; "))
    }
}

/// Census root, or (offline only, no override) a skip note; panics when the skip contract fails
/// closed. Every explicit override is validated first ([`validate_explicit_overrides`]).
fn census_or_skip(case: &str) -> Option<PathBuf> {
    validate_explicit_overrides(
        live_mode(),
        env_override(ENV_CENSUS_SOURCES),
        env_override(ENV_IVCRC_FIXTURE),
        env_override(ENV_AVAR_ADO),
    )
    .unwrap_or_else(|err| panic!("{case}: {err}"));
    let root = resolve_census_root(
        live_mode(),
        env_override(ENV_CENSUS_SOURCES),
        &default_census_roots(),
    )
    .unwrap_or_else(|err| panic!("{case}: {err}"));
    if root.is_none() {
        eprintln!("skipping {case} offline: census sources not found (set {ENV_CENSUS_SOURCES})");
    }
    root
}

// =============================================================================================
// 1. rdperm
// =============================================================================================

const RDPERM: PkgFile = PkgFile {
    census: "pkg_rdperm_CanayKamat/v.4.0.0/rdperm_v400/rdperm.ado",
    stage: "pkg/rdperm/rdperm.ado",
};

/// `rdperm` (Canay & Kamat 2018 approximate permutation test): single-covariate CvM, joint
/// max and joint CvM statistics, a fixed `q()`, `if` samples and a non-zero cutoff. The Mata
/// permutation draws (`rseed(12345)` + `jumble()`) are part of the parity observable.
#[test]
fn community_11_rdperm() {
    let Some(root) = census_or_skip("community_11_rdperm") else {
        return;
    };
    let ado = read_census(&root, &RDPERM);
    let body = r#"
clear
set seed 20261210
set obs 600
gen double z = 2*runiform() - 1
gen double w1 = 0.4*z + rnormal()
gen double w2 = 0.3*z + 0.15*(z > 0) + rnormal()
gen double w3 = 0.2*z^2 + rnormal()
gen byte use = mod(_n, 7) != 0
quietly rdperm z w1 if use == 1, c(0)
scalar r1_pval = r(pval)
scalar r1_N = r(N)
scalar r1_Nl = r(N_l)
scalar r1_Nr = r(N_r)
scalar r1_hl = r(h_l)
scalar r1_hr = r(h_r)
scalar r1_q = r(q)
scalar r1_P = r(P)
scalar r1_c = r(c)
scalar r1_cvm = r(teststat) == "CvM"
quietly rdperm z w1 w2 w3, c(0) perm(399)
scalar r2_pval = r(pval)
scalar r2_hl = r(h_l)
scalar r2_hr = r(h_r)
scalar r2_q = r(q)
scalar r2_max = r(teststat) == "max"
quietly rdperm z w1 w2 w3, c(0.1) cvm q(45) perm(299)
scalar r3_pval = r(pval)
scalar r3_hl = r(h_l)
scalar r3_hr = r(h_r)
scalar r3_q = r(q)
scalar r3_Nl = r(N_l)
scalar r3_Nr = r(N_r)
scalar r3_cvm = r(teststat) == "CvM"
quietly rdperm z w2 in 1/400, c(0) q(30)
scalar r4_pval = r(pval)
scalar r4_N = r(N)
scalar r4_hl = r(h_l)
scalar r4_hr = r(h_r)
* @OBSERVE
"#;
    let case = package_case(
        "community_11_rdperm",
        "rdperm",
        std::slice::from_ref(&ado),
        body,
    )
    .require_scalars(scalars(&[
        "r1_pval", "r1_N", "r1_Nl", "r1_Nr", "r1_hl", "r1_hr", "r1_q", "r1_P", "r1_c", "r1_cvm",
        "r2_pval", "r2_hl", "r2_hr", "r2_q", "r2_max", "r3_pval", "r3_hl", "r3_hr", "r3_q",
        "r3_Nl", "r3_Nr", "r3_cvm", "r4_pval", "r4_N", "r4_hl", "r4_hr",
    ]));
    run_parity(
        &case,
        &[disk_ado("rdperm", &ado), mata_fn("rdperm_work", &ado)],
    );
}

// =============================================================================================
// 2. sreg
// =============================================================================================

const SREG_ADO: PkgFile = PkgFile {
    census: "pkg_sreg_TabordMeehan/ado/sreg.ado",
    stage: "pkg/sreg/sreg.ado",
};
const SREG_MATA: PkgFile = PkgFile {
    census: "pkg_sreg_TabordMeehan/ado/sreg_mata.mata",
    stage: "pkg/sreg/sreg_mata.mata",
};

/// `sreg` (saturated regression under covariate-adaptive randomization): large strata with a
/// linear adjustment, small strata (triplets), the mixed design, and cluster assignment with
/// `clustersize()`; `e(b)`, `e(V)` and the design-specific matrices, plus `lincom` / `test`.
#[test]
fn community_11_sreg() {
    let Some(root) = census_or_skip("community_11_sreg") else {
        return;
    };
    let ado = read_census(&root, &SREG_ADO);
    let mata = read_census(&root, &SREG_MATA);
    let body = r#"
clear
set seed 20260910
set obs 240
generate block = ceil(_n/60)
generate assignment = mod(_n, 3)
generate double baseline = rnormal()
generate double earnings = .5*(assignment==1) + .9*(assignment==2) + baseline + rnormal()
quietly sreg earnings baseline, treatment(assignment) strata(block)
matrix s1_rt = r(table)
scalar s1_rl = r(level)
matrix s1_b = e(b)
matrix s1_V = e(V)
matrix s1_beta = e(beta)
scalar s1_N = e(N)
scalar s1_Nu = e(N_units)
scalar s1_Ns = e(N_strata)
scalar s1_Nt = e(N_treatments)
scalar s1_adj = e(adjusted)
scalar s1_k = e(k)
quietly lincom tau2 - tau1
scalar s1_lc = r(estimate)
scalar s1_lcse = r(se)
quietly test tau1 tau2
scalar s1_F = r(F)
scalar s1_chi2 = r(chi2)
scalar s1_p = r(p)
generate triplet = ceil(_n/3)
quietly sreg earnings baseline, treatment(assignment) strata(triplet) smallstrata
matrix s2_b = e(b)
matrix s2_V = e(V)
scalar s2_k = e(k)
scalar s2_Ns = e(N_strata)
generate mixedblock = cond(_n <= 180, ceil(_n/3), 61)
quietly sreg earnings baseline, treatment(assignment) strata(mixedblock) smallstrata
matrix s3_b = e(b)
matrix s3_V = e(V)
matrix s3_bs = e(b_small)
matrix s3_bl = e(b_large)
matrix s3_Vs = e(V_small)
matrix s3_Vl = e(V_large)
scalar s3_ps = e(p_small)
scalar s3_ns = e(N_small)
scalar s3_nl = e(N_large)
quietly sreg earnings, treatment(assignment) strata(block) nohc1
matrix s4_b = e(b)
matrix s4_V = e(V)
scalar s4_hc = e(HC1)
clear
set obs 240
generate village = _n
generate block = ceil(_n/60)
generate assignment = mod(_n, 3)
generate double baseline = rnormal()
generate population = 10 + mod(_n, 7)
expand 3
sort village, stable
generate double earnings = .5*(assignment==1) + .9*(assignment==2) + baseline + rnormal()
quietly sreg earnings baseline, treatment(assignment) strata(block) cluster(village) clustersize(population)
matrix s5_b = e(b)
matrix s5_V = e(V)
scalar s5_N = e(N)
scalar s5_Nc = e(N_clust)
* @OBSERVE
"#;
    let case = package_case(
        "community_11_sreg",
        "sreg",
        &[ado.clone(), mata.clone()],
        body,
    )
    .require_scalars(scalars(&[
        "s1_rl", "s1_N", "s1_Nu", "s1_Ns", "s1_Nt", "s1_adj", "s1_k", "s1_lc", "s1_lcse", "s1_F",
        "s1_p", "s2_k", "s2_Ns", "s3_ps", "s3_ns", "s3_nl", "s4_hc", "s5_N", "s5_Nc",
    ]))
    .optional_scalars(scalars(&["s1_chi2"]))
    .require_matrices(matrices(&[
        "s1_rt", "s1_b", "s1_V", "s1_beta", "s2_b", "s2_V", "s3_b", "s3_V", "s3_bs", "s3_bl",
        "s3_Vs", "s3_Vl", "s4_b", "s4_V", "s5_b", "s5_V",
    ]));
    run_parity(
        &case,
        &[
            disk_ado("sreg", &ado),
            mata_fn("sreg_api_version", &mata),
            mata_fn("sreg_run", &mata),
            mata_fn("sreg_small", &mata),
            mata_fn("sreg_large_variance", &mata),
        ],
    );
}

// =============================================================================================
// 3. regsensitivity
// =============================================================================================

const REGSEN_DIR: &str = "pkg_regsensitivity_Masten/regsensitivityStataPackage";
const REGSEN_FILES: [&str; 8] = [
    "regsensitivity.ado",
    "regsen.ado",
    "_regsen_display.ado",
    "_regsen_write_table_header.ado",
    "_regsen_write_tuples.ado",
    "_regsen_write_scalar_table.ado",
    "_regsen_idset_plot.ado",
    "_regsen_breakfront_plot.ado",
];

/// `regsensitivity` (Diegert, Masten & Poirier 2022 / Oster 2019 sensitivity analysis): the
/// default summary (DMP bounds + Oster breakdown frontier), DMP bounds for a scalar and a grid
/// of `cbar` / `rxbar`, DMP breakdown frontiers over `cbar` and over `beta()` hypotheses,
/// `rybar(=rxbar)`, and Oster bounds. Every call passes the package's own `noplot` option
/// (graphics are outside this suite).
#[test]
fn community_11_regsensitivity() {
    let Some(root) = census_or_skip("community_11_regsensitivity") else {
        return;
    };
    let files: Vec<Staged> = REGSEN_FILES
        .iter()
        .map(|f| {
            read_census_at(
                &root,
                &format!("{REGSEN_DIR}/{f}"),
                &format!("pkg/regsensitivity/{f}"),
            )
        })
        .collect();
    let body = r#"
clear
set seed 20261211
set obs 500
gen double w1 = rnormal()
gen double w2 = rnormal() + 0.3*w1
gen double w3 = rnormal()
gen byte g = mod(_n, 4)
gen double x = 0.5*w1 - 0.4*w2 + 0.2*w3 + rnormal()
gen double y = 1 + 0.8*x + 0.5*w1 + 0.3*w2 - 0.2*w3 + 0.1*g + rnormal()
quietly regsensitivity y x w1 w2 w3 i.g, compare(w1 w2) noplot
scalar a_N = e(N)
scalar a_hyp = e(hypoval)
scalar a_x = "`e(indvar)'" == "x"
scalar a_bd = "`e(subcmd)'" == "breakdown"
matrix a_bf = e(breakfront)
matrix a_bft = e(breakfront_table)
matrix a_ss = e(sumstats)
quietly regsensitivity bounds y x w1 w2 w3 i.g, compare(w1 w2) cbar(.1) noplot
scalar b_N = e(N)
scalar b_bd = e(breakdown)
matrix b_id = e(idset)
matrix b_idt = e(idset_table)
matrix b_ss = e(sumstats)
quietly regsensitivity bounds y x w1 w2 w3 i.g, compare(w1 w2) cbar(0(.25)1) rxbar(0 1 2) noplot
matrix c_idt = e(idset_table)
quietly regsensitivity breakdown y x w1 w2 w3 i.g, compare(w1 w2) cbar(0(.25)1) noplot
matrix d_bf = e(breakfront)
matrix d_bft = e(breakfront_table)
quietly regsensitivity breakdown y x w1 w2 w3 i.g, compare(w1 w2) beta(-1(.5)1 lb) noplot
matrix e_bft = e(breakfront_table)
quietly regsensitivity bounds y x w1 w2 w3 i.g, compare(w1 w2) rybar(=rxbar) noplot
matrix f_idt = e(idset_table)
quietly regsensitivity bounds y x w1 w2 w3 i.g, oster compare(w1 w2) r2long(.5) noplot
matrix g_idt = e(idset_table)
scalar g_ost = "`e(analysis)'" == "Oster (2019)"
* @OBSERVE
"#;
    let case = package_case(
        "community_11_regsensitivity",
        "regsensitivity",
        &files,
        body,
    )
    .require_scalars(scalars(&[
        "a_N", "a_hyp", "a_x", "a_bd", "b_N", "b_bd", "g_ost",
    ]))
    .require_matrices(matrices(&[
        "a_bf", "a_bft", "a_ss", "b_id", "b_idt", "b_ss", "c_idt", "d_bf", "d_bft", "e_bft",
        "f_idt", "g_idt",
    ]));
    let main = &files[0];
    run_parity(
        &case,
        &[
            disk_ado("regsensitivity", main),
            disk_ado("_regsen_display", &files[2]),
            disk_ado("_regsen_write_table_header", &files[3]),
            mata_fn("get_dgp", main),
            mata_fn("identified_set", main),
            mata_fn("breakdown_frontier", main),
            mata_fn("dmp_sparam_safe", main),
            mata_fn("oster_idset_eq", main),
            mata_fn("oster_breakdown_eq", main),
            disk_ado("_regsen_write_tuples", &files[4]),
        ],
    );
}

// =============================================================================================
// 4. ivcrc (frozen canonical fixture)
// =============================================================================================

const IVCRC_ADO: PkgFile = PkgFile {
    census: "pkg_ivcrc_Torgovitsky/ivcrc.ado",
    stage: "pkg/ivcrc/ivcrc.ado",
};
const IVCRC_ESTIMATOR: PkgFile = PkgFile {
    census: "pkg_ivcrc_Torgovitsky/_ivcrc_estimator.ado",
    stage: "pkg/ivcrc/_ivcrc_estimator.ado",
};
/// SHA-256 of the frozen canonical verification fixture `ivcrc_canonical.do` (pinned before
/// the implementation so expectations cannot be shaped post hoc); never committed.
const IVCRC_FIXTURE_SHA256: &str =
    "605eda931d0e90fbede8a7771f70e140b23579a4991d2f8e27e18d11fe724862";

/// The default fixture location, in the folder `rustata-papers-11-30-frozen` beside the census
/// directory.
fn default_ivcrc_fixture(census: &Path) -> PathBuf {
    census.with_file_name("rustata-papers-11-30-frozen/fixtures/ivcrc_canonical.do")
}

/// The frozen fixture under the skip contract: the explicit `RUSTATA_IVCRC_FIXTURE`
/// (`explicit`, which must read as the pinned bytes in every mode, whether or not the census
/// directory exists), else [`default_ivcrc_fixture`] of `census`; `Ok(None)` (skip) only
/// offline.
fn resolve_ivcrc_fixture(
    live: bool,
    explicit: Option<PathBuf>,
    census: Option<&Path>,
) -> Result<Option<Vec<u8>>, String> {
    let what = "the frozen ivcrc_canonical.do fixture";
    let (path, explicit_var) = match (explicit, census) {
        (Some(path), _) => (path, Some(ENV_IVCRC_FIXTURE)),
        (None, Some(census)) => (default_ivcrc_fixture(census), None),
        (None, None) if live => {
            return Err(format!(
                "{ENV_STATA_MODE}=live requires {what}, but neither {ENV_IVCRC_FIXTURE} nor the \
                 census directory locates it (fail closed)"
            ));
        }
        (None, None) => return Ok(None),
    };
    let Some(bytes) = read_required_input(what, &path, explicit_var, live)? else {
        return Ok(None);
    };
    let sha256 = sha256_hex(&bytes);
    if sha256 != IVCRC_FIXTURE_SHA256 {
        return Err(format!(
            "{} (sha256 {sha256}) is not the frozen canonical ivcrc fixture \
             {IVCRC_FIXTURE_SHA256} (fail closed)",
            path.display()
        ));
    }
    Ok(Some(bytes))
}

/// `ivcrc y (d = z), ranks(5) bootstrap(reps(20) seed(20261209))`: the rule-of-thumb
/// bandwidth, the local-quantile `_qreg` rank estimates, the `bootstrap:` prefix it wraps
/// itself in and the `_bs_display` / `._tab` table, all from the frozen fixture run verbatim.
#[test]
fn community_11_ivcrc() {
    let census = census_or_skip("community_11_ivcrc");
    // Resolved even when the census is absent: a broken explicit override never skips.
    let fixture = resolve_ivcrc_fixture(
        live_mode(),
        env_override(ENV_IVCRC_FIXTURE),
        census.as_deref(),
    )
    .unwrap_or_else(|err| panic!("community_11_ivcrc: {err}"));
    let Some(root) = census else {
        return;
    };
    let Some(fixture) = fixture else {
        eprintln!(
            "skipping community_11_ivcrc offline: the frozen ivcrc_canonical.do fixture is absent \
             (set {ENV_IVCRC_FIXTURE})"
        );
        return;
    };
    let ado = read_census(&root, &IVCRC_ADO);
    let estimator = read_census(&root, &IVCRC_ESTIMATOR);
    let body = r#"
quietly do ivcrc_canonical.do
matrix ivb = e(b)
matrix ivV = e(V)
matrix ivb_bs = e(b_bs)
matrix ivbias = e(bias)
matrix ivse = e(se)
matrix ivci_n = e(ci_normal)
matrix ivci_p = e(ci_percentile)
matrix ivci_bc = e(ci_bc)
matrix ivz0 = e(z0)
scalar iv_N = e(N)
scalar iv_reps = e(N_reps)
scalar iv_misreps = e(N_misreps)
scalar iv_chi2 = e(chi2)
scalar iv_rank = e(rank)
* @OBSERVE
"#;
    let case = package_case(
        "community_11_ivcrc",
        "ivcrc",
        &[ado.clone(), estimator.clone()],
        body,
    )
    .with_input_file("ivcrc_canonical.do", fixture)
    .with_pinned_source(
        "ivcrc_canonical.do",
        IVCRC_FIXTURE_SHA256,
        "AIE-110 ivcrc: frozen canonical verification fixture (pinned before implementation; \
         never committed)",
    )
    .require_scalars(scalars(&[
        "iv_N",
        "iv_reps",
        "iv_misreps",
        "iv_chi2",
        "iv_rank",
    ]))
    .require_matrices(matrices(&[
        "ivb", "ivV", "ivb_bs", "ivbias", "ivse", "ivci_n", "ivci_p", "ivci_bc", "ivz0",
    ]));
    run_parity(
        &case,
        &[
            disk_ado("ivcrc", &ado),
            disk_ado("_ivcrc_estimator", &estimator),
            mata_fn("aveparse", &estimator),
            mata_fn("ivcrc_rotbw", &estimator),
            mata_fn("ivcrc_beta_onevar", &estimator),
        ],
    );
}

// =============================================================================================
// 6. did_imputation (+ live ms_get_version)
// =============================================================================================

const DID_IMPUTATION: PkgFile = PkgFile {
    census: "pkg_did_imputation/did_imputation.ado",
    stage: "pkg/did_imputation/did_imputation.ado",
};
const FTOOLS_ADO: PkgFile = PkgFile {
    census: "pkg_ftools_Correia/src/ftools.ado",
    stage: "pkg/ftools/ftools.ado",
};
const MS_GET_VERSION: PkgFile = PkgFile {
    census: "pkg_ftools_Correia/src/ms_get_version.ado",
    stage: "pkg/ftools/ms_get_version.ado",
};

/// Balanced staggered-adoption panel (120 units x 10 periods; adoption in periods 5-10, every
/// fifth unit never treated) with dynamic effects, shared by the event-study packages.
const STAGGERED_PANEL: &str = r#"
clear
set seed 10
set obs 1200
gen i = int((_n-1)/10)+1
gen t = mod((_n-1),10)+1
gen Ei = ceil(runiform()*6)+4 if t==1
replace Ei = . if t==1 & mod(i,5)==0
bys i (t): replace Ei = Ei[1]
gen K = t-Ei
gen D = K>=0 & Ei!=.
gen tau = cond(D==1, (t-6.5), 0)
gen double x = rnormal()
gen double Y = i/10 + 0.5*t + tau*D + 0.3*x + rnormal()
"#;

/// `did_imputation` (Borusyak, Jaravel & Spiess imputation estimator): all horizons with a
/// pre-trend test (and the minimum-effective-sample suppression of late horizons), selected
/// horizons with `autosample`, and time-varying controls with clustering. Its first statement
/// is the live `ms_get_version` gate on `reghdfe` (>= 5.7.3) and `ftools` (>= 2.37.0): the
/// unmodified ftools `ms_get_version.ado` reads the `*! version` header of the `reghdfe`
/// native companion installed by `ssc install reghdfe` and of the staged `ftools.ado`.
#[test]
fn community_11_did_imputation() {
    let Some(root) = census_or_skip("community_11_did_imputation") else {
        return;
    };
    let ado = read_census(&root, &DID_IMPUTATION);
    let ftools = read_census(&root, &FTOOLS_ADO);
    let msgv = read_census(&root, &MS_GET_VERSION);
    let body = format!(
        r#"
capture ssc install reghdfe
{STAGGERED_PANEL}
quietly ms_get_version reghdfe, min_version("5.7.3")
scalar v_reghdfe_ok = "`version_number'" != ""
quietly ms_get_version ftools, min_version("2.37.0")
scalar v_ftools = real(subinstr("`version_number'", ".", "", .))
quietly did_imputation Y i t Ei, allhorizons pretrend(3)
matrix d1_b = e(b)
matrix d1_V = e(V)
matrix d1_Nt = e(Nt)
scalar d1_N = e(N)
scalar d1_Nc = e(Nc)
scalar d1_Niter = e(Niter)
scalar d1_preF = e(pre_F)
scalar d1_prep = e(pre_p)
scalar d1_predf = e(pre_df)
scalar d1_ndrop = wordcount("`e(droplist)'")
scalar d1_cmd = "`e(cmd)'" == "did_imputation"
quietly did_imputation Y i t Ei, horizons(0/3) pretrend(2) autosample
matrix d2_b = e(b)
matrix d2_V = e(V)
matrix d2_Nt = e(Nt)
scalar d2_N = e(N)
scalar d2_Nc = e(Nc)
scalar d2_preF = e(pre_F)
scalar d2_prep = e(pre_p)
scalar d2_ndrop = wordcount("`e(autosample_drop)'")
quietly did_imputation Y i t Ei, controls(x) cluster(i) horizons(0/4)
matrix d3_b = e(b)
matrix d3_V = e(V)
matrix d3_Nt = e(Nt)
scalar d3_N = e(N)
scalar d3_Nc = e(Nc)
scalar d3_ndrop = wordcount("`e(droplist)'")
* @OBSERVE
"#
    );
    let case = package_case(
        "community_11_did_imputation",
        "did_imputation",
        &[ado.clone(), ftools, msgv.clone()],
        &body,
    )
    .with_reference_ssc_packages(["reghdfe"])
    .require_scalars(scalars(&[
        "v_reghdfe_ok",
        "v_ftools",
        "d1_N",
        "d1_Nc",
        "d1_Niter",
        "d1_preF",
        "d1_prep",
        "d1_predf",
        "d1_ndrop",
        "d1_cmd",
        "d2_N",
        "d2_Nc",
        "d2_preF",
        "d2_prep",
        "d2_ndrop",
        "d3_N",
        "d3_Nc",
        "d3_ndrop",
    ]))
    .require_matrices(matrices(&[
        "d1_b", "d1_V", "d1_Nt", "d2_b", "d2_V", "d2_Nt", "d3_b", "d3_V", "d3_Nt",
    ]));
    run_parity(
        &case,
        &[
            disk_ado("did_imputation", &ado),
            disk_ado("ms_get_version", &msgv),
        ],
    );
}

/// Live `ms_get_version` against the pinned LOCAL mirror (Rustata-only; there is no Stata
/// counterpart to a Rustata mirror install): the unmodified census ftools members are laid out
/// as `<mirror>/ftools/<file>`, `ssc install ftools` verifies them against the built-in
/// catalog pins and installs them into `PLUS`, `ssc install reghdfe` writes the native
/// companion header, and the installed `ms_get_version.ado` (autoloaded from `PLUS`) reports
/// both versions and enforces `min_version()`.
#[test]
fn community_11_ms_get_version_pinned_mirror() {
    use rustata_kernel::commands::pkg_mirror::{MIRROR_GLOBAL, builtin_manifest};
    use rustata_kernel::session::{AdoSysdirs, StataScalar, StataSession};

    let Some(root) = census_or_skip("community_11_ms_get_version_pinned_mirror") else {
        return;
    };
    let tmp = tempfile::TempDir::new().expect("tempdir");
    let base = std::fs::canonicalize(tmp.path()).expect("canonical tempdir");
    let work = base.join("work");
    let mirror = base.join("mirror").join("ftools");
    let plus = base.join("home").join("ado").join("plus");
    std::fs::create_dir_all(&work).expect("mkdir work");
    std::fs::create_dir_all(&mirror).expect("mkdir mirror");
    let ftools = builtin_manifest().package("ftools").expect("ftools pinned");
    for member in &ftools.members {
        let src = root.join("pkg_ftools_Correia/src").join(&member.file);
        let bytes = std::fs::read(&src).unwrap_or_else(|e| panic!("census {}: {e}", src.display()));
        std::fs::write(mirror.join(&member.file), bytes).expect("stage mirror member");
    }
    let mut session = StataSession::new(&work);
    session.set_ado_sysdirs(AdoSysdirs {
        personal: Some(base.join("home").join("ado").join("personal")),
        plus: Some(plus.clone()),
        oldplace: Some(base.join("home").join("ado")),
    });
    session.set_global_macro(MIRROR_GLOBAL, base.join("mirror").display().to_string());
    let mut run = |command: &str| {
        session
            .eval(command)
            .unwrap_or_else(|e| panic!("`{command}` failed: r({}) {e}", e.rc()));
    };
    run("ssc install ftools");
    run("ssc install reghdfe");
    run(r#"ms_get_version ftools, min_version("2.37.0")"#);
    run("scalar ftools_v = \"`version_number'\" == \"2.50.0\"");
    run(r#"ms_get_version reghdfe, min_version("5.7.3")"#);
    run("scalar reghdfe_v = \"`version_number'\" == \"6.12.3\"");
    run("scalar reghdfe_d = \"`version_date'\" == \"Rustata\"");
    run("capture ms_get_version reghdfe, min_version(\"99.0.0\")");
    run("scalar too_new_rc = _rc");
    for (name, want) in [
        ("ftools_v", 1.0),
        ("reghdfe_v", 1.0),
        ("reghdfe_d", 1.0),
        ("too_new_rc", 9.0),
    ] {
        let got = session.scalar(name).cloned();
        assert_eq!(got, Some(StataScalar::Float(want)), "scalar {name}");
    }
    let installed = plus.join("m").join("ms_get_version.ado");
    let pinned = sha256_hex(&std::fs::read(&installed).expect("ms_get_version installed"));
    assert!(
        is_catalog_pinned_digest(&pinned),
        "installed bytes are not the pinned member"
    );
    let hits: Vec<_> = session
        .execution_trace()
        .iter()
        .filter(|e| e.kind == TraceKind::DiskAdo && e.name == "ms_get_version")
        .collect();
    assert!(
        !hits.is_empty(),
        "ms_get_version was not autoloaded from disk"
    );
    for hit in hits {
        assert_eq!(hit.source_sha256, pinned);
        assert_eq!(hit.source_path.as_deref(), Some(installed.as_path()));
    }
}

// =============================================================================================
// 5. sdid
// =============================================================================================

const SDID: PkgFile = PkgFile {
    census: "pkg_sdid_Clarke/sdid.ado",
    stage: "pkg/sdid/sdid.ado",
};

/// `sdid` (Arkhangelsky et al. synthetic difference-in-differences, Clarke et al. port) on a
/// Prop-99-style balanced state x year panel (39 states, 1970-2000): one treated state with
/// placebo inference (over an `if` subsample), staggered adoption with jackknife, unit bootstrap
/// and a clustered `bsample` bootstrap, covariates (optimized and `projected`), and the
/// `did` / `sc` methods. Every draw (`set seed`, `bsample, cluster() idcluster()`, Mata
/// `uniform()` placebo assignment) is part of the parity observable.
#[test]
fn community_11_sdid() {
    let Some(root) = census_or_skip("community_11_sdid") else {
        return;
    };
    let ado = read_census(&root, &SDID);
    let body = r#"
clear
set seed 1213
set obs 1209
gen state = int((_n-1)/31)+1
gen year = 1970 + mod(_n-1,31)
gen double a = rnormal() if year==1970
bys state (year): replace a = a[1]
gen double x = rnormal()
gen double packs = 120 + 10*a - 1.5*(year-1970) + 0.5*x + 3*rnormal()
gen byte treated = state==3 & year>=1989
gen byte treated2 = (state<=4 & year>=1989) | (state>=5 & state<=7 & year>=1993)
replace packs = packs - 15*treated2 - 10*treated
gen region = mod(state,13)+1
quietly sdid packs state year treated if state==3 | state>7, vce(placebo) seed(1213) reps(25)
scalar s1_ATT = e(ATT)
scalar s1_se = e(se)
scalar s1_reps = e(reps)
scalar s1_N = e(N)
scalar s1_Ng = e(N_group)
scalar s1_ATTl = e(ATT_l)
scalar s1_ATTr = e(ATT_r)
matrix s1_b = e(b)
matrix s1_V = e(V)
matrix s1_tau = e(tau)
matrix s1_lambda = e(lambda)
matrix s1_omega = e(omega)
matrix s1_series = e(series)
matrix s1_diff = e(difference)
quietly sdid packs state year treated2, vce(jackknife)
scalar s2_ATT = e(ATT)
scalar s2_se = e(se)
scalar s2_Ng = e(N_group)
matrix s2_V = e(V)
matrix s2_tau = e(tau)
matrix s2_lambda = e(lambda)
matrix s2_omega = e(omega)
matrix s2_adopt = e(adoption)
quietly sdid packs state year treated2, vce(bootstrap) seed(77) reps(20)
scalar s3_ATT = e(ATT)
scalar s3_se = e(se)
matrix s3_V = e(V)
matrix s3_tau = e(tau)
quietly sdid packs state year treated2, vce(bootstrap) seed(5) reps(15) cluster(region)
scalar s4_se = e(se)
scalar s4_Nc = e(N_clust)
matrix s4_tau = e(tau)
quietly sdid packs state year treated2, vce(placebo) seed(9) reps(15) covariates(x)
scalar s5_ATT = e(ATT)
scalar s5_se = e(se)
matrix s5_beta = e(beta)
matrix s5_tau = e(tau)
quietly sdid packs state year treated2, vce(jackknife) covariates(x, projected)
scalar s6_ATT = e(ATT)
scalar s6_se = e(se)
matrix s6_beta = e(beta)
matrix s6_tau = e(tau)
quietly sdid packs state year treated2, vce(bootstrap) seed(3) reps(10) method(did)
scalar s7_ATT = e(ATT)
scalar s7_se = e(se)
matrix s7_tau = e(tau)
quietly sdid packs state year treated2, vce(jackknife) method(sc)
scalar s8_ATT = e(ATT)
scalar s8_se = e(se)
matrix s8_tau = e(tau)
matrix s8_omega = e(omega)
* @OBSERVE
"#;
    let case = package_case(
        "community_11_sdid",
        "sdid",
        std::slice::from_ref(&ado),
        body,
    )
    .require_scalars(scalars(&[
        "s1_ATT", "s1_se", "s1_reps", "s1_N", "s1_Ng", "s1_ATTl", "s1_ATTr", "s2_ATT", "s2_se",
        "s2_Ng", "s3_ATT", "s3_se", "s4_se", "s4_Nc", "s5_ATT", "s5_se", "s6_ATT", "s6_se",
        "s7_ATT", "s7_se", "s8_ATT", "s8_se",
    ]))
    .require_matrices(matrices(&[
        "s1_b",
        "s1_V",
        "s1_tau",
        "s1_lambda",
        "s1_omega",
        "s1_series",
        "s1_diff",
        "s2_V",
        "s2_tau",
        "s2_lambda",
        "s2_omega",
        "s2_adopt",
        "s3_V",
        "s3_tau",
        "s4_tau",
        "s5_beta",
        "s5_tau",
        "s6_beta",
        "s6_tau",
        "s7_tau",
        "s8_tau",
        "s8_omega",
    ]));
    let mut required = vec![disk_ado("sdid", &ado)];
    for func in [
        "synthdid",
        "lambda",
        "fw",
        "sspar",
        "sum_norm",
        "smerge",
        "projected",
        "placebo_treat",
    ] {
        required.push(mata_fn(func, &ado));
    }
    run_parity(&case, &required);
}

// =============================================================================================
// 7. eventstudyinteract
// =============================================================================================

const EVENTSTUDYINTERACT: PkgFile = PkgFile {
    census: "pkg_EventStudyInteract/eventstudyinteract.ado",
    stage: "pkg/eventstudyinteract/eventstudyinteract.ado",
};

/// `eventstudyinteract` (Sun & Abraham interaction-weighted event study) on the shared
/// staggered panel: never-treated controls with clustered errors, a shorter window with a
/// covariate and robust errors, and the last-treated cohort as control over an `if` sample.
/// Unweighted calls exercise the package's empty `[]` weight clauses on `regress`,
/// `matrix accum`, `avar` and `reghdfe`.
#[test]
fn community_11_eventstudyinteract() {
    let census = census_or_skip("community_11_eventstudyinteract");
    // Resolved even when the census is absent: a broken explicit override never skips.
    let avar = read_avar("community_11_eventstudyinteract");
    let Some(root) = census else {
        return;
    };
    let Some(avar) = avar else {
        eprintln!(
            "skipping community_11_eventstudyinteract offline: SSC avar.ado not found (set \
             {ENV_AVAR_ADO})"
        );
        return;
    };
    let ado = read_census(&root, &EVENTSTUDYINTERACT);
    let body = format!(
        r#"
{STAGGERED_PANEL}
gen never = Ei==.
forvalues k = 4(-1)2 {{
    gen g_`k' = K == -`k'
}}
forvalues k = 0/3 {{
    gen g`k' = K == `k'
}}
quietly eventstudyinteract Y g_4 g_3 g_2 g0 g1 g2 g3, cohort(Ei) control_cohort(never) absorb(i t) vce(cluster i)
matrix e1_biw = e(b_iw)
matrix e1_Viw = e(V_iw)
matrix e1_ffw = e(ff_w)
matrix e1_Sff = e(Sigma_ff)
matrix e1_bint = e(b_interact)
matrix e1_Vint = e(V_interact)
scalar e1_N = e(N)
scalar e1_Ncl = e(N_clust)
quietly eventstudyinteract Y g_3 g_2 g0 g1 g2, cohort(Ei) control_cohort(never) absorb(i t) covariates(x) vce(robust)
matrix e2_biw = e(b_iw)
matrix e2_Viw = e(V_iw)
matrix e2_ffw = e(ff_w)
matrix e2_bint = e(b_interact)
scalar e2_N = e(N)
replace Ei = 99 if Ei==.
gen last = Ei==10
quietly eventstudyinteract Y g_4 g_3 g_2 g0 g1 g2 if t < 10 & Ei < 99, cohort(Ei) control_cohort(last) absorb(i t) vce(cluster i)
matrix e3_biw = e(b_iw)
matrix e3_Viw = e(V_iw)
matrix e3_ffw = e(ff_w)
matrix e3_Sff = e(Sigma_ff)
scalar e3_N = e(N)
* @OBSERVE
"#
    );
    let case = package_case(
        "community_11_eventstudyinteract",
        "eventstudyinteract",
        &[ado.clone(), avar],
        &body,
    )
    .with_reference_ssc_packages(["reghdfe", "ivreg2"])
    .require_scalars(scalars(&["e1_N", "e1_Ncl", "e2_N", "e3_N"]))
    .require_matrices(matrices(&[
        "e1_biw", "e1_Viw", "e1_ffw", "e1_Sff", "e1_bint", "e1_Vint", "e2_biw", "e2_Viw", "e2_ffw",
        "e2_bint", "e3_biw", "e3_Viw", "e3_ffw", "e3_Sff",
    ]));
    run_parity(&case, &[disk_ado("eventstudyinteract", &ado)]);
}

// =============================================================================================
// 8. csdid / drdid
// =============================================================================================

const CSDID_DIR: &str = "pkg_csdid_drdid/code";
const CSDID_FILES: [&str; 16] = [
    "csdid.ado",
    "csdid_estat.ado",
    "csdid_plot.ado",
    "csdid_rif.ado",
    "csdid_stats.ado",
    "csdid_table.ado",
    "csgvar.ado",
    "_gcsgvar.ado",
    "drdid.ado",
    "drdid_display.ado",
    "drdid_predict.ado",
    "_gmm_dripw.ado",
    "_gmm_regipw.ado",
    "_gmm_repeated.ado",
    "_het_did_gmm.ado",
    "tsvmat.ado",
];

/// `csdid` (Callaway & Sant'Anna group-time ATTs, Rios-Avila port) on the shared staggered
/// panel: the unconditional never-treated design with every `estat` aggregation (`simple`,
/// `event`, `group`, `calendar`, `pretrend`), not-yet-treated controls with a covariate and
/// the doubly robust IPW estimator, and outcome regression with `long2` gaps; then `drdid`
/// (Sant'Anna & Zhao) on one 2 x 2 panel with the `dripw`, `reg`, `stdipw` and `ipw`
/// estimators. Every group-time ATT is itself an unmodified `drdid` call, and the influence
/// functions, aggregations and Wald tests run in the packages' own Mata. The group-time VCEs
/// are observed through their diagonal and leading 24 x 24 block (the full matrices are about
/// 250 x 250).
// Good test, 2026-12-22: new program dispatch made syntax read an empty weight [] as part of the if
// condition, so csdid failed.
#[test]
fn community_11_csdid_drdid() {
    let Some(root) = census_or_skip("community_11_csdid_drdid") else {
        return;
    };
    let files: Vec<Staged> = CSDID_FILES
        .iter()
        .map(|f| {
            read_census_at(
                &root,
                &format!("{CSDID_DIR}/{f}"),
                &format!("pkg/csdid/{f}"),
            )
        })
        .collect();
    let by_name = |name: &str| {
        files
            .iter()
            .find(|f| f.stage.ends_with(&format!("/{name}")))
            .expect("staged file")
            .clone()
    };
    let body = format!(
        r#"
{STAGGERED_PANEL}
gen gvar = cond(Ei==., 0, Ei)
gen double xc = rnormal() if t==1
bys i (t): replace xc = xc[1]
quietly csdid Y, ivar(i) time(t) gvar(gvar)
matrix c1_b = e(b)
matrix V = e(V)
matrix c1_Vd = vecdiag(V)
matrix c1_V = V[1..24, 1..24]
scalar c1_N = e(N)
quietly estat simple
matrix c1_sb = r(b)
matrix c1_sV = r(V)
quietly estat event
matrix c1_eb = r(b)
matrix c1_eV = r(V)
quietly estat group
matrix c1_gb = r(b)
matrix c1_gV = r(V)
quietly estat calendar
matrix c1_cb = r(b)
matrix c1_cV = r(V)
quietly estat pretrend
scalar c1_pchi2 = r(chi2)
scalar c1_pdf = r(df)
scalar c1_pp = r(pchi2)
quietly csdid Y xc, ivar(i) time(t) gvar(gvar) notyet method(dripw)
matrix c2_b = e(b)
matrix V = e(V)
matrix c2_Vd = vecdiag(V)
matrix c2_V = V[1..24, 1..24]
quietly estat simple
matrix c2_sb = r(b)
matrix c2_sV = r(V)
quietly estat event
matrix c2_eb = r(b)
matrix c2_eV = r(V)
quietly csdid Y xc, ivar(i) time(t) gvar(gvar) method(reg) long2
matrix c3_b = e(b)
quietly estat event
matrix c3_eb = r(b)
matrix c3_eV = r(V)
keep if t==4 | t==5
gen byte treat = Ei==5
quietly drdid Y xc, ivar(i) time(t) treatment(treat) dripw
matrix d1_b = e(b)
matrix d1_V = e(V)
scalar d1_N = e(N)
quietly drdid Y xc, ivar(i) time(t) treatment(treat) reg
matrix d2_b = e(b)
matrix d2_V = e(V)
quietly drdid Y xc, ivar(i) time(t) treatment(treat) stdipw
matrix d3_b = e(b)
matrix d3_V = e(V)
quietly drdid Y xc, ivar(i) time(t) treatment(treat) ipw
matrix d4_b = e(b)
matrix d4_V = e(V)
* @OBSERVE
"#
    );
    let case = package_case("community_11_csdid_drdid", "csdid/drdid", &files, &body)
        .require_scalars(scalars(&["c1_N", "c1_pchi2", "c1_pdf", "c1_pp", "d1_N"]))
        .require_matrices(matrices(&[
            "c1_b", "c1_Vd", "c1_V", "c1_sb", "c1_sV", "c1_eb", "c1_eV", "c1_gb", "c1_gV", "c1_cb",
            "c1_cV", "c2_b", "c2_Vd", "c2_V", "c2_sb", "c2_sV", "c2_eb", "c2_eV", "c3_b", "c3_eb",
            "c3_eV", "d1_b", "d1_V", "d2_b", "d2_V", "d3_b", "d3_V", "d4_b", "d4_V",
        ]));
    let csdid = by_name("csdid.ado");
    let estat = by_name("csdid_estat.ado");
    let drdid = by_name("drdid.ado");
    let mut required = vec![
        disk_ado("csdid", &csdid),
        disk_ado("csdid_estat", &estat),
        disk_ado("drdid", &drdid),
        mata_fn("makerif2", &csdid),
        mata_fn("data_check", &csdid),
    ];
    for func in [
        "csdid_simple",
        "csdid_event",
        "csdid_group",
        "csdid_calendar",
        "csdid_pretrend",
    ] {
        required.push(mata_fn(func, &estat));
    }
    for func in [
        "drdid_panel",
        "reg_panel",
        "std_ipw_panel",
        "ipw_abadie_panel",
        "is_2x2",
    ] {
        required.push(mata_fn(func, &drdid));
    }
    run_parity(&case, &required);
}

// =============================================================================================
// 9. boottest
// =============================================================================================

const BOOTTEST_DIR: &str = "pkg_boottest_Roodman";
const BOOTTEST_FILES: [&str; 5] = [
    "boottest.ado",
    "boottest.mata",
    "waldtest.ado",
    "scoretest.ado",
    "artest.ado",
];

/// `boottest`'s Stata (Mata) implementation, compiled from its unmodified `boottest.mata`, which
/// ends by saving `lboottest.mlib` into PLUS: the driver first creates the throwaway stage's
/// private `$HOME/ado/plus/l` (both engines run with `HOME=$STAGE/.home`). Covered: wild
/// bootstrap-t after `regress`
/// (one hypothesis, a linear combination, two independent hypotheses with a Bonferroni
/// adjustment, and a hypothesis given as a `constraint` number), the WRE bootstrap after
/// `ivregress 2sls`, the score bootstrap after `probit`, and `waldtest`; plus the `makecns`
/// `e(Cns)` that boottest builds its constraint matrices from.
#[test]
fn community_11_boottest() {
    let Some(root) = census_or_skip("community_11_boottest") else {
        return;
    };
    let files: Vec<Staged> = BOOTTEST_FILES
        .iter()
        .map(|f| {
            read_census_at(
                &root,
                &format!("{BOOTTEST_DIR}/{f}"),
                &format!("pkg/boottest/{f}"),
            )
        })
        .collect();
    let by_name = |name: &str| {
        files
            .iter()
            .find(|f| f.stage.ends_with(&format!("/{name}")))
            .expect("staged file")
            .clone()
    };
    let body = r#"
capture mkdir "`c(pwd)'/.home/ado"
capture mkdir "`c(pwd)'/.home/ado/plus"
capture mkdir "`c(pwd)'/.home/ado/plus/l"
quietly run "`c(pwd)'/pkg/boottest/boottest.mata"
clear
set seed 2468
quietly set obs 500
gen int g = ceil(_n/20)
quietly gen double cg = rnormal() if mod(_n, 20) == 1
quietly replace cg = cg[_n-1] if missing(cg)
gen double x1 = rnormal()
gen double x2 = rnormal() + 0.3*x1
gen double z1 = rnormal()
gen double z2 = rnormal()
gen double v = rnormal()
gen double xe = 0.6*z1 + 0.4*z2 + 0.5*v + rnormal()
gen double y = 1 + 0.15*x1 + 0.5*x2 + 0.3*xe + cg + 0.6*v + rnormal()
gen byte d = (y + rnormal()) > 1.5
quietly regress y x1 x2, cluster(g)
quietly boottest x1, reps(999) seed(123) nograph
scalar a_p = r(p)
scalar a_t = r(t)
scalar a_F = r(F)
scalar a_df = r(df)
scalar a_dfr = r(df_r)
scalar a_reps = r(reps)
scalar a_repsF = r(repsFeas)
scalar a_level = r(level)
scalar a_null = r(null)
scalar a_nh0 = r(NH0s)
matrix a_CI = r(CI)
matrix a_b = r(b)
matrix a_V = r(V)
matrix a_plot = r(plot)
quietly boottest x1 = x2, reps(999) seed(123) nograph
scalar b_p = r(p)
scalar b_t = r(t)
scalar b_F = r(F)
matrix b_CI = r(CI)
matrix b_b = r(b)
matrix b_V = r(V)
quietly boottest {x1} {x2}, reps(999) seed(123) nograph madjust(bonferroni)
scalar c_p1 = r(p_1)
scalar c_p2 = r(p_2)
scalar c_padj1 = r(padj_1)
scalar c_padj2 = r(padj_2)
scalar c_t1 = r(t_1)
scalar c_t2 = r(t_2)
scalar c_F1 = r(F_1)
scalar c_F2 = r(F_2)
scalar c_nh0 = r(NH0s)
matrix c_CI1 = r(CI_1)
matrix c_CI2 = r(CI_2)
matrix c_b1 = r(b_1)
matrix c_V2 = r(V_2)
quietly ivregress 2sls y x2 (xe = z1 z2), vce(cluster g)
quietly boottest xe, reps(999) seed(123) nograph
scalar d_p = r(p)
scalar d_z = r(z)
scalar d_chi2 = r(chi2)
scalar d_df = r(df)
matrix d_CI = r(CI)
matrix d_b = r(b)
matrix d_V = r(V)
constraint 1 x2 = 0.5
quietly regress y x1 x2, cluster(g)
matrix cns_bb = e(b)
_estimates hold cns_hold, restore
ereturn post cns_bb
makecns 1
matrix cns_C = e(Cns)
scalar cns_k = r(k)
_estimates unhold cns_hold
quietly boottest, h0(1) reps(999) seed(123) nograph
scalar e_p = r(p)
scalar e_t = r(t)
scalar e_F = r(F)
matrix e_CI = r(CI)
matrix e_b = r(b)
matrix e_V = r(V)
quietly waldtest x1, nograph
scalar f_p = r(p)
scalar f_t = r(t)
scalar f_F = r(F)
scalar f_reps = r(reps)
matrix f_CI = r(CI)
matrix f_b = r(b)
matrix f_V = r(V)
quietly probit d x1 x2, vce(cluster g)
quietly boottest x1, nonull reps(999) seed(123) nograph
scalar h_p = r(p)
scalar h_z = r(z)
scalar h_chi2 = r(chi2)
scalar h_null = r(null)
matrix h_b = r(b)
matrix h_V = r(V)
* @OBSERVE
"#;
    let case = package_case("community_11_boottest", "boottest", &files, body)
        .require_scalars(scalars(&[
            "a_p", "a_t", "a_F", "a_df", "a_dfr", "a_reps", "a_repsF", "a_level", "a_null",
            "a_nh0", "b_p", "b_t", "b_F", "c_p1", "c_p2", "c_padj1", "c_padj2", "c_t1", "c_t2",
            "c_F1", "c_F2", "c_nh0", "d_p", "d_z", "d_chi2", "d_df", "cns_k", "e_p", "e_t", "e_F",
            "f_p", "f_t", "f_F", "f_reps", "h_p", "h_z", "h_chi2", "h_null",
        ]))
        .require_matrices(matrices(&[
            "a_CI", "a_b", "a_V", "a_plot", "b_CI", "b_b", "b_V", "c_CI1", "c_CI2", "c_b1", "c_V2",
            "d_CI", "d_b", "d_V", "cns_C", "e_CI", "e_b", "e_V", "f_CI", "f_b", "f_V", "h_b",
            "h_V",
        ]));
    let boottest = by_name("boottest.ado");
    let mata = by_name("boottest.mata");
    let waldtest = by_name("waldtest.ado");
    let mut required = vec![
        disk_ado("boottest", &boottest),
        disk_ado("waldtest", &waldtest),
    ];
    // Class methods are traced by their bare names.
    for func in ["boottest_stata", "Init", "InitWRE", "PrepWRE", "MakeH"] {
        required.push(mata_fn(func, &mata));
    }
    run_parity(&case, &required);
}

// =============================================================================================
// 10. weakivtest
// =============================================================================================

const WEAKIVTEST: PkgFile = PkgFile {
    census: "slot17_81NHTH_Makarin/Code/ado/w/weakivtest.ado",
    stage: "pkg/weakivtest/weakivtest.ado",
};

/// The `r()` results of every `weakivtest` call the case observes.
const WEAKIV_RESULTS: [&str; 26] = [
    "F_eff",
    "c_TSLS_5",
    "c_TSLS_10",
    "c_TSLS_20",
    "c_TSLS_30",
    "c_LIML_5",
    "c_LIML_10",
    "c_LIML_20",
    "c_LIML_30",
    "c_simp_5",
    "c_simp_10",
    "c_simp_20",
    "c_simp_30",
    "K_eff_TSLS_5",
    "K_eff_TSLS_30",
    "K_eff_LIML_5",
    "K_eff_LIML_30",
    "K_eff_simp_5",
    "x_TSLS_5",
    "x_TSLS_30",
    "x_LIML_5",
    "x_LIML_30",
    "N",
    "K",
    "level",
    "eps",
];

/// The `weakivtest` call labels of the case.
const WEAKIV_CALLS: [&str; 7] = ["k1", "k2", "k3", "k4", "k5", "k6", "k7"];

/// `weakivtest` (Montiel Olea & Pflueger effective F and critical values, Pflueger & Wang)
/// after `ivreg2` (homoskedastic, `robust`, `cluster()` with `level(0.10)`, and analytic
/// weights with `robust`) and `ivregress 2sls` (unadjusted, `vce(robust)` with `eps()`,
/// `vce(cluster)`): the effective F, the simplified / TSLS / LIML critical values and effective
/// degrees of freedom, with the Nelder-Mead worst-case-bias searches, `orthog` and `avar` all
/// running unmodified (in Stata, `weakivtest`'s `version 10` makes `avar` fork to `avar9`).
/// The package leaves its orthogonalized instruments behind as `__*` variables, which the
/// driver drops between calls.
#[test]
fn community_11_weakivtest() {
    let census = census_or_skip("community_11_weakivtest");
    // Resolved even when the census is absent: a broken explicit override never skips.
    let avar = read_avar("community_11_weakivtest");
    let avar9 = read_avar_file("community_11_weakivtest", "avar9.ado", AVAR9_SHA256);
    let Some(root) = census else {
        return;
    };
    let (Some(avar), Some(avar9)) = (avar, avar9) else {
        eprintln!(
            "skipping community_11_weakivtest offline: the pinned SSC avar package is not \
             present (set {ENV_AVAR_ADO})"
        );
        return;
    };
    let ado = read_census(&root, &WEAKIVTEST);
    let keep = WEAKIV_RESULTS.join(" ");
    let body = format!(
        r#"
program define zkeep
    args p
    foreach s in {keep} {{
        scalar `p'_`s' = r(`s')
    }}
end
clear
set seed 4242
set obs 600
gen double z1 = rnormal()
gen double z2 = rnormal()
gen double z3 = rnormal()
gen double w = rnormal()
gen int g = ceil(_n/12)
gen double u = rnormal()
gen double v = 0.6*u + rnormal()
gen double x = 0.25*z1 + 0.12*z2 + 0.05*z3 + 0.3*w + v
gen double y = 1 + 0.5*x - 0.4*w + u
gen double wt = 0.5 + runiform()
quietly ivreg2 y w (x = z1 z2 z3)
quietly weakivtest
zkeep k1
capture drop __*
quietly ivreg2 y w (x = z1 z2 z3), robust
quietly weakivtest
zkeep k2
capture drop __*
quietly ivreg2 y w (x = z1 z2 z3), cluster(g)
quietly weakivtest, level(0.10)
zkeep k3
capture drop __*
quietly ivregress 2sls y w (x = z1 z2 z3)
quietly weakivtest
zkeep k4
capture drop __*
quietly ivregress 2sls y w (x = z1 z2 z3), vce(robust)
quietly weakivtest, eps(0.01)
zkeep k5
capture drop __*
quietly ivregress 2sls y w (x = z1 z2 z3), vce(cluster g)
quietly weakivtest
zkeep k6
capture drop __*
quietly ivreg2 y w (x = z1 z2 z3) [aw=wt], robust
quietly weakivtest
zkeep k7
* @OBSERVE
"#
    );
    let names: Vec<String> = WEAKIV_CALLS
        .iter()
        .flat_map(|call| WEAKIV_RESULTS.iter().map(move |s| format!("{call}_{s}")))
        .collect();
    let names: Vec<&str> = names.iter().map(String::as_str).collect();
    let case = package_case(
        "community_11_weakivtest",
        "weakivtest",
        &[ado.clone(), avar, avar9],
        &body,
    )
    .with_reference_ssc_packages(["ivreg2"])
    .require_scalars(scalars(&names));
    let mut required = vec![disk_ado("weakivtest", &ado)];
    for func in [
        "cpatnaikgen",
        "Bmaxfunction",
        "BTSLS_start",
        "myfun",
        "BTSLS",
        "BmaxLIML",
        "BLIML_start",
        "myfun2",
        "BLIML",
    ] {
        required.push(mata_fn(func, &ado));
    }
    run_parity(&case, &required);
}

// =============================================================================================
// 11. did_multiplegt_dyn
// =============================================================================================

const DID_MULTIPLEGT_DYN: PkgFile = PkgFile {
    census: "slot11_SQFG9J_dCDH/replication package/version of did_multiplegt_dyn ado used in \
             paper/did_multiplegt_dyn.ado",
    stage: "pkg/did_multiplegt_dyn/did_multiplegt_dyn.ado",
};

/// Synthetic stand-in for SSC `gtools`, which neither engine has here: the reference `PLUS`
/// does not carry it (and its compiled plugin can never be a staged input), and Rustata's
/// native `gtools` is separate work. `gegen` runs Stata's own `egen` on the same arguments
/// (the functions this package calls, `mean count min max sd group total`, are `egen`
/// functions), and `gtools` exists so the package's `cap which gtools` finds it instead of
/// attempting `ssc install gtools`. Written here (clean-room), staged in both engines.
const GEGEN_SHIM: &str = "*! synthetic AIE-110 stand-in for gtools' gegen: egen on the same \
arguments\nprogram gegen, byable(onecall)\n    version 12\n    if _by() {\n        by \
`_byvars' `_byrc0': egen `0'\n    }\n    else {\n        egen `0'\n    }\nend\n";
const GTOOLS_SHIM: &str = "*! synthetic AIE-110 stand-in: marks gtools as present\nprogram \
gtools\n    version 12\nend\n";

/// The `e()` results of every `did_multiplegt_dyn` call the case observes (`#` is replaced by
/// each effect / placebo index).
const DMD_EFFECT_RESULTS: [&str; 4] = [
    "Effect_#",
    "se_effect_#",
    "N_effect_#",
    "N_switchers_effect_#",
];
const DMD_PLACEBO_RESULTS: [&str; 4] = [
    "Placebo_#",
    "se_placebo_#",
    "N_placebo_#",
    "N_switchers_placebo_#",
];
const DMD_AVERAGE_RESULTS: [&str; 4] = [
    "Av_tot_effect",
    "se_avg_total_effect",
    "N_avg_total_effect",
    "N_switchers_effect_average",
];

/// `(label, effects, placebos, extra e() scalars)` of the case's calls.
const DMD_CALLS: [(&str, usize, usize, &[&str]); 3] = [
    ("m1", 3, 2, &["p_jointplacebo"]),
    ("m2", 3, 2, &["p_jointplacebo", "p_equality_effects"]),
    ("m3", 2, 1, &[]),
];

/// `did_multiplegt_dyn` (de Chaisemartin & D'Haultfoeuille event-study DID with switchers, the
/// version used in the paper) on a staggered binary-treatment panel: `effects()` with
/// `placebo()` and the joint placebo test; `effects_equal` with `cluster()` (the effects
/// equality test and its variance matrix); and `normalized` effects with `controls()`. The
/// estimates matrix `mat_res_XX` (estimate, SE, CI, N, switchers, relative time) and the
/// placebo / effects variance matrices the package leaves behind are observed with every
/// `e()` result. gtools is replaced by the synthetic `egen` shim above in both engines.
#[test]
fn community_11_did_multiplegt_dyn() {
    let Some(root) = census_or_skip("community_11_did_multiplegt_dyn") else {
        return;
    };
    let ado = read_census(&root, &DID_MULTIPLEGT_DYN);
    let shims = [
        ("pkg/gtools/gegen.ado", GEGEN_SHIM),
        ("pkg/gtools/gtools.ado", GTOOLS_SHIM),
    ];
    let mut scalar_names: Vec<String> = Vec::new();
    let mut keeps = String::new();
    for (label, effects, placebos, extra) in DMD_CALLS {
        let mut names: Vec<String> = Vec::new();
        for i in 1..=effects {
            names.extend(
                DMD_EFFECT_RESULTS
                    .iter()
                    .map(|s| s.replace('#', &i.to_string())),
            );
        }
        for i in 1..=placebos {
            names.extend(
                DMD_PLACEBO_RESULTS
                    .iter()
                    .map(|s| s.replace('#', &i.to_string())),
            );
        }
        names.extend(DMD_AVERAGE_RESULTS.iter().map(|s| (*s).to_string()));
        names.extend(extra.iter().map(|s| (*s).to_string()));
        keeps.push_str(&format!("local keep_{label} {}\n", names.join(" ")));
        scalar_names.extend(names.iter().map(|n| format!("{label}_{n}")));
    }
    let body = format!(
        r#"
quietly adopath ++ "`c(pwd)'/pkg/gtools"
program define zkeep
    args p
    foreach s of global zkeep_list {{
        scalar `p'_`s' = e(`s')
    }}
    matrix `p'_res = mat_res_XX
end
{keeps}clear
set seed 777
set obs 80
gen int g = _n
gen int cl = ceil(g/4)
gen double F = cond(g <= 20, ., 3 + mod(g, 6))
gen double ag = rnormal()
expand 10
bys g: gen int t = _n
gen byte D = !missing(F) & t >= F
gen double x = 0.3*t + rnormal()
gen double Y = ag + 0.2*t + 0.5*x + 1.5*D*(t - F + 1) + rnormal()
quietly did_multiplegt_dyn Y g t D, effects(3) placebo(2) graph_off
global zkeep_list `keep_m1'
zkeep m1
matrix m1_VP = didmgt_Var_Placebo
quietly did_multiplegt_dyn Y g t D, effects(3) placebo(2) effects_equal cluster(cl) graph_off
global zkeep_list `keep_m2'
zkeep m2
matrix m2_VP = didmgt_Var_Placebo
matrix m2_VE = didmgt_Var_Effects
quietly did_multiplegt_dyn Y g t D, effects(2) placebo(1) normalized controls(x) graph_off
global zkeep_list `keep_m3'
zkeep m3
* @OBSERVE
"#
    );
    let names: Vec<&str> = scalar_names.iter().map(String::as_str).collect();
    let mut case = package_case(
        "community_11_did_multiplegt_dyn",
        "did_multiplegt_dyn",
        std::slice::from_ref(&ado),
        &body,
    )
    .require_scalars(scalars(&names))
    .require_matrices(matrices(&[
        "m1_res", "m1_VP", "m2_res", "m2_VP", "m2_VE", "m3_res",
    ]));
    for (stage, text) in shims {
        case = case
            .with_input_file(stage, text.as_bytes().to_vec())
            .with_pinned_community_ado(
                stage,
                sha256_hex(text.as_bytes()),
                "AIE-110: synthetic clean-room gtools stand-in written for this suite",
            );
    }
    run_parity(&case, &[disk_ado("did_multiplegt_dyn", &ado)]);
}

// =============================================================================================
// Catalog-pin guard (clean-room allowance boundary)
// =============================================================================================

/// The catalog allowance keys on the EXACT census bytes. Unmodified `boottest.mata` (which names
/// `c(sysdir_plus)` to save its own library) passes the clean-room scan; a 1-byte-tampered copy
/// fails closed against its pin, and re-pinning that copy to its own digest still fails closed
/// (it is no longer a catalog member, so the `c(sysdir_plus)` allowance is gone).
#[test]
fn community_11_catalog_pin_tamper_fails_closed() {
    let Some(root) = census_or_skip("community_11_catalog_pin_tamper_fails_closed") else {
        return;
    };
    let mata = read_census_at(
        &root,
        &format!("{BOOTTEST_DIR}/boottest.mata"),
        "pkg/boottest/boottest.mata",
    );
    let driver = "* @OBSERVE scalar x\nscalar x = 1\n";
    let case = package_case(
        "aie110_pin_guard",
        "boottest",
        std::slice::from_ref(&mata),
        driver,
    );
    validate_fixture_bytes(&case, &mata.stage, &mata.bytes)
        .expect("the unmodified catalog member passes the clean-room scan");

    let mut tampered = mata.bytes.clone();
    let at = tampered
        .iter()
        .position(u8::is_ascii_lowercase)
        .expect("an ASCII letter");
    tampered[at] = if tampered[at] == b'z' {
        b'y'
    } else {
        tampered[at] + 1
    };
    assert!(
        validate_fixture_bytes(&case, &mata.stage, &tampered).is_err(),
        "a 1-byte-tampered copy must fail its pin"
    );
    let repinned = Staged {
        sha256: sha256_hex(&tampered),
        bytes: tampered,
        stage: mata.stage.clone(),
    };
    assert!(!is_catalog_pinned_digest(&repinned.sha256));
    let case = package_case(
        "aie110_pin_guard_repinned",
        "boottest",
        std::slice::from_ref(&repinned),
        driver,
    );
    assert!(
        validate_fixture_bytes(&case, &repinned.stage, &repinned.bytes).is_err(),
        "a tampered copy re-pinned to its own digest must lose the catalog allowance"
    );
}

// =============================================================================================
// Skip contract proofs: no environment mutation, temp dirs only
// =============================================================================================

#[test]
fn skip_contract_ivcrc_fixture_override_to_a_missing_path_fails_closed_in_every_mode() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let census = tmp.path().join("stata-manual-audit/census-sources");
    std::fs::create_dir_all(&census).expect("mkdir census");
    let missing = tmp.path().join("nonexistent/ivcrc_canonical.do");
    for live in [false, true] {
        for census in [None, Some(census.as_path())] {
            let err = resolve_ivcrc_fixture(live, Some(missing.clone()), census)
                .expect_err("a missing explicit fixture override must never skip or pass");
            assert!(
                err.contains(ENV_IVCRC_FIXTURE) && err.contains("fail closed"),
                "live={live} census={census:?}: {err}"
            );
        }
        // A directory is unreadable as a fixture: fail closed.
        let err = resolve_ivcrc_fixture(live, Some(tmp.path().to_path_buf()), None)
            .expect_err("an unreadable explicit override fails closed");
        assert!(err.contains(ENV_IVCRC_FIXTURE), "{err}");
        // Present but not the frozen bytes: fail closed.
        let wrong = tmp.path().join("wrong_ivcrc_canonical.do");
        std::fs::write(&wrong, b"* not the frozen fixture\n").expect("write");
        let err = resolve_ivcrc_fixture(live, Some(wrong), Some(&census))
            .expect_err("a drifted fixture fails closed");
        assert!(
            err.contains("is not the frozen canonical ivcrc fixture"),
            "{err}"
        );
    }
}

#[test]
fn skip_contract_live_mode_fails_closed_on_a_missing_fixture_or_census_root() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let census = tmp.path().join("stata-manual-audit/census-sources");
    std::fs::create_dir_all(&census).expect("mkdir census");

    // The census exists but the default fixture beside it does not.
    assert!(!default_ivcrc_fixture(&census).exists());
    let err = resolve_ivcrc_fixture(true, None, Some(&census))
        .expect_err("live mode never skips a missing fixture");
    assert!(
        err.contains("RUSTATA_STATA_MODE=live") && err.contains("fail closed"),
        "{err}"
    );
    assert_eq!(
        resolve_ivcrc_fixture(false, None, Some(&census)),
        Ok(None),
        "offline without an override: graceful skip"
    );
    // No census directory at all: live fails closed, offline skips.
    let err = resolve_ivcrc_fixture(true, None, None).expect_err("live never skips");
    assert!(err.contains("RUSTATA_STATA_MODE=live"), "{err}");
    assert_eq!(resolve_ivcrc_fixture(false, None, None), Ok(None));

    // The census root resolver.
    let absent = [tmp.path().join("absent-a"), tmp.path().join("absent-b")];
    let err = resolve_census_root(true, None, &absent).expect_err("live never skips");
    assert!(
        err.contains("RUSTATA_STATA_MODE=live") && err.contains("fail closed"),
        "{err}"
    );
    assert_eq!(resolve_census_root(false, None, &absent), Ok(None));
    let found = [tmp.path().join("absent-a"), census.clone()];
    assert_eq!(
        resolve_census_root(true, None, &found),
        Ok(Some(census.clone()))
    );
    for live in [false, true] {
        // An explicit override to a missing directory never falls back to a present default.
        let err = resolve_census_root(live, Some(tmp.path().join("absent")), &found)
            .expect_err("a broken explicit census override fails closed");
        assert!(
            err.contains(ENV_CENSUS_SOURCES) && err.contains("fail closed"),
            "{err}"
        );
        assert_eq!(
            resolve_census_root(live, Some(census.clone()), &[]),
            Ok(Some(census.clone()))
        );
    }
}

#[test]
fn skip_contract_avar_and_reference_packages_fail_closed() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let home = tmp.path().join("home");
    std::fs::create_dir_all(&home).expect("mkdir home");
    let resolve = |live: bool, explicit: Option<PathBuf>, home: Option<PathBuf>| {
        resolve_avar_file(live, explicit, home, "avar.ado", AVAR_SHA256).map(|s| s.is_some())
    };
    for live in [false, true] {
        let err = resolve(live, Some(tmp.path().join("nonexistent/avar.ado")), None)
            .expect_err("a broken explicit avar override fails closed");
        assert!(
            err.contains(ENV_AVAR_ADO) && err.contains("fail closed"),
            "{err}"
        );
    }
    // The default location is absent: live fails closed, offline skips.
    let err = resolve(true, None, Some(home.clone())).expect_err("live never skips");
    assert!(err.contains("RUSTATA_STATA_MODE=live"), "{err}");
    assert_eq!(resolve(false, None, Some(home.clone())), Ok(false));
    assert!(resolve(true, None, None).is_err());
    assert_eq!(resolve(false, None, None), Ok(false));
    // Present but not the pinned bytes: fail closed in every mode.
    let dir = home.join(".cache/rustata-wave2-ado/aie110/avar");
    std::fs::create_dir_all(&dir).expect("mkdir avar");
    std::fs::write(dir.join("avar.ado"), b"program avar\nend\n").expect("write");
    for live in [false, true] {
        let err = resolve(live, None, Some(home.clone())).expect_err("a drifted avar fails");
        assert!(
            err.contains("is not the pinned SSC avar package file"),
            "{err}"
        );
    }

    // Reference SSC packages (live preflight): every requested package must be in stata.trk.
    let plus = tmp.path().join("plus");
    std::fs::create_dir_all(&plus).expect("mkdir plus");
    std::fs::write(
        plus.join("stata.trk"),
        "* 00000000\nS http://fmwww.bc.edu/repec/bocode/f\nN ftools.pkg\nf f/ftools.ado\ne\n",
    )
    .expect("write stata.trk");
    let pkgs = |names: &[&str]| names.iter().map(|n| (*n).to_string()).collect::<Vec<_>>();
    assert_eq!(require_reference_packages(&[], None), Ok(()));
    assert_eq!(
        require_reference_packages(&pkgs(&["FTools"]), Some(&plus)),
        Ok(())
    );
    let err = require_reference_packages(&pkgs(&["ftools", "reghdfe"]), Some(&plus))
        .expect_err("a missing reference package fails closed");
    assert!(
        err.contains("\"reghdfe\"") && !err.contains("\"ftools\"") && err.contains("fail closed"),
        "{err}"
    );
    let err = require_reference_packages(&pkgs(&["ivreg2"]), None)
        .expect_err("no host reference PLUS fails closed");
    assert!(err.contains("fail closed"), "{err}");
    let err = require_reference_packages(&pkgs(&["ivreg2"]), Some(&tmp.path().join("absent")))
        .expect_err("an unreadable stata.trk fails closed");
    assert!(err.contains("stata.trk"), "{err}");
}

/// `RUSTATA_AVAR_ADO` is validated as the exact pinned `avar.ado`
/// file (a nonexistent basename beside a pinned `avar.ado`, a wrongly named file, a directory or
/// unpinned bytes fail closed in both modes) before its sibling `avar9.ado` is derived.
#[test]
fn skip_contract_avar_override_names_the_exact_pinned_file() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let dir = tmp.path().join("avar");
    std::fs::create_dir_all(&dir).expect("mkdir avar");
    // A sibling avar.ado (not the pinned bytes here) must never stand in for a missing basename.
    std::fs::write(dir.join("avar.ado"), b"program avar\nend\n").expect("write avar.ado");
    std::fs::write(dir.join("avar9.ado"), b"program avar9\nend\n").expect("write avar9.ado");
    for live in [false, true] {
        for name in ["avar.ado", "avar9.ado"] {
            let sha = if name == "avar.ado" {
                AVAR_SHA256
            } else {
                AVAR9_SHA256
            };
            let resolve = |explicit: PathBuf| {
                resolve_avar_file(live, Some(explicit), None, name, sha).map(|s| s.is_some())
            };
            let err = resolve(dir.join("absent-review.ado"))
                .expect_err("a nonexistent explicit avar override must fail closed");
            assert!(
                err.contains("absent-review.ado")
                    && err.contains(ENV_AVAR_ADO)
                    && err.contains("cannot be read")
                    && err.contains("fail closed")
                    && !err.contains(&format!("{}", dir.join("avar.ado").display())),
                "live={live} {name}: the explicit path itself is reported, never its sibling: {err}"
            );
            let err = resolve(dir.join("avar9.ado")).expect_err("a wrongly named file fails");
            assert!(
                err.contains("must name the pinned SSC avar.ado itself"),
                "{err}"
            );
            let err = resolve(dir.clone()).expect_err("a directory fails");
            assert!(err.contains("is not a regular file"), "{err}");
            let err = resolve(dir.join("avar.ado")).expect_err("unpinned bytes fail");
            assert!(
                err.contains("is not the pinned SSC avar package file"),
                "{err}"
            );
        }
        // The preflight reports the same failure even with no census at all (offline it runs
        // before the census-missing skip).
        let err =
            validate_explicit_overrides(live, None, None, Some(dir.join("absent-review.ado")))
                .expect_err("the preflight fails closed");
        assert!(
            err.contains("absent-review.ado") && err.contains("fail closed"),
            "{err}"
        );
        let err = validate_explicit_overrides(
            live,
            Some(tmp.path().join("absent-census")),
            Some(tmp.path().join("absent/ivcrc_canonical.do")),
            Some(dir.join("absent-review.ado")),
        )
        .expect_err("every broken override is reported");
        assert!(
            err.contains(ENV_CENSUS_SOURCES)
                && err.contains(ENV_IVCRC_FIXTURE)
                && err.contains(ENV_AVAR_ADO),
            "{err}"
        );
        assert_eq!(validate_explicit_overrides(live, None, None, None), Ok(()));
    }

    // On a host with the pinned SSC avar install, the real avar.ado resolves both pinned files.
    let Some(real) = home_dir().map(|h| h.join(".cache/rustata-wave2-ado/aie110/avar")) else {
        return;
    };
    if !real.join("avar.ado").is_file() {
        eprintln!(
            "note: no pinned SSC avar install at {}; host check skipped",
            real.display()
        );
        return;
    }
    for live in [false, true] {
        let avar = resolve_avar_file(
            live,
            Some(real.join("avar.ado")),
            None,
            "avar.ado",
            AVAR_SHA256,
        )
        .expect("the pinned avar.ado resolves")
        .expect("present");
        assert_eq!(avar.sha256, AVAR_SHA256);
        let avar9 = resolve_avar_file(
            live,
            Some(real.join("avar.ado")),
            None,
            "avar9.ado",
            AVAR9_SHA256,
        )
        .expect("its sibling avar9.ado resolves")
        .expect("present");
        assert_eq!(avar9.sha256, AVAR9_SHA256);
    }
}

/// End to end, both halves of Review #2 P1 #10: `community_11_eventstudyinteract` re-run as a
/// child of this test binary with `RUSTATA_AVAR_ADO` naming a nonexistent `absent-review.ado` in
/// the pinned avar directory FAILS live (it loaded the sibling `avar.ado` and passed) and
/// offline with no census directory (it skipped and passed in 0.00s).
#[test]
fn skip_contract_community_11_eventstudyinteract_fails_closed_on_a_missing_avar_override() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let absent = home_dir().map_or_else(
        || PathBuf::from("/nonexistent/avar/absent-review.ado"),
        |h| h.join(".cache/rustata-wave2-ado/aie110/avar/absent-review.ado"),
    );
    assert!(!absent.exists());
    let exe = std::env::current_exe().expect("test binary");
    // Offline the HOME default census is moved away (an empty HOME); the explicit override is
    // still checked first.
    let empty_home = tmp.path().join("home");
    std::fs::create_dir_all(&empty_home).expect("mkdir home");
    for (mode, home) in [("live", None), ("golden", Some(&empty_home))] {
        let mut cmd = std::process::Command::new(&exe);
        cmd.args([
            "--exact",
            "community_11_parity::community_11_eventstudyinteract",
            "--nocapture",
            "--test-threads=1",
        ])
        .env(ENV_STATA_MODE, mode)
        .env(ENV_AVAR_ADO, &absent)
        .env_remove(ENV_CENSUS_SOURCES)
        .env_remove(ENV_IVCRC_FIXTURE)
        .env_remove(ENV_UPDATE_GOLDEN);
        if let Some(home) = home {
            cmd.env("HOME", home);
        }
        let out = cmd.output().expect("run community_11_eventstudyinteract");
        let text = format!(
            "{}{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
        assert!(
            !out.status.success(),
            "{mode}: a missing avar override must fail the case:\n{text}"
        );
        assert!(
            text.contains("community_11_eventstudyinteract: ")
                && text.contains("absent-review.ado")
                && text.contains("fail closed"),
            "{mode}: the case fails closed on the explicit path itself:\n{text}"
        );
        assert!(
            text.contains("test community_11_parity::community_11_eventstudyinteract ... FAILED")
                && !text.contains("1 passed"),
            "{mode}:\n{text}"
        );
    }
}

/// End to end: `community_11_ivcrc` itself, re-run as a child of this test binary with
/// `RUSTATA_IVCRC_FIXTURE` naming a missing file, FAILS in both modes (never `1 passed`), and
/// fails before either engine runs (it panics while resolving its inputs).
#[test]
fn skip_contract_community_11_ivcrc_fails_closed_on_a_missing_fixture_override() {
    let exe = std::env::current_exe().expect("test binary");
    for mode in ["golden", "live"] {
        let out = std::process::Command::new(&exe)
            .args([
                "--exact",
                "community_11_parity::community_11_ivcrc",
                "--nocapture",
                "--test-threads=1",
            ])
            .env(ENV_STATA_MODE, mode)
            .env(ENV_IVCRC_FIXTURE, "/nonexistent/ivcrc_canonical.do")
            .env_remove(ENV_UPDATE_GOLDEN)
            .output()
            .expect("run community_11_ivcrc");
        let text = format!(
            "{}{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
        assert!(
            !out.status.success(),
            "{mode}: a missing fixture override must fail the case:\n{text}"
        );
        assert!(
            text.contains("community_11_ivcrc: ") && text.contains("fail closed"),
            "{mode}: the case fails closed with a diagnostic:\n{text}"
        );
        assert!(
            text.contains("test community_11_parity::community_11_ivcrc ... FAILED")
                && !text.contains("1 passed"),
            "{mode}:\n{text}"
        );
    }
}
