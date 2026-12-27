use rustata_kernel::{ProjectAssetKind, ProjectInventory};
use std::fs;
use std::path::PathBuf;
use tempfile::tempdir;

fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .ancestors()
        .nth(2)
        .expect("repo root")
        .to_path_buf()
}

#[test]
fn scans_project_assets_with_classification_and_sorting() {
    let tempdir = tempdir().expect("tempdir");
    let root = tempdir.path();

    fs::create_dir_all(root.join("analysis")).expect("analysis dir");
    fs::create_dir_all(root.join("data")).expect("data dir");
    fs::create_dir_all(root.join(".git")).expect("git dir");

    fs::write(root.join("analysis/main.do"), "use auto.dta, clear\n").expect("write do file");
    fs::write(root.join("data/auto.dta"), b"placeholder").expect("write dta");
    fs::write(root.join("data/input.csv"), "x,y\n1,2\n").expect("write csv");
    fs::write(root.join("requirements.txt"), "statsmodels==0.14.4\n").expect("write reqs");
    fs::write(root.join("README.md"), "# Rustata\n").expect("write readme");
    fs::write(root.join(".git/ignored.txt"), "ignore me\n").expect("write ignored");

    let inventory = ProjectInventory::scan(root).expect("scan inventory");

    let kinds = inventory
        .entries
        .iter()
        .map(|entry| {
            (
                entry.relative_path.to_string_lossy().to_string(),
                entry.kind,
            )
        })
        .collect::<Vec<_>>();

    assert!(kinds.contains(&("analysis/main.do".to_string(), ProjectAssetKind::DoFile)));
    assert!(kinds.contains(&("data/auto.dta".to_string(), ProjectAssetKind::StataDataset)));
    assert!(kinds.contains(&(
        "data/input.csv".to_string(),
        ProjectAssetKind::DelimitedDataset
    )));
    assert!(kinds.contains(&(
        "requirements.txt".to_string(),
        ProjectAssetKind::PackageManifest
    )));
    assert!(kinds.contains(&("README.md".to_string(), ProjectAssetKind::Documentation)));
    assert!(!kinds.iter().any(|(path, _)| path.starts_with(".git/")));
}

#[test]
fn ranks_master_style_entrypoints_above_nested_scripts() {
    let tempdir = tempdir().expect("tempdir");
    let root = tempdir.path();

    fs::create_dir_all(root.join("analysis")).expect("dir");
    fs::write(root.join("master.do"), "").expect("write");
    fs::write(root.join("analysis/cleanup.do"), "").expect("write");

    let inventory = ProjectInventory::scan(root).expect("scan inventory");
    let candidates = inventory.candidate_entrypoints();

    assert_eq!(candidates.len(), 2);
    assert_eq!(candidates[0].path, root.join("master.do"));
    assert!(candidates[0].confidence > candidates[1].confidence);
}

#[test]
fn detects_external_tool_and_missing_dataset_findings() {
    let tempdir = tempdir().expect("tempdir");
    let root = tempdir.path();

    fs::create_dir_all(root.join("analysis")).expect("dir");
    fs::write(
        root.join("analysis/main.do"),
        "use data/missing.dta, clear\n",
    )
    .expect("write do");
    fs::write(root.join("helpers.py"), "print('hello')\n").expect("write py");

    let inventory = ProjectInventory::scan(root).expect("scan inventory");
    let findings = inventory.detect_findings().expect("detect findings");
    let codes: Vec<&str> = findings.iter().map(|f| f.code.as_str()).collect();

    assert!(codes.contains(&"inspection.external_tool.python"));
    assert!(codes.contains(&"inspection.path.missing_dataset"));
}

#[test]
fn inspects_retained_workspace_fixtures_without_support_root() {
    for rel in [
        "tests/fixtures/projects/fe_reporting_workspace",
        "tests/fixtures/projects/fe_reporting_runtime_workspace",
    ] {
        let fixture_root = repo_root().join(rel);
        let inventory = ProjectInventory::scan(&fixture_root).expect("scan fixture");
        assert!(
            !inventory.candidate_entrypoints().is_empty(),
            "expected entrypoints in {rel}"
        );
        let findings = inventory.detect_findings().expect("detect findings");
        assert!(
            findings
                .iter()
                .any(|f| f.code == "inspection.install.stata_package_required"),
            "expected package install finding in {rel}"
        );
    }
}
