//! Acceptance tests for the kernel seams the workbench builds on:
//! graphics dispatch, cooperative cancellation (mid-solver and mid-Mata), and workspace-root
//! confinement of every path an evaluated command reaches.

use std::fs;
use std::path::Path;
use std::sync::mpsc;
use std::thread;
use std::time::Duration;

use rustata_kernel::commands::graphics::{GRAPHICS_STUB_MESSAGE, GRAPHICS_STUB_RC};
use rustata_kernel::{
    CancelToken, INTERRUPTED_RC, PlotKind, SessionError, StataSession, WORKSPACE_DENIED_PREFIX,
    WORKSPACE_DENIED_RC, WorkspaceRootPolicy,
};
use tempfile::tempdir;

/// Run `job` on a thread with the protocol worker's stack size, failing (instead of hanging)
/// when it does not finish within `limit`.
fn run_with_deadline<T: Send + 'static>(
    limit: Duration,
    job: impl FnOnce() -> T + Send + 'static,
) -> T {
    let (tx, rx) = mpsc::channel();
    thread::Builder::new()
        .stack_size(64 * 1024 * 1024)
        .spawn(move || {
            let _ = tx.send(job());
        })
        .unwrap();
    match rx.recv_timeout(limit) {
        Ok(value) => value,
        Err(mpsc::RecvTimeoutError::Timeout) => panic!("job did not finish within {limit:?}"),
        Err(mpsc::RecvTimeoutError::Disconnected) => panic!("job panicked (see its output)"),
    }
}

fn eval_output(session: &mut StataSession, code: &str) -> String {
    session
        .run_script(code)
        .unwrap_or_else(|err| panic!("{code}: {err}"))
        .output
}

// ---------------------------------------------------------------------------------------------
// 1. Graphics dispatch
// ---------------------------------------------------------------------------------------------

#[test]
fn graphics_commands_reach_the_graphics_module_through_the_runtime() {
    let dir = tempdir().unwrap();
    let mut session = StataSession::new(dir.path());
    session
        .run_script("set obs 5\ngenerate x = _n\ngenerate y = 2*x + 1\n")
        .unwrap();

    // Abbreviations, plottype shorthands and every implemented graph command route to
    // `commands::graphics` and record a PlotSpec.
    for (command, kind, shown) in [
        ("twoway scatter y x", PlotKind::Twoway, "twoway scatter y x"),
        ("tw scatter y x", PlotKind::Twoway, "twoway scatter y x"),
        ("scatter y x", PlotKind::Twoway, "twoway scatter y x"),
        ("sc y x", PlotKind::Twoway, "twoway scatter y x"),
        ("line y x", PlotKind::Twoway, "twoway line y x"),
        ("connected y x", PlotKind::Twoway, "twoway connected y x"),
        (
            "graph twoway scatter y x",
            PlotKind::Twoway,
            "twoway scatter y x",
        ),
        (
            "histogram x, bin(2)",
            PlotKind::Histogram,
            "histogram x, bin(2)",
        ),
        ("binscatter y x", PlotKind::Binscatter, "binscatter y x"),
    ] {
        let before = session.plots().len();
        session
            .eval(command)
            .unwrap_or_else(|err| panic!("{command}: {err}"));
        assert_eq!(session.plots().len(), before + 1, "{command}");
        let plot = session.latest_plot().unwrap();
        assert_eq!(plot.kind, kind, "{command}");
        assert_eq!(plot.command.as_deref(), Some(shown), "{command}");
        assert!(plot.svg.as_deref().is_some_and(|svg| svg.contains("<svg")));
    }
    session.eval("graph export fig.svg").unwrap();
    assert!(dir.path().join("fig.svg").is_file());
    assert_eq!(session.eval("coefplot").unwrap_err().rc(), 301);

    // Graph families without an implementation keep the distinct graphics diagnostic.
    let err = session.eval("graph describe").unwrap_err();
    assert_eq!(err.rc(), GRAPHICS_STUB_RC);
    assert!(
        err.to_string()
            .starts_with(&format!("{GRAPHICS_STUB_MESSAGE}: graph describe")),
        "{err}"
    );

    // `graph set` stays a preference no-op; `capture` records the graphics return code.
    let recorded = session.plots().len();
    session.eval("graph set window fontface \"Arial\"").unwrap();
    let out = eval_output(&mut session, "capture graph describe\ndisplay _rc");
    assert_eq!(out.trim(), GRAPHICS_STUB_RC.to_string());
    assert_eq!(session.plots().len(), recorded, "stubs record no PlotSpec");
}

