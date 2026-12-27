//! `ssc install` and `net install` in the desktop app: packages go into the user's
//! Rustata `PLUS` and run at once, whatever workspace folder is open and whether or not that
//! directory exists yet, while the rest of the disk outside the workspace stays denied.
//!
//! No test reaches the network: packages come from a local directory or mirror, and a URL is
//! only ever recorded (`net from`) or refused before a request is made.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use rustata_app::commands::{self, DesktopConfig, DesktopState, TelemetryConfigStorage};
use rustata_kernel::StataSession;
use rustata_kernel::runtime::ado_loader::source_sha256_hex;
use rustata_kernel::session::AdoSysdirs;
use serde_json::json;

const DEMO_ADO: &str = "program define deskdemo\n    display \"DESKDEMO_OK\"\nend\n";

/// A user's home directory and, outside it, the workspace folder the app opens.
struct Desk {
    _tmp: tempfile::TempDir,
    home: PathBuf,
    workspace: PathBuf,
}

impl Desk {
    fn new() -> Self {
        let tmp = tempfile::tempdir().unwrap();
        let base = fs::canonicalize(tmp.path()).unwrap();
        let desk = Self {
            home: base.join("home"),
            workspace: base.join("projects/paper"),
            _tmp: tmp,
        };
        let pkg = desk.workspace.join("pkg");
        fs::create_dir_all(&pkg).unwrap();
        fs::create_dir_all(&desk.home).unwrap();
        fs::write(pkg.join("deskdemo.ado"), DEMO_ADO).unwrap();
        fs::write(
            pkg.join("deskdemo.pkg"),
            "v 3\nd 'DESKDEMO': demo\nf deskdemo.ado\ne\n",
        )
        .unwrap();
        // The same package as a pinned `ssc` mirror.
        let manifest = json!({
            "schema": "rustata-pkg-mirror/1",
            "packages": [{
                "name": "deskdemo", "title": "demo", "version": "1.0.0",
                "git_sha": "0123456789ab", "distribution_date": "20260101",
                "source": "synthetic:aie-293", "bundle_license": null,
                "dependency_license": "MIT", "kind": "pure_source",
                "members": [{
                    "file": "deskdemo.ado",
                    "sha256": source_sha256_hex(DEMO_ADO.as_bytes()),
                }],
            }],
        });
        let member = desk.workspace.join("mirror/deskdemo/deskdemo.ado");
        fs::create_dir_all(member.parent().unwrap()).unwrap();
        fs::write(member, DEMO_ADO).unwrap();
        fs::write(
            desk.workspace.join("mirror/manifest.json"),
            manifest.to_string(),
        )
        .unwrap();
        desk
    }

    fn ado_root(&self) -> PathBuf {
        self.home.join(".rustata/ado")
    }

    fn installed(&self) -> PathBuf {
        self.ado_root().join("plus/d/deskdemo.ado")
    }

    /// The app on the workspace folder, with this home's ado directories.
    fn open(&self) -> DesktopState {
        let sysdirs = AdoSysdirs::from_ado_root(&self.ado_root());
        open(&self.workspace, Some(sysdirs))
    }
}

fn open(workspace: &Path, ado_sysdirs: Option<AdoSysdirs>) -> DesktopState {
    let mut config = DesktopConfig::new(workspace);
    config.ado_sysdirs = ado_sysdirs;
    config.telemetry_storage = TelemetryConfigStorage::MemoryOnly;
    DesktopState::start(config).unwrap()
}

/// Run `code` as the command box does: its return code and output.
fn eval(state: &DesktopState, code: &str) -> (i64, String) {
    let request = json!({
        "jsonrpc": "2.0", "id": code, "method": "session.eval", "params": { "code": code },
    });
    let result = &commands::handle_rpc(state.session(), request)["result"];
    let rc = result["rc"].as_i64().unwrap_or_else(|| panic!("{result}"));
    (rc, result.to_string())
}

fn assert_runs(state: &DesktopState, code: &str) {
    let (rc, output) = eval(state, code);
    assert_eq!(rc, 0, "{code}: {output}");
    assert!(output.contains("DESKDEMO_OK"), "{code}: {output}");
}

