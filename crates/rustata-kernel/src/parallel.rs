//! Multi-core CPU parallelism runtime (free Stata/MP scaling).
//!
//! Design invariants:
//! - **Single-owner processor control:** Every session carries `processors` in `1..=processors_max`
//!   (initialized from `RUSTATA_THREADS` -> `RAYON_NUM_THREADS` -> `available_parallelism()`, or
//!   explicit `--threads` / `set processors`).
//! - **Zero global pool pollution & bounded worker count:** Parallel kernels execute ONLY inside a
//!   bounded single-slot cached `rayon::ThreadPool` via [`try_run_in_pool`]. If `threads <= 1` or
//!   thread-pool creation fails (e.g. under tight `RLIMIT_NPROC`), [`try_run_in_pool`] returns
//!   `None` and callers fall back to genuine serial code — never touching Rayon's global pool or
//!   mutating `faer`'s global parallelism (which stays pinned to `Par::Seq`).
//! - **Deterministic reductions & tie-breaking:** Every parallel sorting, grouping, wrangling, and
//!   column-summary reduction either preserves exact tie order (`(key, row_idx)` / stable merge) or
//!   combines fixed-size [`CHUNK_SIZE`] chunks in ascending chunk order so results are bit-identical
//!   across `threads = 2, 4, 8, ...` (except wide `faer` QR, which can vary at ~1e-14 across core
//!   counts).
//! - **WASM cleanliness:** Under `target_arch = "wasm32"`, all entrypoints compile with zero `rayon`
//!   dependency and execute synchronously on the single thread.

#[cfg(not(target_arch = "wasm32"))]
use std::sync::{Arc, Mutex, OnceLock};

#[cfg(not(target_arch = "wasm32"))]
mod busy;
#[cfg(not(target_arch = "wasm32"))]
pub(crate) use busy::{is_worth_threads, leaves_room_for};

/// The browser has one thread.
#[cfg(target_arch = "wasm32")]
pub(crate) fn is_worth_threads(_amount: usize, _limit: usize) -> bool {
    false
}

/// Fixed chunk size for deterministic chunk-ordered reductions (aligned with `fixreg-core`).
pub(crate) const CHUNK_SIZE: usize = 16_384;

// The limits of light work are asked with [`is_worth_threads`], which raises them while other
// programs use the processors.

/// Row threshold above which parallel sorting activates when `threads > 1`.
pub(crate) const PARALLEL_SORT_THRESHOLD: usize = 32_768;

/// Cell (`n_obs * n_vars`) threshold above which parallel row permutation activates.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) const PARALLEL_PERMUTE_CELL_THRESHOLD: usize = 200_000;

/// Row threshold above which parallel `group_rows_sorted` activates.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) const PARALLEL_GROUP_THRESHOLD: usize = 32_768;

/// Row threshold above which parallel `collapse` group reductions activate.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) const PARALLEL_COLLAPSE_THRESHOLD: usize = 32_768;

/// Cell threshold above which parallel `merge` column gathers activate.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) const PARALLEL_MERGE_CELL_THRESHOLD: usize = 200_000;

/// Row threshold above which parallel `egen` group reductions activate.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) const PARALLEL_EGEN_THRESHOLD: usize = 32_768;

/// Row threshold above which within-column chunked summary/histogram scans activate.
pub(crate) const PARALLEL_SUMMARY_ROW_THRESHOLD: usize = 262_144;

/// Row threshold for tall-skinny parallel OLS (centering, Gram-Schmidt, TSQR, residual pass).
pub(crate) const PARALLEL_OLS_ROW_THRESHOLD: usize = 32_768;

/// Row threshold above which pure `BoundNumExpr` evaluations (`generate`, `replace`, `egen`, `if`)
/// parallelize across fixed chunks via `try_run_in_pool`.
pub(crate) const PARALLEL_EXPR_THRESHOLD: usize = 32_768;

/// Maximum logical CPUs available on this host (`1` on `wasm32`).
#[must_use]
pub fn host_processors_max() -> usize {
    #[cfg(target_arch = "wasm32")]
    {
        1
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        std::thread::available_parallelism()
            .map(std::num::NonZeroUsize::get)
            .unwrap_or(1)
            .max(1)
    }
}

/// Resolve the default session processor count from environment variables:
/// `RUSTATA_THREADS` takes precedence over `RAYON_NUM_THREADS`, falling back to `max`.
#[must_use]
pub fn default_processors_from_env(max: usize) -> usize {
    let max = max.max(1);
    #[cfg(target_arch = "wasm32")]
    {
        let _ = max;
        1
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        for key in ["RUSTATA_THREADS", "RAYON_NUM_THREADS"] {
            if let Ok(raw) = std::env::var(key)
                && let Ok(n) = raw.trim().parse::<usize>()
                && n >= 1
            {
                return n.clamp(1, max);
            }
        }
        max
    }
}

