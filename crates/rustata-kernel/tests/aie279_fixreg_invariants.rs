//! Two properties of the vendored `fixreg-core` solver that no live golden can pin.
//!
//! Stata stops with r(3498) on the overflowed designs below, and the vendored copy's own unit tests do
//! not build in this repository, so both are checked here through a session.

use std::sync::{Mutex, MutexGuard, PoisonError};

use rustata_kernel::session::StataSession;

/// Held by every test here: the solver keeps one worker per calling thread, and
/// [`kept_worker_survives_floating_point_exceptions`] counts the workers of the whole process.
fn serial() -> MutexGuard<'static, ()> {
    static LOCK: Mutex<()> = Mutex::new(());
    LOCK.lock().unwrap_or_else(PoisonError::into_inner)
}

fn run(session: &mut StataSession, script: &str) {
    if let Err(err) = session.run_script(script) {
        panic!("{err}\n--- script ---\n{script}");
    }
}

/// 10 groups of 4 rows. `inf` overflows to an infinity when it is demeaned by `id`, `nan2` to
/// infinity minus infinity when it is demeaned by `id` and `id2`; the fit drops both. `y0` is
/// orthogonal to everything within `id`, so its residual is the outcome column itself.
const OVERFLOW: &str = r"
clear
set obs 40
gen int id = 1 + floor((_n - 1) / 4)
gen int tm = 1 + mod(_n - 1, 4)
gen int id2 = cond(_n == 4 | _n == 8, 1, 2 + mod(_n, 5))
gen double x1 = cond(tm == 1 | tm == 3, 1, -1)
gen double z1 = cond(tm == 1 | tm == 2, 1, -1)
gen double z2 = cond(id <= 5, 1, -1) * cond(tm == 1 | tm == 4, 1, -1)
gen double y0 = cond(inlist(id, 1, 2, 6, 7), 1, cond(inlist(id, 5, 10), 0, -1)) * cond(tm == 1 | tm == 4, 1, -1)
gen double en1 = 0.8 * z1 + 0.2 * z2
gen double en = en1 + 0.3 * sin(7 * _n)
gen double y1 = en + cos(3 * _n)
gen double inf = 0
replace inf = 8e307 in 1/3
replace inf = -8e307 in 4
gen double nan2 = 0
replace nan2 = 8e307 in 1/3
replace nan2 = -8e307 in 5/7
";

/// A combination of row columns that picks a single one is read, not summed, but 0 times an
/// infinity or a NaN in another column still has to make the whole combination NaN.
#[test]
fn overflowed_dropped_column_leaves_no_usable_variance() {
    let _serial = serial();
    let mut session = StataSession::new(".");
    run(&mut session, OVERFLOW);

    // The same design without the overflowed column is an ordinary fit.
    run(
        &mut session,
        "ivreghdfe y1 (en = z1 z2), absorb(id) robust\n\
         assert e(rankV) == 1 & e(rankS) == 2 & e(idstat) > 30 & e(idp) < 1e-6 & e(rss) < .\n",
    );
    for fit in [
        // Zero coefficients: the residual is the outcome column.
        "ivreghdfe y0 x1 (en1 inf = z1 z2), absorb(id) robust",
        "ivreghdfe y0 x1 (en1 inf = z1 z2), absorb(id) cluster(id)",
        // No exogenous regressor left: the rank test combines single columns only.
        "ivreghdfe y1 (en = z1 z2 inf), absorb(id) robust",
        "ivreghdfe y1 (en = z1 z2 nan2), absorb(id id2) robust",
    ] {
        run(
            &mut session,
            &format!(
                "{fit}\n\
                 assert e(rss) == . & e(j) == .\n\
                 assert e(rankV) == 0 & e(rankS) == 0\n\
                 assert e(idstat) == 0 & e(idp) == 1 & e(widstat) == 0\n"
            ),
        );
    }
}

/// Ids of this process's live one-worker solver threads.
#[cfg(target_os = "linux")]
fn solver_workers() -> std::collections::BTreeSet<u64> {
    std::fs::read_dir("/proc/self/task")
        .expect("list threads")
        .filter_map(Result::ok)
        // A thread that ends while the list is read has no name any more.
        .filter(|t| {
            std::fs::read_to_string(t.path().join("comm")).is_ok_and(|c| c.trim() == "fixreg-0")
        })
        .filter_map(|t| t.file_name().to_str()?.parse().ok())
        .collect()
}

/// The solver replaces its kept worker when the caller's floating-point control state changes. The
/// MXCSR also holds sticky flags of past exceptions, which must not count as a change.
///
/// Every exception gets a thread of its own, so its flag is not already set by an earlier one, and
/// neither the worker nor the flags depend on the tests that ran before. The sixth flag, for an
/// inexact result, is set by the first fit.
#[cfg(target_os = "linux")]
#[test]
fn kept_worker_survives_floating_point_exceptions() {
    use std::hint::black_box;
    type Operation = fn() -> f64;

    let _serial = serial();
    // Native operations: the expression evaluator catches a zero divisor or a negative square root
    // before the processor sees it, so no Stata statement raises the last two.
    let operations: [(&str, Operation); 5] = [
        ("denormal operand", || black_box(1e-315) * black_box(2.0)),
        ("underflow", || black_box(1e-200) * black_box(1e-150)),
        ("overflow", || black_box(1e200) * black_box(1e200)),
        ("division by zero", || black_box(1.0) / black_box(0.0)),
        ("invalid operation", || black_box(0.0) / black_box(0.0)),
    ];
    for (exception, operation) in operations {
        std::thread::spawn(move || {
            let before = solver_workers();
            let new_workers =
                || -> Vec<u64> { solver_workers().difference(&before).copied().collect() };
            let mut session = StataSession::new(".");
            run(
                &mut session,
                "set obs 40\n\
                 gen int f = 1 + mod(_n - 1, 4)\n\
                 gen double x = _n\n\
                 gen double y = mod(_n * 7, 11)\n\
                 reghdfe y x, absorb(f)\n",
            );
            let kept = new_workers();
            assert_eq!(kept.len(), 1, "one worker for the first fit: {kept:?}");

            black_box(operation());
            run(&mut session, "reghdfe y x, absorb(f)\n");
            assert_eq!(
                new_workers(),
                kept,
                "the worker was replaced after: {exception}"
            );
        })
        .join()
        .unwrap_or_else(|panic| std::panic::resume_unwind(panic));
    }
}
