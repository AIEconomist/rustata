use clap::Args;
use rustata_kernel::{StateRoot, load_transcript};
use serde::Serialize;

use crate::output::{CliResult, OutputMode, emit_error, emit_success};

#[derive(Debug, Clone, Args)]
pub struct SessionScriptArgs {
    #[arg(long, value_name = "SESSION_ID")]
    pub session_id: String,
}

#[derive(Debug, Serialize)]
struct SessionScriptPayload {
    session_id: String,
    entry_count: usize,
    script_text: String,
}

pub fn run(args: SessionScriptArgs, mode: OutputMode) -> CliResult {
    let state_root = StateRoot::detect_default();
    let transcript = match load_transcript(state_root.path(), &args.session_id) {
        Ok(Some(t)) => t,
        Ok(None) => {
            return emit_error(
                "session_script",
                601,
                format!("session transcript `{}` not found", args.session_id),
                mode,
            );
        }
        Err(err) => return emit_error("session_script", err.rc(), err.to_string(), mode),
    };

    let cleaned = transcript.cleaned_entries();
    let script_text = transcript.cleaned_script_text();
    let payload = SessionScriptPayload {
        session_id: args.session_id,
        entry_count: cleaned.len(),
        script_text,
    };

    emit_success("session_script", 0, &payload, mode, |p| {
        p.script_text.trim_end_matches('\n').to_string()
    })
}
