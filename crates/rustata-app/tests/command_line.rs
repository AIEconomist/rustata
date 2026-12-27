//! `rustata`, the program beside the app, from the outside: as someone at a terminal, or their
//! script, gets to know it.

use std::io::{BufRead as _, BufReader};
use std::path::Path;
use std::process::{Command, Output, Stdio};

fn rustata(folder: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_rustata"))
        .args(args)
        .current_dir(folder)
        .output()
        .expect("start rustata")
}

fn text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

#[test]
fn a_do_file_runs_in_the_folder_of_the_terminal() {
    let home = tempfile::tempdir().unwrap();
    let folder = home.path().join("my papers");
    std::fs::create_dir(&folder).unwrap();
    std::fs::write(
        folder.join("my analysis.do"),
        "set obs 3\ngenerate x = _n\nsave \"my data.dta\"\ndisplay 6*7\n",
    )
    .unwrap();
    let ran = rustata(&folder, &["run", "my analysis.do"]);
    assert!(ran.status.success(), "{ran:?}");
    assert!(
        text(&ran.stdout).lines().any(|line| line.trim() == "42"),
        "{ran:?}"
    );
    assert!(folder.join("my data.dta").is_file());
}

#[test]
fn a_script_can_tell_that_a_do_file_failed() {
    let folder = tempfile::tempdir().unwrap();
    std::fs::write(folder.path().join("wrong.do"), "display nothing\n").unwrap();
    let ran = rustata(folder.path(), &["run", "wrong.do"]);
    assert_eq!(ran.status.code(), Some(1), "{ran:?}");
    assert!(text(&ran.stderr).contains("r(111)"), "{ran:?}");
}

#[test]
fn a_reader_that_stops_early_sees_no_crash_report() {
    let folder = tempfile::tempdir().unwrap();
    std::fs::write(
        folder.path().join("long.do"),
        "forvalues i = 1/5000 {\n display \"line `i' of far more than a pipe holds at once\"\n}\n",
    )
    .unwrap();
    let mut running = Command::new(env!("CARGO_BIN_EXE_rustata"))
        .args(["run", "long.do"])
        .current_dir(folder.path())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("start rustata");
    let mut first = String::new();
    BufReader::new(running.stdout.take().unwrap())
        .read_line(&mut first)
        .unwrap();
    assert!(first.starts_with("line 1 of"), "{first}");
    let ended = running.wait_with_output().unwrap();
    assert!(!ended.status.success(), "{ended:?}");
    assert_eq!(text(&ended.stderr), "");
}

#[test]
fn it_answers_to_its_name_and_has_the_apps_version() {
    let folder = tempfile::tempdir().unwrap();
    let version = rustata(folder.path(), &["--version"]);
    assert!(version.status.success());
    assert!(
        text(&version.stdout).contains(env!("CARGO_PKG_VERSION")),
        "{version:?}"
    );
    let help = rustata(folder.path(), &["--help"]);
    assert!(text(&help.stdout).contains("Usage: rustata "), "{help:?}");
    // Nothing asked for: the help, and no window.
    assert_eq!(rustata(folder.path(), &[]).status.code(), Some(2));
}

#[test]
fn serve_says_where_to_get_it() {
    let folder = tempfile::tempdir().unwrap();
    let ran = rustata(folder.path(), &["serve"]);
    assert_eq!(ran.status.code(), Some(1), "{ran:?}");
    assert!(
        text(&ran.stderr).contains("https://rustata.org/downloads"),
        "{ran:?}"
    );
}
