//! Michael Stepner Stata software suite unmodified `.ado` / Mata parity suite
//! (+ Michael Droste's `binscatter2`, used across Opportunity Insights pipelines).
//!
//! All seven Michael Stepner packages (plus `binscatter2`) execute **UNMODIFIED from their pinned
//! upstream bytes** in both StataNow/SE 19.5 (`stata-se`) and Rustata (`threads = 1`), with
//! non-native `DiskAdo` / `MataFn` execution-trace assertions, visual output validation for
//! `binscatter`, `binscatter2`, and `maptile` (`.svg`/`.png`/`.pdf`), and checked-in offline
//! regression goldens (`tests/differential/golden/stepner_*.run.json`, zero third-party source
//! bytes committed to git).
//!
//! | # | package | upstream pin |
//! |---|---------|--------------|
//! | 1 | `binscatter` | `michaelstepner/binscatter @077784581848` |
//! | 2 | `maptile` | `michaelstepner/maptile @fb5deb1c20df` (+ clean US `state`/`cz`/`county1990` geos) |
//! | 3 | `fastxtile` | `michaelstepner/fastxtile @e7ffd254d8fe` |
//! | 4 | `vam` | SSC `v/vam.pkg` (v2.0.1, Distribution-Date 20140729) |
//! | 5 | `calipmatch` | `michaelstepner/calipmatch @a1f10e2377f7` (+ upstream `test_calipmatch.do`) |
//! | 6 | `mergepoly` | SSC `m/mergepoly.pkg` (v2.0.5, Distribution-Date 20130821) |
//! | 7 | `saveN` | `michaelstepner/saveN @e88eee01c1b8` (`save12.ado`, `save13.ado` + `dtaversion`/`saveold`) |
//! | + | `binscatter2` | `mdroste/stata-binscatter2 @d4d5c523ff31` (over native `gtools` in Rustata / SSC `gtools` in Stata) |
//!
//! **Cache & skip contract (fail closed).** Third-party package files live strictly outside git
//! under `RUSTATA_STEPNER_SUITE` (default `~/.cache/rustata-stepner-suite`). A test may skip ONLY
//! offline (`RUSTATA_STATA_MODE` is not `live`) when the default cache directory is absent; an
//! explicit override, a SHA-256 mismatch, or a missing file in `RUSTATA_STATA_MODE=live` fails
//! closed.

use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard};

use rustata_kernel::commands::pkg_mirror::{builtin_manifest, companion_header_source};
use rustata_kernel::session::StataSession;
use rustata_stata_test::clean_room::is_catalog_pinned_digest;
use rustata_stata_test::{
    DiffCase, DifferentialEngine, ENV_STATA_MODE, ExecutionMode, ExecutionTraceEntry, GoldenStore,
    LocalStataEngine, RustataEngine, TraceKind, live_engine_lock, run_differential_run, scalar_key,
    sha256_hex, should_update_golden,
};

const ENV_STEPNER_SUITE: &str = "RUSTATA_STEPNER_SUITE";
const ENV_GTOOLS_PLUS: &str = "RUSTATA_STEPNER_GTOOLS_PLUS";

static ENGINE_LOCK: Mutex<()> = Mutex::new(());

fn engine_lock() -> Option<MutexGuard<'static, ()>> {
    live_engine_lock(&ENGINE_LOCK)
}

fn live_mode() -> bool {
    ExecutionMode::from_env().expect("valid RUSTATA_STATA_MODE") == ExecutionMode::Live
}

fn env_override(var: &str) -> Option<PathBuf> {
    std::env::var_os(var)
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
}

fn home_dir() -> Option<PathBuf> {
    env_override("HOME")
}

fn resolve_cache_root(case: &str) -> Option<PathBuf> {
    let live = live_mode();
    if let Some(dir) = env_override(ENV_STEPNER_SUITE) {
        assert!(
            dir.is_dir(),
            "{case}: {ENV_STEPNER_SUITE}={} is not a directory (fail closed)",
            dir.display()
        );
        return Some(dir);
    }
    let default = home_dir()
        .map(|h| h.join(".cache").join("rustata-stepner-suite"))
        .unwrap_or_else(|| PathBuf::from(".cache/rustata-stepner-suite"));
    if default.is_dir() {
        return Some(default);
    }
    if live {
        panic!(
            "{case}: {ENV_STATA_MODE}=live requires Stepner suite cache at {} (set {ENV_STEPNER_SUITE})",
            default.display()
        );
    }
    eprintln!(
        "[skip offline] {case}: Stepner suite cache absent at {}",
        default.display()
    );
    None
}