#[test]
fn a_fresh_machine_installs_into_user_plus_and_runs_the_package_at_once() {
    let desk = Desk::new();
    let state = desk.open();
    assert!(
        !desk.home.join(".rustata").exists(),
        "start creates nothing"
    );
    assert_eq!(eval(&state, "deskdemo").0, 199);

    // From the command box, against a pinned `ssc` mirror.
    let mirror = "global RUSTATA_PKG_MIRROR mirror";
    assert_runs(&state, &format!("{mirror}\nssc install deskdemo\ndeskdemo"));
    assert_eq!(fs::read_to_string(desk.installed()).unwrap(), DEMO_ADO);
    // Nothing was installed into the workspace instead.
    assert!(!desk.workspace.join(".rustata").exists());
    assert_eq!(eval(&state, "ado uninstall deskdemo").0, 0);
    assert!(!desk.installed().exists());

    // From a do-file.
    fs::write(
        desk.workspace.join("setup.do"),
        "net install deskdemo, from(\"pkg\") replace\ndeskdemo\n",
    )
    .unwrap();
    assert_runs(&state, "do setup.do");
    assert!(desk.installed().is_file());
    state.shutdown();

    // The next launch, on another folder, finds it.
    let other = desk.workspace.parent().unwrap().join("other");
    fs::create_dir(&other).unwrap();
    let sysdirs = AdoSysdirs::from_ado_root(&desk.ado_root());
    let state = open(&other, Some(sysdirs));
    assert_runs(&state, "deskdemo");
    state.shutdown();
}

#[test]
fn the_app_and_the_command_line_share_installed_packages() {
    let desk = Desk::new();
    let sysdirs = AdoSysdirs::from_ado_root(&desk.ado_root());
    // `rustata-cli run` / `eval`: an unconfined session with the same ado directories.
    let mut cli = StataSession::new(&desk.workspace);
    cli.set_ado_sysdirs(sysdirs);
    cli.eval("net install deskdemo, from(\"pkg\")").unwrap();
    assert!(desk.installed().is_file());

    let state = desk.open();
    assert_runs(&state, "deskdemo");
    assert_runs(&state, "net install deskdemo, from(\"pkg\")\ndeskdemo");
    assert_eq!(eval(&state, "ado uninstall deskdemo").0, 0);
    assert!(!desk.installed().exists());

    // And the other way round.
    assert_runs(&state, "net install deskdemo, from(\"pkg\")\ndeskdemo");
    state.shutdown();
    let mut cli = StataSession::new(&desk.home);
    cli.set_ado_sysdirs(AdoSysdirs::from_ado_root(&desk.ado_root()));
    cli.eval("deskdemo").unwrap();
    cli.eval("ado uninstall deskdemo").unwrap();
    assert!(!desk.installed().exists());
}

/// Mata code in a do-file cannot change installed packages, while everything Stata finds along
/// the ado-path, Mata sources and libraries included, still loads from a `PLUS` outside the
/// workspace.
#[test]
fn mata_cannot_change_installed_packages_and_still_loads_from_them() {
    let desk = Desk::new();
    let pkg = desk.workspace.join("pkg");
    for (name, text) in [
        (
            "matademo.pkg",
            "v 3\nd 'MATADEMO': demo\nf matademo.ado\nf matademo.mata\nf lmatademo.mlib\ne\n",
        ),
        (
            "matademo.ado",
            "program define matademo\n    mata: st_numscalar(\"squared\", matademo_sq(9))\nend\n",
        ),
        (
            "matademo.mata",
            "mata:\nreal scalar matademo_sq(real scalar x) return(x * x)\nend\n",
        ),
        // Loads its Mata source itself, as many packages do.
        (
            "incdemo.pkg",
            "v 3\nd 'INCDEMO': demo\nf incdemo.ado\nf incdemo_fn.mata\ne\n",
        ),
        (
            "incdemo.ado",
            "program define incdemo\n    mata: st_numscalar(\"cubed\", incdemo_cube(3))\nend\n\
             findfile \"incdemo_fn.mata\"\ninclude \"incdemo_fn.mata\", adopath\n",
        ),
        (
            "incdemo_fn.mata",
            "mata:\nreal scalar incdemo_cube(real scalar x) return(x * x * x)\nend\n",
        ),
    ] {
        fs::write(pkg.join(name), text).unwrap();
    }
    let state = desk.open();
    assert_runs(&state, "net install deskdemo, from(\"pkg\")\ndeskdemo");
    let plus = desk.ado_root().join("plus");
    for code in [
        // The library built from the package's Mata source.
        "net install matademo, from(\"pkg\")\nmatademo\nassert squared == 81",
        "mata: mata clear\nmata: mata mlib index\nmatademo\nassert squared == 81",
        "net install incdemo, from(\"pkg\")\nincdemo\nassert cubed == 27",
        "findfile matademo.mata\nconfirm file \"`r(fn)'\"",
    ] {
        let (rc, output) = eval(&state, code);
        assert_eq!(rc, 0, "{code}: {output}");
    }

    let before = fs::read_to_string(plus.join("stata.trk")).unwrap();
    let (plus_text, demo) = (plus.display(), desk.installed());
    let demo = demo.display();
    for code in [
        format!("mata: fh = fopen(\"{demo}\", \"rw\")"),
        format!("mata: fh = fopen(\"{demo}\", \"a\")"),
        format!("mata: fh = fopen(\"{plus_text}/d/planted.ado\", \"w\")"),
        format!("mata: unlink(\"{demo}\")"),
        format!("mata: unlink(\"{plus_text}/stata.trk\")"),
    ] {
        let (rc, output) = eval(&state, &code);
        assert_eq!(rc, 603, "{code}: {output}");
    }
    assert_eq!(fs::read_to_string(desk.installed()).unwrap(), DEMO_ADO);
    assert_eq!(fs::read_to_string(plus.join("stata.trk")).unwrap(), before);
    assert!(!plus.join("d/planted.ado").exists());
    state.shutdown();
}