#[cfg(not(target_arch = "wasm32"))]
type CachedPoolSlot = Mutex<Option<(usize, Arc<rayon::ThreadPool>)>>;

#[cfg(not(target_arch = "wasm32"))]
static CACHED_POOL: OnceLock<CachedPoolSlot> = OnceLock::new();

/// The pool of `threads` workers, which lasts until another size is asked for.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn cached_pool(threads: usize) -> Option<Arc<rayon::ThreadPool>> {
    if threads <= 1 {
        return None;
    }
    let slot = CACHED_POOL.get_or_init(|| Mutex::new(None));
    let mut guard = slot
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let cached = |size: usize| guard.as_ref().filter(|(cached, _)| *cached == size);
    if let Some((_, pool)) = cached(threads) {
        return Some(Arc::clone(pool));
    }
    // This reads several files, so only when the pool of the last call does not fit.
    let max = host_processors_max();
    if max <= 1 {
        return None;
    }
    let clamped = threads.clamp(2, max);
    if let Some((_, pool)) = cached(clamped) {
        return Some(Arc::clone(pool));
    }
    // Drop any previous pool before building a new size so OS worker counts never accumulate
    // quadratically across `set processors` changes.
    *guard = None;
    let builder = rayon::ThreadPoolBuilder::new()
        .num_threads(clamped)
        .thread_name(move |idx| format!("rustata-mp-{clamped}-{idx}"))
        // They also run whole commands (`runtime::repetitions`), which need more than the usual 2 MB.
        .stack_size(16 << 20)
        .exit_handler(|_| crate::heap::release_heap_of_ending_thread());
    // Darwin's RLIMIT_NPROC counts processes only. Exercise Rayon's actual
    // spawn error path in the isolated fallback test, never in a shipped build.
    #[cfg(all(test, target_os = "macos"))]
    let result = if mata_parallel_parity::reject_workers() {
        builder
            .spawn_handler(|_| {
                mata_parallel_parity::SPAWN_ATTEMPTED
                    .store(true, std::sync::atomic::Ordering::Relaxed);
                Err(std::io::Error::from_raw_os_error(libc::EAGAIN))
            })
            .build()
    } else {
        builder.build()
    };
    #[cfg(not(all(test, target_os = "macos")))]
    let result = builder.build();
    let pool = result.ok().map(Arc::new)?;
    *guard = Some((clamped, Arc::clone(&pool)));
    Some(pool)
}

/// Runs `f` once on every thread of the cached pool, as soon as it has nothing else to do. Does not
/// wait for them.
#[cfg(all(target_os = "linux", target_env = "gnu"))]
pub(crate) fn on_every_worker(f: fn()) {
    if let Some(slot) = CACHED_POOL.get() {
        let guard = slot
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some((_, pool)) = guard.as_ref() {
            pool.spawn_broadcast(move |_| f());
        }
    }
}

/// Drop any cached worker pool (called when resetting a session to `set processors 1`).
pub(crate) fn clear_cached_pool() {
    #[cfg(not(target_arch = "wasm32"))]
    if let Some(slot) = CACHED_POOL.get() {
        let mut guard = slot
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        *guard = None;
    }
}

/// Execute `f` inside a bounded cached `rayon::ThreadPool` of `threads` workers.
///
/// Returns `None` if `threads <= 1`, the host has only 1 CPU, or thread-pool creation fails
/// (for instance under a strict `RLIMIT_NPROC`). Callers MUST run a genuinely serial fallback
/// when `None` is returned rather than invoking Rayon parallel iterators on the global pool.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn try_run_in_pool<R: Send>(threads: usize, f: impl FnOnce() -> R + Send) -> Option<R> {
    // A thread of the pool that runs a whole command shares the work with the others.
    if threads > 1 && rayon::current_thread_index().is_some() {
        return Some(f());
    }
    let pool = cached_pool(threads)?;
    Some(pool.install(f))
}

/// `len` cells that several threads fill in blocks of up to `N`: `fill` gets the place of its first
/// cell and the cells, which are all `empty`. Also returns the sum of what `fill` returns. `None`
/// like [`try_run_in_pool`].
///
/// The threads that fill the new memory are the first to touch it. One thread that cleared it
/// before would take longer than several need for cheap cells.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn collect_blocks<T: Copy + Send + Sync, S, const N: usize>(
    threads: usize,
    len: usize,
    empty: T,
    state: impl Fn() -> S + Send + Sync,
    fill: impl Fn(&mut S, usize, &mut [T]) -> usize + Send + Sync,
) -> Option<(Vec<T>, usize)> {
    use rayon::prelude::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    /// Adds what one thread has counted to the total when the thread is done.
    struct Tally<'a> {
        total: &'a AtomicUsize,
        count: usize,
    }
    impl Drop for Tally<'_> {
        fn drop(&mut self) {
            self.total.fetch_add(self.count, Ordering::Relaxed);
        }
    }

    let total = AtomicUsize::new(0);
    let mut cells = try_run_in_pool(threads, || {
        let blocks: Vec<[T; N]> = (0..len.div_ceil(N))
            .into_par_iter()
            .with_min_len((CHUNK_SIZE / N).max(1))
            .map_init(
                || {
                    let total = &total;
                    (Tally { total, count: 0 }, state())
                },
                |(tally, state), block| {
                    let mut cells = [empty; N];
                    let start = block * N;
                    tally.count += fill(state, start, &mut cells[..(len - start).min(N)]);
                    cells
                },
            )
            .collect();
        blocks.into_flattened()
    })?;
    cells.truncate(len);
    Some((cells, total.into_inner()))
}

