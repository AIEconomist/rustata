use std::fmt::Write as _;

use clap::Args;
use rustata_kernel::{StateRoot, TranscriptEntry, TranscriptOrigin, load_transcript};
use serde::Serialize;

use crate::output::{CliResult, OutputMode, emit_error, emit_success};

const LIFETIME_NOTE: &str = "Cross-process history restores command transcripts only; live dataset, macro, scalar, matrix, and estimation state remain process-scoped.";

#[derive(Debug, Clone, Args)]
pub struct SessionHistoryArgs {
    #[arg(long, value_name = "SESSION_ID")]
    pub session_id: Option<String>,

    #[arg(long, value_name = "LIMIT")]
    pub limit: Option<usize>,
}

#[derive(Debug, Serialize)]
struct SessionHistoryPayload {
    session_id: String,
    lifetime_note: &'static str,
    entries: Vec<TranscriptEntry>,
}

pub fn run(args: SessionHistoryArgs, mode: OutputMode) -> CliResult {
    let state_root = StateRoot::detect_default();
    let session_id = match args.session_id {
        Some(id) => id,
        None => {
            return emit_error(
                "session_history",
                198,
                "missing --session-id (live sessions are process-scoped; specify a persisted session id)",
                mode,
            );
        }
    };

    let transcript = match load_transcript(state_root.path(), &session_id) {
        Ok(Some(t)) => t,
        Ok(None) => {
            return emit_error(
                "session_history",
                601,
                format!("session transcript `{session_id}` not found"),
                mode,
            );
        }
        Err(err) => return emit_error("session_history", err.rc(), err.to_string(), mode),
    };

    let mut entries = transcript.entries;
    if let Some(limit) = args.limit
        && entries.len() > limit
    {
        let start = entries.len() - limit;
        entries = entries.split_off(start);
    }

    let payload = SessionHistoryPayload {
        session_id,
        lifetime_note: LIFETIME_NOTE,
        entries,
    };

    emit_success("session_history", 0, &payload, mode, |p| {
        let mut out = String::new();
        let _ = writeln!(out, "session-history: {}", p.session_id);
        let _ = writeln!(out, "note: {}", p.lifetime_note);
        let _ = writeln!(out, "entries: {}", p.entries.len());
        for entry in &p.entries {
            let origin = match entry.origin {
                TranscriptOrigin::Cli => "cli",
                TranscriptOrigin::DoFile => "do_file",
                TranscriptOrigin::Generated => "generated",
            };
            let _ = writeln!(
                out,
                "- [{}] {} {}",
                entry.sequence, origin, entry.command_text
            );
        }
        out.trim_end().to_string()
    })
}
