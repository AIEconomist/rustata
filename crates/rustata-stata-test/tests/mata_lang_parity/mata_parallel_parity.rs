//! Integration, bit-identity (`to_bits()`), `RLIMIT_NPROC` fallback,
//! `CancelToken`, live StataNow/SE 19.5 parity, real-workload (`sdid`/`rdperm`), and `1T` vs
//! `4T`/`8T` speedup tests for deterministic auto-parallel Mata `for` loops.

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Instant;

use rustata_kernel::StataSession;
use rustata_mata::MataEngineMode;
use rustata_stata_test::mata_fuzz::{
    DEFAULT_MATA_FUZZ_SEED, GeneratorOptions, MataFuzzCategory, SessionBitSnap,
    generate_mata_cases, run_parallel_thread_parity,
};
use rustata_stata_test::{
    DiffCase, DifferentialEngine, LocalStataEngine, RustataEngine, compare_runs, scalar_key,
};

fn host_processors_max() -> usize {
    std::thread::available_parallelism()
        .map(std::num::NonZeroUsize::get)
        .unwrap_or(1)
        .max(1)
}

fn run_session_snap(script: &str, procs: usize) -> (SessionBitSnap, u64, u64) {
    let dir = tempfile::tempdir().expect("tempdir");
    let mut session = StataSession::new(dir.path());
    let _ = session.set_processors(procs.max(1));
    session
        .mata_vm_mut()
        .set_engine_mode(MataEngineMode::Bytecode);
    session.mata_vm_mut().set_collect_counters(true);
    let rc = match session.run_script(script) {
        Ok(_) => session.last_rc(),
        Err(e) => e.rc(),
    };
    let c = session.mata_vm().exec_counters().clone();
    let snap = SessionBitSnap::capture(&session, rc);
    (snap, c.parallel_loops, c.parallel_loop_iters)
}

#[test]
fn mata_parallel_fuzz_1t_vs_4t_vs_8t_bit_identical() {
    let mut cases = generate_mata_cases(
        DEFAULT_MATA_FUZZ_SEED ^ 0xA1E1_5800,
        MataFuzzCategory::ALL.len() * 6,
        GeneratorOptions::default(),
    );
    // Add 30 more stratified `ParallelLoops` cases (36 total covering all 6 variants x 6 seeds).
    let extra: Vec<_> = generate_mata_cases(
        DEFAULT_MATA_FUZZ_SEED ^ 0xA1E1_58FF,
        MataFuzzCategory::ALL.len() * 30,
        GeneratorOptions::default(),
    )
    .into_iter()
    .filter(|c| c.category == MataFuzzCategory::ParallelLoops)
    .collect();
    cases.extend(extra);
    let threads = [1usize, 4, 8];
    let report = run_parallel_thread_parity(DEFAULT_MATA_FUZZ_SEED ^ 0xA1E1_5800, &cases, &threads);
    assert!(report.is_ok(), "{report}");
    let pl_stats = report
        .category_histogram
        .get(MataFuzzCategory::ParallelLoops.as_str())
        .expect("ParallelLoops histogram entry");
    assert!(
        pl_stats.passed == pl_stats.total && pl_stats.passed >= 36,
        "ParallelLoops incomplete: {pl_stats:?}"
    );
    let c1 = report
        .counters_by_mode
        .get("bytecode_1t")
        .expect("bytecode_1t counters");
    assert_eq!(
        c1.parallel_loops, 0,
        "1T must never dispatch parallel loops"
    );
    if host_processors_max() >= 2 {
        for key in ["bytecode_4t", "bytecode_8t"] {
            let ct = report
                .counters_by_mode
                .get(key)
                .unwrap_or_else(|| panic!("missing {key} counters"));
            assert!(
                ct.parallel_loops > 0 && ct.parallel_loop_iters > 0,
                "expected {key} to dispatch parallel loops, got {ct:?}\n{report}"
            );
        }
    }
}

