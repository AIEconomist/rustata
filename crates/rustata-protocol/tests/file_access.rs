//! Which files a session reaches: a `serve` session only its folder, the desktop app every file
//! of its user ([`FileAccess::Everywhere`]), the browser version none of a computer.

use std::fs;
use std::path::{Path, PathBuf};

use rustata_kernel::MemoryFs;
use rustata_kernel::session::AdoSysdirs;
use rustata_protocol::{DirectProtocolSession, FileAccess, ProtocolConfig, ProtocolSession, codes};
use serde_json::{Value, json};

/// base/{home/proj/a.do, drive/paper/{main.do, data.dta}} and a session with the root `home`.
struct Desk {
    session: ProtocolSession,
    base: PathBuf,
    home: PathBuf,
    paper: PathBuf,
    _dir: tempfile::TempDir,
}

fn text(path: &Path) -> String {
    path.to_str().unwrap().to_string()
}

impl Desk {
    fn open() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let base = fs::canonicalize(dir.path()).unwrap();
        let (home, paper) = (base.join("home"), base.join("drive/paper"));
        fs::create_dir_all(home.join("proj")).unwrap();
        fs::create_dir_all(&paper).unwrap();
        fs::write(home.join("proj/a.do"), "display 1\n").unwrap();
        fs::write(paper.join("main.do"), "display \"main\"\n").unwrap();
        let mut config = ProtocolConfig::new(&home);
        config.file_access = FileAccess::Everywhere;
        config.ado_sysdirs = Some(AdoSysdirs::default());
        let desk = Self {
            session: ProtocolSession::start(config).unwrap(),
            base,
            home,
            paper,
            _dir: dir,
        };
        desk.eval("set obs 3\ngenerate x = _n");
        desk.eval(&format!("save \"{}\"", text(&desk.paper.join("data.dta"))));
        desk
    }

    fn call(&self, method: &str, params: Value) -> Value {
        self.session.handle_value(json!({
            "jsonrpc": "2.0", "id": method, "method": method, "params": params,
        }))
    }

    fn ok(&self, method: &str, params: Value) -> Value {
        let response = self.call(method, params);
        assert!(response.get("result").is_some(), "{method}: {response}");
        response["result"].clone()
    }

    fn eval(&self, code: &str) -> Value {
        let result = self.ok("session.eval", json!({ "code": code }));
        assert_eq!(result["rc"], 0, "{code}: {result}");
        result
    }

    fn working_directory(&self) -> Value {
        self.ok("session.inspect", json!({}))["working_directory"].clone()
    }

    /// The paths that `files.list` gives for the entries of `dir`.
    fn list(&self, dir: &str) -> (Value, Vec<String>) {
        let list = self.ok("files.list", json!({ "dir": dir }));
        let entries = list["entries"].as_array().unwrap();
        let paths = entries.iter().map(|e| e["path"].as_str().unwrap().into());
        (list["dir"].clone(), paths.collect())
    }
}

#[test]
fn a_session_keeps_to_its_folder_unless_the_host_says_otherwise() {
    assert_eq!(
        ProtocolConfig::new("/").file_access,
        FileAccess::Workspace,
        "`serve` relies on the default"
    );
}

#[test]
fn commands_and_file_methods_reach_every_folder() {
    let desk = Desk::open();
    let (paper, home) = (text(&desk.paper), text(&desk.home));
    assert_eq!(desk.working_directory(), ".");

    desk.eval(&format!("cd \"{paper}\""));
    assert_eq!(desk.working_directory(), paper.as_str());
    desk.eval("use data.dta, clear\ndo main.do\nsave copy.dta\nerase copy.dta");
    desk.eval(&format!("cd \"{home}/proj\""));
    assert_eq!(desk.working_directory(), "proj");

    let main = format!("{paper}/main.do");
    let read = desk.ok("files.read_do", json!({ "path": main }));
    assert_eq!(read["path"], main.as_str());
    let ran = desk.ok("session.run_file", json!({ "path": main }));
    assert_eq!(ran["rc"], 0, "{ran}");
    let new = desk.ok(
        "files.write_do",
        json!({ "path": format!("{paper}/new"), "content": "display 2\n" }),
    );
    assert_eq!(new["path"], format!("{paper}/new.do"));
    let opened = desk.ok(
        "files.open_dta",
        json!({ "path": format!("{paper}/data.dta") }),
    );
    assert_eq!(opened["n_obs"], 3);
    let saved = desk.ok(
        "files.save_dta",
        json!({ "path": format!("{paper}/saved") }),
    );
    assert_eq!(saved["path"], format!("{paper}/saved.dta"));
    fs::write(desk.paper.join("x.csv"), "a,b\n1,2\n").unwrap();
    let imported = desk.ok(
        "files.import_data",
        json!({ "path": format!("{paper}/x.csv") }),
    );
    assert_eq!(imported["path"], format!("{paper}/x.csv"));

    // Up from the root, along the way and back into it.
    let base = text(&desk.base);
    let (dir, paths) = desk.list("..");
    assert_eq!(dir, base.as_str());
    assert_eq!(paths, [format!("{base}/drive"), home.clone()]);
    assert_eq!(desk.list(&home), (json!("."), vec!["proj".to_string()]));
    let (dir, paths) = desk.list("/");
    assert_eq!(dir, "/");
    assert!(
        paths.iter().all(|path| !path.starts_with("//")),
        "{paths:?}"
    );
}

