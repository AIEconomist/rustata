//! A project that ships its own copy of a command Rustata has built in: every call looks for the
//! file, and the note that it is not used comes once per file, and
//! once more after `discard`.

use std::path::Path;
use std::time::{Duration, SystemTime};

use rustata_kernel::StataSession;

/// The folder names of the notes that `script` prints, in order.
fn notes(session: &mut StataSession, script: &str) -> Vec<String> {
    session.run_script(script).unwrap();
    let text = session.take_output();
    let mut found = Vec::new();
    for part in text.split("shadowing local ado ").skip(1) {
        let path = part.split(".ado (use").next().unwrap().replace("\n> ", "");
        let folder = Path::new(&path).parent().unwrap().file_name().unwrap();
        found.push(folder.to_string_lossy().into_owned());
    }
    found
}

fn program(name: &str) -> String {
    format!("program define {name}\n    display \"local copy\"\nend\n")
}

/// Write `text` with a fixed time stamp, so that neither size nor time tells two texts apart.
fn write(path: &Path, text: &str) {
    std::fs::write(path, text).unwrap();
    let time = SystemTime::UNIX_EPOCH + Duration::from_secs(1_700_000_000);
    let file = std::fs::File::options().write(true).open(path).unwrap();
    file.set_modified(time).unwrap();
}

const CALL: &str = "eststo clear\n";

#[test]
fn a_local_file_is_noticed_when_it_changes_between_two_calls() {
    let dir = tempfile::tempdir().unwrap();
    for name in ["ado", "two", "sub/ado", "three"] {
        std::fs::create_dir_all(dir.path().join(name)).unwrap();
    }
    let ado = dir.path().join("ado/eststo.ado");
    let mut session = StataSession::new(dir.path());
    let mut call = |script: &str| notes(&mut session, &format!("{script}\n{CALL}{CALL}"));
    let none: [&str; 0] = [];

    assert_eq!(call("adopath ++ ado"), none);
    // The same size and time stamp, another program name.
    write(&ado, &program("eststx"));
    assert_eq!(call(""), none);
    write(&ado, &program("eststo"));
    assert_eq!(call(""), ["ado"]);
    assert_eq!(call(""), none, "one note per file");
    assert_eq!(call("discard"), ["ado"], "and one more after discard");

    // A folder in front of it, which gets its file later.
    assert_eq!(call("adopath ++ two"), none);
    write(&dir.path().join("two/eststo.ado"), &program("eststo"));
    assert_eq!(call(""), ["two"]);
    std::fs::remove_file(dir.path().join("two/eststo.ado")).unwrap();
    std::fs::remove_file(&ado).unwrap();
    assert_eq!(call(""), none);

    // Another working directory, and a file that turns up in it.
    write(&dir.path().join("sub/ado/eststo.ado"), &program("eststo"));
    assert_eq!(call(""), none);
    assert_eq!(call("quietly cd sub"), ["ado"]);
    assert_eq!(call("quietly cd .."), none);
    write(&dir.path().join("three/eststo.ado"), &program("eststo"));
    assert_eq!(call(""), none);
    assert_eq!(call("sysdir set PERSONAL three"), ["three"]);
}

/// The answer kept for a file is no permission: a folder that becomes a link to another place, or
/// part of a Stata installation, is not searched from the next call on.
#[cfg(unix)]
#[test]
fn a_swapped_folder_is_not_searched() {
    for swap in ["link", "marker", "parent marker"] {
        let dir = tempfile::tempdir().unwrap();
        let away = tempfile::tempdir().unwrap();
        let ado = dir.path().join("code/ado");
        std::fs::create_dir_all(&ado).unwrap();
        write(&ado.join("eststo.ado"), &program("eststo"));
        write(&away.path().join("eststo.ado"), &program("eststo"));
        let mut session = StataSession::new(dir.path());
        assert_eq!(
            notes(&mut session, &format!("adopath ++ code/ado\n{CALL}{CALL}")),
            ["ado"]
        );
        match swap {
            "link" => {
                std::fs::rename(&ado, dir.path().join("kept")).unwrap();
                std::os::unix::fs::symlink(away.path(), &ado).unwrap();
            }
            "marker" => std::fs::write(ado.join("stata.lic"), "").unwrap(),
            _ => std::fs::write(dir.path().join("code/stata.lic"), "").unwrap(),
        }
        let none: [&str; 0] = [];
        let call = format!("discard\n{CALL}{CALL}");
        assert_eq!(notes(&mut session, &call), none, "{swap}");
        if swap == "link" {
            std::fs::remove_file(&ado).unwrap();
            std::fs::rename(dir.path().join("kept"), &ado).unwrap();
        } else {
            let _ = std::fs::remove_file(ado.join("stata.lic"));
            let _ = std::fs::remove_file(dir.path().join("code/stata.lic"));
        }
        assert_eq!(notes(&mut session, &call), ["ado"], "{swap}");
    }
}