// ---------------------------------------------------------------------------------------------
// 2. Cancellation
// ---------------------------------------------------------------------------------------------

/// Panel data with absorbed fixed effects and a count outcome (reghdfe and ppmlhdfe).
const PANEL_SETUP: &str = "\
set obs 400
generate firm = mod(_n, 20) + 1
generate year = mod(_n, 7) + 1
generate x = sin(_n) + mod(_n, 5) / 3
generate y = 1.5 * x + firm / 10 + mod(_n * 7, 11) / 5
generate count = mod(_n * 13, 9) + round(x + 2)
quietly regress y x
";

struct StateSnapshot {
    dataset: rustata_kernel::StataDataset,
    e_returns: rustata_kernel::ReturnStore,
    e_sample: Option<Vec<bool>>,
    generation: u64,
}

fn snapshot(session: &StataSession) -> StateSnapshot {
    StateSnapshot {
        dataset: session.dataset().clone(),
        e_returns: session.e_returns().clone(),
        e_sample: session.e_sample().map(<[bool]>::to_vec),
        generation: session.estimation_generation(),
    }
}

fn assert_state_preserved(session: &StataSession, before: &StateSnapshot, what: &str) {
    assert!(
        session.dataset() == &before.dataset,
        "{what}: the dataset changed"
    );
    assert!(
        session.e_returns() == &before.e_returns,
        "{what}: e() changed"
    );
    assert_eq!(
        session.e_sample().map(<[bool]>::to_vec),
        before.e_sample,
        "{what}: e(sample) changed"
    );
    assert_eq!(
        session.estimation_generation(),
        before.generation,
        "{what}: the estimation identity changed"
    );
}

/// Solver polls a complete, uncancelled run of `command` makes on fresh panel data.
fn solver_polls_of(command: &str) -> u64 {
    let dir = tempdir().unwrap();
    let mut session = StataSession::new(dir.path());
    session.run_script(PANEL_SETUP).unwrap();
    let token = CancelToken::new();
    session.set_cancel_token(token.clone());
    session
        .eval(command)
        .unwrap_or_else(|err| panic!("{command}: {err}"));
    token.solver_polls()
}

fn assert_mid_solver_cancellation(command: &str, expected_cmd: &str) {
    let total = solver_polls_of(command);
    assert!(
        total >= 2,
        "{command}: the solver polls its interrupt between kernels ({total} polls)"
    );
    // Trip on a poll strictly after the solver started: the cancellation lands mid-solver.
    let trip_at = total.div_ceil(2).max(2);

    let dir = tempdir().unwrap();
    let mut session = StataSession::new(dir.path());
    session.run_script(PANEL_SETUP).unwrap();
    let before = snapshot(&session);
    assert_eq!(
        session.e_returns().macros.get("cmd").map(String::as_str),
        Some("regress")
    );

    let token = CancelToken::cancelling_after_solver_polls(trip_at);
    session.set_cancel_token(token.clone());
    let err = session.eval(command).unwrap_err();
    assert!(err.is_interrupted(), "{command}: {err}");
    assert_eq!(err.rc(), INTERRUPTED_RC);
    assert!(err.to_string().contains("Break"));
    assert_eq!(
        token.solver_polls(),
        trip_at,
        "{command}: aborted at the tripping poll"
    );
    assert_state_preserved(&session, &before, command);

    // `capture` cannot swallow a pending cancellation: the next boundary re-raises it.
    let err = session.eval("capture display 1").unwrap_err();
    assert!(err.is_interrupted());
    assert_state_preserved(&session, &before, command);

    // Re-armed (as the protocol worker does after every request), the session is released and
    // the very same estimation now completes.
    token.reset();
    let out = eval_output(&mut session, "display e(cmd) \" \" e(N)");
    assert_eq!(out.trim(), "regress 400");
    session
        .eval(command)
        .unwrap_or_else(|err| panic!("{command} after cancel: {err}"));
    assert_eq!(
        session.e_returns().macros.get("cmd").map(String::as_str),
        Some(expected_cmd)
    );
    assert!(session.dataset() == &before.dataset);
}

