//! Clustered diagnostic report formatter, minimal `.do` repro selector, and JSON reporter.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::fs;
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::doc_fuzz::generator::{FuzzCase, StressAxis};
use crate::doc_fuzz::oracle::{CaseOutcome, OracleDiff};

/// Per-command pass/fail/skip summary.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CommandSummary {
    pub command: String,
    pub total: usize,
    pub passed: usize,
    pub failed: usize,
    pub skipped_unimplemented: usize,
}

/// One clustered failure class grouped by `(command, failure_signature)`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FailureCluster {
    pub command: String,
    pub failure_signature: String,
    pub count: usize,
    pub known_stata_ols_1e8_cancellation: bool,
    pub stress_axes: Vec<StressAxis>,
    pub sample_case_ids: Vec<String>,
    pub minimal_repro_case_id: String,
    pub minimal_repro_do: String,
    pub representative_diffs: Vec<OracleDiff>,
}

/// Complete structured report emitted by a Tier-2 fuzz run.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FuzzReport {
    pub mode: String,
    pub suite: String,
    pub seed: u64,
    pub reference_engine: String,
    pub candidate_engine: String,
    pub rtol: f64,
    pub atol: f64,
    pub ignore_unimplemented: bool,
    pub strict_macros: bool,
    pub batch_size: usize,
    pub batches: usize,
    pub jobs: usize,
    pub duration_secs: f64,
    pub cases_per_sec: f64,
    pub total_cases: usize,
    pub passed: usize,
    pub failed: usize,
    pub skipped_unimplemented: usize,
    pub per_command: Vec<CommandSummary>,
    pub failure_clusters: Vec<FailureCluster>,
}

impl FuzzReport {
    /// True if zero cases failed.
    #[must_use]
    pub const fn is_pass(&self) -> bool {
        self.failed == 0
    }

    /// Build a clustered [`FuzzReport`] from evaluated `(case, outcome)` pairs.
    #[allow(clippy::too_many_arguments)]
    #[must_use]
    pub fn build(
        mode: String,
        suite: String,
        seed: u64,
        reference_engine: String,
        candidate_engine: String,
        rtol: f64,
        atol: f64,
        ignore_unimplemented: bool,
        strict_macros: bool,
        batch_size: usize,
        batches: usize,
        jobs: usize,
        duration_secs: f64,
        results: &[(FuzzCase, CaseOutcome)],
    ) -> Self {
        let mut passed = 0usize;
        let mut failed = 0usize;
        let mut skipped_unimplemented = 0usize;
        let mut cmd_map: BTreeMap<String, CommandSummary> = BTreeMap::new();

        struct ClusterAcc {
            count: usize,
            known_1e8: bool,
            axes: BTreeSet<StressAxis>,
            sample_ids: Vec<String>,
            best_repro_id: String,
            best_repro_do: String,
            best_diffs: Vec<OracleDiff>,
        }

        let mut clusters: BTreeMap<(String, String), ClusterAcc> = BTreeMap::new();

        for (case, outcome) in results {
            let entry = cmd_map
                .entry(case.command.clone())
                .or_insert_with(|| CommandSummary {
                    command: case.command.clone(),
                    ..CommandSummary::default()
                });
            entry.total += 1;
            match outcome {
                CaseOutcome::Pass => {
                    passed += 1;
                    entry.passed += 1;
                }
                CaseOutcome::SkippedUnimplemented { .. } => {
                    skipped_unimplemented += 1;
                    entry.skipped_unimplemented += 1;
                }
                CaseOutcome::Fail {
                    diffs,
                    failure_signature,
                } => {
                    failed += 1;
                    entry.failed += 1;
                    let key = (case.command.clone(), failure_signature.clone());
                    let repro_do = case.self_contained_do();
                    let acc = clusters.entry(key).or_insert_with(|| ClusterAcc {
                        count: 0,
                        known_1e8: case.oracle.known_stata_ols_1e8_cancellation,
                        axes: BTreeSet::new(),
                        sample_ids: Vec::new(),
                        best_repro_id: case.case_id.clone(),
                        best_repro_do: repro_do.clone(),
                        best_diffs: diffs.iter().take(6).cloned().collect(),
                    });
                    acc.count += 1;
                    acc.known_1e8 |= case.oracle.known_stata_ols_1e8_cancellation;
                    for &ax in &case.stress_axes {
                        acc.axes.insert(ax);
                    }
                    if acc.sample_ids.len() < 8 {
                        acc.sample_ids.push(case.case_id.clone());
                    }
                    // Keep the shortest self-contained `.do` reproduction in the cluster.
                    if repro_do.len() < acc.best_repro_do.len() {
                        acc.best_repro_id = case.case_id.clone();
                        acc.best_repro_do = repro_do;
                        acc.best_diffs = diffs.iter().take(6).cloned().collect();
                    }
                }
            }
        }

        let mut failure_clusters: Vec<FailureCluster> = clusters
            .into_iter()
            .map(|((command, failure_signature), acc)| FailureCluster {
                command,
                failure_signature,
                count: acc.count,
                known_stata_ols_1e8_cancellation: acc.known_1e8,
                stress_axes: acc.axes.into_iter().collect(),
                sample_case_ids: acc.sample_ids,
                minimal_repro_case_id: acc.best_repro_id,
                minimal_repro_do: acc.best_repro_do,
                representative_diffs: acc.best_diffs,
            })
            .collect();
        // Sort clusters by descending failure count, then by command/signature.
        failure_clusters.sort_by(|a, b| {
            b.count
                .cmp(&a.count)
                .then_with(|| a.command.cmp(&b.command))
                .then_with(|| a.failure_signature.cmp(&b.failure_signature))
        });

        let total_cases = results.len();
        let cases_per_sec = if duration_secs > 0.0 {
            total_cases as f64 / duration_secs
        } else {
            0.0
        };

        Self {
            mode,
            suite,
            seed,
            reference_engine,
            candidate_engine,
            rtol,
            atol,
            ignore_unimplemented,
            strict_macros,
            batch_size,
            batches,
            jobs,
            duration_secs,
            cases_per_sec,
            total_cases,
            passed,
            failed,
            skipped_unimplemented,
            per_command: cmd_map.into_values().collect(),
            failure_clusters,
        }
    }

