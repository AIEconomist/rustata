//! Hidden `rustata-cli run --execution-policy` (release-benchmark protocol) and
//! `rustata-cli __build-fingerprint`: the timed run enforces the same admitted-source policy as
//! the differential `__diff-capture` restricted mode, and the binary reports the source-content
//! fingerprint it was built from.

use std::collections::BTreeMap;
use std::fs;
use std::path::Path;
use std::process::{Command, Output};

use serde_json::{Value, json};
use tempfile::tempdir;

fn cli_bin() -> &'static str {
    env!("CARGO_BIN_EXE_rustata-cli")
}

fn sha256(path: &Path) -> String {
    let out = Command::new("sha256sum").arg(path).output().unwrap();
    assert!(out.status.success(), "sha256sum is required for this test");
    String::from_utf8(out.stdout).unwrap()[..64].to_string()
}

fn write_policy(root: &Path, admitted: &[&str]) -> std::path::PathBuf {
    let sources: BTreeMap<String, String> = admitted
        .iter()
        .map(|rel| ((*rel).to_string(), sha256(&root.join(rel))))
        .collect();
    let policy = root.join("policy.json");
    fs::write(
        &policy,
        serde_json::to_vec(&json!({
            "schema": "rustata.execution_policy",
            "version": 1,
            "root": root,
            "admitted_sources": sources,
        }))
        .unwrap(),
    )
    .unwrap();
    policy
}

fn run_with_policy(root: &Path, policy: &Path, entry: &str) -> Output {
    let state = tempdir().unwrap();
    Command::new(cli_bin())
        .current_dir(root)
        .env("RUSTATA_STATE_ROOT", state.path())
        .arg("--json")
        .arg("run")
        .arg("--execution-policy")
        .arg(policy)
        .arg("--working-directory")
        .arg(root)
        .arg(entry)
        .output()
        .unwrap()
}