/// The do-file in the editor stays the same file, whatever folder the do-file itself moves to.
#[test]
fn a_relative_path_never_follows_the_working_directory() {
    let desk = Desk::open();
    fs::create_dir(desk.paper.join("proj")).unwrap();
    fs::write(desk.paper.join("proj/a.do"), "display \"theirs\"\n").unwrap();
    desk.eval(&format!("cd \"{}\"", text(&desk.paper)));

    let read = desk.ok("files.read_do", json!({ "path": "proj/a.do" }));
    assert_eq!(read["content"], "display 1\n");
    let written = desk.ok(
        "files.write_do",
        json!({ "path": "proj/a.do", "content": "display 2\n" }),
    );
    assert_eq!(written["path"], "proj/a.do");
    let file = |dir: &Path| fs::read_to_string(dir.join("proj/a.do")).unwrap();
    assert_eq!(file(&desk.home), "display 2\n");
    assert_eq!(file(&desk.paper), "display \"theirs\"\n");
    assert_eq!(desk.list(".").1, ["proj"]);
}

#[cfg(unix)]
#[test]
fn links_keep_their_names_and_saving_changes_the_file_behind_them() {
    use std::os::unix::fs::symlink;

    let desk = Desk::open();
    symlink(&desk.paper, desk.home.join("paper")).unwrap();
    symlink(desk.paper.join("main.do"), desk.home.join("main.do")).unwrap();
    symlink(desk.paper.join("data.dta"), desk.home.join("data.dta")).unwrap();
    symlink(desk.home.join("gone.do"), desk.home.join("dangling.do")).unwrap();

    let read = desk.ok("files.read_do", json!({ "path": "paper/main.do" }));
    assert_eq!(read["path"], "paper/main.do");
    let written = desk.ok(
        "files.write_do",
        json!({ "path": "main.do", "content": "display 3\n" }),
    );
    assert_eq!(written["path"], "main.do");
    let saved = desk.ok(
        "files.save_dta",
        json!({ "path": "data.dta", "replace": true }),
    );
    assert_eq!(saved["path"], "data.dta");
    for link in ["main.do", "data.dta"] {
        let meta = fs::symlink_metadata(desk.home.join(link)).unwrap();
        assert!(meta.file_type().is_symlink(), "{link}");
    }
    let main = fs::read_to_string(desk.paper.join("main.do")).unwrap();
    assert_eq!(main, "display 3\n");

    // They run too, from the folder that holds the links as well as from elsewhere.
    for folder in [&desk.home, &desk.base] {
        desk.eval(&format!("cd \"{}\"", text(folder)));
        for path in ["main.do", "paper/main.do"] {
            let ran = desk.ok("session.run_file", json!({ "path": path }));
            assert_eq!(ran["rc"], 0, "{path}: {ran}");
            let typed = text(&desk.home.join(path));
            for command in ["do", "run", "include"] {
                desk.eval(&format!("{command} \"{typed}\""));
            }
        }
    }
    desk.eval(&format!("cd \"{}\"\ndo paper/main.do", text(&desk.home)));
    let (dir, paths) = desk.list("paper");
    assert_eq!(dir, "paper");
    assert!(paths.contains(&"paper/main.do".to_string()), "{paths:?}");
    let new = desk.ok(
        "files.write_do",
        json!({ "path": "paper/new.do", "content": "display 4\n" }),
    );
    assert_eq!(new["path"], "paper/new.do");
    assert!(desk.paper.join("new.do").is_file());

    // A do-file that is also an open log has the lines written so far, whatever its link is called.
    symlink(desk.home.join("log.do"), desk.home.join("other.do")).unwrap();
    let logged = desk.eval(
        "log using log.do, text replace\ndisplay \"display 800 + 88\"\ndo other.do\nlog close",
    );
    assert!(
        logged["output"].as_str().unwrap().contains("888"),
        "{logged}"
    );

    // Nobody waits for a named pipe that has no writer.
    let pipe = desk.paper.join("pipe.do");
    let made = std::process::Command::new("mkfifo").arg(&pipe).status();
    assert!(made.unwrap().success());
    for path in [text(&pipe), "paper/pipe.do".to_string()] {
        let refused = desk.call("files.read_do", json!({ "path": path }));
        assert_eq!(refused["error"]["data"]["rc"], 601, "{refused}");
    }

    // Nothing is made at the end of a link that leads nowhere.
    let missing = desk.call("files.read_do", json!({ "path": "dangling.do" }));
    assert_eq!(missing["error"]["data"]["rc"], 601, "{missing}");
    let refused = desk.call(
        "files.write_do",
        json!({ "path": "dangling.do", "content": "x\n" }),
    );
    assert_eq!(refused["error"]["code"], codes::FILE_ERROR, "{refused}");
    assert!(!desk.home.join("gone.do").exists());
    assert!(!desk.list(".").1.contains(&"dangling.do".to_string()));
}