#[test]
fn reghdfe_cancelled_mid_solver_returns_break_and_preserves_state() {
    assert_mid_solver_cancellation("reghdfe y x, absorb(firm year)", "reghdfe");
}

#[test]
fn glm_family_cancelled_mid_solver_returns_break_and_preserves_state() {
    assert_mid_solver_cancellation("ppmlhdfe count x, absorb(firm)", "ppmlhdfe");
}

#[test]
fn mata_infinite_loop_is_cancelled_from_another_thread() {
    let token = CancelToken::new();
    let canceller = token.clone();
    let (started_tx, started_rx) = mpsc::channel();
    let result = thread::scope(|scope| {
        scope.spawn(move || {
            started_rx
                .recv_timeout(Duration::from_secs(60))
                .expect("the session thread starts");
            thread::sleep(Duration::from_millis(250));
            canceller.cancel();
        });
        run_with_deadline(Duration::from_secs(120), move || {
            let dir = tempdir().unwrap();
            let mut session = StataSession::new(dir.path());
            session.run_script(PANEL_SETUP).unwrap();
            session.set_cancel_token(token.clone());
            let before = snapshot(&session);
            started_tx.send(()).unwrap();

            let err = session.eval("mata: while (1) { }").unwrap_err();
            let interrupted = (err.is_interrupted(), err.rc());
            assert_state_preserved(&session, &before, "mata loop");

            // The session is released for the next command once the token is re-armed.
            token.reset();
            let out = eval_output(
                &mut session,
                "display e(cmd) \" \" e(N)\nmata: st_numscalar(\"k\", 21 * 2)\ndisplay k",
            );
            (interrupted, out)
        })
    });
    let ((is_interrupted, rc), out) = result;
    assert!(is_interrupted, "the Mata loop ends with --Break--");
    assert_eq!(rc, INTERRUPTED_RC);
    assert_eq!(out, "regress 400\n42\n");
}

// ---------------------------------------------------------------------------------------------
// 3. Workspace-root confinement of evaluated commands
// ---------------------------------------------------------------------------------------------

struct Workspace {
    _root: tempfile::TempDir,
    _outside: tempfile::TempDir,
    root: std::path::PathBuf,
    outside: std::path::PathBuf,
    outside_name: String,
}

/// A canonical workspace root with `sub/`, a sibling `outside` directory holding a dataset and
/// an ado directory, and symbolic links inside the root that point outside it.
fn confined_workspace() -> (Workspace, StataSession) {
    let root_dir = tempdir().unwrap();
    let outside_dir = tempdir().unwrap();
    let root = fs::canonicalize(root_dir.path()).unwrap();
    let outside = fs::canonicalize(outside_dir.path()).unwrap();
    fs::create_dir(root.join("sub")).unwrap();
    fs::create_dir(outside.join("ado")).unwrap();

    // Outside data written by an unconfined session.
    let mut writer = StataSession::new(&outside);
    writer
        .run_script("set obs 2\ngenerate id = _n\ngenerate secret = 99\nsave secret\n")
        .unwrap();
    assert!(outside.join("secret.dta").is_file());

    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(outside.join("secret.dta"), root.join("escape.dta")).unwrap();
        std::os::unix::fs::symlink(&outside, root.join("escape_dir")).unwrap();
    }

    let mut session = StataSession::new(&root);
    session.set_workspace_policy(WorkspaceRootPolicy::confined(&root).unwrap());
    let outside_name = outside.file_name().unwrap().to_string_lossy().into_owned();
    (
        Workspace {
            _root: root_dir,
            _outside: outside_dir,
            root,
            outside,
            outside_name,
        },
        session,
    )
}

fn assert_denied(session: &mut StataSession, code: &str) {
    let err: SessionError = session
        .run_script(code)
        .err()
        .unwrap_or_else(|| panic!("`{code}` must be refused outside the workspace root"));
    assert_eq!(err.rc(), WORKSPACE_DENIED_RC, "{code}: {err}");
    assert!(
        err.to_string().contains(WORKSPACE_DENIED_PREFIX),
        "{code}: {err}"
    );
}