#[test]
fn mata_parallel_set_processors_command_and_cancel_token() {
    let script_body = r#"
clear all
set seed 20261214
mata:
real colvector f_proc_test(real scalar n) {
    real colvector out
    real scalar i
    out = J(n, 1, .)
    for (i = 1; i <= n; i++) {
        out[i] = sum(runiform(32, 1)) + sum(rnormal(32, 1, 0, 1)) + sum(sin(J(1, 64, i * 0.17)))
    }
    return(out)
}
OUT = f_proc_test(256)
st_matrix("out_m", OUT)
st_strscalar("out_rng", rseed())
end
"#;

    // Explicit Stata `set processors 1` vs `set processors 4` syntax.
    let s1_script = format!("set processors 1\n{script_body}");
    let s4_script = format!("set processors 4\n{script_body}");
    let (snap1, pl1, _) = run_session_snap(&s1_script, 4);
    let (snap4, pl4, it4) = run_session_snap(&s4_script, 1);
    assert_eq!(snap1.rc, 0);
    assert_eq!(snap4.rc, 0);
    assert_eq!(pl1, 0, "`set processors 1` must keep parallel_loops == 0");
    if host_processors_max() >= 2 {
        assert!(
            pl4 > 0 && (240..=256).contains(&it4),
            "`set processors 4` must dispatch parallel iters after pilot, got loops={pl4}, iters={it4}"
        );
    }
    assert!(
        snap1.diff(&snap4).is_none(),
        "set processors 1 vs 4 diff: {:?}",
        snap1.diff(&snap4)
    );

    // Pre-cancelled `CancelToken` aborts cleanly with `r(1)` (both RNG and non-RNG parallel loops).
    for cancel_script in [
        r#"
clear all
set seed 77
mata:
real colvector f_cancel_rng(real scalar n) {
    real colvector out
    real scalar i
    out = J(n, 1, 0)
    for (i = 1; i <= n; i++) {
        out[i] = sum(runiform(4, 1))
    }
    return(out)
}
OUT = f_cancel_rng(4096)
end
"#,
        r#"
clear all
mata:
real colvector f_cancel_pure(real scalar n) {
    real colvector out
    real scalar i
    out = J(n, 1, 0)
    for (i = 1; i <= n; i++) {
        out[i] = sin(i) + cos(i)
    }
    return(out)
}
OUT = f_cancel_pure(4096)
end
"#,
    ] {
        let dir = tempfile::tempdir().expect("tempdir");
        let mut session = StataSession::new(dir.path());
        let _ = session.set_processors(4);
        session.cancel_token().cancel();
        let err = session
            .run_script(cancel_script)
            .expect_err("cancelled session must return r(1)");
        assert_eq!(err.rc(), 1, "expected INTERRUPTED_RC (1), got {err:?}");
    }

    // Mid-execution asynchronous `CancelToken` cancellation during an ACTUALLY-PARALLEL heavy loop!
    // First confirm on `n = 40` that `f_cancel_mid` genuinely dispatches in parallel (`pl > 0`):
    // `out[i] = out[i] + ...` used to disqualify the outer loop.
    let heavy_fn_def = r#"
clear all
mata:
real colvector f_cancel_mid(real scalar n) {
    real colvector out
    real matrix A
    real scalar i, k, acc
    A = J(40, 40, 1.25)
    out = J(n, 1, 0)
    for (i = 1; i <= n; i++) {
        acc = 0
        for (k = 1; k <= 5; k++) {
            acc = acc + sum(A * A) * 1e-9
        }
        out[i] = acc
    }
    return(out)
}
"#;
    let (_, dry_pl, _) =
        run_session_snap(&format!("{heavy_fn_def}\nOUT = f_cancel_mid(40)\nend\n"), 4);
    if host_processors_max() >= 2 {
        assert!(
            dry_pl > 0,
            "f_cancel_mid dry run must actually dispatch in parallel (got par_loops={dry_pl})"
        );
    }

    let dir = tempfile::tempdir().expect("tempdir");
    let mut session = StataSession::new(dir.path());
    let _ = session.set_processors(4);
    let tok = session.cancel_token().clone();
    let armed = Arc::new(AtomicBool::new(false));
    let armed_bg = Arc::clone(&armed);
    let killer = std::thread::spawn(move || {
        while !armed_bg.load(Ordering::Acquire) {
            std::thread::yield_now();
        }
        std::thread::sleep(std::time::Duration::from_millis(15));
        tok.cancel();
    });
    armed.store(true, Ordering::Release);
    let heavy_script = format!("{heavy_fn_def}\nOUT = f_cancel_mid(200000)\nend\n");
    let res = session.run_script(&heavy_script);
    killer.join().expect("killer thread join");
    let err = res.expect_err("mid-loop CancelToken must interrupt heavy parallel loop");
    assert_eq!(err.rc(), 1, "expected r(1) interrupt, got {err:?}");
}

const RLIMIT_NPROC_CHILD_ENV: &str = "RUSTATA_AIE158_RLIMIT_NPROC_CHILD";

const RLIMIT_PARITY_SCRIPT: &str = r#"
clear all
set seed 314159
mata:
real colvector f_rlimit(real scalar n) {
    real colvector out
    real scalar i
    out = J(n, 1, .)
    for (i = 1; i <= n; i++) {
        out[i] = sum(runiform(4, 1)) + sum(rnormal(2, 1, 0, 1))
    }
    return(out)
}
OUT = f_rlimit(128)
st_numscalar("out_sum", sum(OUT))
st_numscalar("out_first", OUT[1])
st_numscalar("out_last", OUT[128])
st_strscalar("out_rng", rseed())
end
"#;