/// An invented Stata installation stays closed, also behind a link.
#[test]
fn a_stata_installation_and_the_shell_stay_closed() {
    let desk = Desk::open();
    let stata = desk.base.join("stata/ado/base/r");
    fs::create_dir_all(&stata).unwrap();
    fs::write(stata.join("invented.ado"), "* invented\n").unwrap();
    let mut files = vec![text(&stata.join("invented.ado"))];
    let mut dirs = vec![text(&stata)];
    #[cfg(unix)]
    {
        use std::os::unix::fs::symlink;
        symlink(stata.join("invented.ado"), desk.home.join("mine.ado")).unwrap();
        symlink(&stata, desk.home.join("mine")).unwrap();
        files.extend(["mine.ado".to_string(), "mine/invented.ado".to_string()]);
        dirs.push("mine".to_string());
    }
    for file in files {
        for method in ["files.read_do", "session.run_file"] {
            let response = desk.call(method, json!({ "path": file }));
            assert_eq!(
                response["error"]["data"]["clean_room"], true,
                "{method} {file}: {response}"
            );
        }
    }
    for dir in dirs {
        let response = desk.call("files.list", json!({ "dir": dir }));
        assert_eq!(
            response["error"]["data"]["clean_room"], true,
            "{dir}: {response}"
        );
    }
    let shell = desk.ok("session.eval", json!({ "code": "shell echo hi" }));
    assert_ne!(shell["rc"], 0, "{shell}");
}