#[test]
fn the_user_ado_directory_opens_nothing_else_outside_the_workspace() {
    let desk = Desk::new();
    fs::write(desk.home.join("private.do"), "display 1\n").unwrap();
    let state = desk.open();
    let install = "net install deskdemo, from(\"pkg\")\ndeskdemo";
    assert_runs(&state, install);
    let home = desk.home.display();
    let plus = desk.ado_root().join("plus");
    let plus_text = plus.display();
    assert_eq!(eval(&state, "set obs 1\ngenerate x = 1").0, 0);
    for code in [
        format!("do \"{home}/private.do\""),
        format!("do \"{plus_text}/../../../private.do\""),
        format!("save \"{home}/x.dta\""),
        format!("save \"{plus_text}/x.dta\""),
        format!("erase \"{}\"", desk.installed().display()),
        format!("cd \"{home}\""),
        format!("cd \"{plus_text}\""),
        "save ../x.dta".to_string(),
        "use ../x.dta, clear".to_string(),
        format!("net set ado \"{home}\""),
    ] {
        let (rc, output) = eval(&state, &code);
        assert_eq!(rc, 603, "{code}: {output}");
    }
    assert_eq!(fs::read_to_string(desk.installed()).unwrap(), DEMO_ADO);

    // A letter directory replaced by a link to somewhere else is not installed through.
    #[cfg(unix)]
    {
        fs::remove_dir_all(plus.join("d")).unwrap();
        std::os::unix::fs::symlink(&desk.home, plus.join("d")).unwrap();
        assert_eq!(eval(&state, "net install deskdemo, from(\"pkg\")").0, 603);
        assert!(!desk.home.join("deskdemo.ado").exists());
    }
    state.shutdown();
}

/// Run the ignored test `name` of this file in its own process, with `desk`'s home directory in
/// the environment variable `home` and no Rustata settings but `extra`: the environment is
/// process-wide, so it cannot be set here.
fn run_with_env(desk: &Desk, name: &str, home: &str, extra: &[(&str, &str)]) {
    let mut child = Command::new(std::env::current_exe().unwrap());
    for (var, _) in std::env::vars_os() {
        // Windows ignores the case of a variable's name.
        let name = var.to_string_lossy().to_uppercase();
        if name.starts_with("RUSTATA_")
            || ["XDG_DATA_HOME", "HOME", "USERPROFILE"].contains(&&*name)
        {
            child.env_remove(&var);
        }
    }
    child
        .args([name, "--exact", "--ignored", "--nocapture"])
        .env("DESK_WORKSPACE", &desk.workspace)
        .env(home, &desk.home);
    let output = child.envs(extra.iter().copied()).output().unwrap();
    let text = String::from_utf8_lossy(&output.stdout);
    assert!(
        output.status.success() && text.contains("1 passed"),
        "{text}\n{}",
        String::from_utf8_lossy(&output.stderr)
    );
}