#[test]
fn mata_parallel_rlimit_nproc_serial_fallback_child() {
    if std::env::var_os(RLIMIT_NPROC_CHILD_ENV).is_none() {
        return;
    }
    let (snap, par_loops, _) = run_session_snap(RLIMIT_PARITY_SCRIPT, 4);
    assert_eq!(snap.rc, 0, "RLIMIT_NPROC child must succeed serially");
    let bits = |k: &str| match snap.scalars.get(k) {
        Some(rustata_stata_test::mata_fuzz::ScalarBitSnap::Float(b)) => format!("{b:016x}"),
        other => panic!("unexpected scalar {k}: {other:?}"),
    };
    println!(
        "AIE158_RLIMIT_CHILD par_loops={} sum={} first={} last={} rng={}",
        par_loops,
        bits("out_sum"),
        bits("out_first"),
        bits("out_last"),
        snap.rng_state
    );
}

/// Under genuine `ulimit -u 1` (`RLIMIT_NPROC=1`), Rayon thread-pool creation fails and
/// `try_exec_parallel_for` falls back cleanly to serial execution with 100% bit-identical
/// outputs and `mt64` RNG post-state.
#[cfg(unix)]
#[test]
fn mata_parallel_rlimit_nproc_serial_fallback() {
    use std::os::unix::process::ExitStatusExt;

    let (ref_snap, ref_pl, _) = run_session_snap(RLIMIT_PARITY_SCRIPT, 1);
    assert_eq!(ref_snap.rc, 0);
    assert_eq!(ref_pl, 0);
    let ref_bits = |k: &str| match ref_snap.scalars.get(k) {
        Some(rustata_stata_test::mata_fuzz::ScalarBitSnap::Float(b)) => format!("{b:016x}"),
        other => panic!("unexpected ref scalar {k}: {other:?}"),
    };
    let expected_payload = format!(
        "sum={} first={} last={} rng={}",
        ref_bits("out_sum"),
        ref_bits("out_first"),
        ref_bits("out_last"),
        ref_snap.rng_state
    );

    let exe = std::env::current_exe().expect("test binary path");
    let output = std::process::Command::new("bash")
        .arg("-c")
        .arg(
            "ulimit -u 1 && exec \"$0\" --exact mata_parallel_parity::mata_parallel_rlimit_nproc_serial_fallback_child --nocapture --test-threads=1",
        )
        .arg(&exe)
        .env(RLIMIT_NPROC_CHILD_ENV, "1")
        .output()
        .expect("spawn RLIMIT_NPROC child");
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert_eq!(
        output.status.signal(),
        None,
        "RLIMIT_NPROC child killed by signal: {:?}\nstdout:\n{stdout}\nstderr:\n{stderr}",
        output.status
    );
    assert!(
        output.status.success(),
        "RLIMIT_NPROC child failed: {:?}\nstdout:\n{stdout}\nstderr:\n{stderr}",
        output.status
    );
    let line = stdout
        .lines()
        .find_map(|l| l.find("AIE158_RLIMIT_CHILD ").map(|at| &l[at..]))
        .unwrap_or_else(|| panic!("missing AIE158_RLIMIT_CHILD marker:\n{stdout}\n{stderr}"));
    assert!(
        line.contains("par_loops=0 "),
        "RLIMIT_NPROC=1 must trigger genuine serial fallback (par_loops=0), got: {line}"
    );
    assert!(
        line.contains(&expected_payload),
        "RLIMIT_NPROC fallback diverged from 1T reference!\nexpected: {expected_payload}\ngot:      {line}"
    );
}