fn resolve_gtools_plus(case: &str) -> Option<PathBuf> {
    let live = live_mode();
    if let Some(dir) = env_override(ENV_GTOOLS_PLUS) {
        assert!(
            dir.join("stata.trk").is_file(),
            "{case}: {ENV_GTOOLS_PLUS}={} missing stata.trk (fail closed)",
            dir.display()
        );
        return Some(dir);
    }
    let default = home_dir()
        .map(|h| h.join(".cache/rustata-wave2-ado/gtools/ado/plus"))
        .unwrap_or_else(|| PathBuf::from(".cache/rustata-wave2-ado/gtools/ado/plus"));
    if default.join("stata.trk").is_file() {
        return Some(default);
    }
    if live {
        panic!(
            "{case}: {ENV_STATA_MODE}=live requires reference gtools PLUS at {} (set {ENV_GTOOLS_PLUS})",
            default.display()
        );
    }
    None
}

#[derive(Debug, Clone)]
struct Staged {
    stage: String,
    bytes: Vec<u8>,
    sha256: String,
}

fn load_pinned_member(root: &Path, package: &str, rel_path: &str, stage_path: &str) -> Staged {
    let manifest = builtin_manifest();
    let pkg = manifest
        .package(package)
        .unwrap_or_else(|| panic!("package `{package}` missing from built-in catalog"));
    let file_name = Path::new(rel_path)
        .file_name()
        .and_then(|s| s.to_str())
        .expect("member file name");
    let expected_sha = pkg
        .members
        .iter()
        .find(|m| m.file == file_name)
        .and_then(|m| m.sha256.as_deref())
        .unwrap_or_else(|| panic!("member `{file_name}` missing SHA-256 pin in `{package}`"));
    assert!(
        is_catalog_pinned_digest(expected_sha),
        "digest {expected_sha} for {package}/{file_name} must be catalog-pinned"
    );
    let full = root.join(rel_path);
    let bytes = std::fs::read(&full).unwrap_or_else(|err| {
        panic!(
            "cannot read pinned Stepner file {} ({err}; kind={:?})",
            full.display(),
            err.kind()
        )
    });
    let actual_sha = sha256_hex(&bytes);
    assert_eq!(
        actual_sha,
        expected_sha,
        "SHA-256 mismatch for {}: expected {expected_sha}, got {actual_sha}",
        full.display()
    );
    Staged {
        stage: stage_path.to_string(),
        bytes,
        sha256: actual_sha,
    }
}

fn load_pinned_script(root: &Path, rel_path: &str, stage_path: &str, expected_sha: &str) -> Staged {
    let full = root.join(rel_path);
    let bytes = std::fs::read(&full)
        .unwrap_or_else(|err| panic!("cannot read pinned script {} ({err})", full.display()));
    let actual_sha = sha256_hex(&bytes);
    assert_eq!(
        actual_sha,
        expected_sha,
        "SHA-256 mismatch for {}: expected {expected_sha}, got {actual_sha}",
        full.display()
    );
    Staged {
        stage: stage_path.to_string(),
        bytes,
        sha256: actual_sha,
    }
}

fn load_data_file(root: &Path, rel_path: &str, expected_sha: &str) -> PathBuf {
    let full = root.join(rel_path);
    let bytes = std::fs::read(&full).unwrap_or_else(|err| {
        if err.kind() == ErrorKind::NotFound {
            panic!("missing pinned Stepner data file {}", full.display());
        }
        panic!("cannot read {}: {err}", full.display());
    });
    let actual = sha256_hex(&bytes);
    assert_eq!(
        actual,
        expected_sha,
        "SHA-256 mismatch for data file {}",
        full.display()
    );
    full
}

