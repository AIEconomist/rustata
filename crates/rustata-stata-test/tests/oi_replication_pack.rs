//! Opportunity Insights Public Replication Pack parity suite
//! (Tier 1: Differential-Privacy, Surrogates-Replication-Code, BartikWithOpportunityIndex;
//!  Tier 2: healthinequality-code, welfare_analysis, race-and-economic-opportunity)
//! plus synthetic offline differential goldens for every OI-discovered Stata/Mata/graphics edge case.
//!
//! **Clean-room & data hygiene:** All third-party OI repos and public aggregate datasets stay
//! strictly outside git under `RUSTATA_OI_PACK` (default `~/.cache/rustata-oi-pack`) and
//! `RUSTATA_STEPNER_SUITE` (default `~/.cache/rustata-stepner-suite`). Zero third-party source
//! code, data payloads, or raw Stata logs are committed to git.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Mutex, MutexGuard};
use std::time::Instant;

use calamine::{Data, Reader, open_workbook_auto};
use rustata_stata_test::{
    DiffCase, DifferentialEngine, ENV_STATA_MODE, ExecutionMode, GoldenStore, LocalStataEngine,
    RustataEngine, live_engine_lock, run_differential_run, scalar_key, sha256_hex,
    should_update_golden,
};
use serde::{Deserialize, Serialize};

const ENV_OI_PACK: &str = "RUSTATA_OI_PACK";
const ENV_STEPNER_SUITE: &str = "RUSTATA_STEPNER_SUITE";
const ENV_REF_CACHE: &str = "RUSTATA_STATA_REF_CACHE";
const ENV_REFRESH_CACHE: &str = "RUSTATA_REFRESH_STATA_CACHE";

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

fn home_dir() -> PathBuf {
    env_override("HOME").unwrap_or_else(|| PathBuf::from("."))
}

fn workspace_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("crates/")
        .parent()
        .expect("workspace root")
        .to_path_buf()
}

fn with_scalars(mut case: DiffCase, names: &[&str]) -> DiffCase {
    case.required_scalars = names.iter().map(|n| scalar_key::scalar(n)).collect();
    case
}

fn run_synthetic_golden(case: DiffCase) {
    let mode = ExecutionMode::from_env().expect("valid RUSTATA_STATA_MODE");
    let _guard = (mode == ExecutionMode::Live).then(engine_lock);
    let reference = match mode {
        ExecutionMode::Live => Some(LocalStataEngine::from_env().expect("live stata-se engine")),
        ExecutionMode::GoldenOnly => None,
    };
    let update = should_update_golden();
    run_differential_run(
        &case,
        &RustataEngine::new(),
        reference.as_ref().map(|r| r as &dyn DifferentialEngine),
        &GoldenStore::workspace_default(),
        mode,
        update,
    )
    .unwrap_or_else(|e| panic!("{}: differential run failed: {e}", case.case_id));
}

// =============================================================================================
// Synthetic offline differential goldens (always executed in `cargo test --workspace`)
// =============================================================================================

#[test]
fn oi_weights_vce_paren_ws() {
    let script = r#"
clear all
set obs 24
gen double x = _n
gen double y = 1.5 + 2.25 * x + mod(_n, 5)
gen byte d = mod(_n, 2)
gen int w = 1 + mod(_n, 3)
gen int g = mod(_n, 4)

qui regress y x [w=w]
scalar s_reg_w_b = _b[x]
scalar s_reg_w_se = _se[x]
qui regress y x [aw=w]
scalar s_reg_aw_diff = abs(_b[x] - s_reg_w_b)

qui regress y x, vce()
scalar s_reg_empty_vce_b = _b[x]
qui areg y x, absorb(g) vce()
scalar s_areg_empty_vce_b = _b[x]
qui logit d x [w=w], vce()
scalar s_logit_w_b = _b[x]

qui tabulate d [w=w]
scalar s_tab_w_N = r(N)

scalar s_level_95 = real("$S_level")
set level 90
scalar s_level_90 = real("$S_level")
set level 95

gen double noise_infused_theta_g_1 = x * 2
gen double diff_1 = (noise_infused_theta_g _1 - x)^2
scalar s_paren_diff5 = diff_1[5]
gen double num_join = 1 + (2 3)
scalar s_paren_num = num_join[1]
* @OBSERVE
"#;

    let case = with_scalars(
        DiffCase::workflow("oi_weights_vce_paren_ws", script).tolerances(1e-7, 1e-7),
        &[
            "s_reg_w_b",
            "s_reg_w_se",
            "s_reg_aw_diff",
            "s_reg_empty_vce_b",
            "s_areg_empty_vce_b",
            "s_logit_w_b",
            "s_tab_w_N",
            "s_level_95",
            "s_level_90",
            "s_paren_diff5",
            "s_paren_num",
        ],
    );
    run_synthetic_golden(case);
}

#[test]
fn oi_misstable_reshape_replace_describe() {
    let script = r#"
clear all
set obs 6
gen int id = ceil(_n / 2)
gen int t = mod(_n, 2) + 1
gen double g_ = _n * 10

misstable sum
scalar s_miss_none_is_dot = missing(r(max))

replace g_ = . in 2
replace g_ = .a in 4
misstable sum g_, showzeros gen(m_)
scalar s_n_eq_dot = r(N_eq_dot)
scalar s_n_gt_dot = r(N_gt_dot)
scalar s_n_lt_dot = r(N_lt_dot)
scalar s_k_uniq = r(K_uniq)
scalar s_min = r(min)
scalar s_max = r(max)
scalar s_gen_sum = m_g_[1] + m_g_[2] + m_g_[4]

replace g = 77 if _n == 1
scalar s_rep_g1 = g_[1]

drop m_g_
describe, varlist short
local vl "`r(varlist)'"
scalar s_desc_k = wordcount("`vl'")

reshape wide g, i(id) j(t)
scalar s_wide_N = _N
scalar s_wide_g2_1 = g_2[1]
scalar s_wide_g1_3 = g_1[3]
* @OBSERVE
"#;

    let case = with_scalars(
        DiffCase::workflow("oi_misstable_reshape_replace_describe", script).tolerances(1e-7, 1e-7),
        &[
            "s_miss_none_is_dot",
            "s_n_eq_dot",
            "s_n_gt_dot",
            "s_n_lt_dot",
            "s_k_uniq",
            "s_min",
            "s_max",
            "s_gen_sum",
            "s_rep_g1",
            "s_desc_k",
            "s_wide_N",
            "s_wide_g2_1",
            "s_wide_g1_3",
        ],
    );
    run_synthetic_golden(case);
}

#[test]
fn oi_glm_from_statsby_total_drawnorm() {
    let script = r#"
clear all
program define oi_gomp_fit, rclass
    syntax, age(varname) mort(varname) n(varname)
    glm `mort' `age' [fw=`n'], link(log) family(binomial) from(_cons=-10 `age'=0.1) vce()
    matrix V = e(V)
    matrix A = cholesky(V)
    return scalar gomp_int = _b[_cons]
    return scalar gomp_slope = _b[`mort':`age']
    return scalar a11 = A[1,1]