/// The app as `DesktopConfig` starts it by default, in a [`run_with_env`] process.
fn open_default() -> DesktopState {
    let workspace = std::env::var_os("DESK_WORKSPACE").expect("run by run_with_env");
    open(Path::new(&workspace), None)
}

#[test]
fn default_ado_directories_follow_the_environment() {
    let child = "child_installs_with_ssc_by_default";
    // Windows sets only `USERPROFILE`.
    for home in ["HOME", "USERPROFILE"] {
        let desk = Desk::new();
        let mirror = desk.workspace.join("mirror");
        let mirror = ("RUSTATA_PKG_MIRROR", mirror.to_str().unwrap());
        run_with_env(&desk, child, home, &[mirror]);
        assert!(desk.installed().is_file(), "{home}");
    }

    let desk = Desk::new();
    let mirror = desk.workspace.join("mirror");
    let mirror = ("RUSTATA_PKG_MIRROR", mirror.to_str().unwrap());
    let xdg = desk.home.join("share");
    run_with_env(
        &desk,
        child,
        "HOME",
        &[mirror, ("XDG_DATA_HOME", xdg.to_str().unwrap())],
    );
    assert!(xdg.join("rustata/ado/plus/d/deskdemo.ado").is_file());

    let ado = desk.home.join("my ado");
    run_with_env(
        &desk,
        child,
        "HOME",
        &[mirror, ("RUSTATA_ADO_HOME", ado.to_str().unwrap())],
    );
    assert!(ado.join("plus/d/deskdemo.ado").is_file());
    assert!(!desk.home.join("ado").exists(), "never Stata's ~/ado");
}

#[test]
#[ignore = "run in its own process by default_ado_directories_follow_the_environment"]
fn child_installs_with_ssc_by_default() {
    let state = open_default();
    assert_runs(&state, "ssc install deskdemo\ndeskdemo");
    state.shutdown();
}

/// Addresses a package URL may never reach from a confined session.
const PRIVATE_URLS: [&str; 6] = [
    "http://127.0.0.1:18080/repo",
    "https://localhost/repo",
    "https://10.0.0.1/repo",
    "https://192.168.1.1/repo",
    "https://169.254.169.254/latest",
    "https://[::ffff:127.0.0.1]/repo",
];

#[test]
fn package_urls_are_allowed_except_offline_and_to_private_addresses() {
    let desk = Desk::new();
    let loopback = ("RUSTATA_ALLOW_LOOPBACK_HTTP", "1");
    let offline = ("RUSTATA_OFFLINE", "1");
    run_with_env(&desk, "child_online", "HOME", &[]);
    run_with_env(&desk, "child_online", "HOME", &[loopback]);
    run_with_env(&desk, "child_offline", "HOME", &[offline]);
}

#[test]
#[ignore = "run in its own process by package_urls_are_allowed_except_offline_and_to_private_addresses"]
fn child_online() {
    let state = open_default();
    // `net from <url>` passes the network policy and records the URL without a request.
    let (rc, output) = eval(&state, "net from https://example.org/stata");
    assert_eq!(rc, 0, "{output}");
    for url in PRIVATE_URLS {
        for code in [
            format!("net from {url}"),
            format!("net install x, from(\"{url}\")"),
        ] {
            let (rc, output) = eval(&state, &code);
            assert_eq!(rc, 631, "{code}: {output}");
            assert!(!output.contains("network policy violation"), "{output}");
        }
    }
    // Packages are all the network policy opens: the shell stays off.
    assert_ne!(eval(&state, "shell echo hi").0, 0);
    state.shutdown();
}

#[test]
#[ignore = "run in its own process by package_urls_are_allowed_except_offline_and_to_private_addresses"]
fn child_offline() {
    let state = open_default();
    for code in [
        "net from https://example.org/stata",
        "net install x, from(\"https://example.org/stata\")",
        "ssc install not_a_builtin_package",
    ] {
        let (rc, output) = eval(&state, code);
        assert_eq!(rc, 631, "{code}: {output}");
        assert!(output.contains("RUSTATA_OFFLINE is set"), "{output}");
    }
    // A local package still installs.
    assert_runs(&state, "net install deskdemo, from(\"pkg\")\ndeskdemo");
    state.shutdown();
}