    /// Write pretty-printed JSON report to `path` (creating parent directories if needed).
    pub fn write_json(&self, path: &Path) -> std::io::Result<()> {
        if let Some(parent) = path.parent()
            && !parent.as_os_str().is_empty()
        {
            fs::create_dir_all(parent)?;
        }
        let mut json = serde_json::to_string_pretty(self)
            .map_err(|e| std::io::Error::other(format!("JSON serialize failed: {e}")))?;
        json.push('\n');
        fs::write(path, json)
    }

    /// Render a concise human-readable terminal summary with clustered minimal `.do` repros.
    #[must_use]
    pub fn render_terminal(&self, max_clusters: usize) -> String {
        let mut out = String::new();
        let status = if self.is_pass() { "PASS" } else { "FAIL" };
        let _ = writeln!(
            out,
            "=== rustata-doc-fuzz [{status}] mode={} suite={} seed={} ===",
            self.mode, self.suite, self.seed
        );
        let _ = writeln!(
            out,
            "engines: ref={} vs cand={} | tol: rtol={:.1e} atol={:.1e}",
            self.reference_engine, self.candidate_engine, self.rtol, self.atol
        );
        let _ = writeln!(
            out,
            "cases: total={} passed={} failed={} skipped_199={} | batches={} (size={}, jobs={}) | {:.2}s ({:.1} cases/s)",
            self.total_cases,
            self.passed,
            self.failed,
            self.skipped_unimplemented,
            self.batches,
            self.batch_size,
            self.jobs,
            self.duration_secs,
            self.cases_per_sec
        );

        let _ = writeln!(out, "\nPer-command summary:");
        for cs in &self.per_command {
            let _ = writeln!(
                out,
                "  {:<20} total={:<4} pass={:<4} fail={:<4} skip199={}",
                cs.command, cs.total, cs.passed, cs.failed, cs.skipped_unimplemented
            );
        }

        if !self.failure_clusters.is_empty() {
            let shown = self.failure_clusters.len().min(max_clusters);
            let _ = writeln!(
                out,
                "\nFailure clusters ({} distinct classes; showing top {}):",
                self.failure_clusters.len(),
                shown
            );
            for (idx, cl) in self.failure_clusters.iter().take(shown).enumerate() {
                let axes_str: Vec<String> =
                    cl.stress_axes.iter().map(ToString::to_string).collect();
                let _ = writeln!(
                    out,
                    "\n--- Cluster #{} [{} x {}] {} ---",
                    idx + 1,
                    cl.command,
                    cl.count,
                    cl.failure_signature
                );
                let _ = writeln!(
                    out,
                    "  axes: [{}] | repro_case: {}",
                    axes_str.join(", "),
                    cl.minimal_repro_case_id
                );
                for d in &cl.representative_diffs {
                    let _ = writeln!(out, "  diff: {d}");
                }
                let _ = writeln!(out, "  minimal_repro.do:");
                for line in cl.minimal_repro_do.lines() {
                    let _ = writeln!(out, "    {line}");
                }
            }
        }
        out
    }
}
