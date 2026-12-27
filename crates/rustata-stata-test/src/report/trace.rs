//! W3 per-workflow execution-trace proof.
//!
//! A W3 workflow passes parity only when Rustata's [`ExecutionTraceEntry`] list proves that the
//! deposit-shipped / hash-pinned `.ado` packages really executed non-natively:
//!
//! - one `DiskAdo` entry per manifest `expected_disk_ados` program, loaded from the staged
//!   `relative_path` and carrying the pinned SHA-256 (EVERY entry of that name must agree);
//! - for a Mata workflow, one `MataFn` entry per manifest `expected_mata_functions` name,
//!   carrying the SHA-256 of the owning `.ado` (the `expected_disk_ados` program whose
//!   `stata_dependency_packages` entry declares `contains_mata: true`).
//!
//! The requirements are derived from the locked manifest alone and fail closed on any
//! ambiguity (no or several Mata owners, an owner without a disk-ado pin, SHA drift between the
//! dependency record and the pin).

use std::path::Path;

use rustata_kernel::{ExecutionTraceEntry, TraceKind};
use serde::{Deserialize, Serialize};

use crate::bundles::{LockedWorkflow, Stratum};

/// One trace entry a workflow run must contain.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RequiredTrace {
    /// `disk_ado` or `mata_fn`.
    pub kind: String,
    pub name: String,
    pub sha256: String,
    /// `disk_ado`: the stage-relative path the program must have been loaded from.
    pub path_suffix: Option<String>,
}

impl RequiredTrace {
    fn trace_kind(&self) -> Option<TraceKind> {
        match self.kind.as_str() {
            "disk_ado" => Some(TraceKind::DiskAdo),
            "mata_fn" => Some(TraceKind::MataFn),
            _ => None,
        }
    }
}

/// Per-workflow trace verification summary (W3 only).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TraceVerification {
    pub required_disk_ados: usize,
    pub required_mata_functions: usize,
    /// The Mata owner program and its pinned SHA-256 (Mata workflows only).
    pub mata_owner: Option<(String, String)>,
    pub passed: bool,
    pub detail: String,
}

/// The Mata-owning program of a W3 workflow: the unique `expected_disk_ados` program whose
/// dependency record declares `contains_mata: true` (`None` for a workflow without
/// `expected_mata_functions`).
pub fn mata_owner(locked: &LockedWorkflow) -> Result<Option<(String, String)>, String> {
    if locked.expected_mata_functions.is_empty() {
        return Ok(None);
    }
    let owners: Vec<_> = locked
        .stata_dependency_packages
        .iter()
        .filter(|p| p.contains_mata == Some(true))
        .collect();
    let [owner] = owners.as_slice() else {
        return Err(format!(
            "{}: {} dependency packages declare contains_mata (exactly one Mata owner required)",
            locked.slot,
            owners.len()
        ));
    };
    let pin = locked
        .expected_disk_ados
        .iter()
        .find(|a| a.program == owner.name)
        .ok_or_else(|| {
            format!(
                "{}: Mata owner {} has no expected_disk_ados pin",
                locked.slot, owner.name
            )
        })?;
    if let Some(sha) = &owner.sha256
        && *sha != pin.sha256
    {
        return Err(format!(
            "{}: Mata owner {} dependency SHA-256 {sha} != expected_disk_ados SHA-256 {}",
            locked.slot, owner.name, pin.sha256
        ));
    }
    Ok(Some((pin.program.clone(), pin.sha256.clone())))
}

/// Every trace entry a W3 workflow run must contain (empty for W2).
pub fn workflow_trace_requirements(locked: &LockedWorkflow) -> Result<Vec<RequiredTrace>, String> {
    if locked.stratum != Stratum::W3 {
        return Ok(Vec::new());
    }
    if locked.expected_disk_ados.is_empty() {
        return Err(format!(
            "{}: a W3 workflow must pin at least one expected disk ado",
            locked.slot
        ));
    }
    let mut required: Vec<RequiredTrace> = locked
        .expected_disk_ados
        .iter()
        .map(|ado| RequiredTrace {
            kind: "disk_ado".to_string(),
            name: ado.program.clone(),
            sha256: ado.sha256.clone(),
            path_suffix: Some(ado.relative_path.clone()),
        })
        .collect();
    if let Some((_, owner_sha)) = mata_owner(locked)? {
        required.extend(
            locked
                .expected_mata_functions
                .iter()
                .map(|name| RequiredTrace {
                    kind: "mata_fn".to_string(),
                    name: name.clone(),
                    sha256: owner_sha.clone(),
                    path_suffix: None,
                }),
        );
    }
    Ok(required)
}

/// Fail unless every requirement is met: at least one entry of the same kind and name exists,
/// and EVERY such entry carries the pinned SHA-256 (and, for `disk_ado`, was loaded from the
/// staged path).
pub fn verify_trace(
    trace: &[ExecutionTraceEntry],
    required: &[RequiredTrace],
) -> Result<String, String> {
    let mut failures = Vec::new();
    for req in required {
        let Some(kind) = req.trace_kind() else {
            failures.push(format!("unknown required trace kind {}", req.kind));
            continue;
        };
        let hits: Vec<&ExecutionTraceEntry> = trace
            .iter()
            .filter(|e| e.kind == kind && e.name == req.name)
            .collect();
        if hits.is_empty() {
            failures.push(format!(
                "{} {} is absent from the execution trace",
                req.kind, req.name
            ));
            continue;
        }
        for hit in hits {
            if hit.source_sha256 != req.sha256 {
                failures.push(format!(
                    "{} {} carries SHA-256 {} instead of the pinned {}",
                    req.kind, req.name, hit.source_sha256, req.sha256
                ));
            }
            if let Some(suffix) = &req.path_suffix
                && !hit
                    .source_path
                    .as_deref()
                    .is_some_and(|p| p.ends_with(Path::new(suffix)))
            {
                failures.push(format!(
                    "{} {} was loaded from {:?}, not the staged {suffix}",
                    req.kind, req.name, hit.source_path
                ));
            }
        }
    }
    if failures.is_empty() {
        let disk = required.iter().filter(|r| r.kind == "disk_ado").count();
        let mata = required.len() - disk;
        Ok(format!(
            "{disk} disk ado(s) and {mata} Mata function(s) traced with their pinned SHA-256"
        ))
    } else {
        Err(failures.join("; "))
    }
}

/// Verify one W3 run's trace against its manifest requirements.
#[must_use]
pub fn verify_workflow_trace(
    locked: &LockedWorkflow,
    trace: &[ExecutionTraceEntry],
) -> TraceVerification {
    let owner = mata_owner(locked);
    let required = workflow_trace_requirements(locked);
    let (passed, detail, required) = match (owner.as_ref().map_err(Clone::clone), required) {
        (Err(err), _) | (_, Err(err)) => (false, err, Vec::new()),
        (Ok(_), Ok(required)) => match verify_trace(trace, &required) {
            Ok(detail) => (true, detail, required),
            Err(detail) => (false, detail, required),
        },
    };
    TraceVerification {
        required_disk_ados: required.iter().filter(|r| r.kind == "disk_ado").count(),
        required_mata_functions: required.iter().filter(|r| r.kind == "mata_fn").count(),
        mata_owner: owner.ok().flatten(),
        passed,
        detail,
    }
}
