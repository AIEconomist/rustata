//! Every test build must ask for the same workspace libraries, or cargo compiles the kernel once
//! per package selection. `crates/rustata-test-features` keeps them equal.

use std::collections::{BTreeMap, BTreeSet};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::path::PathBuf;
use std::process::{Command, Stdio};

use serde_json::Value;

/// One compilation in cargo's plan.
struct Unit {
    /// Package, target and mode.
    name: String,
    /// Features, profile, and whether code links it: what decides the unit itself.
    settings: String,
    /// Everything that decides the output file, dependencies included.
    identity: u64,
    workspace_library: bool,
}

/// The exact compilations `cargo <args>` would run. `--unit-graph` prints the plan and builds
/// nothing. It is unstable, hence `RUSTC_BOOTSTRAP` for this one call; `rust-toolchain.toml` pins
/// the cargo version that prints it. (`cargo tree` is stable but shows features only, and a
/// difference in the profile recompiles just as much.)
fn units(args: &[&str]) -> Vec<Unit> {
    let cargo = std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into());
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    let out = Command::new(cargo)
        .current_dir(root)
        .args(args)
        .args(["--locked", "--offline"])
        .args(["--unit-graph", "-Z", "unstable-options"])
        .env("RUSTC_BOOTSTRAP", "1")
        .env("CARGO_CACHE_RUSTC_INFO", "0")
        .stdin(Stdio::null())
        .output()
        .expect("cargo runs");
    assert!(
        out.status.success(),
        "cargo {args:?} --unit-graph: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let graph: Value = serde_json::from_slice(&out.stdout).expect("a JSON unit graph");
    let raw = graph["units"].as_array().expect("units");
    let index = |value: &Value| value.as_u64().expect("index") as usize;

    // Whether code links the unit, or only macros and build scripts use it. Cargo picks the debug
    // info and the LTO mode of the second kind differently, and the plan does not show the LTO mode.
    let mut linked = vec![false; raw.len()];
    let mut open: Vec<usize> = graph["roots"]
        .as_array()
        .expect("roots")
        .iter()
        .map(index)
        .collect();
    while let Some(next) = open.pop() {
        let kind = &raw[next]["target"]["kind"][0];
        if linked[next] || kind == "proc-macro" || kind == "custom-build" {
            continue;
        }
        linked[next] = true;
        let below = raw[next]["dependencies"].as_array().expect("dependencies");
        open.extend(below.iter().map(|dep| index(&dep["index"])));
    }

    fn identity(
        raw: &[Value],
        linked: &[bool],
        index: usize,
        memo: &mut BTreeMap<usize, u64>,
    ) -> u64 {
        if let Some(known) = memo.get(&index) {
            return *known;
        }
        let unit = &raw[index];
        let mut below: Vec<u64> = unit["dependencies"]
            .as_array()
            .expect("dependencies")
            .iter()
            .map(|dep| {
                let dep = dep["index"].as_u64().expect("index") as usize;
                identity(raw, linked, dep, memo)
            })
            .collect();
        below.sort_unstable();
        let mut hasher = DefaultHasher::new();
        (name(unit), settings(unit, linked[index]), below).hash(&mut hasher);
        let hash = hasher.finish();
        memo.insert(index, hash);
        hash
    }
    fn name(unit: &Value) -> String {
        let package = unit["pkg_id"].as_str().expect("pkg_id");
        let target = &unit["target"];
        format!(
            "{} {} {} {} {}",
            package, target["kind"], target["name"], unit["mode"], unit["platform"]
        )
    }
    fn settings(unit: &Value, linked: bool) -> String {
        // `test` and `dev` with equal settings share their output; the profile name does not count.
        let mut profile = unit["profile"].clone();
        profile.as_object_mut().expect("profile").remove("name");
        let used_by = if linked {
            "code"
        } else {
            "macros and build scripts only"
        };
        format!(
            "features {} profile {profile} used by {used_by}",
            unit["features"]
        )
    }

    let mut memo = BTreeMap::new();
    raw.iter()
        .enumerate()
        .map(|(index, unit)| Unit {
            name: name(unit),
            settings: settings(unit, linked[index]),
            identity: identity(raw, &linked, index, &mut memo),
            workspace_library: unit["mode"] == "build"
                && unit["target"]["kind"][0] == "lib"
                && unit["pkg_id"]
                    .as_str()
                    .is_some_and(|id| id.contains("/crates/rustata-")),
        })
        .collect()
}

#[test]
fn one_feature_graph_for_every_test_build() {
    let workspace = units(&["test", "--workspace"]);
    let known: BTreeSet<u64> = workspace.iter().map(|unit| unit.identity).collect();
    let selections: [&[&str]; 6] = [
        // What `provision_cli_binary` builds in the middle of `cargo test --workspace`.
        &["build", "--bin", "rustata-cli"],
        &["test", "-p", "rustata-cli"],
        &["test", "-p", "rustata-kernel"],
        &["test", "-p", "rustata-mata"],
        &["test", "-p", "rustata-protocol"],
        &["test", "-p", "rustata-stata-test"],
    ];
    for selection in selections {
        let selected = units(selection);
        let again: Vec<_> = selected
            .iter()
            .filter(|unit| unit.workspace_library && !known.contains(&unit.identity))
            .map(|unit| unit.name.as_str())
            .collect();
        if again.is_empty() {
            continue;
        }
        // Name the cause, not the crates above it: units the workspace build has with other settings.
        let causes: Vec<_> = selected
            .iter()
            .filter(|unit| {
                !workspace
                    .iter()
                    .any(|other| other.name == unit.name && other.settings == unit.settings)
            })
            .map(|unit| format!("{}\n    {}", unit.name, unit.settings))
            .collect();
        panic!(
            "`cargo {}` compiles these again after `cargo test --workspace`: {again:#?}\nbecause of \
             these units, which the workspace build has with other settings or not at all:\n{}\nAdd \
             missing features to crates/rustata-test-features/Cargo.toml.",
            selection.join(" "),
            causes.join("\n")
        );
    }
}

/// The shared features are for tests: they must not reach the binary users install.
#[test]
fn test_features_stay_out_of_the_shipped_cli() {
    let shipped = units(&["build", "--release", "-p", "rustata-cli"]);
    assert!(shipped.iter().any(|unit| unit.workspace_library));
    let leaked: Vec<_> = shipped
        .iter()
        .filter(|unit| unit.name.contains("rustata-test-features"))
        .map(|unit| unit.name.as_str())
        .collect();
    assert!(
        leaked.is_empty(),
        "rustata-test-features may only be a dev-dependency: {leaked:?}"
    );
}