end

set obs 74
gen int grp = cond(_n <= 37, 1, 2)
gen int age = 40 + mod(_n - 1, 37)
gen long n = 2000 + 100 * grp
gen double mort = round(n * exp(-9.5 - 0.1 * grp + 0.09 * age)) / n
expand 2
bys grp age: replace n = cond(_n == 1, round(mort * n), round(n - mort * n))
by grp age: replace mort = (_n == 1)

statsby gomp_int = r(gomp_int) gomp_slope = r(gomp_slope) a11 = r(a11), by(grp) clear: oi_gomp_fit, age(age) mort(mort) n(n)
scalar s_sb_N = _N
scalar s_sb_int1 = gomp_int[1]
scalar s_sb_slp1 = gomp_slope[1]
scalar s_sb_a11_1 = a11[1]
scalar s_sb_int2 = gomp_int[2]
scalar s_sb_slp2 = gomp_slope[2]

clear
set obs 10
gen double x = _n
gen double y = _n * _n
gen int g = mod(_n, 2)
gen int w = 1 + mod(_n, 3)

qui total x y
matrix b_tot = e(b)
matrix V_tot = e(V)
scalar s_tot_x = b_tot[1,1]
scalar s_tot_y = b_tot[1,2]
scalar s_tot_vx = V_tot[1,1]
scalar s_tot_vxy = V_tot[1,2]

qui total x [fw=w]
matrix b_fw = e(b)
matrix V_fw = e(V)
scalar s_tot_fw_b = b_fw[1,1]
scalar s_tot_fw_v = V_fw[1,1]

qui total x [pw=w]
matrix b_pw = e(b)
matrix V_pw = e(V)
scalar s_tot_pw_b = b_pw[1,1]
scalar s_tot_pw_v = V_pw[1,1]

qui total x, over(g)
matrix b_ov = e(b)
matrix V_ov = e(V)
scalar s_tot_ov0 = b_ov[1,1]
scalar s_tot_ov1 = b_ov[1,2]
scalar s_tot_ov_v0 = V_ov[1,1]

matrix mu = (3 \ -2)
matrix sd = (0.5 \ 1.5)
matrix R = (1, 0.4 \ 0.4, 1)
drawnorm u1 u2, n(500) clear double means(mu) sds(sd) corr(R) seed(2026)
scalar s_dn_N = _N
qui summarize u1
scalar s_dn_m1_ok = abs(r(mean) - 3) < 0.25
qui summarize u2
scalar s_dn_m2_ok = abs(r(mean) + 2) < 0.5
* @OBSERVE
"#;

    let case = with_scalars(
        DiffCase::workflow("oi_glm_from_statsby_total_drawnorm", script).tolerances(1e-5, 1e-5),
        &[
            "s_sb_N",
            "s_sb_int1",
            "s_sb_slp1",
            "s_sb_a11_1",
            "s_sb_int2",
            "s_sb_slp2",
            "s_tot_x",
            "s_tot_y",
            "s_tot_vx",
            "s_tot_vxy",
            "s_tot_fw_b",
            "s_tot_fw_v",
            "s_tot_pw_b",
            "s_tot_pw_v",
            "s_tot_ov0",
            "s_tot_ov1",
            "s_tot_ov_v0",
            "s_dn_N",
            "s_dn_m1_ok",
            "s_dn_m2_ok",
        ],
    );
    run_synthetic_golden(case);
}

// =============================================================================================
// Fixed-denominator 6-pack Opportunity Insights 1-pass parity suite (live cache-backed)
// =============================================================================================