#[test]
fn mata_parallel_live_stata_parity_1t_4t_8t() {
    let script = r#"clear all
set seed 20261214
mata:
real scalar lp_boot_one(real matrix Y, real colvector probs) {
    real colvector idx
    real matrix Z, P
    idx = ceil(runiform(rows(Y), 1) :* rows(Y))
    Z = rnormal(rows(Y), cols(Y), 0, 1)
    P = Y
    _jumble(P)
    return(sum(Y[idx, .] :+ Z) + sum(P) + sum(rdiscrete(2, 2, probs)))
}
void lp_run_all(
    real colvector OUT_BOOT,
    real matrix OUT_ROW,
    real scalar SUM_S,
    real scalar COND_CNT,
    real scalar LAST_V
) {
    real matrix Y, X
    real colvector probs
    real scalar B, b, u
    B = 120
    Y = J(20, 4, 1.5) :+ (1::20) * (1..4) * 0.125
    probs = (0.2 \ 0.3 \ 0.5)
    OUT_BOOT = J(B, 1, .)
    for (b = 1; b <= B; b++) {
        OUT_BOOT[b] = lp_boot_one(Y, probs)
    }
    X = J(B, 3, 0)
    for (b = 1; b <= B; b++) {
        X[b, 1] = sin(b * 0.13)
        X[b, 2] = cos(b * 0.29)
        X[b, 3] = (mod(b, 7) == 0 ? .a : b * 0.5)
    }
    OUT_ROW = J(B, 3, .)
    SUM_S = 0
    COND_CNT = 0
    for (b = 1; b <= B; b++) {
        u = sum(runiform(2, 1))
        OUT_ROW[b, .] = X[b, .] :+ u
        SUM_S = SUM_S + (mod(b, 2) == 0 ? u : -u)
        if (mod(b, 4) == 0) COND_CNT++
        LAST_V = u
    }
}
void lp_err_order(real scalar n, real colvector out, real scalar acc) {
    real colvector probe
    real scalar i, u
    probe = J(5, 1, 1)
    for (i = 1; i <= n; i++) {
        u = sum(runiform(2, 1))
        acc = acc + u
        if (i == 19) u = u + probe[9999]
        if (i == 47) u = u + probe[8888]
        out[i] = u
    }
}
OUT_BOOT = . ; OUT_ROW = . ; SUM_S = . ; COND_CNT = . ; LAST_V = .
lp_run_all(OUT_BOOT, OUT_ROW, SUM_S, COND_CNT, LAST_V)
st_matrix("m_boot", OUT_BOOT)
st_matrix("m_row", OUT_ROW)
st_numscalar("s_sum", SUM_S)
st_numscalar("s_cnt", COND_CNT)
st_numscalar("s_last", LAST_V)
st_numscalar("s_post_u", runiform(1, 1))
OUT_E = J(64, 1, 0)
ACC_E = 0
end
capture mata: lp_err_order(64, OUT_E, ACC_E)
scalar s_err_rc = _rc
mata:
st_matrix("m_err", OUT_E)
st_numscalar("s_acc_e", ACC_E)
st_numscalar("s_post_err_u", runiform(1, 1))
end
capture scalar lp_done = 1
"#;

    // 1. Always verify 1T vs 4T vs 8T 100% `to_bits()` bit-identity + RNG state in-process.
    let (s1, pl1, _) = run_session_snap(script, 1);
    let (s4, pl4, _) = run_session_snap(script, 4);
    let (s8, pl8, _) = run_session_snap(script, 8);
    assert_eq!(s1.rc, 0);
    assert_eq!(
        s1.scalars.get("s_err_rc"),
        Some(&rustata_stata_test::mata_fuzz::ScalarBitSnap::Float(
            3301.0_f64.to_bits()
        ))
    );
    assert_eq!(pl1, 0);
    if host_processors_max() >= 2 {
        assert!(
            pl4 > 0 && pl8 > 0,
            "expected 4T/8T dispatch: pl4={pl4}, pl8={pl8}"
        );
    }
    assert!(s1.diff(&s4).is_none(), "1T vs 4T diff: {:?}", s1.diff(&s4));
    assert!(s1.diff(&s8).is_none(), "1T vs 8T diff: {:?}", s1.diff(&s8));

    // 2. When `RUSTATA_STATA_MODE=live`, also cross-check against live StataNow/SE 19.5!
    if std::env::var("RUSTATA_STATA_MODE").as_deref() == Ok("live") {
        let case = DiffCase::new("aie158_parallel_live_parity", script)
            .require_scalars([
                scalar_key::scalar("s_sum"),
                scalar_key::scalar("s_cnt"),
                scalar_key::scalar("s_last"),
                scalar_key::scalar("s_post_u"),
                scalar_key::scalar("s_err_rc"),
                scalar_key::scalar("s_acc_e"),
                scalar_key::scalar("s_post_err_u"),
            ])
            .require_matrices(["m_boot", "m_row", "m_err"])
            .timeout_secs(120);
        let stata = LocalStataEngine::from_env().expect("stata-se available in live mode");
        let ref_run = stata.execute_run(&case).expect("stata-se run");
        for threads in ["1", "4", "8"] {
            let rustata = RustataEngine::new().with_env("RUSTATA_THREADS", threads);
            let cand_run = rustata.execute_run(&case).expect("rustata live run");
            if let Err(report) = compare_runs(&case, &ref_run, &cand_run) {
                panic!("live Stata parity failed at RUSTATA_THREADS={threads}:\n{report}");
            }
        }
    }
}

fn find_census_root() -> Option<PathBuf> {
    if let Ok(explicit) = std::env::var("RUSTATA_CENSUS_SOURCES") {
        let p = PathBuf::from(explicit);
        if p.is_dir() {
            return Some(p);
        }
    }
    let home = std::env::var("HOME").ok()?;
    Some(PathBuf::from(home).join(".cache/rustata-census-sources")).filter(|p| p.is_dir())
}

/// Runs `script` with one, four and eight threads side by side: all three must end in the same bits,
/// and one thread must dispatch no loop.
fn assert_same_bits_on_1_4_and_8_threads(label: &str, script: &str) {
    let [(s1, loops1, _), (s4, loops4, _), (s8, loops8, _)] = std::thread::scope(|scope| {
        [1, 4, 8]
            .map(|threads| scope.spawn(move || run_session_snap(script, threads)))
            .map(|run| run.join().expect("session"))
    });
    assert_eq!(s1.rc, 0, "{label} 1T failed");
    assert_eq!(loops1, 0);
    for (threads, snap) in [(4, s4), (8, s8)] {
        let diff = s1.diff(&snap);
        assert!(diff.is_none(), "{label} 1T vs {threads}T diff: {diff:?}");
    }
    eprintln!("{label} parity PASS: parallel loops 4T {loops4}, 8T {loops8}");
}

