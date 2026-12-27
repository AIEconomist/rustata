//! `log using` writes its file while the commands run, not only at `log close`.

use std::path::Path;
use std::time::{Duration, Instant};

use rustata_kernel::{CancelToken, MemoryFs, StataSession};

fn read(dir: &Path, name: &str) -> String {
    std::fs::read_to_string(dir.join(name)).unwrap()
}

/// Run `script`; its return code (0 without an error).
fn run(session: &mut StataSession, script: &str) -> i32 {
    session.run_script(script).err().map_or(0, |err| err.rc())
}

#[test]
fn a_log_is_kept_without_log_close() {
    let dir = tempfile::tempdir().unwrap();
    for (name, end, rc) in [
        ("closed", "log close\n", 0),
        ("open", "", 0),
        ("exit", "exit\ndisplay \"never\"\n", 0),
        ("exit_code", "exit 7\n", 7),
        ("error", "error 111\n", 111),
        ("syntax", "display (\n", 198),
    ] {
        let mut session = StataSession::new(dir.path());
        let script = format!(
            "log using {name}.log, text replace\ndisplay \"résumé 42\"\ndisplay \"no end\" _c\n{end}"
        );
        let code = run(&mut session, &script);
        assert_eq!(code == 0, rc == 0, "{name}: r({code})");
        // While the session lives, and after it.
        assert_eq!(
            read(dir.path(), &format!("{name}.log")),
            "résumé 42\nno end",
            "{name}"
        );
        drop(session);
        assert_eq!(
            read(dir.path(), &format!("{name}.log")),
            "résumé 42\nno end",
            "{name}"
        );
    }
}