fn json_of(out: &Output) -> Value {
    serde_json::from_slice(&out.stdout).unwrap_or_else(|err| {
        panic!(
            "non-JSON output ({err}): {}{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        )
    })
}

fn assert_refused(out: &Output, needle: &str) {
    let body = json_of(out);
    assert!(!out.status.success(), "must fail: {body}");
    assert_eq!(body["ok"], false, "{body}");
    let message = body["error"]["message"].as_str().unwrap_or_default();
    assert!(message.contains(needle), "{needle:?} not in {message:?}");
}

#[test]
fn policy_admits_pinned_sources_and_refuses_everything_else() {
    let dir = tempdir().unwrap();
    let root = fs::canonicalize(dir.path()).unwrap();
    fs::write(root.join("helper.do"), "scalar from_helper = 7\n").unwrap();
    fs::write(root.join("rogue.do"), "scalar from_rogue = 1\n").unwrap();
    fs::write(
        root.join("myprog.ado"),
        "program define myprog\n display \"rogue ado\"\nend\n",
    )
    .unwrap();
    fs::write(root.join("payload.txt"), "display \"payload\"\n").unwrap();
    let outside = tempdir().unwrap();
    fs::write(outside.path().join("outside.do"), "display \"outside\"\n").unwrap();

    // Admitted entry + admitted nested script: runs.
    fs::write(
        root.join("ok.do"),
        "do \"helper.do\"\ndisplay \"helper=\" scalar(from_helper)\n",
    )
    .unwrap();
    let policy = write_policy(&root, &["ok.do", "helper.do"]);
    let out = run_with_policy(&root, &policy, "ok.do");
    let body = json_of(&out);
    assert!(out.status.success(), "{body}");
    assert_eq!(body["payload"]["rc"], 0);
    assert!(
        body["payload"]["output"]
            .as_str()
            .unwrap()
            .contains("helper=7")
    );

    // A staged but unadmitted nested `.do` is refused.
    fs::write(root.join("e1.do"), "do \"rogue.do\"\n").unwrap();
    let policy = write_policy(&root, &["e1.do", "helper.do"]);
    assert_refused(
        &run_with_policy(&root, &policy, "e1.do"),
        "rogue.do is not an admitted source",
    );

    // A non-`.do` staged file is never executable.
    fs::write(root.join("e2.do"), "do \"payload.txt\"\n").unwrap();
    let policy = write_policy(&root, &["e2.do"]);
    assert_refused(
        &run_with_policy(&root, &policy, "e2.do"),
        "payload.txt is not an admitted source",
    );

    // An out-of-stage script is refused.
    fs::write(
        root.join("e3.do"),
        format!("do \"{}\"\n", outside.path().join("outside.do").display()),
    )
    .unwrap();
    let policy = write_policy(&root, &["e3.do"]);
    assert_refused(
        &run_with_policy(&root, &policy, "e3.do"),
        "outside the confined working directory",
    );

    // An admitted script rewritten after the policy was written is refused (hash pin).
    fs::write(root.join("e4.do"), "do \"helper.do\"\n").unwrap();
    let policy = write_policy(&root, &["e4.do", "helper.do"]);
    fs::write(root.join("helper.do"), "scalar from_helper = 8\n").unwrap();
    assert_refused(
        &run_with_policy(&root, &policy, "e4.do"),
        "not its admitted sha256",
    );

    // An unpinned `.ado` beside the entry is never autoloaded (it would be without a policy).
    fs::write(root.join("e5.do"), "myprog\n").unwrap();
    let policy = write_policy(&root, &["e5.do"]);
    let out = run_with_policy(&root, &policy, "e5.do");
    assert_refused(&out, "myprog.ado is not an admitted source");
    assert!(
        !json_of(&out).to_string().contains("rogue ado"),
        "the unpinned .ado executed"
    );

    // The entry script itself must be admitted.
    let policy = write_policy(&root, &["helper.do"]);
    assert_refused(
        &run_with_policy(&root, &policy, "ok.do"),
        "ok.do is not an admitted source",
    );
}

#[test]
fn malformed_or_misrooted_policies_fail_closed() {
    let dir = tempdir().unwrap();
    let root = fs::canonicalize(dir.path()).unwrap();
    fs::write(root.join("ok.do"), "display 1\n").unwrap();
    let other = tempdir().unwrap();

    let policy = root.join("bad.json");
    fs::write(&policy, "{not json").unwrap();
    assert_refused(
        &run_with_policy(&root, &policy, "ok.do"),
        "malformed execution policy",
    );

    fs::write(
        &policy,
        serde_json::to_vec(&json!({
            "schema": "rustata.execution_policy",
            "version": 1,
            "root": other.path(),
            "admitted_sources": {"ok.do": sha256(&root.join("ok.do"))},
        }))
        .unwrap(),
    )
    .unwrap();
    assert_refused(
        &run_with_policy(&root, &policy, "ok.do"),
        "is not the session working directory",
    );

    fs::write(
        &policy,
        serde_json::to_vec(&json!({
            "schema": "rustata.execution_policy",
            "version": 1,
            "root": root,
            "admitted_sources": {"../ok.do": sha256(&root.join("ok.do"))},
        }))
        .unwrap(),
    )
    .unwrap();
    assert_refused(
        &run_with_policy(&root, &policy, "ok.do"),
        "admits an invalid source",
    );

    let missing = root.join("missing.json");
    assert_refused(
        &run_with_policy(&root, &missing, "ok.do"),
        "cannot read execution policy",
    );
}

#[test]
fn run_without_a_policy_is_unchanged() {
    let dir = tempdir().unwrap();
    let state = tempdir().unwrap();
    fs::write(dir.path().join("helper.do"), "display \"plain\"\n").unwrap();
    fs::write(dir.path().join("main.do"), "do \"helper.do\"\n").unwrap();
    let out = Command::new(cli_bin())
        .current_dir(dir.path())
        .env("RUSTATA_STATE_ROOT", state.path())
        .args(["--json", "run", "main.do"])
        .output()
        .unwrap();
    let body = json_of(&out);
    assert!(out.status.success(), "{body}");
    assert!(
        body["payload"]["output"]
            .as_str()
            .unwrap()
            .contains("plain")
    );
    // The policy flag stays out of the public help.
    let help = Command::new(cli_bin())
        .args(["run", "--help"])
        .output()
        .unwrap();
    assert!(!String::from_utf8_lossy(&help.stdout).contains("execution-policy"));
}

#[test]
fn build_fingerprint_reports_the_source_content_it_was_built_from() {
    let out = Command::new(cli_bin())
        .arg("__build-fingerprint")
        .output()
        .unwrap();
    assert!(out.status.success());
    let body: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(body["schema"], "rustata.build_fingerprint");
    assert_eq!(
        body["profile"],
        if cfg!(debug_assertions) {
            "debug"
        } else {
            "release"
        }
    );
    let files = body["files"].as_array().unwrap();
    let paths: Vec<&str> = files.iter().map(|f| f["path"].as_str().unwrap()).collect();
    let mut sorted = paths.clone();
    sorted.sort_unstable();
    assert_eq!(paths, sorted, "deterministic order");
    for required in [
        "Cargo.lock",
        "Cargo.toml",
        "rust-toolchain.toml",
        "crates/rustata-cli/build.rs",
        "crates/rustata-cli/src/main.rs",
        "crates/rustata-kernel/Cargo.toml",
        "crates/rustata-kernel/src/lib.rs",
    ] {
        assert!(paths.contains(&required), "{required} is fingerprinted");
    }
    assert!(
        paths.iter().all(|p| !p.starts_with('/')),
        "no absolute paths"
    );
    // The embedded per-file digests are the content this test binary was built from.
    let workspace = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let main = files
        .iter()
        .find(|f| f["path"] == "crates/rustata-cli/src/main.rs")
        .unwrap();
    assert_eq!(
        main["sha256"].as_str().unwrap(),
        sha256(&workspace.join("crates/rustata-cli/src/main.rs"))
    );
    // The public help does not list the internal subcommand.
    let help = Command::new(cli_bin()).arg("--help").output().unwrap();
    assert!(!String::from_utf8_lossy(&help.stdout).contains("__build-fingerprint"));
}