/// The real `sdid` (placebo, bootstrap and jackknife), when the local census checkout has it.
#[test]
fn mata_parallel_real_sdid_1t_vs_4t_vs_8t() {
    let Some(dir) = find_census_root().map(|root| root.join("pkg_sdid_Clarke")) else {
        eprintln!("skipping real sdid workload parity (census sources not present)");
        return;
    };
    if !dir.join("sdid.ado").is_file() {
        return;
    }
    let script = format!(
        r#"adopath ++ "{}"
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
quietly sdid packs state year treated if state==3 | state>7, vce(placebo) seed(1213) reps(25)
scalar s1_ATT = e(ATT)
scalar s1_se = e(se)
matrix s1_b = e(b)
matrix s1_V = e(V)
matrix s1_tau = e(tau)
quietly sdid packs state year treated2, vce(bootstrap) seed(77) reps(20)
scalar s2_ATT = e(ATT)
scalar s2_se = e(se)
matrix s2_V = e(V)
matrix s2_tau = e(tau)
quietly sdid packs state year treated2, vce(jackknife)
scalar s3_ATT = e(ATT)
scalar s3_se = e(se)
matrix s3_V = e(V)
"#,
        dir.display()
    );
    assert_same_bits_on_1_4_and_8_threads("sdid", &script);
}

/// The real `rdperm` (Canay & Kamat approximate permutation test), when the local census checkout
/// has it.
#[test]
fn mata_parallel_real_rdperm_1t_vs_4t_vs_8t() {
    let Some(dir) =
        find_census_root().map(|root| root.join("pkg_rdperm_CanayKamat/v.4.0.0/rdperm_v400"))
    else {
        eprintln!("skipping real rdperm workload parity (census sources not present)");
        return;
    };
    if !dir.join("rdperm.ado").is_file() {
        return;
    }
    let script = format!(
        r#"adopath ++ "{}"
clear
set seed 2026
set obs 400
gen double z = rnormal()
gen double w1 = 0.4 * z + rnormal()
gen double w2 = -0.2 * z + rnormal()
quietly rdperm z w1 w2, c(0) perm(199)
scalar r1_p = r(pval_joint)
matrix r1_s = r(stat)
matrix r1_pmat = r(pval)
"#,
        dir.display()
    );
    assert_same_bits_on_1_4_and_8_threads("rdperm", &script);
}