fn temp_leftovers(dir: &Path) -> Vec<String> {
    fs::read_dir(dir)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .filter(|name| name.starts_with('.') || name.contains("tmp"))
        .collect()
}

#[test]
fn confined_session_creates_outputs_under_authorized_subdirectories() {
    let (ws, mut session) = confined_workspace();

    // `save sub/out` infers `.dta` and authorises the FINAL path, which does not exist yet.
    session
        .run_script("set obs 3\ngenerate id = _n\ngenerate x = 2 * _n\nsave sub/out\n")
        .unwrap();
    assert!(ws.root.join("sub/out.dta").is_file());
    // Replacing goes through a sibling temporary file created inside the authorised directory.
    session.eval("save sub/out, replace").unwrap();
    assert!(
        temp_leftovers(&ws.root.join("sub")).is_empty(),
        "no temporary files left behind"
    );

    session
        .run_script(
            "use sub/out, clear\n\
             generate z = id * 10\n\
             keep id z\n\
             save sub/other\n\
             use sub/out, clear\n\
             merge 1:1 id using sub/other, nogenerate\n\
             append using sub/out\n\
             quietly regress x id\n\
             estout using sub/table.txt, replace\n\
             mkdir sub/newdir\n\
             adopath + sub/newdir\n\
             local listing : dir \"sub\" files \"*.dta\"\n\
             display `\"`listing'\"'\n\
             erase sub/other.dta\n",
        )
        .unwrap();
    assert_eq!(session.dataset().n_obs(), 6);
    assert!(session.dataset().variable_index("z").is_some());
    assert!(ws.root.join("sub/table.txt").is_file());
    assert!(ws.root.join("sub/newdir").is_dir());
    assert!(!ws.root.join("sub/other.dta").exists());
}

#[cfg(unix)]
#[test]
fn confined_session_refuses_traversal_and_symlink_escapes_in_evaluated_commands() {
    let (ws, mut session) = confined_workspace();
    session
        .run_script("set obs 2\ngenerate id = _n\ngenerate x = _n\nsave sub/out\n")
        .unwrap();
    let up = format!("../{}", ws.outside_name);
    let abs = ws.outside.display().to_string();

    for code in [
        // use: `..` traversal, an absolute path outside, a symlinked file pointing outside.
        format!("use {up}/secret, clear"),
        format!("use \"{abs}/secret.dta\", clear"),
        "use escape, clear".to_string(),
        "use escape_dir/secret, clear".to_string(),
        // save: traversal, a symlinked directory, and over a symlinked file.
        format!("save {up}/stolen"),
        "save escape_dir/stolen".to_string(),
        "save escape, replace".to_string(),
        // merge / append using.
        format!("merge 1:1 id using {up}/secret"),
        "merge 1:1 id using escape".to_string(),
        format!("append using {up}/secret"),
        "append using escape_dir/secret".to_string(),
        // estout using (after an estimation).
        format!("quietly regress x id\nestout using {up}/table.txt, replace"),
        "quietly regress x id\nestout using escape_dir/table.txt, replace".to_string(),
        // adopath +, mkdir, erase, and the `: dir` extended macro function.
        format!("adopath + {up}/ado"),
        "adopath + escape_dir/ado".to_string(),
        format!("mkdir {up}/made"),
        "mkdir escape_dir/made".to_string(),
        format!("erase {up}/secret.dta"),
        "erase escape_dir/secret.dta".to_string(),
        format!("local listing : dir \"{up}\" files \"*\""),
        "local listing : dir \"escape_dir\" files \"*\"".to_string(),
    ] {
        assert_denied(&mut session, &code);
    }

    // Nothing outside the root was read into the session, created, or removed.
    assert!(session.dataset().variable_index("secret").is_none());
    assert_eq!(session.dataset().n_obs(), 2);
    assert!(ws.outside.join("secret.dta").is_file());
    let mut outside_entries: Vec<String> = fs::read_dir(&ws.outside)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    outside_entries.sort();
    assert_eq!(outside_entries, ["ado", "secret.dta"]);
    assert!(
        fs::read_dir(ws.outside.join("ado"))
            .unwrap()
            .next()
            .is_none()
    );
}
