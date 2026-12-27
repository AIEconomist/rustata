//! Deterministic `ssc` / `net` installation from a pinned LOCAL package mirror, plus the
//! clean-room version-probe companion headers for natively dispatched commands.
//!
//! Rustata-only, offline: every mirror is a synthetic directory built in a `TempDir` by this
//! file (no network, no third-party or StataCorp bytes; `.ado` fixtures are authored inline).
//! The suite covers the five gates:
//!
//! 1. `ssc install` of a pinned pure-source package into `<PLUS>/<letter>/`, SHA-256
//!    verification with zero partial installation on a corrupt / missing / unpinned member,
//!    `replace`, `ssc describe`, `ssc uninstall`, and fresh-session discovery via `adopath`.
//! 2. `net install <pkg>, from(<dir>)` from a pinned `manifest.json` and from a Stata `.pkg`,
//!    refusal of remote `http(s)://` sources (`r(199)`), and `WorkspaceRootPolicy` confinement.
//! 3. Opaque binary members (`.plugin`, `.dll`, `.so`, `.dylib`, `.mlib`) fail closed with
//!    `r(199)` and install nothing.
//! 4. Companion headers for the 8 native families exist at `<PLUS>/<letter>/<cmd>.ado`, carry
//!    `*! version` headers, pass `which` and the ado parser, and native dispatch still wins.
//! 5. The built-in pin catalog carries separate `bundle_license` / `dependency_license` fields
//!    and every required package.

use std::fs;
use std::path::{Path, PathBuf};

use rustata_kernel::commands::pkg_mirror::{
    self, MANIFEST_SCHEMA, MIRROR_GLOBAL, MirrorManifest, NATIVE_COMPANIONS, PackageKind,
    REQUIRED_WAVE2_PACKAGES,
};
use rustata_kernel::session::{AdoSysdirs, NetworkPolicy, StataScalar, StataSession};
use rustata_kernel::{NETWORK_DENIED_RC, TraceKind, WORKSPACE_DENIED_RC, WorkspaceRootPolicy};
use rustata_stata_test::sha256_hex;
use tempfile::TempDir;

/// A scratch layout: `work/` (session working directory), `home/ado/{plus,personal}` (sysdirs)
/// and `mirror/` (the local package mirror), all beneath one canonical temporary directory.
struct Fixture {
    _tmp: TempDir,
    base: PathBuf,
    work: PathBuf,
    plus: PathBuf,
    mirror: PathBuf,
}

impl Fixture {
    fn new() -> Self {
        let tmp = TempDir::new().expect("tempdir");
        let base = fs::canonicalize(tmp.path()).expect("canonical tempdir");
        let work = base.join("work");
        let mirror = base.join("mirror");
        fs::create_dir_all(&work).expect("mkdir work");
        fs::create_dir_all(&mirror).expect("mkdir mirror");
        Self {
            plus: base.join("home").join("ado").join("plus"),
            _tmp: tmp,
            base,
            work,
            mirror,
        }
    }

    fn sysdirs(&self) -> AdoSysdirs {
        AdoSysdirs {
            personal: Some(self.base.join("home").join("ado").join("personal")),
            plus: Some(self.plus.clone()),
            oldplace: Some(self.base.join("home").join("ado")),
        }
    }

    /// A session in `work/` using this fixture's sysdirs and mirror (`RUSTATA_PKG_MIRROR`
    /// global, so the process environment is never consulted or mutated).
    fn session(&self) -> StataSession {
        let mut session = self.bare_session();
        session.set_global_macro(MIRROR_GLOBAL, self.mirror.display().to_string());
        session
    }

    /// A fresh session (same sysdirs) with no mirror configured.
    fn bare_session(&self) -> StataSession {
        let mut session = StataSession::new(&self.work);
        session.set_ado_sysdirs(self.sysdirs());
        session
    }
}

fn write(path: &Path, bytes: &[u8]) {
    fs::create_dir_all(path.parent().expect("parent")).expect("mkdir");
    fs::write(path, bytes).expect("write fixture");
}

/// Every regular file beneath `dir` (sorted; empty when `dir` is missing).
fn files_under(dir: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let Ok(entries) = fs::read_dir(dir) else {
        return out;
    };
    for entry in entries {
        let path = entry.expect("dir entry").path();
        if path.is_dir() {
            out.extend(files_under(&path));
        } else {
            out.push(path);
        }
    }
    out.sort();
    out
}

fn rc_of(session: &mut StataSession, command: &str) -> i32 {
    match session.eval(command) {
        Ok(_) => 0,
        Err(err) => err.rc(),
    }
}

fn ok(session: &mut StataSession, command: &str) {
    if let Err(err) = session.eval(command) {
        panic!("`{command}` failed: r({}) {err}", err.rc());
    }
}

const MIRDEMO_ADO: &str = "*! version 1.2.3  synthetic AIE-83 mirror fixture\nprogram define mirdemo\n    scalar mirdemo_ran = 42\nend\n";
const MIRDEMO_HELPER: &str = "*! version 1.2.3  synthetic AIE-83 helper\nprogram define _mirdemo_helper\n    scalar mirdemo_helper = 1\nend\n";
const MIRDEMO_MATA: &str = "* synthetic AIE-83 Mata source member (never executed by this suite)\n";
const MIRDEMO_HELP: &str = "{smcl}\n{title:mirdemo} synthetic AIE-83 help file\n";