fn sdid_style_workload_script(
    n_units: usize,
    n_pre: usize,
    n_post: usize,
    reps: usize,
    fw_iters: usize,
) -> String {
    format!(
        r#"clear all
set seed 20261214
mata:
real colvector sdid_fw_weights(real matrix A, real colvector b, real scalar n_iter) {{
    real scalar n, it, k, idx_min, eta, denom
    real colvector w, grad, d, r, Ad
    real rowvector e
    n = cols(A)
    w = J(n, 1, 1 / n)
    for (it = 1; it <= n_iter; it++) {{
        r = A * w - b
        grad = A' * r
        idx_min = 1
        for (k = 2; k <= n; k++) {{
            if (grad[k] < grad[idx_min]) idx_min = k
        }}
        e = J(1, n, 0)
        e[idx_min] = 1
        d = e' - w
        Ad = A * d
        denom = cross(Ad, Ad)
        if (denom > 1e-12) {{
            eta = -(r' * Ad) / denom
            if (eta < 0) eta = 0
            if (eta > 1) eta = 1
            w = w + eta * d
        }}
    }}
    return(w)
}}

real colvector sdid_bootstrap_reps(real matrix Y0, real matrix Y1, real scalar B, real scalar fw_iters) {{
    real colvector taus, idx, omega, lam, y_tr_pre, y_tr_post
    real matrix Y0_b, Y1_b, A_u, A_t
    real scalar b, n0, t0
    n0 = rows(Y0)
    t0 = cols(Y0)
    taus = J(B, 1, .)
    for (b = 1; b <= B; b++) {{
        idx = ceil(runiform(n0, 1) :* n0)
        Y0_b = Y0[idx, .]
        Y1_b = Y1[idx, .]
        A_u = Y0_b'
        y_tr_pre = mean(Y0_b[1..4, .])'
        y_tr_post = mean(Y1_b[1..4, .])'
        omega = sdid_fw_weights(A_u, y_tr_pre, fw_iters)
        A_t = Y0_b
        lam = sdid_fw_weights(A_t, mean(Y1_b')', fw_iters)
        taus[b] = (mean(y_tr_post) - mean(Y1_b' * omega)) - (y_tr_pre' * lam - (omega' * Y0_b) * lam)
    }}
    return(taus)
}}

real colvector sdid_placebo_reps(real matrix Y0, real matrix Y1, real scalar B, real scalar fw_iters) {{
    real colvector taus, perm, omega, lam, y_tr_pre, y_tr_post
    real matrix Y0_p, Y1_p, Y0_c, Y1_c
    real scalar b, n0
    n0 = rows(Y0)
    taus = J(B, 1, .)
    for (b = 1; b <= B; b++) {{
        perm = unorder(n0)
        Y0_p = Y0[perm, .]
        Y1_p = Y1[perm, .]
        Y0_c = Y0_p[5..n0, .]
        Y1_c = Y1_p[5..n0, .]
        y_tr_pre = mean(Y0_p[1..4, .])'
        y_tr_post = mean(Y1_p[1..4, .])'
        omega = sdid_fw_weights(Y0_c', y_tr_pre, fw_iters)
        lam = sdid_fw_weights(Y0_c, mean(Y1_c')', fw_iters)
        taus[b] = (mean(y_tr_post) - mean(Y1_c' * omega)) - (y_tr_pre' * lam - (omega' * Y0_c) * lam)
    }}
    return(taus)
}}

Y0 = rnormal({n_units}, {n_pre}, 10, 2)
Y1 = rnormal({n_units}, {n_post}, 11, 2)
BOOT_TAUS = sdid_bootstrap_reps(Y0, Y1, {reps}, {fw_iters})
PLAC_TAUS = sdid_placebo_reps(Y0, Y1, {reps}, {fw_iters})
st_matrix("boot_taus", BOOT_TAUS)
st_matrix("plac_taus", PLAC_TAUS)
st_numscalar("boot_se", sqrt(variance(BOOT_TAUS)))
st_numscalar("plac_se", sqrt(variance(PLAC_TAUS)))
st_numscalar("post_u", runiform(1, 1))
st_strscalar("post_rng", rseed())
end
"#
    )
}

#[test]
fn mata_parallel_sdid_style_bootstrap_and_placebo_bit_identical() {
    let script = sdid_style_workload_script(24, 16, 6, 40, 12);
    let (s1, pl1, _) = run_session_snap(&script, 1);
    let (s4, pl4, it4) = run_session_snap(&script, 4);
    let (s8, pl8, it8) = run_session_snap(&script, 8);
    assert_eq!(s1.rc, 0);
    assert_eq!(pl1, 0);
    if host_processors_max() >= 2 {
        assert_eq!(
            pl4, 2,
            "expected both bootstrap & placebo loops to parallelize on 4T"
        );
        assert!(
            (64..=80).contains(&it4),
            "expected 4T parallel iters after pilot in 64..=80, got {it4}"
        );
        assert_eq!(
            pl8, 2,
            "expected both bootstrap & placebo loops to parallelize on 8T"
        );
        assert!(
            (64..=80).contains(&it8),
            "expected 8T parallel iters after pilot in 64..=80, got {it8}"
        );
    }
    assert!(s1.diff(&s4).is_none(), "1T vs 4T diff: {:?}", s1.diff(&s4));
    assert!(s1.diff(&s8).is_none(), "1T vs 8T diff: {:?}", s1.diff(&s8));
}

/// Release speedup benchmark measuring `1T` vs `4T` vs `8T` wall-time on a high-iteration
/// `sdid`-style bootstrap + placebo workload (400 bootstrap + 400 placebo Frank-Wolfe simplex
/// replications on a 60x30 panel) while asserting 100% `to_bits()` bit-identity and identical
/// post-run `mt64` RNG state.
///
/// Run with:
/// `cargo test --release -p rustata-stata-test --test mata_lang_parity mata_parallel_sdid_style_benchmark_1t_4t_8t -- --ignored --nocapture`
#[test]
#[ignore]
fn mata_parallel_sdid_style_benchmark_1t_4t_8t() {
    let script = sdid_style_workload_script(60, 24, 8, 400, 35);
    // Warm up once at 1T and 8T.
    let (ref_snap, _, _) = run_session_snap(&script, 1);
    assert_eq!(ref_snap.rc, 0);
    let _ = run_session_snap(&script, 8);

    let mut timings = Vec::new();
    for procs in [1usize, 4, 8] {
        let mut best_ms = f64::INFINITY;
        let mut last_pl = 0u64;
        let mut last_it = 0u64;
        for _ in 0..3 {
            let t0 = Instant::now();
            let (snap, pl, it) = run_session_snap(&script, procs);
            let ms = t0.elapsed().as_secs_f64() * 1000.0;
            assert_eq!(snap.rc, 0);
            assert!(
                ref_snap.diff(&snap).is_none(),
                "1T vs {procs}T bit-identity mismatch: {:?}",
                ref_snap.diff(&snap)
            );
            best_ms = best_ms.min(ms);
            last_pl = pl;
            last_it = it;
        }
        timings.push((procs, best_ms, last_pl, last_it));
    }
    let t1 = timings[0].1;
    println!(
        "\n=== AIE-158 SDID-style Bootstrap+Placebo (400+400 reps, 60x32 panel, 35 FW iters) ==="
    );
    for (procs, ms, pl, it) in &timings {
        println!(
            "  {procs}T: {ms:8.2} ms  (speedup = {:5.2}x, par_loops={pl}, par_iters={it}, to_bits=IDENTICAL)",
            t1 / *ms
        );
    }
}

const RLIMIT_VMEM_CHILD_ENV: &str = "RUSTATA_AIE158_RLIMIT_VMEM_CHILD";

const RLIMIT_VMEM_SCRIPT: &str = r#"
clear all
set seed 20261214
mata:
real scalar f_coal_30k(real scalar n) {
    real colvector out
    real scalar i, k
    out = J(32, 1, 0)
    for (i = 1; i <= 32; i++) {
        for (k = 1; k <= n; k++) out[i] = k
    }
    return(out[1])
}
real matrix f_mat_red_vmem(real matrix X, real colvector u) {
    real matrix S
    real scalar i, n
    n = rows(X)
    S = J(cols(X), cols(X), 0)
    for (i = 1; i <= n; i++) {
        S = S + (u[i]^2 + sum(runiform(1, 1)) * 0) * (X[i, .]' * X[i, .])
    }
    return(S)
}
real scalar f_live_vmem(real scalar n) {
    real matrix last
    real colvector out
    real scalar i
    out = J(n, 1, 0)
    for (i = 1; i <= n; i++) {
        last = J(128, 256, i * 0.5)
        out[i] = last[1, 1] + sum(runiform(1, 1))
    }
    return(sum(last) + sum(out))
}
real scalar f_ptr_and_assoc_vmem(real scalar n) {
    pointer rowvector P
    transmorphic A
    real rowvector key
    real colvector out
    real scalar i
    out = J(n, 1, 0)
    key = J(1, 16384, 1)
    for (i = 1; i <= n; i++) {
        P = J(1, 32768, NULL)
        A = asarray_create("real", 16384)
        asarray(A, key, i)
        out[i] = cols(P) + asarray(A, key)
    }
    return(sum(out) + cols(P) + asarray(A, key))
}
R1 = f_coal_30k(30000)
X = rnormal(200, 120, 0, 1)
U = rnormal(200, 1, 0, 1)
S = f_mat_red_vmem(X, U)
R3 = f_live_vmem(128)
R4 = f_ptr_and_assoc_vmem(128)
st_numscalar("out_r1", R1)
st_numscalar("out_s", sum(S))
st_numscalar("out_r3", R3 + R4)
st_strscalar("out_rng", rseed())
end
"#;

#[test]
fn mata_parallel_ulimit_v_bounded_capture_memory_child() {
    if std::env::var_os(RLIMIT_VMEM_CHILD_ENV).is_none() {
        return;
    }
    let (snap, par_loops, _) = run_session_snap(RLIMIT_VMEM_SCRIPT, 4);
    assert_eq!(snap.rc, 0, "ulimit -v child must complete with rc=0");
    let bits = |k: &str| match snap.scalars.get(k) {
        Some(rustata_stata_test::mata_fuzz::ScalarBitSnap::Float(b)) => format!("{b:016x}"),
        other => panic!("unexpected scalar {k}: {other:?}"),
    };
    println!(
        "AIE158_VMEM_CHILD par_loops={} r1={} s={} r3={} rng={}",
        par_loops,
        bits("out_r1"),
        bits("out_s"),
        bits("out_r3"),
        snap.rng_state
    );
}

/// Under a tight virtual memory cap (`ulimit -v 786432` = 768 MiB
/// with 4 threads), repeated 30k overwrites, large matrix reductions (`200 * 115 KiB`), and large
/// live-out matrices (`128 * 256 KiB`) NEVER abort with SIGABRT and match 1T `to_bits()`.
#[cfg(unix)]
#[test]
fn mata_parallel_ulimit_v_bounded_capture_memory() {
    use std::os::unix::process::ExitStatusExt;

    let (ref_snap, _, _) = run_session_snap(RLIMIT_VMEM_SCRIPT, 1);
    assert_eq!(ref_snap.rc, 0);
    let ref_bits = |k: &str| match ref_snap.scalars.get(k) {
        Some(rustata_stata_test::mata_fuzz::ScalarBitSnap::Float(b)) => format!("{b:016x}"),
        other => panic!("unexpected ref scalar {k}: {other:?}"),
    };
    let expected = format!(
        "r1={} s={} r3={} rng={}",
        ref_bits("out_r1"),
        ref_bits("out_s"),
        ref_bits("out_r3"),
        ref_snap.rng_state
    );

    let exe = std::env::current_exe().expect("test binary path");
    let output = std::process::Command::new("bash")
        .arg("-c")
        .arg(
            "ulimit -v 786432 && exec \"$0\" --exact mata_parallel_parity::mata_parallel_ulimit_v_bounded_capture_memory_child --nocapture --test-threads=1",
        )
        .arg(&exe)
        .env(RLIMIT_VMEM_CHILD_ENV, "1")
        .env("MALLOC_ARENA_MAX", "1")
        .output()
        .expect("spawn ulimit -v child");
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert_eq!(
        output.status.signal(),
        None,
        "ulimit -v child killed by signal: {:?}\nstdout:\n{stdout}\nstderr:\n{stderr}",
        output.status
    );
    assert!(
        output.status.success(),
        "ulimit -v child failed: {:?}\nstdout:\n{stdout}\nstderr:\n{stderr}",
        output.status
    );
    let line = stdout
        .lines()
        .find_map(|l| l.find("AIE158_VMEM_CHILD ").map(|at| &l[at..]))
        .unwrap_or_else(|| panic!("missing AIE158_VMEM_CHILD marker:\n{stdout}\n{stderr}"));
    assert!(
        line.contains(&expected),
        "ulimit -v 4T output diverged from 1T!\nexpected: {expected}\ngot:      {line}"
    );
}

/// `rseed()` under `set rng mt64s` and foreign state codes (`"XAA..."`)
/// retains the exact serial behavior (separate `parallel_rng_snapshot`/`restore` seam).
#[test]
fn mata_parallel_rseed_mt64s_and_foreign_state_unchanged() {
    let script = r#"
clear all
set rng mt64s
capture mata: S1 = rseed()
scalar rc_mt64s = _rc
set rng mt64
set seed 12345
capture mata: rseed("XAA00000000000000000000000000000000000000000000000000000000000000")
scalar rc_foreign_set = _rc
capture mata: U_BAD = runiform(1, 1)
scalar rc_foreign_draw = _rc
"#;
    let (s1, _, _) = run_session_snap(script, 1);
    let (s4, _, _) = run_session_snap(script, 4);
    assert_eq!(
        s1.scalars.get("rc_mt64s"),
        Some(&rustata_stata_test::mata_fuzz::ScalarBitSnap::Float(
            0.0_f64.to_bits()
        )),
        "set rng mt64s + rseed() must return rc=0"
    );
    assert_eq!(
        s1.scalars.get("rc_foreign_set"),
        Some(&rustata_stata_test::mata_fuzz::ScalarBitSnap::Float(
            3300.0_f64.to_bits()
        )),
        "rseed(invalid state code) must be r(3300)"
    );
    assert_eq!(
        s1.scalars.get("rc_foreign_draw"),
        Some(&rustata_stata_test::mata_fuzz::ScalarBitSnap::Float(
            0.0_f64.to_bits()
        )),
        "the draw after a refused rseed must succeed"
    );
    assert!(s1.diff(&s4).is_none(), "1T vs 4T diff: {:?}", s1.diff(&s4));
}

/// Tiny loops stay serial without pool thrash, and `.ado`-tagged
/// `execution_trace` counts/entries are 100% identical across `1T`, `4T`, and `8T`.
#[test]
fn mata_parallel_threshold_and_ado_execution_trace_parity() {
    let dir = tempfile::tempdir().expect("tempdir");
    let ado_path = dir.path().join("mytr_aie158.ado");
    std::fs::write(
        &ado_path,
        r#"program define mytr_aie158
    mata: mytr_aie158_entry()
end
mata:
real scalar mytr_aie158_helper(real scalar x) {
    return(sum(sin(J(1, 128, x)) :+ sqrt(abs(J(1, 128, x)) :+ 1)))
}
void mytr_aie158_entry() {
    real colvector x, out
    real scalar i, rep
    x = (1::128) :* 0.1
    out = J(rows(x), 1, 0)
    for (rep = 1; rep <= 3; rep++) {
        for (i = 1; i <= rows(x); i++) {
            out[i] = mytr_aie158_helper(x[i]) + mytr_aie158_helper(x[i] + 1)
        }
    }
    st_numscalar("tr_sum", sum(out))
}
end
"#,
    )
    .expect("write ado");

    let script = format!("adopath ++ \"{}\"\nmytr_aie158\n", dir.path().display());
    let run_with_trace = |procs: usize| {
        let mut s = StataSession::new(dir.path());
        let _ = s.set_processors(procs);
        s.mata_vm_mut().set_engine_mode(MataEngineMode::Bytecode);
        s.mata_vm_mut().set_collect_counters(true);
        s.run_script(&script).expect("mytr_aie158 succeeds");
        let snap = SessionBitSnap::capture(&s, s.last_rc());
        let trace: Vec<(String, String)> = s
            .execution_trace()
            .iter()
            .map(|e| (e.name.clone(), e.source_sha256.clone()))
            .collect();
        (snap, trace, s.mata_vm().exec_counters().parallel_loops)
    };

    let (s1, t1, pl1) = run_with_trace(1);
    let (s4, t4, pl4) = run_with_trace(4);
    let (s8, t8, pl8) = run_with_trace(8);
    assert_eq!(pl1, 0);
    if host_processors_max() >= 2 {
        assert!(
            pl4 > 0 && pl8 > 0,
            "expected mytr_aie158 to dispatch in parallel"
        );
    }
    assert!(s1.diff(&s4).is_none());
    assert!(s1.diff(&s8).is_none());
    assert_eq!(
        t1, t4,
        "execution_trace must be 100% identical between 1T and 4T"
    );
    assert_eq!(
        t1, t8,
        "execution_trace must be 100% identical between 1T and 8T"
    );
}