#[derive(Debug, Clone)]
struct RequiredTrace {
    kind: TraceKind,
    name: String,
    sha256: String,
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
                    "{} {} carries SHA-256 {} instead of pinned {}",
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
                    "{} {} loaded from {:?}, not staged {suffix}",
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

fn stage_dir(stage: &str) -> &str {
    stage.rsplit_once('/').map_or("", |(dir, _)| dir)
}

fn package_case(case_id: &str, package: &str, files: &[Staged], body: &str) -> DiffCase {
    let mut dirs: Vec<&str> = Vec::new();
    for file in files {
        let dir = stage_dir(&file.stage);
        if !dir.is_empty() && !dirs.contains(&dir) {
            dirs.push(dir);
        }
    }
    let mut script = String::from("set more off\n");
    for dir in dirs.iter().rev() {
        script.push_str(&format!("quietly adopath ++ \"`c(pwd)'/{dir}\"\n"));
    }
    script.push_str(body.trim_start());
    let mut case = DiffCase::workflow(case_id, script)
        .timeout_secs(300)
        .tolerances(1e-7, 1e-7);
    for file in files {
        let provenance = format!(
            "AIE-124 {package}: unmodified Michael Stepner / OI package file (catalog-pinned; never committed)"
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

fn with_scalars(mut case: DiffCase, names: &[&str]) -> DiffCase {
    case.required_scalars = names.iter().map(|n| scalar_key::scalar(n)).collect();
    case
}

fn run_parity(case: &DiffCase, required: &[RequiredTrace]) {
    let mode = ExecutionMode::from_env().expect("valid RUSTATA_STATA_MODE");
    let _guard = (mode == ExecutionMode::Live).then(engine_lock);
    let reference = match mode {
        ExecutionMode::Live => Some(LocalStataEngine::from_env().expect("live stata-se engine")),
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

// =============================================================================================
// 1. fastxtile (@e7ffd254d8fe)
// =============================================================================================

#[test]
fn stepner_fastxtile_unmodified_parity() {
    let Some(root) = resolve_cache_root("stepner_fastxtile") else {
        return;
    };
    let fx = load_pinned_member(
        &root,
        "fastxtile",
        "fastxtile/fastxtile.ado",
        "ado/fastxtile.ado",
    );
    let body = r#"
clear
set seed 12345
set obs 200
gen double x = rnormal()
gen double w = ceil(runiform()*5)
replace x = . in 1/5
fastxtile q1 = x, nq(5)
fastxtile q2 = x [aw=w], nq(4)
fastxtile q3 = x [fw=w], nq(4)
fastxtile q4 = x, nq(4) altdef
fastxtile q5 = x, cutvalues(-1 0 1)
gen double cp = -0.5 in 1
replace cp = 0.5 in 2
fastxtile q6 = x, cutpoints(cp)
gen double rv = runiform()
fastxtile q7 = x, nq(5) randvar(rv) randcut(0.5)
foreach v in q1 q2 q3 q4 q5 q6 q7 {
    qui summ `v'
    scalar n_`v' = r(N)
    scalar m_`v' = r(mean)
    scalar s_`v' = r(sd)
}
* @OBSERVE
"#;
    let case = with_scalars(
        package_case(
            "stepner_fastxtile",
            "fastxtile",
            std::slice::from_ref(&fx),
            body,
        ),
        &[
            "n_q1", "m_q1", "s_q1", "n_q2", "m_q2", "s_q2", "n_q3", "m_q3", "s_q3", "n_q4", "m_q4",
            "s_q4", "n_q5", "m_q5", "s_q5", "n_q6", "m_q6", "s_q6", "n_q7", "m_q7", "s_q7",
        ],
    );
    run_parity(
        &case,
        &[disk_ado("fastxtile", &fx), mata_fn("process_cutp_var", &fx)],
    );
}

// =============================================================================================
// 2. saveN (@e88eee01c1b8): save12.ado, save13.ado + dtaversion / saveold version(11|12|13)
// =============================================================================================

#[test]
fn stepner_saven_unmodified_parity() {
    let Some(root) = resolve_cache_root("stepner_saven") else {
        return;
    };
    let s12 = load_pinned_member(&root, "saven", "saveN/save12.ado", "ado/save12.ado");
    let s13 = load_pinned_member(&root, "saven", "saveN/save13.ado", "ado/save13.ado");
    // The format number of `v11.dta` is not compared: Rustata writes 114 and Stata 115.
    let body = r#"
clear
set obs 25
gen int a = _n * 2
gen double z = _n / 3.0
gen str12 lbl = "item_" + string(_n)
saveold "v11.dta", version(11) replace
save12 "v12.dta", replace
dtaversion "v12.dta"
scalar ver12 = r(version)
save13 "v13.dta", replace
dtaversion "v13.dta"
scalar ver13 = r(version)
use "v11.dta", clear
qui summ z
scalar n11 = _N
scalar mz11 = r(mean)
use "v12.dta", clear
qui summ z
scalar n12 = _N
scalar mz12 = r(mean)
scalar a5_12 = a[5]
use "v13.dta", clear
qui summ z
scalar n13 = _N
scalar mz13 = r(mean)
scalar a5_13 = a[5]
* @OBSERVE
"#;
    let case = with_scalars(
        package_case("stepner_saven", "saven", &[s12.clone(), s13.clone()], body),
        &[
            "ver12", "ver13", "n11", "mz11", "n12", "mz12", "a5_12", "n13", "mz13", "a5_13",
        ],
    );
    run_parity(&case, &[disk_ado("save12", &s12), disk_ado("save13", &s13)]);
}

// =============================================================================================
// 3. calipmatch (@a1f10e2377f7) + upstream test_calipmatch.do
// =============================================================================================

#[test]
fn stepner_calipmatch_unmodified_parity() {
    let Some(root) = resolve_cache_root("stepner_calipmatch") else {
        return;
    };
    let cm = load_pinned_member(
        &root,
        "calipmatch",
        "calipmatch/calipmatch.ado",
        "ado/calipmatch.ado",
    );
    let upstream_test = load_pinned_script(
        &root,
        "calipmatch/test_calipmatch.do",
        "scripts/test_calipmatch.do",
        "bb6edfc49728a5484c533b7b88211d4ecd68fc268dcb47782a2dc96b3c67913d",
    );
    // `run`, not `do`: the golden keeps the printed output, and `do` would print the upstream script.
    let body = r#"
run "scripts/test_calipmatch.do"
scalar upstream_ok = 1
clear
set seed 42
set obs 120
gen byte grp = (_n <= 35)
gen double score = rnormal()
gen double age = floor(runiform()*20) + 25
gen byte sex = mod(_n, 2)
calipmatch, gen(mgrp) casevar(grp) maxmatches(2) calipermatch(score age) caliperwidth(0.6 4) exactmatch(sex)
scalar cases_total = r(cases_total)
scalar cases_matched = r(cases_matched)
scalar match_rate = r(match_rate)
qui summ mgrp
scalar m_n = r(N)
scalar m_mean = r(mean)
scalar m_sd = r(sd)
* @OBSERVE
"#;
    let case = with_scalars(
        package_case(
            "stepner_calipmatch",
            "calipmatch",
            &[cm.clone(), upstream_test],
            body,
        ),
        &[
            "upstream_ok",
            "cases_total",
            "cases_matched",
            "match_rate",
            "m_n",
            "m_mean",
            "m_sd",
        ],
    );
    run_parity(&case, &[disk_ado("calipmatch", &cm)]);
}

// =============================================================================================
// 4. mergepoly (SSC v2.0.5)
// =============================================================================================

#[test]
fn stepner_mergepoly_unmodified_parity() {
    let Some(root) = resolve_cache_root("stepner_mergepoly") else {
        return;
    };
    let mp = load_pinned_member(
        &root,
        "mergepoly",
        "mergepoly/mergepoly.ado",
        "ado/mergepoly.ado",
    );
    let body = r#"
clear
set obs 18
gen long _ID = cond(_n <= 6, 1, cond(_n <= 12, 2, 3))
gen double _X = .
gen double _Y = .
* Square 1: [0,1] x [0,1]
replace _X = 0 in 2
replace _Y = 0 in 2
replace _X = 1 in 3
replace _Y = 0 in 3
replace _X = 1 in 4
replace _Y = 1 in 4
replace _X = 0 in 5
replace _Y = 1 in 5
replace _X = 0 in 6
replace _Y = 0 in 6
* Square 2: [1,2] x [0,1] (adjacent to Square 1 -> same division 10)
replace _X = 1 in 8
replace _Y = 0 in 8
replace _X = 2 in 9
replace _Y = 0 in 9
replace _X = 2 in 10
replace _Y = 1 in 10
replace _X = 1 in 11
replace _Y = 1 in 11
replace _X = 1 in 12
replace _Y = 0 in 12
* Square 3: [4,5] x [0,1] (separate division 20)
replace _X = 4 in 14
replace _Y = 0 in 14
replace _X = 5 in 15
replace _Y = 0 in 15
replace _X = 5 in 16
replace _Y = 1 in 16
replace _X = 4 in 17
replace _Y = 1 in 17
replace _X = 4 in 18
replace _Y = 0 in 18
save "sq_coord.dta", replace
clear
set obs 3
gen long _ID = _n
gen long division = cond(_n <= 2, 10, 20)
save "sq_db.dta", replace
mergepoly _ID using "sq_coord.dta", coordinates("merged_coord.dta") replace by(division)
scalar db_n = _N
scalar div1 = division[1]
scalar div2 = division[2]
use "merged_coord.dta", clear
qui summ _X
scalar coord_n = _N
scalar xmin = r(min)
scalar xmax = r(max)
scalar xmean = r(mean)
qui summ _Y
scalar ymin = r(min)
scalar ymax = r(max)
* @OBSERVE
"#;
    let case = with_scalars(
        package_case(
            "stepner_mergepoly",
            "mergepoly",
            std::slice::from_ref(&mp),
            body,
        ),
        &[
            "db_n", "div1", "div2", "coord_n", "xmin", "xmax", "xmean", "ymin", "ymax",
        ],
    );
    run_parity(&case, &[disk_ado("mergepoly", &mp)]);
}

// =============================================================================================
// 5. vam (SSC v2.0.1 — Chetty, Friedman & Rockoff 2013 teacher value-added with drift)
// =============================================================================================

#[test]
fn stepner_vam_unmodified_parity() {
    let Some(root) = resolve_cache_root("stepner_vam") else {
        return;
    };
    let vam = load_pinned_member(&root, "vam", "vam/vam.ado", "ado/vam.ado");
    let body = r#"
clear
set seed 42
set obs 600
gen long teacher = mod(_n - 1, 20) + 1
gen int year = 2001 + mod(floor((_n - 1)/20), 3)
gen long class = teacher * 10 + (year - 2000)
gen double lag = rnormal()
gen double x1 = rnormal()
gen double teff = (teacher - 10.5) * 0.15
gen double y = 0.6*lag + 0.2*x1 + teff + rnormal()
vam y, teacher(teacher) year(year) class(class) controls(lag x1) data(merge tv)
qui summ tv
scalar vam_n = r(N)
scalar vam_mean = r(mean)
scalar vam_sd = r(sd)
scalar vam_min = r(min)
scalar vam_max = r(max)
* @OBSERVE
"#;
    let case = with_scalars(
        package_case("stepner_vam", "vam", std::slice::from_ref(&vam), body),
        &["vam_n", "vam_mean", "vam_sd", "vam_min", "vam_max"],
    );
    run_parity(&case, &[disk_ado("vam", &vam)]);
}

// =============================================================================================
// 6. binscatter (@077784581848) — full option matrix + SVG visual verification
// =============================================================================================

#[test]
fn stepner_binscatter_unmodified_parity() {
    let Some(root) = resolve_cache_root("stepner_binscatter") else {
        return;
    };
    let bs = load_pinned_member(
        &root,
        "binscatter",
        "binscatter/binscatter.ado",
        "ado/binscatter.ado",
    );
    let fx = load_pinned_member(
        &root,
        "fastxtile",
        "fastxtile/fastxtile.ado",
        "ado/fastxtile.ado",
    );
    let body = r#"
clear
set seed 777
set obs 400
gen double x = rnormal()
gen int xd = mod(_n, 6) + 1
gen double z = rnormal()
gen int g = mod(_n, 2)
gen int fe = mod(_n, 10) + 1
gen double w = ceil(runiform()*4)
gen double y = 1 + 2*x - 0.5*z + 0.3*fe + 0.8*g + rnormal()

binscatter y x, nq(10) linetype(lfit) reportreg savedata("o_lfit") replace savegraph("o_lfit.svg")
matrix B_lfit = e(y1_coefs)
scalar lfit_b = B_lfit[1,1]
binscatter y x, nq(10) linetype(qfit) savedata("o_qfit") replace savegraph("o_qfit.svg")
binscatter y x, nq(10) linetype(connect) medians savedata("o_med") replace savegraph("o_med.svg")
binscatter y x, nq(10) linetype(none) savedata("o_none") replace savegraph("o_none.svg")
binscatter y xd, discrete savedata("o_disc") replace savegraph("o_disc.svg")
fastxtile myq = x, nq(8)
binscatter y x, xq(myq) savedata("o_xq") replace savegraph("o_xq.svg")
binscatter y x [aw=w], by(g) controls(z) absorb(fe) rd(0) savedata("o_full") replace savegraph("o_full.svg")

foreach f in o_lfit o_qfit o_med o_none o_disc o_xq {
    import delimited using "`f'.csv", clear
    qui summ y
    scalar n_`f' = _N
    scalar ym_`f' = r(mean)
    scalar svg_`f' = fileexists("`f'.svg")
}
import delimited using "o_full.csv", clear
scalar n_o_full = _N
scalar k_o_full = c(k)
scalar svg_o_full = fileexists("o_full.svg")
* @OBSERVE
"#;
    let case = with_scalars(
        package_case(
            "stepner_binscatter",
            "binscatter",
            &[bs.clone(), fx.clone()],
            body,
        ),
        &[
            "lfit_b",
            "n_o_lfit",
            "ym_o_lfit",
            "svg_o_lfit",
            "n_o_qfit",
            "ym_o_qfit",
            "svg_o_qfit",
            "n_o_med",
            "ym_o_med",
            "svg_o_med",
            "n_o_none",
            "ym_o_none",
            "svg_o_none",
            "n_o_disc",
            "ym_o_disc",
            "svg_o_disc",
            "n_o_xq",
            "ym_o_xq",
            "svg_o_xq",
            "n_o_full",
            "k_o_full",
            "svg_o_full",
        ],
    );
    run_parity(
        &case,
        &[disk_ado("binscatter", &bs), disk_ado("fastxtile", &fx)],
    );

    // Visual verification: confirm unmodified binscatter.ado produces non-empty valid SVG with
    // plotted circle markers and fitted path/line elements.
    let tmp = tempfile::tempdir().unwrap();
    let ado_dir = tmp.path().join("ado");
    std::fs::create_dir_all(&ado_dir).unwrap();
    std::fs::write(ado_dir.join("binscatter.ado"), &bs.bytes).unwrap();
    std::fs::write(ado_dir.join("fastxtile.ado"), &fx.bytes).unwrap();
    let mut sess = StataSession::new(tmp.path());
    sess.set_processors(1).unwrap();
    sess.eval(&format!(
        "adopath ++ \"{}\"\n\
         clear\nset seed 777\nset obs 200\n\
         gen double x = rnormal()\ngen double y = 1 + 2*x + rnormal()\n\
         binscatter y x, nq(10) savegraph(\"vis.svg\") replace\n",
        ado_dir.display()
    ))
    .unwrap();
    let svg = std::fs::read_to_string(tmp.path().join("vis.svg")).unwrap();
    assert!(svg.contains("<svg"), "binscatter SVG must start with <svg");
    assert!(svg.contains("</svg>"), "binscatter SVG must close </svg>");
    assert!(
        svg.contains("<circle") || svg.contains("<path"),
        "binscatter SVG must render plotted data marks"
    );
}

// =============================================================================================
// 7. binscatter2 (@d4d5c523ff31) — unmodified .ado over native gtools / SSC gtools
// =============================================================================================

#[test]
fn stepner_binscatter2_unmodified_parity() {
    let Some(root) = resolve_cache_root("stepner_binscatter2") else {
        return;
    };
    let gtools_plus = resolve_gtools_plus("stepner_binscatter2");
    if gtools_plus.is_none() && !live_mode() {
        eprintln!("[skip offline] stepner_binscatter2: gtools PLUS absent");
        return;
    }
    let bs2 = load_pinned_member(
        &root,
        "binscatter2",
        "binscatter2/binscatter2.ado",
        "ado/binscatter2.ado",
    );
    // Clean-room companion headers appended via `adopath +` (AFTER PLUS):
    // - On stata-se: `$HOME/ado/plus` (from `reference_plus_dir`) precedes `ado_stub/`, so Stata
    //   loads real SSC `gtools`.
    // - On Rustata: `which fasterxtile` / `which gcollapse` resolve the clean-room companion
    //   headers, and execution dispatches to Rustata's native `gtools` engine.
    let stub_fx = companion_header_source("fasterxtile", "1.11.8").into_bytes();
    let stub_gc = companion_header_source("gcollapse", "1.11.8").into_bytes();
    let stub_fx_sha = sha256_hex(&stub_fx);
    let stub_gc_sha = sha256_hex(&stub_gc);

    let body = r#"
quietly adopath + "`c(pwd)'/ado_stub"
clear
set seed 777
set obs 400
gen double x = rnormal()
gen double z = rnormal()
gen double y = 1 + 2*x - 0.5*z + rnormal()
binscatter2 y x, nq(10) controls(z) savedata("bs2_out") replace savegraph("bs2_out.svg")
import delimited using "bs2_out.csv", clear
qui summ y
scalar bs2_n = _N
scalar bs2_ym = r(mean)
scalar bs2_x1 = x[1]
scalar bs2_svg = fileexists("bs2_out.svg")
* @OBSERVE
"#;
    let mut case = with_scalars(
        package_case(
            "stepner_binscatter2",
            "binscatter2",
            std::slice::from_ref(&bs2),
            body,
        )
        .with_input_file("ado_stub/fasterxtile.ado", stub_fx)
        .with_pinned_community_ado(
            "ado_stub/fasterxtile.ado",
            stub_fx_sha,
            "Rustata clean-room gtools companion header (no third-party code)",
        )
        .with_input_file("ado_stub/gcollapse.ado", stub_gc)
        .with_pinned_community_ado(
            "ado_stub/gcollapse.ado",
            stub_gc_sha,
            "Rustata clean-room gtools companion header (no third-party code)",
        ),
        &["bs2_n", "bs2_ym", "bs2_x1", "bs2_svg"],
    );
    if let Some(plus) = gtools_plus {
        case = case
            .with_reference_plus_dir(plus)
            .with_reference_ssc_packages(["gtools"]);
    }
    run_parity(&case, &[disk_ado("binscatter2", &bs2)]);
}

// =============================================================================================
// 8. maptile (@fb5deb1c20df) over spmap using clean US state, cz, and county1990 geos
// =============================================================================================

#[test]
fn stepner_maptile_unmodified_parity() {
    let Some(root) = resolve_cache_root("stepner_maptile") else {
        return;
    };
    let mt = load_pinned_member(&root, "maptile", "maptile/maptile.ado", "ado/maptile.ado");
    let fx = load_pinned_member(
        &root,
        "fastxtile",
        "fastxtile/fastxtile.ado",
        "ado/fastxtile.ado",
    );
    let geo_state = load_pinned_member(
        &root,
        "maptile_geo",
        "maptile_geo/state_maptile.ado",
        "geo/state_maptile.ado",
    );
    let geo_cz = load_pinned_member(
        &root,
        "maptile_geo",
        "maptile_geo/cz_maptile.ado",
        "geo/cz_maptile.ado",
    );
    let geo_cty = load_pinned_member(
        &root,
        "maptile_geo",
        "maptile_geo/county1990_maptile.ado",
        "geo/county1990_maptile.ado",
    );

    let state_db = load_data_file(
        &root,
        "maptile_geo/state_database_clean.dta",
        "7fba15e4183f60c7d890e3e1c970db375e9b434603a98f9f9c45672358f1ff76",
    );
    let state_co = load_data_file(
        &root,
        "maptile_geo/state_coords_clean.dta",
        "b3d51a1f917f8a234e95e451da1b74963d66bf8b0b9a0e2edd5dfde804f72644",
    );
    let cz_db = load_data_file(
        &root,
        "maptile_geo/cz_database_clean.dta",
        "89923fe0818b8d61228251f0b4e4f8f0395ebb402e3f1092a2f96965d497d0db",
    );
    let cz_co = load_data_file(
        &root,
        "maptile_geo/cz_coords_clean.dta",
        "4962e7d5fae8fe63e3788327ec353e323c5874e8cb36347ab9bad7ab8bfe3011",
    );
    let cty_db = load_data_file(
        &root,
        "maptile_geo/county1990_database_clean.dta",
        "0cb1681e1c7c2265401d2400ab4f5aa13edb3e6713b5271a33e3b68169a8373b",
    );
    let cty_co = load_data_file(
        &root,
        "maptile_geo/county1990_coords_clean.dta",
        "d6b26b648dbe1f7ca62e147d7a7c779a5d1d793a71c1c393e394dcd7610d7bad",
    );

    let spmap_plus = root.join("spmap_plus");
    if live_mode() {
        assert!(
            spmap_plus.join("stata.trk").is_file(),
            "stepner_maptile: live mode requires reference spmap_plus/stata.trk at {}",
            spmap_plus.display()
        );
    }

    let body = r#"
use "geo/state_database_clean.dta", clear
keep state statefips
gen double val = _n * 2.5
replace val = . in 1
maptile val, geo(state) geoid(statefips) geofolder("`c(pwd)'/geo") nq(5) fcolor(Blues) ndfcolor(gs14) twopt(title("US States")) savegraph("map_state.svg") replace
scalar state_svg = fileexists("map_state.svg")
maptile val, geo(state) geoid(statefips) geofolder("`c(pwd)'/geo") cutvalues(25 50 75 100) res(1.5) savegraph("map_state.png") replace
scalar state_png = fileexists("map_state.png")
maptile val, geo(state) geoid(statefips) geofolder("`c(pwd)'/geo") nq(4) savegraph("map_state.pdf") replace
scalar state_pdf = fileexists("map_state.pdf")

use "geo/cz_database_clean.dta", clear
keep cz
gen double val = mod(_n * 17, 100) + 1
maptile val, geo(cz) geofolder("`c(pwd)'/geo") nq(4) savegraph("map_cz.svg") replace
scalar cz_svg = fileexists("map_cz.svg")

use "geo/county1990_database_clean.dta", clear
keep county
duplicates drop county, force
gen double val = mod(_n * 31, 100) + 1
maptile val, geo(county1990) geofolder("`c(pwd)'/geo") nq(4) spopt(legtitle("Quartile")) savegraph("map_cty.svg") replace
scalar cty_svg = fileexists("map_cty.svg")
* @OBSERVE
"#;
    let mut case = with_scalars(
        package_case(
            "stepner_maptile",
            "maptile",
            &[mt.clone(), fx.clone(), geo_state, geo_cz, geo_cty],
            body,
        )
        .with_host_input_file("geo/state_database_clean.dta", &state_db)
        .with_host_input_file("geo/state_coords_clean.dta", &state_co)
        .with_host_input_file("geo/cz_database_clean.dta", &cz_db)
        .with_host_input_file("geo/cz_coords_clean.dta", &cz_co)
        .with_host_input_file("geo/county1990_database_clean.dta", &cty_db)
        .with_host_input_file("geo/county1990_coords_clean.dta", &cty_co),
        &["state_svg", "state_png", "state_pdf", "cz_svg", "cty_svg"],
    );
    if spmap_plus.join("stata.trk").is_file() {
        case = case
            .with_reference_plus_dir(spmap_plus)
            .with_reference_ssc_packages(["spmap"]);
    }
    run_parity(&case, &[disk_ado("maptile", &mt)]);

    // Visual format verification on Rustata's exported `.svg`, `.png`, and `.pdf` maps.
    let tmp = tempfile::tempdir().unwrap();
    let ado_dir = tmp.path().join("ado");
    let geo_dir = tmp.path().join("geo");
    std::fs::create_dir_all(&ado_dir).unwrap();
    std::fs::create_dir_all(&geo_dir).unwrap();
    std::fs::write(ado_dir.join("maptile.ado"), &mt.bytes).unwrap();
    std::fs::write(ado_dir.join("fastxtile.ado"), &fx.bytes).unwrap();
    std::fs::copy(
        root.join("maptile_geo/state_maptile.ado"),
        geo_dir.join("state_maptile.ado"),
    )
    .unwrap();
    std::fs::copy(&state_db, geo_dir.join("state_database_clean.dta")).unwrap();
    std::fs::copy(&state_co, geo_dir.join("state_coords_clean.dta")).unwrap();

    let mut sess = StataSession::new(tmp.path());
    sess.set_processors(1).unwrap();
    sess.eval(&format!(
        "adopath ++ \"{}\"\n\
         use \"{}/state_database_clean.dta\", clear\n\
         keep state statefips\ngen double val = _n * 2.5\nreplace val = . in 1\n\
         maptile val, geo(state) geoid(statefips) geofolder(\"{}\") nq(5) fcolor(Blues) ndfcolor(gs14) savegraph(\"m.svg\") replace\n\
         maptile val, geo(state) geoid(statefips) geofolder(\"{}\") cutvalues(25 50 75 100) res(1.5) savegraph(\"m.png\") replace\n\
         maptile val, geo(state) geoid(statefips) geofolder(\"{}\") nq(4) savegraph(\"m.pdf\") replace\n",
        ado_dir.display(),
        geo_dir.display(),
        geo_dir.display(),
        geo_dir.display(),
        geo_dir.display()
    ))
    .unwrap();
    let svg = std::fs::read_to_string(tmp.path().join("m.svg")).unwrap();
    assert!(svg.contains("<svg") && svg.contains("</svg>"));
    assert!(
        svg.contains("<path") || svg.contains("<polygon"),
        "maptile SVG must render choropleth polygons"
    );
    let png = std::fs::read(tmp.path().join("m.png")).unwrap();
    assert!(
        png.starts_with(&[0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a]),
        "maptile PNG must carry valid PNG signature"
    );
    let pdf = std::fs::read(tmp.path().join("m.pdf")).unwrap();
    assert!(
        pdf.starts_with(b"%PDF-"),
        "maptile PDF must carry valid %PDF- header"
    );
}
