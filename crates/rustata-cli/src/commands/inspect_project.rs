use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::path::PathBuf;

use clap::Args;
use rustata_kernel::{CandidateEntrypoint, InspectionFinding, ProjectAssetKind, ProjectInventory};
use serde::Serialize;

use crate::output::{CliResult, OutputMode, emit_error, emit_success};

#[derive(Debug, Clone, Args)]
pub struct InspectProjectArgs {
    #[arg(value_name = "PROJECT_ROOT")]
    pub project_root: PathBuf,
}

#[derive(Debug, Serialize)]
struct InspectPayload {
    project_root: PathBuf,
    inventory: ProjectInventory,
    candidate_entrypoints: Vec<CandidateEntrypoint>,
    findings: Vec<InspectionFinding>,
}

pub fn run(args: InspectProjectArgs, mode: OutputMode) -> CliResult {
    let inventory = match ProjectInventory::scan(&args.project_root) {
        Ok(inv) => inv,
        Err(err) => return emit_error("inspect", 601, err.to_string(), mode),
    };
    let candidate_entrypoints = inventory.candidate_entrypoints();
    let findings = match inventory.detect_findings() {
        Ok(f) => f,
        Err(err) => return emit_error("inspect", 601, err.to_string(), mode),
    };

    let payload = InspectPayload {
        project_root: args.project_root,
        inventory,
        candidate_entrypoints,
        findings,
    };

    emit_success("inspect", 0, &payload, mode, render_inspect)
}

fn render_inspect(payload: &InspectPayload) -> String {
    let mut out = String::new();
    let _ = writeln!(out, "inspect: {}", payload.project_root.display());
    let _ = writeln!(
        out,
        "inventory entries: {}",
        payload.inventory.entries.len()
    );

    let mut by_kind = BTreeMap::<&'static str, usize>::new();
    for entry in &payload.inventory.entries {
        *by_kind.entry(asset_kind_label(entry.kind)).or_default() += 1;
    }
    if !by_kind.is_empty() {
        let summary = by_kind
            .into_iter()
            .map(|(k, v)| format!("{k}={v}"))
            .collect::<Vec<_>>()
            .join(", ");
        let _ = writeln!(out, "asset kinds: {summary}");
    }

    let _ = writeln!(
        out,
        "candidate entrypoints: {}",
        payload.candidate_entrypoints.len()
    );
    for c in payload.candidate_entrypoints.iter().take(5) {
        let _ = writeln!(out, "- {} (confidence={})", c.path.display(), c.confidence);
    }

    if !payload.findings.is_empty() {
        let _ = writeln!(out, "findings: {}", payload.findings.len());
        for f in &payload.findings {
            let subject = f
                .subject
                .as_deref()
                .map(|s| format!(" [{s}]"))
                .unwrap_or_default();
            let _ = writeln!(out, "- {}: {}{}", f.code, f.message, subject);
        }
    }

    out.trim_end().to_string()
}

fn asset_kind_label(kind: ProjectAssetKind) -> &'static str {
    match kind {
        ProjectAssetKind::DoFile => "do_file",
        ProjectAssetKind::StataDataset => "stata_dataset",
        ProjectAssetKind::DelimitedDataset => "delimited_dataset",
        ProjectAssetKind::PythonScript => "python_script",
        ProjectAssetKind::RScript => "r_script",
        ProjectAssetKind::PackageManifest => "package_manifest",
        ProjectAssetKind::Documentation => "documentation",
        ProjectAssetKind::TextData => "text_data",
        ProjectAssetKind::Other => "other",
    }
}