#[derive(Debug, Clone, Serialize, Deserialize)]
struct FigureCheck {
    path: String,
    format: String,
    rustata_bytes: usize,
    stata_bytes: usize,
    valid: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct PackCapture {
    rc: i32,
    elapsed_ms: u64,
    metrics: BTreeMap<String, f64>,
    text_outputs: BTreeMap<String, String>,
    csv_tables: BTreeMap<String, Vec<Vec<String>>>,
    xlsx_tables: BTreeMap<String, Vec<Vec<String>>>,
    figures: BTreeMap<String, (String, usize, bool)>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct PackResult {
    id: String,
    tier: u8,
    repo: String,
    commit_pin: String,
    pass: bool,
    rustata_ms: u64,
    stata_ms: u64,
    stata_from_cache: bool,
    speedup_vs_stata: f64,
    max_abs_diff: f64,
    max_rel_diff: f64,
    numeric_checks: usize,
    table_cells_checked: usize,
    figures: Vec<FigureCheck>,
    notes: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct OiPackReport {
    schema_version: u32,
    threads: usize,
    rustata_cli: String,
    tier1_pass: usize,
    tier1_total: usize,
    tier2_pass: usize,
    tier2_total: usize,
    overall_pass: bool,
    packs: Vec<PackResult>,
}

fn resolve_oi_pack_root() -> Option<PathBuf> {
    let live = live_mode();
    if let Some(dir) = env_override(ENV_OI_PACK) {
        assert!(
            dir.is_dir(),
            "oi_replication_pack: {ENV_OI_PACK}={} is not a directory (fail closed)",
            dir.display()
        );
        return Some(dir);
    }
    let default = home_dir().join(".cache/rustata-oi-pack");
    if default.is_dir() {
        return Some(default);
    }
    if live {
        panic!(
            "oi_replication_pack: {ENV_STATA_MODE}=live requires OI pack cache at {} (set {ENV_OI_PACK})",
            default.display()
        );
    }
    eprintln!(
        "[skip offline] oi_replication_pack: cache absent at {}",
        default.display()
    );
    None
}

fn resolve_stepner_root() -> PathBuf {
    if let Some(dir) = env_override(ENV_STEPNER_SUITE) {
        assert!(
            dir.is_dir(),
            "{ENV_STEPNER_SUITE}={} is not a directory",
            dir.display()
        );
        return dir;
    }
    let default = home_dir().join(".cache/rustata-stepner-suite");
    assert!(
        default.is_dir(),
        "Stepner suite cache missing at {} (set {ENV_STEPNER_SUITE})",
        default.display()
    );
    default
}

fn ref_cache_dir() -> PathBuf {
    env_override(ENV_REF_CACHE)
        .unwrap_or_else(|| home_dir().join(".cache/rustata-stata-ref-cache"))
        .join("oi-pack-v1")
}

fn refresh_cache_requested() -> bool {
    std::env::var(ENV_REFRESH_CACHE)
        .map(|v| v == "1" || v.eq_ignore_ascii_case("true"))
        .unwrap_or(false)
}

fn release_cli_path() -> PathBuf {
    let p = workspace_root().join("target/release/rustata-cli");
    assert!(
        p.is_file(),
        "release rustata-cli binary missing at {} — run `cargo build --release --locked -p rustata-cli`",
        p.display()
    );
    p
}

fn verify_git_pin(repo_dir: &Path, expected_prefix: &str) -> String {
    let out = Command::new("git")
        .args(["rev-parse", "HEAD"])
        .current_dir(repo_dir)
        .output()
        .unwrap_or_else(|e| panic!("git rev-parse HEAD in {} failed: {e}", repo_dir.display()));
    assert!(
        out.status.success(),
        "git rev-parse HEAD failed in {}",
        repo_dir.display()
    );
    let head = String::from_utf8_lossy(&out.stdout).trim().to_string();
    assert!(
        head.starts_with(expected_prefix),
        "OI repo {} HEAD {head} does not match pinned prefix {expected_prefix} (fail closed)",
        repo_dir.display()
    );
    head
}

fn copy_dir_recursive(src: &Path, dst: &Path) {
    std::fs::create_dir_all(dst).expect("mkdir dst");
    for entry in std::fs::read_dir(src).expect("read_dir src") {
        let entry = entry.expect("dir entry");
        let name = entry.file_name();
        if name == ".git" {
            continue;
        }
        let sp = entry.path();
        let dp = dst.join(&name);
        if sp.is_dir() {
            copy_dir_recursive(&sp, &dp);
        } else {
            std::fs::copy(&sp, &dp).expect("copy file");
        }
    }
}

fn validate_figure(path: &Path) -> (String, usize, bool) {
    let ext = path
        .extension()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    let Ok(bytes) = std::fs::read(path) else {
        return (ext, 0, false);
    };
    let valid = match ext.as_str() {
        "svg" => {
            let txt = String::from_utf8_lossy(&bytes);
            bytes.len() > 256 && txt.contains("<svg") && txt.contains("</svg>")
        }
        "pdf" => bytes.len() > 512 && bytes.starts_with(b"%PDF-"),
        "png" => bytes.len() > 256 && bytes.starts_with(&[0x89, b'P', b'N', b'G']),
        _ => !bytes.is_empty(),
    };
    (ext, bytes.len(), valid)
}

fn parse_csv_rows(path: &Path) -> Vec<Vec<String>> {
    let Ok(raw) = std::fs::read(path) else {
        return Vec::new();
    };
    let text = String::from_utf8_lossy(&raw);
    let mut rows = Vec::new();
    for line in text.lines() {
        if line.trim().is_empty() {
            continue;
        }
        let mut fields = Vec::new();
        let mut cur = String::new();
        let mut in_q = false;
        let mut chars = line.chars().peekable();
        while let Some(c) = chars.next() {
            if c == '"' {
                if in_q && chars.peek() == Some(&'"') {
                    chars.next();
                    cur.push('"');
                } else {
                    in_q = !in_q;
                }
            } else if c == ',' && !in_q {
                fields.push(cur.trim().to_string());
                cur.clear();
            } else {
                cur.push(c);
            }
        }
        fields.push(cur.trim().to_string());
        rows.push(fields);
    }
    rows
}

fn parse_xlsx_rows(path: &Path) -> Vec<Vec<String>> {
    let Ok(mut wb) = open_workbook_auto(path) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    let sheets = wb.sheet_names();
    for name in sheets {
        if let Ok(range) = wb.worksheet_range(&name) {
            out.push(vec![format!("__SHEET__:{name}")]);
            for row in range.rows() {
                let cells: Vec<String> = row
                    .iter()
                    .map(|c| match c {
                        Data::Empty => String::new(),
                        Data::String(s) => s.trim().to_string(),
                        Data::Float(f) => format!("{f:.12}"),
                        Data::Int(i) => i.to_string(),
                        Data::Bool(b) => b.to_string(),
                        other => other.to_string(),
                    })
                    .collect();
                out.push(cells);
            }
        }
    }
    out
}

fn parse_metrics_from_output(text: &str) -> BTreeMap<String, f64> {
    let mut map = BTreeMap::new();
    for line in text.lines() {
        let t = line.trim();
        if let Some(rest) = t.strip_prefix("__OI_METRIC__ ")
            && let Some((k, v)) = rest.split_once('=')
        {
            let v = v.trim();
            if v == "." {
                map.insert(k.trim().to_string(), f64::NAN);
            } else if let Ok(num) = v.parse::<f64>() {
                map.insert(k.trim().to_string(), num);
            }
        }
    }
    map
}

fn run_engine_do(is_stata: bool, cli: &Path, workdir: &Path, do_file: &str) -> (i32, u64, String) {
    let t0 = Instant::now();
    if is_stata {
        let out = Command::new("stata-se")
            .args(["-q", "-b", "do", do_file])
            .current_dir(workdir)
            .output()
            .expect("spawn stata-se");
        let ms = t0.elapsed().as_millis() as u64;
        let log_path = workdir.join(Path::new(do_file).with_extension("log"));
        let log = std::fs::read_to_string(&log_path).unwrap_or_default();
        let rc = if !out.status.success()
            || log.lines().any(|l| {
                let t = l.trim();
                t.starts_with("r(") && t.ends_with(");")
            }) {
            1
        } else {
            0
        };
        (rc, ms, log)
    } else {
        let out = Command::new(cli)
            .args(["run", "--offline", "--threads", "1", do_file])
            .env("RUSTATA_THREADS", "1")
            .current_dir(workdir)
            .output()
            .expect("spawn rustata-cli");
        let ms = t0.elapsed().as_millis() as u64;
        let mut combined = String::from_utf8_lossy(&out.stdout).into_owned();
        if !out.stderr.is_empty() {
            combined.push('\n');
            combined.push_str(&String::from_utf8_lossy(&out.stderr));
        }
        let rc = out.status.code().unwrap_or(1);
        (rc, ms, combined)
    }
}

#[allow(clippy::too_many_arguments)]
fn compare_table_cells(
    table_name: &str,
    rustata_rows: &[Vec<String>],
    stata_rows: &[Vec<String>],
    abs_tol: f64,
    rel_tol: f64,
    max_abs: &mut f64,
    max_rel: &mut f64,
    checked: &mut usize,
    notes: &mut Vec<String>,
) -> bool {
    if rustata_rows.len() != stata_rows.len() {
        notes.push(format!(
            "{table_name}: row count mismatch (rustata={} vs stata={})",
            rustata_rows.len(),
            stata_rows.len()
        ));
        return false;
    }
    let mut ok = true;
    for (r_idx, (rr, sr)) in rustata_rows.iter().zip(stata_rows).enumerate() {
        if rr.len() != sr.len() {
            notes.push(format!(
                "{table_name} row {r_idx}: col count mismatch (rustata={} vs stata={})",
                rr.len(),
                sr.len()
            ));
            ok = false;
            continue;
        }
        for (c_idx, (rc, sc)) in rr.iter().zip(sr).enumerate() {
            *checked += 1;
            if rc == sc {
                continue;
            }
            // Numeric cell comparison (strip surrounding parens for SE formatting like "(0.004)").
            let r_clean = rc.trim_matches(|ch| ch == '(' || ch == ')');
            let s_clean = sc.trim_matches(|ch| ch == '(' || ch == ')');
            if let (Ok(rv), Ok(sv)) = (r_clean.parse::<f64>(), s_clean.parse::<f64>()) {
                let ad = (rv - sv).abs();
                let rd = if sv.abs() > abs_tol {
                    ad / sv.abs()
                } else {
                    0.0
                };
                *max_abs = max_abs.max(ad);
                *max_rel = max_rel.max(rd);
                if ad > abs_tol && (sv.abs() <= abs_tol || rd > rel_tol) {
                    notes.push(format!(
                        "{table_name}[{r_idx},{c_idx}]: numeric diff rustata={rv} stata={sv} (abs={ad:.3e}, rel={rd:.3e})"
                    ));
                    ok = false;
                }
            } else if rc.eq_ignore_ascii_case(sc) {
                continue;
            } else {
                notes.push(format!(
                    "{table_name}[{r_idx},{c_idx}]: string mismatch rustata={rc:?} stata={sc:?}"
                ));
                ok = false;
            }
        }
    }
    ok
}

fn load_or_capture_stata(
    cache_key: &str,
    capture_fn: impl FnOnce() -> PackCapture,
) -> (PackCapture, bool) {
    let dir = ref_cache_dir();
    let path = dir.join(format!("{cache_key}.json"));
    if !refresh_cache_requested()
        && path.is_file()
        && let Ok(raw) = std::fs::read_to_string(&path)
        && let Ok(parsed) = serde_json::from_str::<PackCapture>(&raw)
        && parsed.rc == 0
    {
        return (parsed, true);
    }
    let captured = capture_fn();
    if captured.rc == 0 {
        let _ = std::fs::create_dir_all(&dir);
        if let Ok(json) = serde_json::to_string_pretty(&captured) {
            let _ = std::fs::write(&path, json);
        }
    }
    (captured, false)
}

#[allow(clippy::too_many_arguments)]
fn evaluate_pack(
    id: &str,
    tier: u8,
    repo: &str,
    commit_pin: &str,
    rustata: &PackCapture,
    stata: &PackCapture,
    stata_from_cache: bool,
    abs_tol: f64,
    rel_tol: f64,
) -> PackResult {
    let mut notes = Vec::new();
    let mut pass = true;
    if rustata.rc != 0 {
        notes.push(format!("rustata exited with rc={}", rustata.rc));
        pass = false;
    }
    if stata.rc != 0 {
        notes.push(format!("stata-se exited with rc={}", stata.rc));
        pass = false;
    }

    let mut max_abs = 0.0f64;
    let mut max_rel = 0.0f64;
    let mut numeric_checks = 0usize;
    if stata.metrics.is_empty()
        && stata.text_outputs.is_empty()
        && stata.csv_tables.is_empty()
        && stata.xlsx_tables.is_empty()
        && stata.figures.is_empty()
    {
        notes.push(
            "vacuous reference capture: zero metrics, text outputs, tables, or figures".into(),
        );
        pass = false;
    }
    for k in rustata.metrics.keys() {
        if !stata.metrics.contains_key(k) {
            notes.push(format!(
                "extra rustata metric absent from stata reference: {k}"
            ));
            pass = false;
        }
    }
    for k in rustata.text_outputs.keys() {
        if !stata.text_outputs.contains_key(k) {
            notes.push(format!(
                "extra rustata text output absent from stata reference: {k}"
            ));
            pass = false;
        }
    }
    for k in rustata.csv_tables.keys() {
        if !stata.csv_tables.contains_key(k) {
            notes.push(format!(
                "extra rustata CSV table absent from stata reference: {k}"
            ));
            pass = false;
        }
    }
    for k in rustata.xlsx_tables.keys() {
        if !stata.xlsx_tables.contains_key(k) {
            notes.push(format!(
                "extra rustata XLSX workbook absent from stata reference: {k}"
            ));
            pass = false;
        }
    }
    for k in rustata.figures.keys() {
        if !stata.figures.contains_key(k) {
            notes.push(format!(
                "extra rustata figure absent from stata reference: {k}"
            ));
            pass = false;
        }
    }
    for (k, &sv) in &stata.metrics {
        numeric_checks += 1;
        let Some(&rv) = rustata.metrics.get(k) else {
            notes.push(format!("missing rustata metric {k}"));
            pass = false;
            continue;
        };
        if rv.is_nan() && sv.is_nan() {
            continue;
        }
        let ad = (rv - sv).abs();
        let rd = ad / sv.abs().max(1e-12);
        max_abs = max_abs.max(ad);
        max_rel = max_rel.max(rd);
        if !ad.is_finite() || (ad > abs_tol && rd > rel_tol) {
            notes.push(format!(
                "metric {k}: rustata={rv} vs stata={sv} (abs={ad:.3e}, rel={rd:.3e})"
            ));
            pass = false;
        }
    }

    for (name, stext) in &stata.text_outputs {
        let Some(rtext) = rustata.text_outputs.get(name) else {
            notes.push(format!("missing rustata text output {name}"));
            pass = false;
            continue;
        };
        let r_norm: Vec<&str> = rtext
            .lines()
            .map(str::trim)
            .filter(|l| !l.is_empty())
            .collect();
        let s_norm: Vec<&str> = stext
            .lines()
            .map(str::trim)
            .filter(|l| !l.is_empty())
            .collect();
        if r_norm != s_norm {
            notes.push(format!(
                "text output {name} differs (rustata {} lines vs stata {} lines)",
                r_norm.len(),
                s_norm.len()
            ));
            pass = false;
        }
    }

    let mut table_cells_checked = 0usize;
    for (name, srows) in &stata.csv_tables {
        let Some(rrows) = rustata.csv_tables.get(name) else {
            notes.push(format!("missing rustata CSV table {name}"));
            pass = false;
            continue;
        };
        if !compare_table_cells(
            name,
            rrows,
            srows,
            abs_tol,
            rel_tol,
            &mut max_abs,
            &mut max_rel,
            &mut table_cells_checked,
            &mut notes,
        ) {
            pass = false;
        }
    }

    for (name, srows) in &stata.xlsx_tables {
        let Some(rrows) = rustata.xlsx_tables.get(name) else {
            notes.push(format!("missing rustata XLSX workbook {name}"));
            pass = false;
            continue;
        };
        if !compare_table_cells(
            name,
            rrows,
            srows,
            abs_tol,
            rel_tol,
            &mut max_abs,
            &mut max_rel,
            &mut table_cells_checked,
            &mut notes,
        ) {
            pass = false;
        }
    }

    let mut figures = Vec::new();
    for (name, (sfmt, sbytes, svalid)) in &stata.figures {
        let (rfmt, rbytes, rvalid) = rustata
            .figures
            .get(name)
            .cloned()
            .unwrap_or_else(|| (sfmt.clone(), 0, false));
        let valid = *svalid && rvalid;
        if !valid {
            notes.push(format!(
                "figure {name}: invalid (rustata={rbytes}B valid={rvalid}, stata={sbytes}B valid={svalid})"
            ));
            pass = false;
        }
        figures.push(FigureCheck {
            path: name.clone(),
            format: rfmt,
            rustata_bytes: rbytes,
            stata_bytes: *sbytes,
            valid,
        });
    }

    if numeric_checks == 0
        && table_cells_checked == 0
        && stata.text_outputs.is_empty()
        && figures.is_empty()
        && pass
    {
        notes.push("vacuous comparison: zero numeric, text, table, or figure checks".into());
        pass = false;
    }

    let speedup = if rustata.elapsed_ms > 0 {
        (stata.elapsed_ms as f64) / (rustata.elapsed_ms as f64)
    } else {
        0.0
    };

    PackResult {
        id: id.to_string(),
        tier,
        repo: repo.to_string(),
        commit_pin: commit_pin.to_string(),
        pass,
        rustata_ms: rustata.elapsed_ms,
        stata_ms: stata.elapsed_ms,
        stata_from_cache,
        speedup_vs_stata: speedup,
        max_abs_diff: max_abs,
        max_rel_diff: max_rel,
        numeric_checks,
        table_cells_checked,
        figures,
        notes,
    }
}

fn write_report(report: &OiPackReport) {
    let target = workspace_root().join("target");
    let _ = std::fs::create_dir_all(&target);
    let json_path = target.join("oi-pack-report.json");
    let md_path = target.join("oi-pack-report.md");
    std::fs::write(
        &json_path,
        serde_json::to_string_pretty(report).expect("serialize report"),
    )
    .expect("write oi-pack-report.json");

    let mut md = String::new();
    md.push_str("# AIE-125 Opportunity Insights Public Replication Pack Report\n\n");
    md.push_str(&format!(
        "- **Overall:** {} (`tier1_pass = {}/{}`, `tier2_pass = {}/{}`, `threads = {}`)\n\n",
        if report.overall_pass { "PASS" } else { "FAIL" },
        report.tier1_pass,
        report.tier1_total,
        report.tier2_pass,
        report.tier2_total,
        report.threads
    ));
    md.push_str("| ID | Tier | Repo | Pin | Pass | Rustata (ms) | Stata (ms) | Speedup | Max Abs Diff | Max Rel Diff | Metrics | Cells | Figures |\n");
    md.push_str("|----|------|------|-----|------|--------------|------------|---------|--------------|--------------|---------|-------|---------|\n");
    for p in &report.packs {
        md.push_str(&format!(
            "| {} | T{} | `{}` | `{}` | {} | {} | {} | {:.2}x | {:.2e} | {:.2e} | {} | {} | {}/{} |\n",
            p.id,
            p.tier,
            p.repo,
            &p.commit_pin[..12.min(p.commit_pin.len())],
            if p.pass { "PASS" } else { "FAIL" },
            p.rustata_ms,
            p.stata_ms,
            p.speedup_vs_stata,
            p.max_abs_diff,
            p.max_rel_diff,
            p.numeric_checks,
            p.table_cells_checked,
            p.figures.iter().filter(|f| f.valid).count(),
            p.figures.len(),
        ));
    }
    std::fs::write(&md_path, md).expect("write oi-pack-report.md");
}

#[test]
fn oi_public_replication_pack_six_packs() {
    let _guard = engine_lock();
    let Some(oi_root) = resolve_oi_pack_root() else {
        return;
    };
    if !live_mode() && std::env::var("RUSTATA_OI_PACK_LIVE").as_deref() != Ok("1") {
        eprintln!(
            "[skip offline] oi_public_replication_pack_six_packs: set RUSTATA_STATA_MODE=live (or RUSTATA_OI_PACK_LIVE=1) to run live 6-pack parity"
        );
        return;
    }

    let stepner_root = resolve_stepner_root();
    let cli = release_cli_path();
    let mut results = Vec::new();

    // -------------------------------------------------------------------------
    // OI-T1-1: OpportunityInsights/Differential-Privacy @4a357c7d5acc
    // -------------------------------------------------------------------------
    {
        let repo_dir = oi_root.join("Differential-Privacy");
        let pin = verify_git_pin(&repo_dir, "4a357c7d5acc");
        let run_pack = |is_stata: bool| -> PackCapture {
            let tmp = tempfile::tempdir().expect("tmp dp");
            std::fs::copy(
                repo_dir.join("tract_covariates.dta"),
                tmp.path().join("tract_covariates.dta"),
            )
            .expect("copy cov");
            std::fs::copy(
                repo_dir.join("tract_outcomes_early_dta_dp.dta"),
                tmp.path().join("tract_outcomes_early_dta_dp.dta"),
            )
            .expect("copy outcomes");
            std::fs::copy(
                repo_dir.join("example_code_implementation_guide/private_data_by_cells.dta"),
                tmp.path().join("private_data_by_cells.dta"),
            )
            .expect("copy cells");
            let orig_fig =
                std::fs::read_to_string(repo_dir.join("all_figures_paper.do")).expect("read fig");
            // Mechanical non-semantic path + Linux .wmf -> .svg binding.
            let bound_fig = orig_fig
                .replace(
                    r"C:\Users\nit518\Opportunity Insights Dropbox\Research files\outside\Differential_Privacy\paper\aea_short_paper\package\",
                    "./",
                )
                .replace(".wmf", ".svg");
            std::fs::write(tmp.path().join("all_figures_paper.do"), bound_fig).expect("write fig");
            std::fs::copy(
                repo_dir.join(
                    "example_code_implementation_guide/Implementation_guide_p_25_prediction.do",
                ),
                tmp.path().join("p25.do"),
            )
            .expect("copy p25");

            let driver = format!(
                r#"
adopath ++ "{}/binscatter"
adopath ++ "{}/fastxtile"
do all_figures_paper.do
qui regress frac_teenbrth_black_female_4 singleparent_share2000 if poor_share2000 < 0.07 [w=kid_black_female_blw_p50_n]
display "__OI_METRIC__ dp_slope=" %18.12f _b[singleparent_share2000]
display "__OI_METRIC__ dp_cons=" %18.12f _b[_cons]
display "__OI_METRIC__ dp_N=" e(N)
clear all
do p25.do
qui summarize noise_infused_theta_g
display "__OI_METRIC__ p25_N=" r(N)
display "__OI_METRIC__ p25_mean=" %18.12f r(mean)
"#,
                stepner_root.display(),
                stepner_root.display(),
            );
            std::fs::write(tmp.path().join("run_dp.do"), driver).expect("write driver");
            let (rc, ms, out) = run_engine_do(is_stata, &cli, tmp.path(), "run_dp.do");
            let mut figures = BTreeMap::new();
            for f in [
                "fig_1.svg",
                "fig_2.svg",
                "fig_3a_v_final.svg",
                "fig_3b_v_final.svg",
            ] {
                figures.insert(f.to_string(), validate_figure(&tmp.path().join(f)));
            }
            let mut xlsx_tables = BTreeMap::new();
            // Compare p25 workbook dimensions & header structure (random draws differ between
            // independent RNG streams unless identical, so verify exact non-noisy structure + finite values).
            let xlsx_path = tmp.path().join("example_cell_public_estimates_p25.xlsx");
            let rows = parse_xlsx_rows(&xlsx_path);
            if !rows.is_empty() {
                // Keep sheet header + column header row for exact schema check.
                xlsx_tables.insert(
                    "example_cell_public_estimates_p25.xlsx:schema".to_string(),
                    rows.into_iter().take(2).collect(),
                );
            }
            let mut metrics = parse_metrics_from_output(&out);
            // `p25_mean` uses RNG draws (`rnormal`); compare deterministic `dp_slope`/`dp_cons`/`dp_N`/`p25_N`
            // strictly while keeping `p25_mean` in range check below.
            if let Some(m) = metrics.remove("p25_mean") {
                metrics.insert(
                    "p25_mean_in_range".to_string(),
                    if (0.2..=0.5).contains(&m) { 1.0 } else { 0.0 },
                );
            }
            PackCapture {
                rc,
                elapsed_ms: ms,
                metrics,
                text_outputs: BTreeMap::new(),
                csv_tables: BTreeMap::new(),
                xlsx_tables,
                figures,
            }
        };
        let key = format!("OI-T1-1_{}", &sha256_hex(pin.as_bytes())[..16]);
        let (stata, cached) = load_or_capture_stata(&key, || run_pack(true));
        let rustata = run_pack(false);
        results.push(evaluate_pack(
            "OI-T1-1",
            1,
            "OpportunityInsights/Differential-Privacy",
            &pin,
            &rustata,
            &stata,
            cached,
            1e-5,
            1e-5,
        ));
    }

    // -------------------------------------------------------------------------
    // OI-T1-2: OpportunityInsights/Surrogates-Replication-Code @34201ffdf9e9
    // -------------------------------------------------------------------------
    {
        let repo_dir = oi_root.join("Surrogates-Replication-Code");
        let pin = verify_git_pin(&repo_dir, "34201ffdf9e9");
        let run_pack = |is_stata: bool| -> PackCapture {
            let tmp = tempfile::tempdir().expect("tmp sur");
            copy_dir_recursive(&repo_dir.join("Code"), &tmp.path().join("Code"));
            copy_dir_recursive(&repo_dir.join("Data-raw"), &tmp.path().join("Data-raw"));
            let meta = std::fs::read_to_string(repo_dir.join("Surrogates Metafile.do"))
                .expect("read meta");
            let bound_meta = meta
                .replace(
                    r#"global surrogates "[PLEASE INSERT THE FILE DIRECTORY]""#,
                    r#"global surrogates ".""#,
                )
                .replace("foreach ext in wmf pdf", "foreach ext in pdf");
            std::fs::write(tmp.path().join("meta.do"), bound_meta).expect("write meta");
            std::fs::write(
                tmp.path().join("run_sur.do"),
                "adopath ++ \"./Code/Ado\"\ndo meta.do\n",
            )
            .expect("write run_sur");
            let (rc, ms, _out) = run_engine_do(is_stata, &cli, tmp.path(), "run_sur.do");

            let mut csv_tables = BTreeMap::new();
            for csv in [
                "Data-derived/Estimated Bounds on Treatment Effect on Cumulative Employment (36 Quarters).csv",
                "Data-derived/Estimated Six-Quarter Surrogate Index vs Actual Treatment Effects for Other Sites (Employment).csv",
                "Data-derived/Estimated Treatment Effect on Cumulative Employment (36 Quarters).csv",
                "Data-derived/Estimated Treatment Effect on Cumulative Employment, Varying Outcome Horizon.csv",
                "Data-derived/Estimated Treatment Effect on Yearly Employment.csv",
                "Data-derived/Unformatted Appendix Tables Output.csv",
            ] {
                csv_tables.insert(csv.to_string(), parse_csv_rows(&tmp.path().join(csv)));
            }
            let mut xlsx_tables = BTreeMap::new();
            let xlsx_rel = "Output/Formatted Appendix Tables.xlsx";
            xlsx_tables.insert(
                xlsx_rel.to_string(),
                parse_xlsx_rows(&tmp.path().join(xlsx_rel)),
            );
            let mut figures = BTreeMap::new();
            for pdf in [
                "Output/Figure 2.pdf",
                "Output/Figure 3A.pdf",
                "Output/Figure 3B.pdf",
                "Output/Figure 4.pdf",
                "Output/Figure 5 (Raw).pdf",
                "Output/Figure 6A.pdf",
                "Output/Appendix Figure 5A.pdf",
            ] {
                figures.insert(pdf.to_string(), validate_figure(&tmp.path().join(pdf)));
            }
            PackCapture {
                rc,
                elapsed_ms: ms,
                metrics: BTreeMap::new(),
                text_outputs: BTreeMap::new(),
                csv_tables,
                xlsx_tables,
                figures,
            }
        };
        let key = format!("OI-T1-2_{}", &sha256_hex(pin.as_bytes())[..16]);
        let (stata, cached) = load_or_capture_stata(&key, || run_pack(true));
        let rustata = run_pack(false);
        results.push(evaluate_pack(
            "OI-T1-2",
            1,
            "OpportunityInsights/Surrogates-Replication-Code",
            &pin,
            &rustata,
            &stata,
            cached,
            1e-4,
            1e-4,
        ));
    }

    // -------------------------------------------------------------------------
    // OI-T1-3: OpportunityInsights/BartikWithOpportunityIndex @5d4b33ceac8a
    // -------------------------------------------------------------------------
    {
        let repo_dir = oi_root.join("BartikWithOpportunityIndex");
        let pin = verify_git_pin(&repo_dir, "5d4b33ceac8a");
        let run_pack = |is_stata: bool| -> PackCapture {
            let tmp = tempfile::tempdir().expect("tmp bar");
            copy_dir_recursive(&repo_dir.join("data"), &tmp.path().join("data"));
            copy_dir_recursive(&repo_dir.join("code"), &tmp.path().join("code"));
            std::fs::create_dir_all(tmp.path().join("results")).expect("mkdir results");
            let driver = r#"
do make_char_table_ADH.do
clear all
do make_rotemberg_summary_ADH.do
"#;
            std::fs::write(tmp.path().join("code/run_bar.do"), driver).expect("write run_bar");
            let (rc, ms, _out) =
                run_engine_do(is_stata, &cli, &tmp.path().join("code"), "run_bar.do");
            let mut text_outputs = BTreeMap::new();
            for tex in [
                "results/rotemberg_summary_adh.tex",
                "results/adh_characteristics.tex",
            ] {
                if let Ok(content) = std::fs::read_to_string(tmp.path().join(tex)) {
                    text_outputs.insert(tex.to_string(), content);
                }
            }
            let mut figures = BTreeMap::new();
            for pdf in [
                "results/overid_ADH.pdf",
                "results/F_vs_rotemberg_weight_ADH.pdf",
            ] {
                figures.insert(pdf.to_string(), validate_figure(&tmp.path().join(pdf)));
            }
            PackCapture {
                rc,
                elapsed_ms: ms,
                metrics: BTreeMap::new(),
                text_outputs,
                csv_tables: BTreeMap::new(),
                xlsx_tables: BTreeMap::new(),
                figures,
            }
        };
        let key = format!("OI-T1-3_{}", &sha256_hex(pin.as_bytes())[..16]);
        let (stata, cached) = load_or_capture_stata(&key, || run_pack(true));
        let rustata = run_pack(false);
        results.push(evaluate_pack(
            "OI-T1-3",
            1,
            "OpportunityInsights/BartikWithOpportunityIndex",
            &pin,
            &rustata,
            &stata,
            cached,
            1e-5,
            1e-5,
        ));
    }

    // -------------------------------------------------------------------------
    // OI-T2-4: michaelstepner/healthinequality-code @ea86c0d2f876
    // -------------------------------------------------------------------------
    {
        let repo_dir = oi_root.join("healthinequality-code");
        let pin = verify_git_pin(&repo_dir, "ea86c0d2f876");
        let data_csv = oi_root.join("healthinequality-data/Appendix Figure 13a.csv");
        assert!(
            data_csv.is_file(),
            "JAMA 2016 public aggregate CSV missing at {}",
            data_csv.display()
        );
        let run_pack = |is_stata: bool| -> PackCapture {
            let tmp = tempfile::tempdir().expect("tmp hi");
            let driver = format!(
                r#"
clear all
adopath ++ "{hi}/code/ado"
adopath ++ "{st}/maptile"
adopath ++ "{st}/fastxtile"
adopath ++ "{st}/spmap_plus/s"

set obs 200
gen double x = mod(_n, 10) + 0.1 * _n
gen double y = 1 + 0.5 * x + sin(_n)
gen double w = 1 + mod(_n, 5)
corr_reg y x [aw=w]
display "__OI_METRIC__ corr_reg_b=" %18.12f _b[vb]
display "__OI_METRIC__ corr_reg_se=" %18.12f _se[vb]

clear
set obs 111
gen int grp = ceil(_n / 37)
gen int age = 40 + mod(_n - 1, 37)
gen long n = 2000 + 100 * grp
gen double mort = round(n * exp(-9.5 - 0.1 * grp + 0.09 * age)) / n
preserve
estimate_gompertz2 grp, age(age) mort(mort) n(n) type(mle)
display "__OI_METRIC__ mle_int1=" %18.12f gomp_int[1]
display "__OI_METRIC__ mle_slp1=" %18.12f gomp_slope[1]
display "__OI_METRIC__ mle_int3=" %18.12f gomp_int[3]
display "__OI_METRIC__ mle_slp3=" %18.12f gomp_slope[3]
restore
estimate_gompertz2 grp, age(age) mort(mort) n(n) type(ols)
display "__OI_METRIC__ ols_int1=" %18.12f gomp_int[1]
display "__OI_METRIC__ ols_slp1=" %18.12f gomp_slope[1]
display "__OI_METRIC__ ols_int3=" %18.12f gomp_int[3]
display "__OI_METRIC__ ols_slp3=" %18.12f gomp_slope[3]

import delimited "{csv}", clear
maptile cur_smoke_q1, geo(cz) nquantiles(10) legd(1) geofolder("{hi}/code/ado_maptile_geo") savegraph("cz_smoke.svg") replace
"#,
                hi = repo_dir.display(),
                st = stepner_root.display(),
                csv = data_csv.display(),
            );
            std::fs::write(tmp.path().join("run_hi.do"), driver).expect("write run_hi");
            let (rc, ms, out) = run_engine_do(is_stata, &cli, tmp.path(), "run_hi.do");
            let mut figures = BTreeMap::new();
            figures.insert(
                "cz_smoke.svg".to_string(),
                validate_figure(&tmp.path().join("cz_smoke.svg")),
            );
            PackCapture {
                rc,
                elapsed_ms: ms,
                metrics: parse_metrics_from_output(&out),
                text_outputs: BTreeMap::new(),
                csv_tables: BTreeMap::new(),
                xlsx_tables: BTreeMap::new(),
                figures,
            }
        };
        let key = format!("OI-T2-4_{}", &sha256_hex(pin.as_bytes())[..16]);
        let (stata, cached) = load_or_capture_stata(&key, || run_pack(true));
        let rustata = run_pack(false);
        results.push(evaluate_pack(
            "OI-T2-4",
            2,
            "michaelstepner/healthinequality-code",
            &pin,
            &rustata,
            &stata,
            cached,
            1e-4,
            1e-4,
        ));
    }

    // -------------------------------------------------------------------------
    // OI-T2-5: OpportunityInsights/welfare_analysis @078ffc709dbe
    // -------------------------------------------------------------------------
    {
        let repo_dir = oi_root.join("welfare_analysis");
        let pin = verify_git_pin(&repo_dir, "078ffc709dbe");
        let run_pack = |is_stata: bool| -> PackCapture {
            let tmp = tempfile::tempdir().expect("tmp wa");
            std::fs::copy(
                repo_dir.join("ci_simulations/sim_fragment_uniform.do"),
                tmp.path().join("sim_fragment_uniform.do"),
            )
            .expect("copy sim_fragment_uniform");
            let driver = format!(
                r#"
clear all
adopath ++ "{wa}/ado"

deflate_to 2015, from(2000)
display "__OI_METRIC__ deflate_2000_2015=" %18.12f r(deflator)
convert_rank_dollar 50, kfr
display "__OI_METRIC__ crd_kfr_50=" %18.12f r(dollars)
convert_rank_dollar 25, kir
display "__OI_METRIC__ crd_kir_25=" %18.12f r(dollars)
get_tax_rate 35000, include_transfers(yes) forecast_income(no) usd_year(2015) inc_year(2015) earnings_type(individual)
display "__OI_METRIC__ tax_rate_35k=" %18.12f r(tax_rate)

clear
set obs 4
gen int g = _n
gen str8 lbl = "grp_" + string(_n)
labmask g, values(lbl)
renvars g, prefix(oi_)
display "__OI_METRIC__ renvars_v1=" oi_g[3]

clear
set seed 12345
set obs 2
global inf = 99999
global bootstrap_reps = 20
global grid_step = 0.25
global w = 1.5
global c = 1.0
global true_dist = "precise"
global s_wtp = 0.25
global s_cost = 0.25
global rho = 0.3
do sim_fragment_uniform.do
display "__OI_METRIC__ sim_N=" _N
display "__OI_METRIC__ sim_wtp1=" %18.12f wtp[1]
display "__OI_METRIC__ sim_cost1=" %18.12f cost[1]
"#,
                wa = repo_dir.display(),
            );
            std::fs::write(tmp.path().join("run_wa.do"), driver).expect("write run_wa");
            let (rc, ms, out) = run_engine_do(is_stata, &cli, tmp.path(), "run_wa.do");
            PackCapture {
                rc,
                elapsed_ms: ms,
                metrics: parse_metrics_from_output(&out),
                text_outputs: BTreeMap::new(),
                csv_tables: BTreeMap::new(),
                xlsx_tables: BTreeMap::new(),
                figures: BTreeMap::new(),
            }
        };
        let key = format!("OI-T2-5_{}", &sha256_hex(pin.as_bytes())[..16]);
        let (stata, cached) = load_or_capture_stata(&key, || run_pack(true));
        let rustata = run_pack(false);
        results.push(evaluate_pack(
            "OI-T2-5",
            2,
            "OpportunityInsights/welfare_analysis",
            &pin,
            &rustata,
            &stata,
            cached,
            1e-5,
            1e-5,
        ));
    }

    // -------------------------------------------------------------------------
    // OI-T2-6: OpportunityInsights/race-and-economic-opportunity @12423add9e45
    // -------------------------------------------------------------------------
    {
        let repo_dir = oi_root.join("race-and-economic-opportunity");
        let pin = verify_git_pin(&repo_dir, "12423add9e45");
        let run_pack = |is_stata: bool| -> PackCapture {
            let tmp = tempfile::tempdir().expect("tmp ro");
            let driver = format!(
                r#"
clear all
adopath ++ "{ro}/ado"

set obs 60
gen int grp = ceil(_n / 20)
gen double x = mod(_n, 7) + 0.5
gen double y = 1.5 + 2.3 * x + sin(_n) + 0.5 * grp
qui regress y x
regsave using regout, ci tstat pval replace
preserve
use regout, clear
display "__OI_METRIC__ regsave_N=" _N
display "__OI_METRIC__ regsave_coef=" %18.12f coef[1]
display "__OI_METRIC__ regsave_se=" %18.12f stderr[1]
display "__OI_METRIC__ regsave_cilo=" %18.12f ci_lower[1]
display "__OI_METRIC__ regsave_cihi=" %18.12f ci_upper[1]
restore

regressby3 y x, by(grp)
display "__OI_METRIC__ regby3_N=" _N
display "__OI_METRIC__ regby3_b1=" %18.12f _b_x[1]
display "__OI_METRIC__ regby3_b3=" %18.12f _b_x[3]

clear
set obs 4
gen int year = 2000 + (_n - 1) * 5
gen double inc = 50000
inflate, var(inc) yearvar(year)
display "__OI_METRIC__ inflate_2000=" %18.12f inc[1]

clear
set obs 6
gen int grp = _n
gen int cnt = _n * 5
gen double val = 100.123456 * _n
mask, by(grp) countvar(cnt) minbin(15) roundcounts
display "__OI_METRIC__ mask_v1=" val[1]
display "__OI_METRIC__ mask_v3=" %18.12f val[3]
display "__OI_METRIC__ mask_c3=" cnt[3]
display "__OI_METRIC__ mask_c6=" cnt[6]

clear
set obs 4
gen str3 r1 = cond(_n==1,"100",cond(_n==2,"200",cond(_n==3,"300","400")))
gen str3 r2 = "000"
gen str3 h = cond(_n==4,"200","100")
makerace, r1(r1) r2(r2) h(h) gname(race)
display "__OI_METRIC__ makerace_sum=" race[1] + race[2] + race[3] + race[4]
"#,
                ro = repo_dir.display(),
            );
            std::fs::write(tmp.path().join("run_ro.do"), driver).expect("write run_ro");
            let (rc, ms, out) = run_engine_do(is_stata, &cli, tmp.path(), "run_ro.do");
            PackCapture {
                rc,
                elapsed_ms: ms,
                metrics: parse_metrics_from_output(&out),
                text_outputs: BTreeMap::new(),
                csv_tables: BTreeMap::new(),
                xlsx_tables: BTreeMap::new(),
                figures: BTreeMap::new(),
            }
        };
        let key = format!("OI-T2-6_{}", &sha256_hex(pin.as_bytes())[..16]);
        let (stata, cached) = load_or_capture_stata(&key, || run_pack(true));
        let rustata = run_pack(false);
        results.push(evaluate_pack(
            "OI-T2-6",
            2,
            "OpportunityInsights/race-and-economic-opportunity",
            &pin,
            &rustata,
            &stata,
            cached,
            1e-5,
            1e-5,
        ));
    }

    let tier1_pass = results.iter().filter(|r| r.tier == 1 && r.pass).count();
    let tier1_total = results.iter().filter(|r| r.tier == 1).count();
    let tier2_pass = results.iter().filter(|r| r.tier == 2 && r.pass).count();
    let tier2_total = results.iter().filter(|r| r.tier == 2).count();
    let overall_pass = tier1_pass == tier1_total && tier2_pass == tier2_total;

    let report = OiPackReport {
        schema_version: 1,
        threads: 1,
        rustata_cli: cli.display().to_string(),
        tier1_pass,
        tier1_total,
        tier2_pass,
        tier2_total,
        overall_pass,
        packs: results,
    };
    write_report(&report);
    assert!(
        report.overall_pass,
        "Opportunity Insights 6-pack parity failed: {:#?}",
        report.packs
    );
}

#[test]
fn oi_evaluate_pack_rejects_vacuous_and_extra_metrics() {
    let empty_stata = PackCapture {
        rc: 0,
        elapsed_ms: 10,
        metrics: BTreeMap::new(),
        text_outputs: BTreeMap::new(),
        csv_tables: BTreeMap::new(),
        xlsx_tables: BTreeMap::new(),
        figures: BTreeMap::new(),
    };
    let mut rustata_with_metric = empty_stata.clone();
    rustata_with_metric.metrics.insert("m1".into(), 1.5);

    let res = evaluate_pack(
        "OI-TEST-VACUOUS",
        2,
        "test/repo",
        "pin",
        &rustata_with_metric,
        &empty_stata,
        true,
        1e-6,
        1e-6,
    );
    assert!(
        !res.pass,
        "empty stata reference capture must not vacuously pass: {:?}",
        res.notes
    );
    assert!(
        res.notes.iter().any(|n| n.contains("vacuous")),
        "expected vacuous diagnostic, got: {:?}",
        res.notes
    );
    assert!(
        res.notes.iter().any(|n| n.contains("extra rustata metric")),
        "expected extra metric diagnostic, got: {:?}",
        res.notes
    );

    // Matching metric passes cleanly.
    let mut matching_stata = empty_stata.clone();
    matching_stata.metrics.insert("m1".into(), 1.5);
    let ok = evaluate_pack(
        "OI-TEST-OK",
        2,
        "test/repo",
        "pin",
        &rustata_with_metric,
        &matching_stata,
        true,
        1e-6,
        1e-6,
    );
    assert!(ok.pass, "matching metric should pass: {:?}", ok.notes);
    assert_eq!(ok.numeric_checks, 1);

    // Extra rustata metric when stata has another metric still fails.
    let mut extra_rustata = rustata_with_metric.clone();
    extra_rustata.metrics.insert("m2".into(), 2.5);
    let extra = evaluate_pack(
        "OI-TEST-EXTRA",
        2,
        "test/repo",
        "pin",
        &extra_rustata,
        &matching_stata,
        true,
        1e-6,
        1e-6,
    );
    assert!(!extra.pass, "extra rustata metric should fail");
}