/// `doedit` names the do-file as `files.read_do` takes it, and opens none that `do` may not read.
#[test]
fn browse_and_doedit_tell_the_workbench_what_to_show() {
    let desk = Desk::open();
    let (paper, home) = (text(&desk.paper), text(&desk.home));
    let editor = |path: Value| json!([{ "window": "editor", "path": path }]);
    assert_eq!(desk.eval("display 1")["windows"], json!([]));
    assert_eq!(
        desk.eval("browse x if x > 1, nolabel")["windows"],
        json!([{ "window": "data", "variable": "x", "observation": 2, "value_labels": false }])
    );
    assert_eq!(desk.eval("doedit")["windows"], editor(Value::Null));
    assert_eq!(
        desk.eval("doedit proj/a")["windows"],
        editor(json!("proj/a.do"))
    );
    let main = format!("{paper}/main.do");
    for (code, path) in [
        (format!("doedit \"{main}\""), main.as_str()),
        (format!("cd \"{paper}\"\ndoedit main"), &main),
        // The editor knows an open do-file by its one name.
        (format!("cd \"{home}/proj\"\ndoedit ../proj/a"), "proj/a.do"),
        (
            format!("cd \"{home}\"\ndoedit proj/../../drive/paper/main"),
            &main,
        ),
    ] {
        let windows = desk.eval(&code)["windows"].clone();
        assert_eq!(windows, editor(json!(path)), "{code}");
        let read = desk.ok("files.read_do", json!({ "path": windows[0]["path"] }));
        assert_eq!(read["path"], path, "{code}");
    }
    // What `files.read_do` would refuse.
    fs::write(desk.home.join("notes.txt"), "a note\n").unwrap();
    let refused = desk.ok("session.eval", json!({ "code": "doedit notes.txt" }));
    assert_eq!(refused["windows"], json!([]), "{refused}");
    assert_eq!(refused["rc"], 198, "{refused}");

    // From a do-file too.
    fs::write(desk.home.join("look.do"), "browse\n").unwrap();
    let ran = desk.ok("session.run_file", json!({ "path": "look.do" }));
    assert_eq!(ran["windows"][0]["window"], "data", "{ran}");

    let mut config = ProtocolConfig::new(&home);
    config.ado_sysdirs = Some(AdoSysdirs::default());
    let confined = ProtocolSession::start(config).unwrap();
    let mut browser = DirectProtocolSession::new("browser", MemoryFs::new(), None);
    let request = |method: &str, params: Value| json!({ "jsonrpc": "2.0", "id": 1, "method": method, "params": params });
    let written = browser.handle_value(request(
        "files.write_do",
        json!({ "path": "b.do", "content": "display 1\n" }),
    ));
    assert_eq!(written["result"]["path"], "b.do", "{written}");
    let mut eval = |inside: bool, code: &str| {
        let request = request("session.eval", json!({ "code": code }));
        let response = if inside {
            confined.handle_value(request)
        } else {
            browser.handle_value(request)
        };
        response["result"].clone()
    };
    assert_eq!(
        eval(true, "doedit proj/a.do")["windows"],
        editor(json!("proj/a.do"))
    );
    assert_eq!(eval(false, "doedit b")["windows"], editor(json!("b.do")));
    for inside in [true, false] {
        let result = eval(inside, &format!("doedit \"{main}\""));
        let refused = eval(inside, &format!("do \"{main}\""));
        assert_eq!(result["windows"], json!([]), "{result}");
        assert_eq!(result["error"]["command"], "doedit", "{result}");
        assert_eq!(refused["error"]["command"], "do", "{refused}");
        for key in ["rc", "message"] {
            assert_eq!(result["error"][key], refused["error"][key], "{result}");
        }
        assert_ne!(result["rc"], 0, "{result}");

        // `do` runs a temporary do-file, but the editor has no way to it.
        let made = "tempfile t\ntempname f\nfile open `f' using \"`t'.do\", write\n\
                    file write `f' \"display 1\" _n\nfile close `f'\n";
        let ran = eval(inside, &format!("{made}do \"`t'.do\""));
        assert_eq!(ran["rc"], 0, "{ran}");
        let result = eval(inside, &format!("{made}doedit \"`t'.do\""));
        assert_eq!(result["windows"], json!([]), "{result}");
        assert_eq!(result["rc"], 603, "{result}");
    }
}

/// `ui/src/results/hostPath.ts` finds the path of a computer in these messages and explains under
/// them that the browser has no such folder.
#[test]
fn the_browser_version_names_the_path_it_does_not_have() {
    let mut session = DirectProtocolSession::new("browser", MemoryFs::new(), None);
    let outside = |verb: &str, path: &str| {
        format!(
            "workspace root violation: cannot {verb} {path}: it resolves outside the workspace root"
        )
    };
    for (code, rc, message) in [
        (
            r#"cd "/Users/ann/paper""#,
            603,
            outside("use directory", "/Users/ann/paper"),
        ),
        (
            r#"do "/Users/ann/x.do""#,
            603,
            outside("read", "/Users/ann/x.do"),
        ),
        (
            r#"cd "C:\Users\ann\paper""#,
            170,
            "unable to change to /workspace/C:/Users/ann/paper".to_string(),
        ),
        (
            "cd ~/paper",
            170,
            "unable to change to /workspace/~/paper".to_string(),
        ),
        (
            r#"use "C:\data\x.dta", clear"#,
            601,
            "file /workspace/C:/data/x.dta not found".to_string(),
        ),
        (
            r#"import delimited "D:/x.csv", clear"#,
            601,
            "file /workspace/D:/x.csv not found".to_string(),
        ),
        (
            r#"log using "C:\logs\x.log", replace"#,
            603,
            "file /workspace/C:/logs/x.log could not be opened: directory /workspace/C:/logs not found"
                .to_string(),
        ),
        (
            "set obs 1\ngenerate x = 1\nsave \"C:\\out\\x.dta\"",
            603,
            "failed to write /workspace/C:/out/x.dta: directory /workspace/C:/out not found"
                .to_string(),
        ),
        (
            r#"mkdir "C:\out""#,
            693,
            "could not create directory /workspace/C:/out: parent directory /workspace/C: not found"
                .to_string(),
        ),
    ] {
        let response = session.handle_value(json!({
            "jsonrpc": "2.0", "id": 1, "method": "session.eval", "params": { "code": code },
        }));
        let error = &response["result"]["error"];
        assert_eq!(error["rc"], rc, "{code}");
        assert_eq!(error["message"], message, "{code}");
    }
}