/// Black-box Stata 19.5: `file read` finds the lines logged so far in a log that is still open.
#[test]
fn a_do_file_reads_its_own_open_log() {
    let dir = tempfile::tempdir().unwrap();
    let mut session = StataSession::new(dir.path());
    let script = r#"
log using a.log, text replace
forvalues i = 1/3 {
    display "line `i'"
    file open f using a.log, read text
    local n = 0
    file read f text
    while r(eof) == 0 {
        local ++n
        file read f text
    }
    file close f
    assert `n' == `i'
    copy a.log copy`i'.log, replace
}
mata: assert(rows(cat("a.log")) == 3)
log using b.do, text replace name(b)
display "scalar from_log = 5"
include b.do
assert from_log == 5
"#;
    assert_eq!(run(&mut session, script), 0);
    assert_eq!(read(dir.path(), "copy2.log"), "line 1\nline 2\n");
}

#[test]
fn named_paused_and_appended_logs_hold_their_own_text() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("b.smcl"), b"\xffold\n").unwrap();
    let mut session = StataSession::new(dir.path());
    let script = r#"
log using a.log, name(a)
display "both 1"
log using b, name(b) append
display "both 2"
log off a
display "only b"
quietly display "neither"
log on a
log off b
display "only a"
"#;
    assert_eq!(run(&mut session, script), 0);
    let files = || {
        ["a.log", "b.smcl"].map(|name| {
            let bytes = std::fs::read(dir.path().join(name)).unwrap();
            String::from_utf8_lossy(&bytes).into_owned()
        })
    };
    let expected = ["both 1\nboth 2\nonly a\n", "\u{fffd}old\nboth 2\nonly b\n"];
    assert_eq!(files(), expected);
    assert_eq!(run(&mut session, "log close _all"), 0);
    assert_eq!(files(), expected);
}

/// The text is on disk while a command runs, so that a killed job keeps it, and after a Break.
#[test]
fn a_running_command_does_not_hold_the_log_back() {
    let dir = tempfile::tempdir().unwrap();
    let cancel = CancelToken::new();
    let (token, folder) = (cancel.clone(), dir.path().to_path_buf());
    let job = std::thread::spawn(move || {
        let mut session = StataSession::new(folder);
        session.set_cancel_token(token);
        let script = "log using a.log, text\ndisplay \"one\"\ndisplay \"two\"\nsleep 3600000\n";
        run(&mut session, script)
    });
    let path = dir.path().join("a.log");
    let deadline = Instant::now() + Duration::from_secs(120);
    while std::fs::read_to_string(&path).unwrap_or_default() != "one\ntwo\n" {
        assert!(Instant::now() < deadline, "the log stays in memory");
        std::thread::sleep(Duration::from_millis(20));
    }
    cancel.cancel();
    assert_eq!(job.join().unwrap(), 1);
    assert_eq!(read(dir.path(), "a.log"), "one\ntwo\n");
}

/// A log whose file goes away stays away while it is open, and `log close` writes all of it, as
/// before logs were written early.
#[test]
fn an_erased_log_is_written_again_by_log_close() {
    let dir = tempfile::tempdir().unwrap();
    let mut session = StataSession::new(dir.path());
    let script = r#"
log using a.log, text
display "one"
erase a.log
display "two"
capture confirm file a.log
assert _rc == 601
"#;
    assert_eq!(run(&mut session, script), 0);
    assert!(!dir.path().join("a.log").exists());
    assert_eq!(run(&mut session, "log close"), 0);
    assert_eq!(read(dir.path(), "a.log"), "one\ntwo\n");

    // Replaced by a shorter file: that file, then the whole log.
    let script = r#"
log using b.log, text
display "one two three"
file open f using b.log, write replace
file write f "new" _n
file close f
display "four"
log close
mkdir gone
log using gone/c.log, text
display "one"
erase gone/c.log
"#;
    assert_eq!(run(&mut session, script), 0);
    assert_eq!(read(dir.path(), "b.log"), "new\none two three\nfour\n");
    std::fs::remove_dir(dir.path().join("gone")).unwrap();
    assert_eq!(run(&mut session, "display 1"), 0);
    assert_eq!(run(&mut session, "log close"), 603);
    // That log is closed all the same.
    assert_eq!(run(&mut session, "log using a.log, text replace"), 0);
}

/// A log that cannot be written fails the run, once, and nothing is lost.
#[cfg(target_os = "linux")]
#[test]
fn a_full_disk_is_reported_and_keeps_the_text() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("a.log");
    std::os::unix::fs::symlink("/dev/full", &path).unwrap();
    let mut session = StataSession::new(dir.path());
    let err = session
        .run_script("log using a.log, text append\ndisplay \"one\"\n")
        .unwrap_err();
    assert_eq!(err.rc(), 603);
    assert!(err.to_string().contains("could not be written"), "{err}");
    assert_eq!(run(&mut session, "display \"two\""), 0);
    assert_eq!(run(&mut session, "log close"), 603);
    std::fs::remove_file(&path).unwrap();
    assert_eq!(run(&mut session, "log close"), 0);
    assert_eq!(read(dir.path(), "a.log"), "one\ntwo\n");
    assert_eq!(run(&mut session, "log close"), 606);
}

/// The browser build has no threads: its log is in the file system when the command ends.
#[test]
fn a_log_in_memory_is_written_at_the_end_of_a_run() {
    let fs = MemoryFs::new();
    let mut session = StataSession::with_memory_fs("log", fs.clone());
    let path = fs.root().join("a.log");
    let text = || fs.read_to_string(&path).unwrap();
    assert_eq!(run(&mut session, "log using a.log\ndisplay \"one\""), 0);
    assert_eq!(text(), "one\n");
    assert_ne!(run(&mut session, "display \"two\"\ndisplay nosuch"), 0);
    assert_eq!(text(), "one\ntwo\n");
    assert_eq!(run(&mut session, "erase a.log\ndisplay \"three\""), 0);
    assert!(!fs.exists(&path));
    assert_eq!(run(&mut session, "log close"), 0);
    assert_eq!(text(), "one\ntwo\nthree\n");
}

/// A confined session never follows a link that takes the place of the log or its folder.
#[cfg(unix)]
#[test]
fn a_confined_log_stays_in_its_workspace() {
    use rustata_kernel::WorkspaceRootPolicy;
    let (dir, outside) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let root = dir.path().canonicalize().unwrap();
    std::fs::create_dir(root.join("logs")).unwrap();
    std::fs::write(outside.path().join("a.log"), b"").unwrap();
    let mut session = StataSession::new(&root);
    session.set_workspace_policy(WorkspaceRootPolicy::confined(&root).unwrap());
    let script = "log using logs/a.log, text\ndisplay \"one\"\n";
    assert_eq!(run(&mut session, script), 0);
    assert_eq!(read(&root, "logs/a.log"), "one\n");
    std::fs::rename(root.join("logs"), root.join("moved")).unwrap();
    std::os::unix::fs::symlink(outside.path(), root.join("logs")).unwrap();
    assert_eq!(run(&mut session, "display \"two\""), 603);
    assert_eq!(run(&mut session, "log close"), 603);
    drop(session);
    assert_eq!(read(outside.path(), "a.log"), "");
}