/// One manifest member as JSON (`sha` = digest to pin, `None` = identity-only).
fn member_json(file: &str, sha: Option<&str>) -> String {
    match sha {
        Some(sha) => format!(r#"{{"file":"{file}","sha256":"{sha}"}}"#),
        None => format!(r#"{{"file":"{file}"}}"#),
    }
}

fn package_json(name: &str, kind: &str, members: &[String]) -> String {
    format!(
        r#"{{"name":"{name}","title":"synthetic AIE-83 fixture","version":"1.2.3","git_sha":"0123456789ab","distribution_date":"20260101","source":"synthetic:aie-83","bundle_license":null,"dependency_license":"MIT","kind":"{kind}","members":[{}]}}"#,
        members.join(",")
    )
}

fn write_manifest(dir: &Path, packages: &[String]) {
    let text = format!(
        r#"{{"schema":"{MANIFEST_SCHEMA}","packages":[{}]}}"#,
        packages.join(",")
    );
    MirrorManifest::from_json(&text).expect("fixture manifest is valid");
    write(&dir.join("manifest.json"), text.as_bytes());
}

/// Stage the `mirdemo` package (4 members, one under `_/`) in `dir` with a pinned manifest.
fn stage_mirdemo(dir: &Path, ado: &str) {
    let files = [
        ("mirdemo.ado", ado),
        ("_mirdemo_helper.ado", MIRDEMO_HELPER),
        ("mirdemo_util.mata", MIRDEMO_MATA),
        ("mirdemo.sthlp", MIRDEMO_HELP),
    ];
    let mut members = Vec::new();
    for (file, body) in files {
        write(&dir.join("mirdemo").join(file), body.as_bytes());
        members.push(member_json(file, Some(&sha256_hex(body.as_bytes()))));
    }
    write_manifest(dir, &[package_json("mirdemo", "pure_source", &members)]);
}

fn mirdemo_targets(plus: &Path) -> Vec<PathBuf> {
    let mut targets = vec![
        plus.join("_").join("_mirdemo_helper.ado"),
        plus.join("m").join("mirdemo.ado"),
        plus.join("m").join("mirdemo.sthlp"),
        plus.join("m").join("mirdemo_util.mata"),
    ];
    targets.sort();
    targets
}

// =============================================================================================
// Gate 1: ssc install / describe / replace / uninstall / fresh-session discovery
// =============================================================================================

#[test]
fn ssc_install_pins_replaces_describes_uninstalls_and_is_discovered_by_a_fresh_session() {
    let fx = Fixture::new();
    stage_mirdemo(&fx.mirror, MIRDEMO_ADO);
    let mut session = fx.session();

    ok(&mut session, "ssc install mirdemo");
    let mut installed = files_under(&fx.plus);
    installed.retain(|p| !p.ends_with("stata.trk"));
    assert_eq!(installed, mirdemo_targets(&fx.plus));
    assert_eq!(
        fs::read_to_string(fx.plus.join("m").join("mirdemo.ado")).unwrap(),
        MIRDEMO_ADO
    );
    let ledger = fs::read_to_string(fx.plus.join("stata.trk")).expect("ledger written");
    assert!(ledger.contains("N mirdemo.pkg\n"), "{ledger}");
    assert!(ledger.contains("f m/mirdemo.ado\n") && ledger.contains("f _/_mirdemo_helper.ado\n"));
    assert!(ledger.contains(&format!(
        "d SHA256 m/mirdemo.ado {}\n",
        sha256_hex(MIRDEMO_ADO.as_bytes())
    )));
    assert!(
        ledger.contains("d Bundle-License: none\n")
            && ledger.contains("d Dependency-License: MIT\n")
    );
    assert!(ledger.contains("d Git-SHA: 0123456789ab\n"));
    assert!(
        !ledger.contains(&fx.mirror.display().to_string()),
        "ledger stays path-independent"
    );

    // Re-installing identical files is a no-op; the ledger is byte-identical (deterministic).
    ok(&mut session, "ssc install mirdemo");
    assert_eq!(
        fs::read_to_string(fx.plus.join("stata.trk")).unwrap(),
        ledger
    );

    // A new pinned version: refused without `replace` (r(602), nothing changes), then replaced.
    let v2 = MIRDEMO_ADO.replace("1.2.3", "2.0.0").replace("42", "43");
    stage_mirdemo(&fx.mirror, &v2);
    assert_eq!(rc_of(&mut session, "ssc install mirdemo"), 602);
    assert_eq!(
        fs::read_to_string(fx.plus.join("m").join("mirdemo.ado")).unwrap(),
        MIRDEMO_ADO
    );
    ok(&mut session, "ssc install mirdemo, replace");
    assert_eq!(
        fs::read_to_string(fx.plus.join("m").join("mirdemo.ado")).unwrap(),
        v2
    );

    // `ssc describe` reports identity, licences and pinned members from the manifest.
    session.clear_output();
    ok(&mut session, "ssc describe mirdemo");
    let described = session.take_output();
    for needle in [
        "package mirdemo from rustata-mirror:ssc (manifest.json)",
        "VERSION:             1.2.3",
        "BUNDLE-LICENSE:      none (not vendored from a replication bundle)",
        "DEPENDENCY-LICENSE:  MIT",
        "KIND:                pure_source",
        "m/mirdemo.sthlp  sha256 ",
        "_/_mirdemo_helper.ado  sha256 ",
    ] {
        assert!(
            described.contains(needle),
            "missing {needle:?} in\n{described}"
        );
    }
    assert_eq!(rc_of(&mut session, "ssc describe nosuchpkg"), 601);
    assert_eq!(rc_of(&mut session, "ssc install nosuchpkg"), 601);

    // A FRESH session (no mirror configured at all) discovers the package on PLUS.
    let mut fresh = fx.bare_session();
    fresh.clear_output();
    ok(&mut fresh, "adopath");
    assert!(
        fresh
            .take_output()
            .contains(&format!("(PLUS)      \"{}/\"", fx.plus.display()))
    );
    ok(&mut fresh, "which mirdemo");
    let which = fresh.take_output();
    assert!(which.contains(&fx.plus.join("m").join("mirdemo.ado").display().to_string()));
    assert!(
        which.contains("*! version 2.0.0  synthetic AIE-83 mirror fixture"),
        "{which}"
    );
    ok(&mut fresh, "which mirdemo_util.mata");
    assert!(fresh.take_output().contains("mirdemo_util.mata"));
    ok(&mut fresh, "mirdemo");
    assert_eq!(fresh.scalar("mirdemo_ran"), Some(&StataScalar::Float(43.0)));
    assert!(fresh.execution_trace().iter().any(|e| {
        matches!(e.kind, TraceKind::DiskAdo)
            && e.name == "mirdemo"
            && e.source_path.as_deref() == Some(fx.plus.join("m").join("mirdemo.ado").as_path())
    }));
    ok(&mut fresh, "_mirdemo_helper");
    assert_eq!(
        fresh.scalar("mirdemo_helper"),
        Some(&StataScalar::Float(1.0))
    );

    // `ssc uninstall` removes every member and the ledger entry; a second uninstall is r(111).
    ok(&mut fresh, "ssc uninstall mirdemo");
    let mut left = files_under(&fx.plus);
    left.retain(|p| !p.ends_with("stata.trk"));
    assert!(left.is_empty(), "{left:?}");
    assert!(
        !fs::read_to_string(fx.plus.join("stata.trk"))
            .unwrap()
            .contains("mirdemo")
    );
    assert_eq!(rc_of(&mut fresh, "ssc uninstall mirdemo"), 111);
    let mut after = fx.bare_session();
    assert_eq!(rc_of(&mut after, "mirdemo"), 199);
    assert_eq!(rc_of(&mut after, "which mirdemo"), 111);
}

#[test]
fn ssc_install_fails_closed_on_corrupt_missing_or_unpinned_members_with_zero_partial_install() {
    let fx = Fixture::new();
    stage_mirdemo(&fx.mirror, MIRDEMO_ADO);
    // Flip one byte of the LAST member: the earlier members verify, yet nothing is written.
    let help = fx.mirror.join("mirdemo").join("mirdemo.sthlp");
    let mut bytes = fs::read(&help).unwrap();
    bytes[0] ^= 0x20;
    fs::write(&help, bytes).unwrap();
    let mut session = fx.session();
    assert_eq!(rc_of(&mut session, "ssc install mirdemo"), 639);
    assert!(
        files_under(&fx.plus).is_empty(),
        "corrupt member: zero partial install"
    );
    assert_eq!(rc_of(&mut session, "capture ssc install mirdemo"), 0);
    assert_eq!(rc_of(&mut session, "assert _rc == 639"), 0);

    // A missing member is r(601), again with nothing written.
    fs::remove_file(&help).unwrap();
    assert_eq!(rc_of(&mut session, "ssc install mirdemo"), 601);
    assert!(files_under(&fx.plus).is_empty());

    // A member with no pinned digest is never installed (r(639)).
    write(
        &fx.mirror.join("loose").join("loose.ado"),
        b"program define loose\nend\n",
    );
    write_manifest(
        &fx.mirror,
        &[package_json(
            "loose",
            "pure_source",
            &[member_json("loose.ado", None)],
        )],
    );
    assert_eq!(rc_of(&mut session, "ssc install loose"), 639);
    assert!(files_under(&fx.plus).is_empty());

    // Built-in pins apply when the mirror has no manifest entry: synthetic bytes staged under a
    // pinned package name never match its pinned SHA-256, and identity-only pins refuse too.
    fs::remove_file(fx.mirror.join("manifest.json")).unwrap();
    write(
        &fx.mirror.join("rwolf2").join("rwolf2.ado"),
        b"*! synthetic stand-in, not the pinned bytes\nprogram define rwolf2\nend\n",
    );
    assert_eq!(rc_of(&mut session, "ssc install rwolf2"), 639);
    write(
        &fx.mirror.join("mhtreg").join("mhtreg.ado"),
        b"program define mhtreg\nend\n",
    );
    assert_eq!(rc_of(&mut session, "ssc install mhtreg"), 639);
    assert_eq!(rc_of(&mut session, "ssc install ftools"), 601);
    assert!(files_under(&fx.plus).is_empty());

    // Without any mirror and with offline policy, a pure-source install fails closed (r(631)).
    if std::env::var_os(pkg_mirror::MIRROR_ENV).is_none() {
        let mut bare = fx.bare_session();
        bare.set_network_policy(NetworkPolicy::Offline);
        assert_eq!(rc_of(&mut bare, "ssc install rwolf2"), NETWORK_DENIED_RC);
        assert_eq!(rc_of(&mut bare, "net install rwolf2"), NETWORK_DENIED_RC);
        assert!(files_under(&fx.plus).is_empty());
    }
}

// =============================================================================================
// Gate 2: net install from manifest / .pkg directories, remote refusal, workspace confinement
// =============================================================================================

const NETDEMO_PKG: &str = "v 3\nd 'NETDEMO': synthetic AIE-83 net fixture\nd Distribution-Date: 20260115\nf netdemo.ado\nf docs/netdemo.sthlp\na netdemo_data.csv\ne\n";
const NETDEMO_ADO: &str = "*! version 0.9.0  synthetic AIE-83 net fixture\nprogram define netdemo\n    scalar netdemo_ran = 7\nend\n";

fn stage_netdemo(dir: &Path, ado: &str) {
    write(&dir.join("netdemo.pkg"), NETDEMO_PKG.as_bytes());
    write(&dir.join("netdemo.ado"), ado.as_bytes());
    write(
        &dir.join("docs").join("netdemo.sthlp"),
        b"{smcl}\nsynthetic\n",
    );
    write(&dir.join("netdemo_data.csv"), b"a,b\n1,2\n");
}

#[test]
fn net_install_supports_manifest_and_pkg_directories_and_refuses_remote_urls() {
    let fx = Fixture::new();
    let pkgdir = fx.base.join("bundle").join("ado").join("netdemo");
    stage_netdemo(&pkgdir, NETDEMO_ADO);
    stage_mirdemo(&fx.mirror, MIRDEMO_ADO);
    let mut session = fx.bare_session();

    // `.pkg` install: `f` members go to letter dirs, the `a` ancillary file only with `all`.
    ok(
        &mut session,
        &format!("net install netdemo, from(\"{}\")", pkgdir.display()),
    );
    assert!(fx.plus.join("n").join("netdemo.ado").is_file());
    assert!(fx.plus.join("n").join("netdemo.sthlp").is_file());
    assert!(!fx.work.join("netdemo_data.csv").exists());
    let ledger = fs::read_to_string(fx.plus.join("stata.trk")).unwrap();
    assert!(
        ledger.contains(&format!("S {}\n", pkgdir.display())),
        "{ledger}"
    );
    assert!(ledger.contains("D 20260115\n"));
    assert!(ledger.contains(&format!(
        "d SHA256 n/netdemo.ado {}\n",
        sha256_hex(NETDEMO_ADO.as_bytes())
    )));
    ok(
        &mut session,
        &format!("net install netdemo, from(\"{}\") all", pkgdir.display()),
    );
    assert_eq!(
        fs::read(fx.work.join("netdemo_data.csv")).unwrap(),
        b"a,b\n1,2\n"
    );

    // Changed bytes: r(602) without replace (nothing written), installed with replace.
    let v2 = NETDEMO_ADO.replace("0.9.0", "1.0.0");
    stage_netdemo(&pkgdir, &v2);
    assert_eq!(
        rc_of(
            &mut session,
            &format!("net install netdemo, from(\"{}\")", pkgdir.display())
        ),
        602
    );
    assert_eq!(
        fs::read_to_string(fx.plus.join("n").join("netdemo.ado")).unwrap(),
        NETDEMO_ADO
    );
    // `net from` sets the default source directory for a later `net install`.
    ok(&mut session, &format!("net from \"{}\"", pkgdir.display()));
    ok(&mut session, "net install netdemo, replace");
    assert_eq!(
        fs::read_to_string(fx.plus.join("n").join("netdemo.ado")).unwrap(),
        v2
    );
    session.clear_output();
    ok(&mut session, "net describe netdemo");
    let described = session.take_output();
    assert!(
        described.contains("n/netdemo.ado  sha256 (unpinned)"),
        "{described}"
    );
    assert!(described.contains("DISTRIBUTION-DATE:   20260115"));

    // Manifest-based (pinned) net install from a local mirror directory.
    ok(
        &mut session,
        &format!("net install mirdemo, from(\"{}\")", fx.mirror.display()),
    );
    assert!(fx.plus.join("m").join("mirdemo.ado").is_file());

    // Installed packages run in a fresh session; `ado` lists and uninstalls them.
    let mut fresh = fx.bare_session();
    ok(&mut fresh, "netdemo");
    assert_eq!(fresh.scalar("netdemo_ran"), Some(&StataScalar::Float(7.0)));
    fresh.clear_output();
    ok(&mut fresh, "ado dir");
    let listing = fresh.take_output();
    assert!(
        listing.contains("[1] package mirdemo from")
            && listing.contains("[2] package netdemo from")
    );
    ok(&mut fresh, "ado uninstall [2]");
    assert!(!fx.plus.join("n").join("netdemo.ado").exists());
    assert!(fx.plus.join("m").join("mirdemo.ado").exists());
    assert_eq!(rc_of(&mut fresh, "ado uninstall netdemo"), 111);

    // A `.pkg` member may not leave its package directory.
    write(&pkgdir.join("escape.pkg"), b"f ../escape.ado\n");
    assert_eq!(
        rc_of(
            &mut session,
            &format!("net install escape, from(\"{}\")", pkgdir.display())
        ),
        198
    );

    // Under offline policy, remote network sources fail closed with r(631) and touch nothing;
    // unsupported `ssc hot` still fails with r(199).
    session.set_network_policy(NetworkPolicy::Offline);
    let before = files_under(&fx.plus);
    for command in [
        "net install netdemo, from(https://example.org/stata/netdemo)",
        "net install netdemo, from(\"http://fmwww.bc.edu/repec/bocode/n\")",
        "net describe netdemo, from(https://example.org/stata)",
        "net from https://example.org/stata",
        "net from www.example.org/stata",
    ] {
        assert_eq!(rc_of(&mut session, command), NETWORK_DENIED_RC, "{command}");
    }
    assert_eq!(rc_of(&mut session, "ssc hot"), 199, "ssc hot");
    assert_eq!(files_under(&fx.plus), before);
    assert_eq!(
        rc_of(
            &mut session,
            "net install nosuchpkg, from(\"/nonexistent/dir\")"
        ),
        601
    );
}

#[test]
fn installs_respect_the_workspace_root_policy() {
    let fx = Fixture::new();
    // Mirror OUTSIDE the workspace root (`work/`); PLUS inside it.
    stage_mirdemo(&fx.mirror, MIRDEMO_ADO);
    let inside_plus = fx.work.join("ado").join("plus");
    let confined = |mirror: Option<&Path>, plus: &Path| {
        let mut session = StataSession::new(&fx.work);
        session.set_ado_sysdirs(AdoSysdirs {
            personal: None,
            plus: Some(plus.to_path_buf()),
            oldplace: None,
        });
        session.set_workspace_policy(WorkspaceRootPolicy::confined(&fx.work).expect("confine"));
        if let Some(mirror) = mirror {
            session.set_global_macro(MIRROR_GLOBAL, mirror.display().to_string());
        }
        session
    };

    let mut session = confined(Some(&fx.mirror), &inside_plus);
    assert_eq!(
        rc_of(&mut session, "ssc install mirdemo"),
        WORKSPACE_DENIED_RC
    );
    assert_eq!(
        rc_of(
            &mut session,
            &format!("net install mirdemo, from(\"{}\")", fx.mirror.display())
        ),
        WORKSPACE_DENIED_RC
    );
    // A symlink inside the root pointing at the outside mirror is refused as well.
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(&fx.mirror, fx.work.join("linkmirror")).unwrap();
        assert_eq!(
            rc_of(&mut session, "net install mirdemo, from(linkmirror)"),
            WORKSPACE_DENIED_RC
        );
    }
    assert!(files_under(&inside_plus).is_empty());
    // `sysdir set` and `net set ado` cannot point outside the root either.
    assert_eq!(
        rc_of(
            &mut session,
            &format!("sysdir set PLUS \"{}\"", fx.plus.display())
        ),
        WORKSPACE_DENIED_RC
    );
    assert_eq!(
        rc_of(
            &mut session,
            &format!("net set ado \"{}\"", fx.plus.display())
        ),
        WORKSPACE_DENIED_RC
    );

    // A mirror inside the root installs into the confined PLUS.
    let local_mirror = fx.work.join("localmirror");
    stage_mirdemo(&local_mirror, MIRDEMO_ADO);
    ok(&mut session, "net install mirdemo, from(localmirror)");
    assert!(inside_plus.join("m").join("mirdemo.ado").is_file());
    let mut session = confined(Some(&local_mirror), &inside_plus);
    ok(&mut session, "ssc install mirdemo");

    // PLUS outside the root: refused before anything is written.
    let mut session = confined(Some(&local_mirror), &fx.plus);
    assert_eq!(
        rc_of(&mut session, "ssc install mirdemo"),
        WORKSPACE_DENIED_RC
    );
    assert!(files_under(&fx.plus).is_empty());
    // `sysdir set PLUS` inside the root redirects the install target.
    ok(&mut session, "sysdir set PLUS \"ado/plus2\"");
    ok(&mut session, "ssc install mirdemo");
    assert!(
        fx.work
            .join("ado")
            .join("plus2")
            .join("m")
            .join("mirdemo.ado")
            .is_file()
    );
}

/// Like the ado-path walk (which opens a sysdir as a trusted base), an install root that is a
/// symlink to a directory is used, but a symlinked letter directory below it is refused: the
/// loader would never search it, so nothing is written through it.
#[cfg(unix)]
#[test]
fn symlinked_plus_root_is_trusted_but_symlinked_letter_dirs_are_refused() {
    let fx = Fixture::new();
    let real = fx.base.join("realplus");
    let elsewhere = fx.base.join("elsewhere");
    fs::create_dir_all(&real).unwrap();
    fs::create_dir_all(&elsewhere).unwrap();
    fs::create_dir_all(fx.plus.parent().unwrap()).unwrap();
    std::os::unix::fs::symlink(&real, &fx.plus).unwrap();
    let mut session = fx.session();
    ok(&mut session, "ssc install reghdfe");
    assert!(real.join("r").join("reghdfe.ado").is_file());
    session.clear_output();
    ok(&mut session, "which reghdfe");
    assert!(session.take_output().contains("*! version 6.12.3"));

    std::os::unix::fs::symlink(&elsewhere, real.join("i")).unwrap();
    assert_eq!(rc_of(&mut session, "ssc install ivreg2"), 603);
    assert!(files_under(&elsewhere).is_empty());
    assert!(
        !fs::read_to_string(real.join("stata.trk"))
            .unwrap()
            .contains("ivreg2")
    );
}

// =============================================================================================
// Gate 3: opaque binary members fail closed with r(199)
// =============================================================================================

#[test]
fn opaque_binary_members_fail_closed_with_rc_199_and_install_nothing() {
    let fx = Fixture::new();
    let ado = b"program define bindemo\nend\n".as_slice();
    let mut packages = Vec::new();
    for ext in ["plugin", "dll", "so", "dylib", "mlib"] {
        let name = format!("bin_{ext}");
        let binary = format!("bindemo.{ext}");
        write(&fx.mirror.join(&name).join("bindemo.ado"), ado);
        write(&fx.mirror.join(&name).join(&binary), b"\x7fELF synthetic");
        packages.push(package_json(
            &name,
            "pure_source",
            &[
                member_json("bindemo.ado", Some(&sha256_hex(ado))),
                member_json(&binary, Some(&sha256_hex(b"\x7fELF synthetic"))),
            ],
        ));
    }
    // A binary member that is not even present is refused before any read (r(199), not 601).
    packages.push(package_json(
        "bin_absent",
        "pure_source",
        &[
            member_json("bindemo.ado", Some(&sha256_hex(ado))),
            member_json("lbindemo.mlib", Some(&"0".repeat(64))),
        ],
    ));
    write(&fx.mirror.join("bin_absent").join("bindemo.ado"), ado);
    // A package declared opaque_binary is refused even with only text members.
    write(&fx.mirror.join("bin_kind").join("bindemo.ado"), ado);
    packages.push(package_json(
        "bin_kind",
        "opaque_binary",
        &[member_json("bindemo.ado", Some(&sha256_hex(ado)))],
    ));
    write_manifest(&fx.mirror, &packages);

    let mut session = fx.session();
    for name in [
        "bin_plugin",
        "bin_dll",
        "bin_so",
        "bin_dylib",
        "bin_mlib",
        "bin_absent",
        "bin_kind",
    ] {
        assert_eq!(
            rc_of(&mut session, &format!("ssc install {name}")),
            199,
            "{name}"
        );
        assert_eq!(
            rc_of(
                &mut session,
                &format!("net install {name}, from(\"{}\")", fx.mirror.display())
            ),
            199,
            "{name}"
        );
    }
    session.clear_output();
    ok(&mut session, "ssc describe bin_dll");
    assert!(
        session
            .take_output()
            .contains("installation is refused (r(199))")
    );

    // `.pkg` files: binary `f` members and `g`/`h` platform lines are refused the same way.
    let pkgdir = fx.base.join("pkgbin");
    write(&pkgdir.join("bindemo.ado"), ado);
    write(
        &pkgdir.join("pkgdll.pkg"),
        b"f bindemo.ado\nf bindemo.dll\n",
    );
    write(
        &pkgdir.join("pkgso.pkg"),
        b"f bindemo.ado\nF lib/bindemo.so\n",
    );
    write(
        &pkgdir.join("pkgplat.pkg"),
        b"f bindemo.ado\ng LINUX64 bindemo.plugin\n",
    );
    write(
        &pkgdir.join("pkgh.pkg"),
        b"f bindemo.ado\nh bindemo.plugin\n",
    );
    for name in ["pkgdll", "pkgso", "pkgplat", "pkgh"] {
        assert_eq!(
            rc_of(
                &mut session,
                &format!("net install {name}, from(\"{}\")", pkgdir.display())
            ),
            199,
            "{name}"
        );
    }
    assert!(
        files_under(&fx.plus).is_empty(),
        "opaque binaries: PLUS untouched"
    );
}

// =============================================================================================
// Gate 4: native companion version-probe headers
// =============================================================================================

const COMPANION_PATHS: &[(&str, &str)] = &[
    ("reghdfe", "r/reghdfe.ado"),
    ("ivreghdfe", "i/ivreghdfe.ado"),
    ("ivreg2", "i/ivreg2.ado"),
    ("ppmlhdfe", "p/ppmlhdfe.ado"),
    ("estout", "e/estout.ado"),
    ("esttab", "e/esttab.ado"),
    ("gtools", "g/gtools.ado"),
    ("outreg2", "o/outreg2.ado"),
    ("rdrobust", "r/rdrobust.ado"),
];

const NATIVE_DATA: &str = "clear\nset obs 60\ngen g = mod(_n, 5)\ngen x = mod(_n * 7, 13) / 3\ngen z = mod(_n * 11, 17) / 4\ngen w = x + z / 2 + mod(_n, 4) / 5\ngen y = 1 + 0.5 * w + 0.3 * x + g / 2 + mod(_n * 5, 9) / 7\ngen yc = mod(_n * 3, 7)\n";

#[test]
fn native_companion_headers_install_parse_and_never_shadow_native_dispatch() {
    let fx = Fixture::new();
    let mut session = fx.session();
    for family in [
        "reghdfe",
        "ivreghdfe",
        "ivreg2",
        "ppmlhdfe",
        "estout",
        "gtools",
        "outreg2",
        "rdrobust",
    ] {
        ok(&mut session, &format!("ssc install {family}"));
    }
    let version_of = |command: &str| {
        NATIVE_COMPANIONS
            .iter()
            .find(|c| c.commands.contains(&command))
            .map(|c| c.version)
            .expect("companion family")
    };
    for (command, rel) in COMPANION_PATHS {
        let path = fx.plus.join(rel);
        let text = fs::read_to_string(&path).unwrap_or_else(|_| panic!("{rel} installed"));
        let version = version_of(command);
        assert_eq!(text, pkg_mirror::companion_header_source(command, version));
        assert!(text.starts_with(&format!(
            "*! version {version}  Rustata native companion header\n"
        )));
        session.clear_output();
        ok(&mut session, &format!("which {command}"));
        let which = session.take_output();
        assert!(which.contains(&path.display().to_string()), "{which}");
        assert!(which.contains(&format!(
            "*! version {version}  Rustata native companion header"
        )));
    }
    session.clear_output();
    ok(&mut session, "ssc describe reghdfe");
    let described = session.take_output();
    assert!(
        described.contains("KIND:                native_companion"),
        "{described}"
    );
    assert!(described.contains("VERSION:             6.12.3"));

    // `replace`: an edited companion is refused (r(602)) and restored with `replace`.
    let reghdfe = fx.plus.join("r").join("reghdfe.ado");
    fs::write(
        &reghdfe,
        "*! version 0.0.1 edited\nprogram define reghdfe\nend\n",
    )
    .unwrap();
    assert_eq!(rc_of(&mut session, "ssc install reghdfe"), 602);
    ok(&mut session, "ssc install reghdfe, replace");
    assert_eq!(
        fs::read_to_string(&reghdfe).unwrap(),
        pkg_mirror::companion_header_source("reghdfe", "6.12.3")
    );

    // Native dispatch keeps priority: in a fresh session every native family runs its Rust
    // implementation; no companion program is loaded and no DiskAdo trace entry appears.
    let mut fresh = fx.bare_session();
    fresh.run_script(NATIVE_DATA).expect("data");
    let natives: &[(&str, &str)] = &[
        ("reghdfe", "reghdfe y x, absorb(g)"),
        ("ivreghdfe", "ivreghdfe y x (w = z), absorb(g)"),
        ("ivreg2", "ivreg2 y x (w = z)"),
        ("ppmlhdfe", "ppmlhdfe yc x, absorb(g)"),
        ("eststo", "eststo m1: regress y x"),
        ("estadd", "estadd scalar extra = 3"),
        ("esttab", "esttab m1"),
        ("estout", "estout m1"),
    ];
    for (command, line) in natives {
        ok(&mut fresh, line);
        assert!(
            fresh.program(command).is_none(),
            "{command}: companion program loaded"
        );
        if matches!(*command, "reghdfe" | "ivreghdfe" | "ivreg2" | "ppmlhdfe") {
            assert!(
                fresh
                    .e_returns()
                    .get_macro("cmd")
                    .is_some_and(|c| !c.is_empty()),
                "{command}: native e(cmd)"
            );
        }
    }
    let disk: Vec<&str> = fresh
        .execution_trace()
        .iter()
        .filter(|e| matches!(e.kind, TraceKind::DiskAdo))
        .map(|e| e.name.as_str())
        .collect();
    assert!(
        disk.is_empty(),
        "native commands autoloaded companions: {disk:?}"
    );

    // Native commands implemented (`outreg2`, `rdrobust`) also dispatch natively
    // rather than autoloading their companion stubs (bare invocation reports syntax/arg error,
    // not stub rc 199, and produces no DiskAdo trace entry).
    for command in ["outreg2", "rdrobust"] {
        let rc = rc_of(&mut fresh, command);
        assert_ne!(rc, 199, "{command} unexpectedly hit companion stub");
        assert!(
            fresh.program(command).is_none(),
            "{command}: companion program loaded"
        );
        assert!(
            !fresh
                .execution_trace()
                .iter()
                .any(|e| matches!(e.kind, TraceKind::DiskAdo) && e.name == command),
            "{command}: autoloaded companion"
        );
    }

    // Families without a native implementation yet autoload their stub, which fails cleanly.
    let command = "gtools";
    assert_eq!(rc_of(&mut fresh, command), 199, "{command}");
    assert!(
        fresh
            .execution_trace()
            .iter()
            .any(|e| { matches!(e.kind, TraceKind::DiskAdo) && e.name == command })
    );
}

// =============================================================================================
// Gate 5: the pin catalog
// =============================================================================================

#[test]
fn pin_catalog_separates_licences_and_covers_every_required_wave2_package() {
    let catalog = pkg_mirror::builtin_manifest();
    catalog.validate().expect("catalog validates");
    let json: serde_json::Value = serde_json::from_str(&catalog.to_json_pretty()).unwrap();
    for package in json["packages"].as_array().expect("packages") {
        let object = package.as_object().expect("package object");
        assert!(object.contains_key("bundle_license"), "{package}");
        assert!(
            object["dependency_license"]
                .as_str()
                .is_some_and(|l| !l.is_empty())
        );
    }
    for name in REQUIRED_WAVE2_PACKAGES {
        let package = catalog
            .package(name)
            .unwrap_or_else(|| panic!("{name} is pinned"));
        assert_eq!(package.kind, PackageKind::PureSource, "{name}");
        assert!(package.opaque_binary_members().is_empty(), "{name}");
        assert!(!package.dependency_license.is_empty(), "{name}");
        let identity_only = matches!(*name, "mhtreg");
        assert_eq!(
            package.members.iter().all(|m| m.sha256.is_some()),
            !identity_only,
            "{name}: digests"
        );
    }
    // The 11 econometrics packages of the parity suite plus ftools / moremata carry
    // real digests and an exact identity (version and/or Git SHA).
    for name in [
        "rdperm",
        "sreg",
        "regsensitivity",
        "ivcrc",
        "sdid",
        "did_imputation",
        "eventstudyinteract",
        "csdid",
        "drdid",
        "boottest",
        "weakivtest",
        "did_multiplegt_dyn",
        "ftools",
        "moremata",
    ] {
        let package = catalog.package(name).unwrap();
        assert!(package.members.iter().all(|m| m.sha256.is_some()), "{name}");
        assert!(!package.version.is_empty(), "{name}");
    }
    // Packages vendored from CC0 replication bundles keep the bundle licence separate from the
    // dependency licence; packages from their own upstream have no bundle licence.
    for name in ["iebaltab", "rwolf2", "did_multiplegt_dyn", "weakivtest"] {
        let package = catalog.package(name).unwrap();
        assert_eq!(package.bundle_license.as_deref(), Some("CC0 1.0"), "{name}");
        assert_ne!(package.dependency_license, "CC0 1.0", "{name}");
    }
    for name in ["ftools", "moremata", "sreg", "boottest", "csdid"] {
        assert_eq!(
            catalog.package(name).unwrap().bundle_license,
            None,
            "{name}"
        );
    }
    assert!(
        catalog
            .package("ftools")
            .unwrap()
            .members
            .iter()
            .any(|m| m.file == "ms_get_version.ado")
    );
    // The native-companion families are catalogued with Rustata's own licence.
    for companion in NATIVE_COMPANIONS {
        let package = catalog.package(companion.package).unwrap();
        assert_eq!(package.kind, PackageKind::NativeCompanion);
        assert_eq!(package.dependency_license, pkg_mirror::COMPANION_LICENSE);
    }
}

/// An unsandboxed `rustata-cli` `ssc install gtools` (native companion) must write into
/// Rustata's own managed `PLUS` directory (`$HOME/.rustata/ado/plus`), leaving any existing Stata
/// `$HOME/ado/plus/stata.trk` and `$HOME/ado/plus/` tree completely untouched.
#[test]
fn unsandboxed_cli_ssc_install_never_pollutes_host_stata_ado_plus() {
    let tmp = TempDir::new().expect("tempdir");
    let home = fs::canonicalize(tmp.path()).expect("canonical tempdir");
    let work = home.join("work");
    let stata_plus = home.join("ado").join("plus");
    fs::create_dir_all(&work).unwrap();
    fs::create_dir_all(&stata_plus).unwrap();
    let original_trk = "* 00000001\n*! version 1.0.0\nS http://example.invalid\nN ftools.pkg\nD  7 Dec 2026\nU 1\nf f/ftools.ado\ne\n";
    fs::write(stata_plus.join("stata.trk"), original_trk).unwrap();

    let do_file = work.join("install_gtools.do");
    fs::write(&do_file, "ssc install gtools\n").unwrap();

    let cli = rustata_stata_test::RustataEngine::new()
        .cli_binary()
        .expect("provision rustata-cli");
    let state_root = home.join("state");
    let output = std::process::Command::new(&cli)
        .args([
            "run",
            "--working-directory",
            work.to_str().unwrap(),
            do_file.to_str().unwrap(),
        ])
        .env("HOME", &home)
        .env("RUSTATA_STATE_ROOT", &state_root)
        .env_remove("XDG_DATA_HOME")
        .env_remove("RUSTATA_ADO_HOME")
        .output()
        .expect("run rustata-cli");
    assert!(
        output.status.success(),
        "rustata-cli run failed:\nstdout: {}\nstderr: {}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );

    // Stata's ~/ado/plus/ is completely untouched.
    assert_eq!(
        fs::read_to_string(stata_plus.join("stata.trk")).unwrap(),
        original_trk,
        "Stata's ~/ado/plus/stata.trk must never be modified by Rustata"
    );
    assert!(
        !stata_plus.join("g").join("gtools.ado").exists(),
        "Rustata native-companion stub must never be written into Stata's ~/ado/plus/"
    );

    // Rustata wrote its companion stub into ~/.rustata/ado/plus instead.
    let rustata_plus = home.join(".rustata").join("ado").join("plus");
    assert!(rustata_plus.join("g").join("gtools.ado").is_file());
    assert!(
        fs::read_to_string(rustata_plus.join("stata.trk"))
            .unwrap()
            .contains("N gtools.pkg\n")
    );
}

/// Project-local `adopath ++` `.ado` files take precedence over native community fast
/// paths by default (`Auto`), while standard `PLUS` installs stay native unless `--prefer-ado`
/// (`set rustata_prefer_ado on`) is active; Rustata companion stubs never shadow native dispatch
/// even under `--prefer-ado`; and `--prefer-native` (`set rustata_native_community on`) forces
/// native dispatch with a deduplicated diagnostic warning naming the shadowed local file.
#[test]
fn project_local_adopath_prepend_overrides_native_community_fast_paths_and_controls() {
    let fx = Fixture::new();

    // 1. Place a REAL (non-stub) `ivreg2.ado` in `PLUS/i/ivreg2.ado` and a DIFFERENT custom
    //    `ivreg2.ado` in project-local `./local_ado/i/ivreg2.ado`.
    let plus_iv = fx.plus.join("i").join("ivreg2.ado");
    fs::create_dir_all(plus_iv.parent().unwrap()).unwrap();
    let plus_src = "*! version 9.9.9 plus test\n\
        program define ivreg2, eclass\n\
            version 11\n\
            ereturn clear\n\
            ereturn scalar from_plus = 1\n\
        end\n";
    fs::write(&plus_iv, plus_src).unwrap();

    let local_dir = fx.work.join("local_ado");
    let local_iv = local_dir.join("i").join("ivreg2.ado");
    fs::create_dir_all(local_iv.parent().unwrap()).unwrap();
    let local_src = "*! version 02.2.08 legacy local test\n\
        program define ivreg2, eclass\n\
            version 11\n\
            ereturn clear\n\
            ereturn scalar from_local = 1\n\
        end\n";
    fs::write(&local_iv, local_src).unwrap();
    let local_sha = rustata_kernel::ado_loader::source_sha256_hex(local_src.as_bytes());
    let plus_sha = rustata_kernel::ado_loader::source_sha256_hex(plus_src.as_bytes());

    // Install a Rustata native-companion stub for `reghdfe` into `PLUS`.
    let mut setup = fx.bare_session();
    ok(&mut setup, "ssc install reghdfe");

    // 2. Under default `Auto` with NO `adopath ++`: `PLUS/i/ivreg2.ado` does NOT shadow native
    //    `ivreg2`; native Rust fast path executes cleanly with zero `DiskAdo` trace.
    let mut auto_plus = fx.bare_session();
    auto_plus.run_script(NATIVE_DATA).unwrap();
    ok(&mut auto_plus, "ivreg2 y x (w = z)");
    assert_eq!(auto_plus.e_returns().get_macro("cmd"), Some("ivreg2"));
    assert!(auto_plus.e_returns().get_scalar("from_plus").is_none());
    assert!(
        auto_plus
            .execution_trace()
            .iter()
            .all(|e| e.kind != TraceKind::DiskAdo)
    );

    // 3. Under `set rustata_prefer_ado on` (`--prefer-ado`): non-stub `PLUS/i/ivreg2.ado` runs
    //    with full `DiskAdo` provenance, while the companion stub `PLUS/r/reghdfe.ado` is skipped
    //    so native `reghdfe` still runs cleanly.
    ok(&mut auto_plus, "set rustata_prefer_ado on");
    ok(&mut auto_plus, "local p = c(rustata_prefer_ado)");
    assert_eq!(auto_plus.local_macro("p"), Some("on"));
    ok(&mut auto_plus, "local n = c(rustata_native_community)");
    assert_eq!(auto_plus.local_macro("n"), Some("off"));
    ok(&mut auto_plus, "ivreg2 y x (w = z)");
    assert_eq!(
        auto_plus.e_returns().get_scalar("from_plus"),
        Some(&rustata_kernel::StataScalar::Float(1.0))
    );
    assert!(auto_plus.execution_trace().iter().any(|e| {
        e.kind == TraceKind::DiskAdo && e.name == "ivreg2" && e.source_sha256 == plus_sha
    }));
    // Companion stub for `reghdfe` must NOT shadow native `reghdfe` even under `--prefer-ado`.
    ok(&mut auto_plus, "reghdfe y x, absorb(g)");
    assert_eq!(auto_plus.e_returns().get_macro("cmd"), Some("reghdfe"));
    assert!(
        auto_plus
            .execution_trace()
            .iter()
            .all(|e| !(e.kind == TraceKind::DiskAdo && e.name == "reghdfe"))
    );

    // 4. Switching back (`set rustata_prefer_ado off`) drops the cached `PLUS` program and
    //    restores native `ivreg2` dispatch.
    ok(&mut auto_plus, "set rustata_prefer_ado off");
    ok(&mut auto_plus, "ivreg2 y x (w = z)");
    assert_eq!(auto_plus.e_returns().get_macro("cmd"), Some("ivreg2"));
    assert!(auto_plus.e_returns().get_scalar("from_plus").is_none());

    // 5. Under default `Auto` WITH `adopath ++ "local_ado"`: project-local `ivreg2.ado` shadows
    //    native `ivreg2` automatically and records `TraceKind::DiskAdo` with its path + SHA-256.
    let mut local_sess = fx.bare_session();
    local_sess.run_script(NATIVE_DATA).unwrap();
    ok(&mut local_sess, r#"adopath ++ "local_ado""#);
    ok(&mut local_sess, "ivreg2 y x (w = z)");
    assert_eq!(
        local_sess.e_returns().get_scalar("from_local"),
        Some(&rustata_kernel::StataScalar::Float(1.0))
    );
    let local_trace = local_sess
        .execution_trace()
        .iter()
        .find(|e| e.kind == TraceKind::DiskAdo && e.name == "ivreg2")
        .expect("local ivreg2 DiskAdo trace entry");
    assert_eq!(local_trace.source_sha256, local_sha);
    assert_eq!(
        local_trace.source_path.as_deref(),
        Some(fs::canonicalize(&local_iv).unwrap().as_path())
    );

    // 6. Under `set rustata_native_community on` (`--prefer-native`): native `ivreg2` wins even
    //    with `adopath ++ "local_ado"`, emitting a deduplicated warning naming the shadowed path.
    local_sess.clear_output();
    ok(&mut local_sess, "set rustata_native_community on");
    ok(&mut local_sess, "ivreg2 y x (w = z)");
    ok(&mut local_sess, "ivreg2 y x (w = z)");
    assert_eq!(local_sess.e_returns().get_macro("cmd"), Some("ivreg2"));
    assert!(local_sess.e_returns().get_scalar("from_local").is_none());
    let out = local_sess.take_output();
    let warn_count = out
        .lines()
        .filter(|l| l.contains("shadowing local ado") && l.contains("ivreg2.ado"))
        .count();
    assert_eq!(
        warn_count, 1,
        "expected exactly one deduplicated shadowing note, got:\n{out}"
    );

    // 7. `by g: gegen ...` honors a project-local `byable(onecall)` `gegen.ado` with `_by() == 1`.
    let local_gegen = local_dir.join("g").join("gegen.ado");
    fs::create_dir_all(local_gegen.parent().unwrap()).unwrap();
    fs::write(
        &local_gegen,
        "program define gegen, byable(onecall)\n\
             version 12\n\
             scalar g_was_by = _by()\n\
             global g_byvars \"`_byvars'\"\n\
         end\n",
    )
    .unwrap();
    ok(&mut local_sess, "set rustata_native_community auto");
    ok(&mut local_sess, "bysort g: gegen dummy = mean(y)");
    assert_eq!(
        local_sess.scalar("g_was_by"),
        Some(&rustata_kernel::StataScalar::Float(1.0))
    );
    assert_eq!(local_sess.global_macro("g_byvars"), Some("g"));
}

/// Verify CLI `--offline` and `RUSTATA_OFFLINE=1` fail closed with `r(631)` and that
/// live CLI `ssc install` against a loopback SSC server installs into Rustata's managed
/// `~/.rustata/ado/plus` without touching host Stata's `~/ado/plus`.
#[test]
fn cli_offline_flags_and_loopback_live_ssc_install_respect_managed_plus() {
    use std::io::{Read as _, Write as _};
    use std::net::{TcpListener, TcpStream};
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};

    let tmp = TempDir::new().expect("tempdir");
    let home = fs::canonicalize(tmp.path()).expect("canonical tempdir");
    let work = home.join("work");
    let stata_plus = home.join("ado").join("plus");
    fs::create_dir_all(&work).unwrap();
    fs::create_dir_all(&stata_plus).unwrap();
    let original_trk = "* 00000000\n";
    fs::write(stata_plus.join("stata.trk"), original_trk).unwrap();

    let cli = rustata_stata_test::RustataEngine::new()
        .cli_binary()
        .expect("provision rustata-cli");
    let state_root = home.join("state");

    // 1. `--offline` flag blocks live `ssc install` with r(631).
    let out_flag = std::process::Command::new(&cli)
        .args([
            "--json",
            "eval",
            "--offline",
            "--working-directory",
            work.to_str().unwrap(),
            "ssc install unique",
        ])
        .env("HOME", &home)
        .env("RUSTATA_STATE_ROOT", &state_root)
        .env_remove("RUSTATA_PKG_MIRROR")
        .env_remove("RUSTATA_OFFLINE")
        .env_remove("RUSTATA_ADO_HOME")
        .env_remove("XDG_DATA_HOME")
        .output()
        .expect("run cli --offline");
    assert!(!out_flag.status.success());
    let json_flag: serde_json::Value =
        serde_json::from_slice(&out_flag.stdout).expect("json error payload");
    assert_eq!(json_flag["rc"].as_i64(), Some(i64::from(NETWORK_DENIED_RC)));

    // 2. `RUSTATA_OFFLINE=1` blocks live `ssc install` with r(631).
    let out_env = std::process::Command::new(&cli)
        .args([
            "--json",
            "eval",
            "--working-directory",
            work.to_str().unwrap(),
            "ssc install unique",
        ])
        .env("HOME", &home)
        .env("RUSTATA_STATE_ROOT", &state_root)
        .env("RUSTATA_OFFLINE", "1")
        .env_remove("RUSTATA_PKG_MIRROR")
        .env_remove("RUSTATA_ADO_HOME")
        .env_remove("XDG_DATA_HOME")
        .output()
        .expect("run cli RUSTATA_OFFLINE=1");
    assert!(!out_env.status.success());
    let json_env: serde_json::Value =
        serde_json::from_slice(&out_env.stdout).expect("json error payload");
    assert_eq!(json_env["rc"].as_i64(), Some(i64::from(NETWORK_DENIED_RC)));

    // 3. Loopback live SSC install via CLI writes into ~/.rustata/ado/plus, never ~/ado/plus.
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind loopback");
    let addr = listener.local_addr().unwrap();
    let stop = Arc::new(AtomicBool::new(false));
    let stop_bg = Arc::clone(&stop);
    let server = std::thread::spawn(move || {
        for stream in listener.incoming() {
            if stop_bg.load(Ordering::Acquire) {
                break;
            }
            let Ok(mut stream) = stream else { continue };
            let mut buf = [0u8; 2048];
            let Ok(n) = stream.read(&mut buf) else {
                continue;
            };
            let line = String::from_utf8_lossy(&buf[..n]);
            let path = line
                .lines()
                .next()
                .and_then(|l| l.split_whitespace().nth(1))
                .unwrap_or("");
            let (status, body): (&str, &[u8]) = match path {
                "/c/clidemo.pkg" => (
                    "200 OK",
                    b"d 'CLIDEMO': loopback cli test\nd Distribution-Date: 20261213\nf clidemo.ado\ne\n",
                ),
                "/c/clidemo.ado" => (
                    "200 OK",
                    b"*! version 1.0.0 cli\nprogram define clidemo\n    display \"CLIDEMO_RAN_OK\"\nend\n",
                ),
                _ => ("404 Not Found", b""),
            };
            let head = format!(
                "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                body.len()
            );
            let _ = stream.write_all(head.as_bytes());
            let _ = stream.write_all(body);
        }
    });

    let do_file = work.join("install_and_run.do");
    fs::write(&do_file, "ssc install clidemo\nclidemo\n").unwrap();
    let out_live = std::process::Command::new(&cli)
        .args([
            "run",
            "--working-directory",
            work.to_str().unwrap(),
            do_file.to_str().unwrap(),
        ])
        .env("HOME", &home)
        .env("RUSTATA_STATE_ROOT", &state_root)
        .env("RUSTATA_SSC_BASE_URL", format!("http://{addr}"))
        .env_remove("RUSTATA_PKG_MIRROR")
        .env_remove("RUSTATA_OFFLINE")
        .env_remove("RUSTATA_ADO_HOME")
        .env_remove("XDG_DATA_HOME")
        .output()
        .expect("run cli loopback ssc install");

    stop.store(true, Ordering::Release);
    let _ = TcpStream::connect(addr);
    let _ = server.join();

    assert!(
        out_live.status.success(),
        "cli loopback ssc install failed:\nstdout: {}\nstderr: {}",
        String::from_utf8_lossy(&out_live.stdout),
        String::from_utf8_lossy(&out_live.stderr)
    );
    assert!(
        String::from_utf8_lossy(&out_live.stdout).contains("CLIDEMO_RAN_OK"),
        "expected clidemo output, got: {}",
        String::from_utf8_lossy(&out_live.stdout)
    );
    assert_eq!(
        fs::read_to_string(stata_plus.join("stata.trk")).unwrap(),
        original_trk
    );
    assert!(!stata_plus.join("c").join("clidemo.ado").exists());
    let rustata_plus = home.join(".rustata").join("ado").join("plus");
    assert!(rustata_plus.join("c").join("clidemo.ado").is_file());
}

/// Opt-in live SSC smoke test (`RUSTATA_LIVE_SSC_TEST=1`): installs real pure-source SSC packages
/// (`unique`, `distinct`, `binscatter`, `winsor2`, plus `fre`) from Boston College RePEc SSC into
/// an isolated temporary `PLUS` directory and verifies:
/// - All five install cleanly via live SSC with verified `stata.trk` entries and `which` hits.
/// - Four (`unique`, `distinct`, `binscatter`, `winsor2`) execute end-to-end via live-downloaded
///   `DiskAdo` in Rustata AND match `stata-se` 19.5 scalar outputs on the exact same `PLUS`.
/// - `fre` is verified for live install + `stata-se` 19.5 execution (Rustata execution awaits
///   Mata `stataversion()`).
#[test]
fn live_ssc_smoke_unique_distinct_fre_binscatter_against_stata_se() {
    if std::env::var("RUSTATA_LIVE_SSC_TEST").ok().as_deref() != Some("1") {
        eprintln!(
            "[skip offline] live_ssc_smoke_unique_distinct_fre_binscatter_against_stata_se: set RUSTATA_LIVE_SSC_TEST=1 to run live Boston College SSC smoke verification"
        );
        return;
    }
    let tmp = TempDir::new().expect("tempdir");
    let base = fs::canonicalize(tmp.path()).expect("canonical tempdir");
    let work = base.join("work");
    let plus = base.join("rustata_home").join("ado").join("plus");
    fs::create_dir_all(&work).unwrap();

    // 1. Install all five pure-source packages live from Boston College SSC via Rustata.
    let mut session = StataSession::new(&work);
    session.set_ado_sysdirs(AdoSysdirs {
        personal: Some(base.join("rustata_home").join("ado").join("personal")),
        plus: Some(plus.clone()),
        oldplace: Some(base.join("rustata_home").join("ado")),
    });
    let live_pkgs = ["unique", "distinct", "binscatter", "winsor2", "fre"];
    for pkg in live_pkgs {
        ok(&mut session, &format!("ssc describe {pkg}"));
        ok(&mut session, &format!("ssc install {pkg}, replace"));
        let letter = pkg_mirror::letter_dir(pkg);
        assert!(
            plus.join(&letter).join(format!("{pkg}.ado")).is_file(),
            "{pkg}.ado installed"
        );
        ok(&mut session, &format!("which {pkg}"));
    }
    let trk = fs::read_to_string(plus.join("stata.trk")).expect("stata.trk written");
    for pkg in live_pkgs {
        assert!(
            trk.contains(&format!("N {pkg}.pkg\n")),
            "missing {pkg} in ledger"
        );
    }

    // 2. Execute four live-installed packages (`unique`, `distinct`, `winsor2`, `binscatter`)
    //    via `DiskAdo` in a fresh Rustata session (`set rustata_prefer_ado on` so `binscatter`
    //    also exercises live-downloaded `PLUS/b/binscatter.ado`).
    let rustata_script = "\
clear
set obs 40
gen int grp = mod(_n - 1, 4) + 1
gen double x = _n / 2.0
gen double y = 2.0 * x + grp + mod(_n, 3)
replace y = 500 in 40
unique grp
scalar r_uniq = r(unique)
scalar r_uniq_n = r(N)
distinct grp
scalar r_dist = r(ndistinct)
scalar r_dist_n = r(N)
winsor2 y, cuts(5 95) suffix(_w)
quietly summarize y_w
scalar r_win_max = round(r(max), 0.001)
set rustata_prefer_ado on
binscatter y x, nquantiles(4) savedata(\"bs_out\") replace
import delimited \"bs_out.csv\", clear
scalar bs_n = _N
";

    let mut fresh = StataSession::new(&work);
    fresh.set_ado_sysdirs(AdoSysdirs {
        personal: Some(base.join("rustata_home").join("ado").join("personal")),
        plus: Some(plus.clone()),
        oldplace: Some(base.join("rustata_home").join("ado")),
    });
    fresh
        .run_script(rustata_script)
        .expect("rustata live ssc script");

    assert_eq!(fresh.scalar("r_uniq"), Some(&StataScalar::Float(4.0)));
    assert_eq!(fresh.scalar("r_uniq_n"), Some(&StataScalar::Float(40.0)));
    assert_eq!(fresh.scalar("r_dist"), Some(&StataScalar::Float(4.0)));
    assert_eq!(fresh.scalar("r_dist_n"), Some(&StataScalar::Float(40.0)));
    assert_eq!(fresh.scalar("bs_n"), Some(&StataScalar::Float(4.0)));
    let rustata_win_max = match fresh.scalar("r_win_max") {
        Some(StataScalar::Float(v)) => *v,
        other => panic!("unexpected r_win_max: {other:?}"),
    };
    assert!(
        rustata_win_max < 100.0,
        "winsor2 did not cap outlier: {rustata_win_max}"
    );
    // Verify all four ran via live-installed DiskAdo.
    for cmd in ["unique", "distinct", "winsor2", "binscatter"] {
        assert!(
            fresh
                .execution_trace()
                .iter()
                .any(|e| e.kind == TraceKind::DiskAdo && e.name == cmd),
            "expected DiskAdo trace for {cmd}"
        );
    }

    // 3. Cross-check against local `stata-se` 19.5 when available (all four Rustata-executed
    //    commands PLUS `fre` to verify the Rustata-installed `PLUS` bytes work identically).
    if std::process::Command::new("stata-se")
        .arg("-h")
        .output()
        .is_ok()
    {
        let stata_work = base.join("stata_work");
        fs::create_dir_all(&stata_work).unwrap();
        let stata_do = stata_work.join("check.do");
        let stata_script = format!(
            "sysdir set PLUS \"{}\"\n\
clear\n\
set obs 40\n\
gen int grp = mod(_n - 1, 4) + 1\n\
gen double x = _n / 2.0\n\
gen double y = 2.0 * x + grp + mod(_n, 3)\n\
replace y = 500 in 40\n\
unique grp\n\
scalar r_uniq = r(unique)\n\
scalar r_uniq_n = r(N)\n\
distinct grp\n\
scalar r_dist = r(ndistinct)\n\
scalar r_dist_n = r(N)\n\
winsor2 y, cuts(5 95) suffix(_w)\n\
quietly summarize y_w\n\
scalar r_win_max = round(r(max), 0.001)\n\
fre grp\n\
scalar r_fre_n = r(N)\n\
scalar r_fre_r = r(r)\n\
binscatter y x, nquantiles(4) savedata(\"bs_out\") replace\n\
import delimited \"bs_out.csv\", clear\n\
scalar bs_n = _N\n\
file open fh using \"res.txt\", write replace\n\
file write fh (scalar(r_uniq)) \" \" (scalar(r_uniq_n)) \" \" (scalar(r_dist)) \" \" (scalar(r_dist_n)) \" \" (scalar(r_win_max)) \" \" (scalar(r_fre_n)) \" \" (scalar(r_fre_r)) \" \" (scalar(bs_n)) _n\n\
file close fh\n",
            plus.display()
        );
        fs::write(&stata_do, stata_script).unwrap();
        let st = std::process::Command::new("stata-se")
            .args(["-b", "do", "check.do"])
            .current_dir(&stata_work)
            .output()
            .expect("run stata-se");
        assert!(st.status.success(), "stata-se exited non-zero");
        let res =
            fs::read_to_string(stata_work.join("res.txt")).expect("stata-se produced res.txt");
        let expected = format!("4 40 4 40 {rustata_win_max} 40 4 4");
        assert_eq!(
            res.trim(),
            expected,
            "stata-se parity mismatch: got {res:?}, expected {expected:?}"
        );
    }
}

/// Synthetic override regression test for `estout`-family dispatch under all three
/// `CommunityDispatchPolicy` modes (`Auto`, `PreferAdo`, `PreferNative`) plus explicit in-memory
/// `program define` override.
#[test]
fn estout_family_dispatch_policy_overrides_and_shadowing_note() {
    let td = tempfile::tempdir().unwrap();
    let local_ado = td.path().join("local_ado");
    fs::create_dir_all(&local_ado).unwrap();
    let local_estout = local_ado.join("estout.ado");
    let local_src = "program define estout, rclass\n    return scalar from_local_estout = 1\nend\n";
    fs::write(&local_estout, local_src).unwrap();
    let local_sha = sha256_hex(local_src.as_bytes());

    let setup = r#"
clear all
set obs 10
gen double x = _n
gen double y = 1 + 2 * x + mod(_n, 3)
quietly regress y x
estimates store m1
"#;

    // 1. Default `Auto` with prepended project-local `estout.ado`: native Rustata `estout` runs
    //    and emits a deduplicated diagnostic note naming the shadowed local file.
    let mut sess = StataSession::new(td.path());
    sess.run_script(setup).unwrap();
    ok(&mut sess, r#"adopath ++ "local_ado""#);
    sess.clear_output();
    ok(&mut sess, "estout m1");
    ok(&mut sess, "estout m1");
    assert!(sess.r_returns().get_scalar("from_local_estout").is_none());
    let out = sess.take_output();
    let auto_warns = out
        .lines()
        .filter(|l| l.contains("shadowing local ado") && l.contains("estout.ado"))
        .count();
    assert_eq!(
        auto_warns, 1,
        "Auto must emit one deduplicated shadowing note for local estout.ado; got:\n{out}"
    );

    // 2. `PreferAdo` (`set rustata_prefer_ado on`): disk `local_ado/estout.ado` runs with
    //    `TraceKind::DiskAdo` provenance and exact SHA-256.
    ok(&mut sess, "set rustata_prefer_ado on");
    ok(&mut sess, "estout m1");
    assert_eq!(
        sess.r_returns().get_scalar("from_local_estout"),
        Some(&rustata_kernel::StataScalar::Float(1.0))
    );
    assert!(sess.execution_trace().iter().any(|e| {
        e.kind == TraceKind::DiskAdo && e.name == "estout" && e.source_sha256 == local_sha
    }));

    // 3. `PreferNative` (`set rustata_native_community on`): native `estout` wins again and
    //    emits a deduplicated shadowing note.
    sess.clear_output();
    sess.r_returns_mut().clear();
    ok(&mut sess, "set rustata_native_community on");
    ok(&mut sess, "estout m1");
    assert!(sess.r_returns().get_scalar("from_local_estout").is_none());
    let out_native = sess.take_output();
    assert!(
        out_native
            .lines()
            .any(|l| l.contains("shadowing local ado") && l.contains("estout.ado")),
        "PreferNative must report shadowed local estout.ado; got:\n{out_native}"
    );

    // 4. Explicit in-memory `program define estout` shadows native even under `Auto`.
    let mut mem_sess = StataSession::new(td.path());
    mem_sess.run_script(setup).unwrap();
    mem_sess
        .run_script(
            "program define estout, rclass\n    return scalar from_mem_estout = 7\nend\nestout m1\n",
        )
        .unwrap();
    assert_eq!(
        mem_sess.r_returns().get_scalar("from_mem_estout"),
        Some(&rustata_kernel::StataScalar::Float(7.0))
    );
}

// =============================================================================================
// Native companion routing + pure-source .mata fallback + strict binary refusal
// =============================================================================================

/// Minimal synchronous loopback HTTP mock server for SSC/GitHub integration tests.
struct MockSscServer {
    addr: std::net::SocketAddr,
    stop: std::sync::Arc<std::sync::atomic::AtomicBool>,
    requests: std::sync::Arc<std::sync::Mutex<Vec<String>>>,
    handle: Option<std::thread::JoinHandle<()>>,
}

impl MockSscServer {
    fn start(routes: std::collections::BTreeMap<String, Vec<u8>>) -> Self {
        use std::io::{Read as _, Write as _};
        use std::net::TcpListener;
        use std::sync::atomic::{AtomicBool, Ordering};
        use std::sync::{Arc, Mutex};

        let listener = TcpListener::bind("127.0.0.1:0").expect("bind loopback");
        let addr = listener.local_addr().unwrap();
        let stop = Arc::new(AtomicBool::new(false));
        let requests = Arc::new(Mutex::new(Vec::new()));
        let stop_bg = Arc::clone(&stop);
        let reqs_bg = Arc::clone(&requests);
        let handle = std::thread::spawn(move || {
            for stream in listener.incoming() {
                if stop_bg.load(Ordering::Acquire) {
                    break;
                }
                let Ok(mut stream) = stream else {
                    continue;
                };
                let mut buf = [0u8; 4096];
                let Ok(n) = stream.read(&mut buf) else {
                    continue;
                };
                if n == 0 {
                    continue;
                }
                let line = String::from_utf8_lossy(&buf[..n]);
                let path = line
                    .lines()
                    .next()
                    .and_then(|l| l.split_whitespace().nth(1))
                    .unwrap_or("/")
                    .to_string();
                reqs_bg.lock().unwrap().push(path.clone());
                let (status, body): (&str, &[u8]) = match routes.get(&path) {
                    Some(b) => ("200 OK", b.as_slice()),
                    None => ("404 Not Found", b""),
                };
                let head = format!(
                    "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    body.len()
                );
                let _ = stream.write_all(head.as_bytes());
                let _ = stream.write_all(body);
                let _ = stream.flush();
            }
        });
        Self {
            addr,
            stop,
            requests,
            handle: Some(handle),
        }
    }

    fn base_url(&self) -> String {
        format!("http://{}", self.addr)
    }

    fn request_paths(&self) -> Vec<String> {
        self.requests.lock().unwrap().clone()
    }
}

impl Drop for MockSscServer {
    fn drop(&mut self) {
        self.stop.store(true, std::sync::atomic::Ordering::Release);
        let _ = std::net::TcpStream::connect(self.addr);
        if let Some(h) = self.handle.take() {
            let _ = h.join();
        }
    }
}

/// `ssc install` targeting any `NATIVE_COMPANIONS` family (`ivreg2`, `gtools`,
/// `reghdfe`, `ivreghdfe`, `ppmlhdfe`, `estout`, `outreg`, `outreg2`, `rdrobust`, `xtivreg2`,
/// `avar`, `shp2dta`, `spmap`, `ineqdeco`) resolves via clean-room native companions with ZERO
/// HTTP requests to the remote SSC archive and ZERO `.mlib`/`.plugin` files written to disk.
#[test]
fn aie189_native_companion_routing_satisfies_ssc_install_without_touching_remote_mlib() {
    let mut routes = std::collections::BTreeMap::new();
    routes.insert(
        "/i/ivreg2.pkg".to_string(),
        b"d 'IVREG2'\nf ivreg2.ado\nf ../l/livreg2.mlib\ne\n".to_vec(),
    );
    routes.insert(
        "/g/gtools.pkg".to_string(),
        b"d 'GTOOLS'\nf gtools.ado\ng LINUX64 gtools_unix_v3.plugin\ne\n".to_vec(),
    );
    routes.insert(
        "/r/reghdfe.pkg".to_string(),
        b"d 'REGHDFE'\nf reghdfe.ado\ne\n".to_vec(),
    );
    routes.insert(
        "/o/outreg.pkg".to_string(),
        b"d 'OUTREG'\nf outreg.ado\nf ../l/l_cfrmt.mlib\ne\n".to_vec(),
    );
    routes.insert(
        "/r/rdrobust.pkg".to_string(),
        b"d 'RDROBUST'\nf rdrobust.ado\nf ../l/lrdrobust.mlib\ne\n".to_vec(),
    );
    let server = MockSscServer::start(routes);

    let fx = Fixture::new();
    let ado_home = fx.base.join("home").join("ado");
    let state_root = fx.base.join("state");
    let do_file = fx.work.join("install_native_companions.do");
    let mut script = String::new();
    for pkg in [
        "ivreg2",
        "gtools",
        "reghdfe",
        "ivreghdfe",
        "ppmlhdfe",
        "estout",
        "outreg",
        "outreg2",
        "rdrobust",
        "xtivreg2",
        "avar",
        "condivreg",
        "shp2dta",
        "spmap",
        "ineqdeco",
        "coefplot",
        "grc1leg",
        "cem",
        "ranktest",
        "ranktest, replace",
    ] {
        script.push_str(&format!("ssc install {pkg}\n"));
    }
    script.push_str("which ranktest\n");
    fs::write(&do_file, &script).expect("write do file");

    let cli = rustata_stata_test::RustataEngine::new()
        .cli_binary()
        .expect("provision rustata-cli");
    let out = std::process::Command::new(&cli)
        .args([
            "run",
            "--working-directory",
            fx.work.to_str().unwrap(),
            do_file.to_str().unwrap(),
        ])
        .env("HOME", fx.base.join("home"))
        .env("RUSTATA_STATE_ROOT", &state_root)
        .env("RUSTATA_ADO_HOME", &ado_home)
        .env("RUSTATA_SSC_BASE_URL", server.base_url())
        .env_remove("RUSTATA_PKG_MIRROR")
        .env_remove("RUSTATA_OFFLINE")
        .env_remove("XDG_DATA_HOME")
        .output()
        .expect("run rustata-cli");
    assert!(
        out.status.success(),
        "native companion ssc installs failed:\nstdout: {}\nstderr: {}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );

    assert!(
        server.request_paths().is_empty(),
        "native companions must make zero network requests, saw {:?}",
        server.request_paths()
    );
    for file in files_under(&fx.plus) {
        let name = file.file_name().and_then(|n| n.to_str()).unwrap_or("");
        assert!(
            !pkg_mirror::is_opaque_binary(name),
            "no opaque binary may ever be written to PLUS: {}",
            file.display()
        );
    }

    // Native dispatch executes cleanly in a fresh session without autoloading companion stubs.
    let mut fresh = fx.bare_session();
    fresh.run_script(NATIVE_DATA).expect("data");
    ok(&mut fresh, "ivreg2 y x (w = z)");
    assert_eq!(fresh.e_returns().get_macro("cmd"), Some("ivreg2"));
    ok(&mut fresh, "ranktest (y) (w z)");
    assert!(fresh.r_returns().get_scalar("chi2").is_some());
    // A call behind `by` must not load the companion stub as a program either.
    ok(&mut fresh, "capture by g, sort: ranktest (y) (w z)");
    ok(&mut fresh, "ranktest (y) (w z)");
    assert!(fresh.r_returns().get_scalar("chi2").is_some());
    ok(&mut fresh, "reghdfe y x, absorb(g)");
    assert_eq!(fresh.e_returns().get_macro("cmd"), Some("reghdfe"));
    ok(&mut fresh, "gcollapse (mean) ym = y, by(g)");
    assert_eq!(fresh.dataset().n_obs(), 5);
    assert!(
        fresh
            .execution_trace()
            .iter()
            .all(|e| e.kind != TraceKind::DiskAdo),
        "native companions must not shadow native Rust dispatch"
    );
}

/// Remote SSC and local `.pkg` packages bundling `.mata` source alongside
/// `.mlib` skip the `.mlib` completely (never fetched, never read, never written to disk) and
/// build a source-backed `MataLibraryState` library that runs cleanly, while genuinely
/// binary-only `.mlib`/`.mo`/`.plugin`/`.so`/`.dll`/`.dylib` payloads remain strictly refused
/// (`r(199)`).
#[test]
fn aie189_source_only_mata_fallback_builds_and_runs_while_strictly_refusing_binaries() {
    let hyb_ado = "*! version 1.0.0\nprogram define hybmata\n    mata: st_numscalar(\"hyb_ans\", hyb_compute(6))\nend\n";
    let hyb_mata = "*! version 1.0.0\nversion 14\nlocal RS real scalar\nlocal S struct HybPair scalar\nmata:\nstruct HybPair {\n    `RS' a\n    `RS' b\n}\n`RS' hyb_compute(`RS' x)\n{\n    `S' p\n    p.a = x\n    p.b = x + 1\n    return(p.a * p.b)\n}\nend\n";

    let mut routes = std::collections::BTreeMap::new();
    routes.insert(
        "/h/hybmata.pkg".to_string(),
        b"v 3\nd 'HYBMATA': hybrid .mata + .mlib fixture\nd Distribution-Date: 20261214\nf hybmata.ado\nf hybmata_lib.mata\nf ../l/lhybmata.mlib\ne\n".to_vec(),
    );
    routes.insert("/h/hybmata.ado".to_string(), hyb_ado.as_bytes().to_vec());
    routes.insert(
        "/h/hybmata_lib.mata".to_string(),
        hyb_mata.as_bytes().to_vec(),
    );
    routes.insert(
        "/l/lhybmata.mlib".to_string(),
        b"\x7fELFBINARY_TRAP_NEVER_TOUCH".to_vec(),
    );

    // Binary-only packages across every forbidden extension: all must fail r(199) with zero
    // member requests.
    for (pkg, ext) in [
        ("onlymlib", "mlib"),
        ("onlymo", "mo"),
        ("onlyplug", "plugin"),
        ("onlyso", "so"),
        ("onlydll", "dll"),
        ("onlydylib", "dylib"),
    ] {
        let letter = pkg_mirror::letter_dir(pkg);
        routes.insert(
            format!("/{letter}/{pkg}.pkg"),
            format!("d '{pkg}'\nf {pkg}.ado\nf {pkg}.{ext}\ne\n").into_bytes(),
        );
    }
    // Hybrid with a native C plugin (`.mata` CANNOT substitute for `.plugin` -> r(199)!).
    routes.insert(
        "/h/hybplug.pkg".to_string(),
        b"d 'HYBPLUG'\nf hybplug.ado\nf hybplug.mata\nf hybplug.plugin\ne\n".to_vec(),
    );

    let server = MockSscServer::start(routes);
    let fx = Fixture::new();
    let ado_home = fx.base.join("home").join("ado");
    let state_root = fx.base.join("state");
    let cli = rustata_stata_test::RustataEngine::new()
        .cli_binary()
        .expect("provision rustata-cli");

    // 1. All binary-only and native-plugin packages fail with r(199) before any member download.
    let refuse_do = fx.work.join("refuse_binaries.do");
    let mut refuse_script = String::new();
    for pkg in [
        "onlymlib",
        "onlymo",
        "onlyplug",
        "onlyso",
        "onlydll",
        "onlydylib",
        "hybplug",
    ] {
        refuse_script.push_str(&format!("capture ssc install {pkg}\nassert _rc == 199\n"));
    }
    fs::write(&refuse_do, &refuse_script).expect("write refuse do");
    let refuse_out = std::process::Command::new(&cli)
        .args([
            "run",
            "--working-directory",
            fx.work.to_str().unwrap(),
            refuse_do.to_str().unwrap(),
        ])
        .env("HOME", fx.base.join("home"))
        .env("RUSTATA_STATE_ROOT", &state_root)
        .env("RUSTATA_ADO_HOME", &ado_home)
        .env("RUSTATA_SSC_BASE_URL", server.base_url())
        .env_remove("RUSTATA_PKG_MIRROR")
        .env_remove("RUSTATA_OFFLINE")
        .env_remove("XDG_DATA_HOME")
        .output()
        .expect("run refuse_binaries.do");
    assert!(
        refuse_out.status.success(),
        "refuse_binaries.do failed:\nstdout: {}\nstderr: {}",
        String::from_utf8_lossy(&refuse_out.stdout),
        String::from_utf8_lossy(&refuse_out.stderr)
    );
    assert!(
        files_under(&fx.plus).is_empty(),
        "refused binary packages must leave PLUS untouched"
    );
    assert!(
        server.request_paths().iter().all(|p| p.ends_with(".pkg")),
        "refused binary packages must not download any member: {:?}",
        server.request_paths()
    );

    // 2. Hybrid `.mata` + `.mlib` installs pure sources + `.rustata-mlib`, never fetches `.mlib`,
    //    and runs cleanly in the installing session.
    let install_do = fx.work.join("install_hybmata.do");
    fs::write(
        &install_do,
        "ssc install hybmata\nhybmata\nassert hyb_ans == 42\n",
    )
    .expect("write install do");
    let install_out = std::process::Command::new(&cli)
        .args([
            "run",
            "--working-directory",
            fx.work.to_str().unwrap(),
            install_do.to_str().unwrap(),
        ])
        .env("HOME", fx.base.join("home"))
        .env("RUSTATA_STATE_ROOT", &state_root)
        .env("RUSTATA_ADO_HOME", &ado_home)
        .env("RUSTATA_SSC_BASE_URL", server.base_url())
        .env_remove("RUSTATA_PKG_MIRROR")
        .env_remove("RUSTATA_OFFLINE")
        .env_remove("XDG_DATA_HOME")
        .output()
        .expect("run install_hybmata.do");
    assert!(
        install_out.status.success(),
        "install_hybmata.do failed:\nstdout: {}\nstderr: {}",
        String::from_utf8_lossy(&install_out.stdout),
        String::from_utf8_lossy(&install_out.stderr)
    );
    assert!(
        server
            .request_paths()
            .iter()
            .all(|p| !p.ends_with(".mlib") && !p.ends_with(".mo") && !p.ends_with(".plugin")),
        "must never fetch compiled binaries over HTTP: {:?}",
        server.request_paths()
    );
    for file in files_under(&fx.plus) {
        let name = file.file_name().and_then(|n| n.to_str()).unwrap_or("");
        assert!(
            !pkg_mirror::is_opaque_binary(name),
            "opaque binary written to PLUS: {}",
            file.display()
        );
    }
    assert!(fx.plus.join("l").join("lhybmata.rustata-mlib").is_file());

    // Runs in a fresh session via MataLibraryState.
    let mut session = fx.bare_session();
    ok(&mut session, "hybmata");
    assert_eq!(session.scalar("hyb_ans"), Some(&StataScalar::Float(42.0)));

    // 3. Local `net install ..., from(<dir>)` with `.mata` + `.mlib` skips `.mlib` even when the
    //    `.mlib` file does not exist on disk (never opened) and builds MataLibraryState cleanly.
    let local_pkg_dir = fx.base.join("local_hyb");
    write(
        &local_pkg_dir.join("locmata.pkg"),
        b"v 3\nd 'LOCMATA'\nf locmata.ado\nf locmata.mata\nf llocmata.mlib\ne\n",
    );
    write(
        &local_pkg_dir.join("locmata.ado"),
        b"program define locmata\n    mata: st_numscalar(\"loc_ans\", loc_sq(9))\nend\n",
    );
    write(
        &local_pkg_dir.join("locmata.mata"),
        b"real scalar loc_sq(real scalar x) return(x * x)\n",
    );
    ok(
        &mut session,
        &format!("net install locmata, from(\"{}\")", local_pkg_dir.display()),
    );
    assert!(fx.plus.join("l").join("llocmata.rustata-mlib").is_file());
    assert!(!fx.plus.join("l").join("llocmata.mlib").exists());
    ok(&mut session, "locmata");
    assert_eq!(session.scalar("loc_ans"), Some(&StataScalar::Float(81.0)));

    // 4. Uninstall cleans up the synthesized `.rustata-mlib`.
    ok(&mut session, "ssc uninstall hybmata");
    assert!(!fx.plus.join("l").join("lhybmata.rustata-mlib").exists());
}

/// End-to-end CLI verification of curated GitHub pure-source fallback via
/// `RUSTATA_SSC_BASE_URL` + `RUSTATA_GITHUB_RAW_BASE_URL` (tamper-proof SHA-256 verification and
/// zero `.mlib` downloads).
#[test]
fn aie189_cli_github_pure_source_fallback_verifies_sha256_and_skips_ssc_mlib() {
    let mut ssc_routes = std::collections::BTreeMap::new();
    ssc_routes.insert(
        "/c/colrspace.pkg".to_string(),
        b"d 'COLRSPACE'\nf colrspace.sthlp\nf lcolrspace.mlib\ne\n".to_vec(),
    );
    let ssc_server = MockSscServer::start(ssc_routes);

    let pin = pkg_mirror::github_pure_source_pin("colrspace").expect("colrspace pin");
    let mut gh_routes = std::collections::BTreeMap::new();
    gh_routes.insert(
        format!("/{}/{}/colrspace.sthlp", pin.repo, pin.full_sha),
        b"corrupted bytes that must fail pinned sha256 check".to_vec(),
    );
    let gh_server = MockSscServer::start(gh_routes);

    let tmp = TempDir::new().expect("tempdir");
    let home = fs::canonicalize(tmp.path()).expect("canonical tempdir");
    let work = home.join("work");
    let state_root = home.join("state");
    fs::create_dir_all(&work).unwrap();

    let cli = rustata_stata_test::RustataEngine::new()
        .cli_binary()
        .expect("provision rustata-cli");
    let out = std::process::Command::new(&cli)
        .args([
            "--json",
            "eval",
            "--working-directory",
            work.to_str().unwrap(),
            "ssc install colrspace",
        ])
        .env("HOME", &home)
        .env("RUSTATA_STATE_ROOT", &state_root)
        .env("RUSTATA_SSC_BASE_URL", ssc_server.base_url())
        .env("RUSTATA_GITHUB_RAW_BASE_URL", gh_server.base_url())
        .env_remove("RUSTATA_PKG_MIRROR")
        .env_remove("RUSTATA_OFFLINE")
        .env_remove("RUSTATA_ADO_HOME")
        .env_remove("XDG_DATA_HOME")
        .output()
        .expect("run rustata-cli");

    assert!(!out.status.success());
    let json: serde_json::Value = serde_json::from_slice(&out.stdout).expect("json error");
    assert_eq!(
        json["rc"].as_i64(),
        Some(639),
        "expected r(639) SHA-256 mismatch from pinned GitHub fallback, got: {json}"
    );
    assert!(
        ssc_server
            .request_paths()
            .iter()
            .all(|p| !p.ends_with(".mlib")),
        "SSC .mlib must never be requested: {:?}",
        ssc_server.request_paths()
    );
    assert!(
        gh_server
            .request_paths()
            .iter()
            .any(|p| p.ends_with("/colrspace.sthlp")),
        "expected fallback fetch from GitHub raw server, got: {:?}",
        gh_server.request_paths()
    );
    assert!(
        files_under(&home.join(".rustata").join("ado").join("plus")).is_empty(),
        "failed SHA-256 check must leave managed PLUS untouched"
    );
}

#[test]
fn aie189_cli_binary_only_package_emits_structured_guidance_text_and_json() {
    let dir = tempfile::TempDir::new().unwrap();
    let base = fs::canonicalize(dir.path()).unwrap();
    let home = base.join("home");
    let work = base.join("work");
    let state_root = base.join("state");
    let pkgsrc = work.join("pkgsrc");
    fs::create_dir_all(&home).unwrap();
    fs::create_dir_all(&pkgsrc).unwrap();
    fs::create_dir_all(&state_root).unwrap();

    write(
        &pkgsrc.join("ranktest.ado"),
        b"program define ranktest\nend\n",
    );
    write(
        &pkgsrc.join("ranktest.pkg"),
        b"d 'RANKTEST': synthetic plugin\nf ranktest.ado\nf ranktest.plugin\ne\n",
    );
    write(
        &pkgsrc.join("onlymlib.ado"),
        b"program define onlymlib\nend\n",
    );
    write(
        &pkgsrc.join("onlymlib.pkg"),
        b"d 'ONLYMLIB': synthetic binary-only mlib\nf onlymlib.ado\nf lonlymlib.mlib\ne\n",
    );

    let bin = rustata_stata_test::RustataEngine::new()
        .cli_binary()
        .expect("provision rustata-cli");

    // 1. CLI text mode on plugin package with native equivalent (`ranktest`).
    let text_out = std::process::Command::new(&bin)
        .args([
            "eval",
            "--working-directory",
            work.to_str().unwrap(),
            "net install ranktest, from(\"pkgsrc\")",
        ])
        .env("HOME", &home)
        .env("RUSTATA_STATE_ROOT", &state_root)
        .env_remove("RUSTATA_PKG_MIRROR")
        .env_remove("RUSTATA_ADO_HOME")
        .env_remove("XDG_DATA_HOME")
        .output()
        .expect("run rustata-cli text");
    assert!(!text_out.status.success());
    let stderr = String::from_utf8_lossy(&text_out.stderr);
    assert!(stderr.contains("r(199)"), "expected r(199), got: {stderr}");
    assert!(
        stderr.contains("clean-room pure-Rust engine"),
        "expected clean-room explanation, got: {stderr}"
    );
    assert!(
        stderr.contains("Native equivalent: ranktest"),
        "expected native equivalent hint, got: {stderr}"
    );
    assert!(
        stderr.contains("net install ranktest, from(\"<source_url>\")"),
        "expected net install source hint, got: {stderr}"
    );
    assert!(
        stderr.contains("Rustata package request: ranktest"),
        "expected copyable request snippet, got: {stderr}"
    );
    assert!(
        !stderr.contains(&base.display().to_string()),
        "CLI diagnostic must never leak host path: {stderr}"
    );

    // 2. CLI --json mode on `.mlib`-only package (`onlymlib`) includes structured `error.diagnostic`.
    let json_out = std::process::Command::new(&bin)
        .args([
            "--json",
            "eval",
            "--working-directory",
            work.to_str().unwrap(),
            "net install onlymlib, from(\"pkgsrc\")",
        ])
        .env("HOME", &home)
        .env("RUSTATA_STATE_ROOT", &state_root)
        .env_remove("RUSTATA_PKG_MIRROR")
        .env_remove("RUSTATA_ADO_HOME")
        .env_remove("XDG_DATA_HOME")
        .output()
        .expect("run rustata-cli json");
    assert!(!json_out.status.success());
    let payload: serde_json::Value = serde_json::from_slice(&json_out.stdout).expect("valid JSON");
    assert_eq!(payload["rc"].as_i64(), Some(199));
    let diag = &payload["error"]["diagnostic"];
    assert_eq!(diag["kind"], "binary_only_package");
    assert_eq!(diag["package"], "onlymlib");
    assert_eq!(diag["binary_kind"], "mlib");
    assert_eq!(
        diag["binary_members"],
        serde_json::json!(["lonlymlib.mlib"])
    );
    assert!(diag.get("native_equivalent").is_none());
    assert!(
        !payload.to_string().contains(&base.display().to_string()),
        "JSON diagnostic must never leak host path: {payload}"
    );
    assert!(
        files_under(&home.join(".rustata").join("ado").join("plus")).is_empty(),
        "binary-only refusals must leave managed PLUS untouched"
    );

    // 3. Runtime compiled `.mo` refusal through CLI text and `--json` modes scrubs host paths,
    //    emits `context = "runtime_library"` + `function = "rtfoo"`, and omits "(r(199))" glue.
    write(&work.join("rtfoo.mo"), b"\x00\x01opaque synthetic mo");
    let rt_text = std::process::Command::new(&bin)
        .args([
            "eval",
            "--working-directory",
            work.to_str().unwrap(),
            "mata: rtfoo()",
        ])
        .env("HOME", &home)
        .env("RUSTATA_STATE_ROOT", &state_root)
        .env_remove("RUSTATA_PKG_MIRROR")
        .env_remove("RUSTATA_ADO_HOME")
        .env_remove("XDG_DATA_HOME")
        .output()
        .expect("run rustata-cli runtime text");
    assert!(!rt_text.status.success());
    let rt_stderr = String::from_utf8_lossy(&rt_text.stderr);
    assert!(rt_stderr.contains("r(199)"), "{rt_stderr}");
    assert!(
        rt_stderr.contains("compiled Mata library rtfoo.mo (providing rtfoo()) cannot be loaded"),
        "{rt_stderr}"
    );
    assert!(
        !rt_stderr
            .to_ascii_lowercase()
            .contains("nothing was installed"),
        "runtime refusal must not claim a failed install: {rt_stderr}"
    );
    assert!(
        !rt_stderr.contains(&base.display().to_string()),
        "CLI runtime refusal must never leak host path: {rt_stderr}"
    );
    assert!(
        !rt_stderr.trim_end().ends_with("(r(199))"),
        "CLI output must not glue duplicate (r(199)) suffix onto Request support line: {rt_stderr}"
    );

    let rt_json = std::process::Command::new(&bin)
        .args([
            "--json",
            "eval",
            "--working-directory",
            work.to_str().unwrap(),
            "mata: rtfoo()",
        ])
        .env("HOME", &home)
        .env("RUSTATA_STATE_ROOT", &state_root)
        .env_remove("RUSTATA_PKG_MIRROR")
        .env_remove("RUSTATA_ADO_HOME")
        .env_remove("XDG_DATA_HOME")
        .output()
        .expect("run rustata-cli runtime json");
    assert!(!rt_json.status.success());
    let rt_payload: serde_json::Value =
        serde_json::from_slice(&rt_json.stdout).expect("valid runtime JSON");
    assert_eq!(rt_payload["rc"].as_i64(), Some(199));
    let rt_diag = &rt_payload["error"]["diagnostic"];
    assert_eq!(rt_diag["kind"], "binary_only_package");
    assert_eq!(rt_diag["context"], "runtime_library");
    assert_eq!(rt_diag["function"], "rtfoo");
    assert_eq!(rt_diag["binary_members"], serde_json::json!(["rtfoo.mo"]));
    assert!(
        !rt_payload.to_string().contains(&base.display().to_string()),
        "CLI JSON runtime refusal must never leak host path: {rt_payload}"
    );
}