/// Calls `f` for every task, on several of the `threads` workers if there is more than one task.
/// The tasks run in any order and at the same time, so none may need the result of another.
/// Without a pool (see [`try_run_in_pool`]) and in the browser they run one after the other.
#[cfg_attr(target_arch = "wasm32", allow(unused_mut, unused_variables))]
pub(crate) fn for_each_task<T: Send>(threads: usize, mut tasks: Vec<T>, f: impl Fn(T) + Sync) {
    #[cfg(not(target_arch = "wasm32"))]
    if tasks.len() > 1 {
        use rayon::prelude::*;
        try_run_in_pool(threads, || {
            let tasks = std::mem::take(&mut tasks);
            tasks.into_par_iter().with_max_len(1).for_each(&f);
        });
    }
    // What the pool did not take.
    tasks.into_iter().for_each(f);
}

#[cfg(all(test, unix))]
mod mata_parallel_parity {
    //! Serial fallback after a Rayon worker fails to start. Kept in the kernel
    //! test binary so the macOS spawn failure cannot enter production builds.
    use crate::{StataScalar, StataSession};
    use rustata_mata::MataEngineMode;
    #[cfg(target_os = "macos")]
    use std::sync::atomic::{AtomicBool, Ordering};

    #[cfg(target_os = "macos")]
    pub(super) static SPAWN_ATTEMPTED: AtomicBool = AtomicBool::new(false);

    #[cfg(target_os = "macos")]
    pub(super) fn reject_workers() -> bool {
        std::env::var_os(RLIMIT_NPROC_CHILD_ENV).is_some()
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
// The adaptive pilot can run the short loop entirely in serial on fast
// hosts. Also exercise a loop large enough to require worker creation.
real colvector f_heavy(real scalar n) {
    real colvector out
    real scalar i
    out = J(n, 1, .)
    for (i = 1; i <= n; i++) {
        out[i] = sum(runiform(1024, 1)) + sum(rnormal(256, 1, 0, 1))
    }
    return(out)
}
LONG = f_heavy(256)
st_numscalar("out_long", sum(LONG))
end
"#;

    fn snapshot(processors: usize) -> String {
        let dir = tempfile::tempdir().unwrap();
        let mut session = StataSession::new(dir.path());
        let _ = session.set_processors(processors);
        session
            .mata_vm_mut()
            .set_engine_mode(MataEngineMode::Bytecode);
        session.mata_vm_mut().set_collect_counters(true);
        session.run_script(RLIMIT_PARITY_SCRIPT).unwrap();
        assert_eq!(session.last_rc(), 0);
        assert_eq!(session.mata_vm().exec_counters().parallel_loops, 0);
        let bits = |key: &str| match session.scalar(key) {
            Some(StataScalar::Float(value)) => value.to_bits(),
            other => panic!("unexpected scalar {key}: {other:?}"),
        };
        format!(
            "sum={:016x} first={:016x} last={:016x} long={:016x} rng={}",
            bits("out_sum"),
            bits("out_first"),
            bits("out_last"),
            bits("out_long"),
            session.rng_state().state_code()
        )
    }

    #[test]
    fn mata_parallel_rlimit_nproc_serial_fallback_child() {
        if std::env::var_os(RLIMIT_NPROC_CHILD_ENV).is_none() {
            return;
        }
        let payload = snapshot(4);
        #[cfg(target_os = "macos")]
        assert!(SPAWN_ATTEMPTED.load(Ordering::Relaxed));
        println!("AIE158_RLIMIT_CHILD {payload}");
    }

    /// Keep the OS limit on all Unix hosts. Darwin additionally injects EAGAIN
    /// at worker creation because its process limit does not apply to pthreads.
    #[test]
    fn mata_parallel_rlimit_nproc_serial_fallback() {
        use std::os::unix::process::ExitStatusExt;
        let expected_payload = snapshot(1);
        let exe = std::env::current_exe().expect("test binary path");
        let output = std::process::Command::new("bash")
        .arg("-c")
        .arg(
            "ulimit -u 1 && exec \"$0\" --exact parallel::mata_parallel_parity::mata_parallel_rlimit_nproc_serial_fallback_child --nocapture --test-threads=1",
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
        assert_eq!(line, format!("AIE158_RLIMIT_CHILD {expected_payload}"));
    }
}
