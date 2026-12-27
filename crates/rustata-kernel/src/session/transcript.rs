//! Persisted session transcript storage (`session-history` / `session-script`).
//!
//! **Lifetime contract:** Cross-process session persistence restores **command transcripts only**.
//! Live dataset state, macros, scalars, matrices, return stores (`r()`/`e()`/`s()`), and stored
//! estimates are strictly **process-scoped** and are never silently deserialized across CLI runs.

use std::fs::{self, OpenOptions};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use serde::{Deserialize, Serialize};

use crate::session::types::SessionError;
use crate::state_root::StateRoot;

pub const CURRENT_TRANSCRIPT_SCHEMA_VERSION: &str = "2";
static NEXT_TMP_SEQ: AtomicU64 = AtomicU64::new(1);

/// File in the sessions folder with the number the next session takes.
const NEXT_SESSION_FILE: &str = "next-session";
/// Numbers to try one by one, for runs that start together, before the folder is listed.
const NEARBY_SESSIONS: usize = 64;

fn legacy_schema_version() -> String {
    "1".to_string()
}

fn legacy_incarnation_id() -> String {
    "legacy-unversioned".to_string()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TranscriptOrigin {
    Cli,
    DoFile,
    Generated,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TranscriptEntry {
    pub sequence: usize,
    pub origin: TranscriptOrigin,
    pub command_text: String,
}

/// On-disk session transcript record (compatible with legacy schema v1 and v2 JSON files).
///
/// Restoring a `PersistedTranscript` recovers command history only; live dataset and
/// estimation state remain process-scoped.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PersistedTranscript {
    #[serde(default = "legacy_schema_version")]
    pub schema_version: String,
    #[serde(default = "legacy_incarnation_id")]
    pub session_incarnation_id: String,
    pub session_id: String,
    pub working_directory: PathBuf,
    #[serde(default)]
    pub entries: Vec<TranscriptEntry>,
}

impl PersistedTranscript {
    /// Return only user-authored (`Cli` and `DoFile`) entries suitable for script replay.
    #[must_use]
    pub fn cleaned_entries(&self) -> Vec<TranscriptEntry> {
        self.entries
            .iter()
            .filter(|e| matches!(e.origin, TranscriptOrigin::Cli | TranscriptOrigin::DoFile))
            .cloned()
            .collect()
    }

    /// Render cleaned transcript entries as a replayable `.do` script.
    #[must_use]
    pub fn cleaned_script_text(&self) -> String {
        let mut script = self
            .cleaned_entries()
            .iter()
            .map(|entry| entry.command_text.as_str())
            .collect::<Vec<_>>()
            .join("\n");
        if !script.is_empty() {
            script.push('\n');
        }
        script
    }
}

/// Validate a session identifier so transcript files can never escape `sessions_root()`.
pub fn validate_session_id(session_id: &str) -> Result<(), SessionError> {
    if session_id.is_empty()
        || !session_id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_'))
    {
        return Err(SessionError::SyntaxError {
            message: format!(
                "invalid session_id {session_id:?}: only ASCII letters, digits, '-' and '_' are allowed"
            ),
            rc: 198,
        });
    }
    Ok(())
}

pub fn transcript_path(state_root: &Path, session_id: &str) -> Result<PathBuf, SessionError> {
    validate_session_id(session_id)?;
    Ok(StateRoot::new(state_root.to_path_buf())
        .sessions_root()
        .join(format!("{session_id}.json")))
}

/// Take the next number `N` for a session `session-N`, which no other run gets.
///
/// Creating `session-N.lock` decides between runs that start together. [`NEXT_SESSION_FILE`] saves
/// listing the folder, which holds two files per past session: it is listed only when that file is
/// missing or far behind, because an older Rustata, which does not write it, was used meanwhile.
/// Where nothing can be written the number is not reserved; saving the transcript then says why.
#[must_use]
pub fn reserve_session_sequence(state_root: &Path) -> usize {
    let sessions_root = StateRoot::new(state_root.to_path_buf()).sessions_root();
    let _ = fs::create_dir_all(&sessions_root);
    let next_file = sessions_root.join(NEXT_SESSION_FILE);
    let mut seq = fs::read_to_string(&next_file)
        .ok()
        .and_then(|text| text.trim().parse().ok())
        .unwrap_or_else(|| sequence_after_all(&sessions_root));
    let mut tried = 0;
    while let Ok(false) = reserve_session(&sessions_root, seq) {
        tried += 1;
        let listed = if tried == NEARBY_SESSIONS {
            sequence_after_all(&sessions_root)
        } else {
            0
        };
        let Some(next) = seq.checked_add(1) else {
            return seq;
        };
        seq = next.max(listed);
    }
    let _ = fs::write(&next_file, seq.saturating_add(1).to_string());
    seq
}

/// Whether session number `seq` was free and is now taken.
fn reserve_session(sessions_root: &Path, seq: usize) -> std::io::Result<bool> {
    let lock_path = sessions_root.join(format!("session-{seq}.lock"));
    match OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(lock_path)
    {
        // A transcript whose lock file was deleted is still a session.
        Ok(_) => Ok(!sessions_root.join(format!("session-{seq}.json")).exists()),
        Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => Ok(false),
        Err(err) => Err(err),
    }
}

/// One more than the highest session number in the folder.
fn sequence_after_all(sessions_root: &Path) -> usize {
    let mut next_seq = 1usize;
    let Ok(entries) = fs::read_dir(sessions_root) else {
        return next_seq;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if !matches!(
            path.extension().and_then(|e| e.to_str()),
            Some("json" | "lock")
        ) {
            continue;
        }
        let Some(stem) = path.file_stem().and_then(|s| s.to_str()) else {
            continue;
        };
        let Some(seq) = stem
            .strip_prefix("session-")
            .and_then(|suffix| suffix.parse::<usize>().ok())
        else {
            continue;
        };
        next_seq = next_seq.max(seq.saturating_add(1));
    }
    next_seq
}

/// Load a persisted session transcript (v1 or v2) if it exists.
///
/// Fails closed (`rc = 610`) if the file exists but contains malformed JSON.
pub fn load_transcript(
    state_root: &Path,
    session_id: &str,
) -> Result<Option<PersistedTranscript>, SessionError> {
    let path = transcript_path(state_root, session_id)?;
    if !path.exists() {
        return Ok(None);
    }
    read_transcript_file(&path).map(Some)
}

fn read_transcript_file(path: &Path) -> Result<PersistedTranscript, SessionError> {
    let raw = fs::read_to_string(path).map_err(|err| SessionError::IoError {
        message: format!(
            "failed to read persisted session transcript {}: {err}",
            path.display()
        ),
        rc: 601,
    })?;
    serde_json::from_str::<PersistedTranscript>(&raw).map_err(|err| SessionError::IoError {
        message: format!(
            "failed to decode persisted session transcript {}: {err}",
            path.display()
        ),
        rc: 610,
    })
}

/// Atomically persist a session transcript using an exclusive file lock and unique temp path.
pub fn save_transcript(
    state_root: &Path,
    transcript: &PersistedTranscript,
) -> Result<PathBuf, SessionError> {
    validate_session_id(&transcript.session_id)?;
    let sessions_root = StateRoot::new(state_root.to_path_buf()).sessions_root();
    fs::create_dir_all(&sessions_root).map_err(|err| SessionError::IoError {
        message: format!(
            "failed to create session transcript root {}: {err}",
            sessions_root.display()
        ),
        rc: 603,
    })?;

    let _lock = acquire_session_lock(&sessions_root, &transcript.session_id)?;
    write_transcript_atomic(&sessions_root, transcript)
}

/// Concurrency-safe load, append, and atomic save under an exclusive per-session file lock.
///
/// Fails closed if an existing transcript file is malformed JSON (never silently replaces it).
pub fn append_transcript_entries(
    state_root: &Path,
    session_id: &str,
    incarnation_id: &str,
    working_directory: &Path,
    new_entries: &[TranscriptEntry],
) -> Result<PathBuf, SessionError> {
    validate_session_id(session_id)?;
    let sessions_root = StateRoot::new(state_root.to_path_buf()).sessions_root();
    fs::create_dir_all(&sessions_root).map_err(|err| SessionError::IoError {
        message: format!(
            "failed to create session transcript root {}: {err}",
            sessions_root.display()
        ),
        rc: 603,
    })?;

    let _lock = acquire_session_lock(&sessions_root, session_id)?;
    let path = sessions_root.join(format!("{session_id}.json"));
    let mut entries = if path.exists() {
        read_transcript_file(&path)?.entries
    } else {
        Vec::new()
    };

    for entry in new_entries {
        let next_seq = entries.len() + 1;
        entries.push(TranscriptEntry {
            sequence: next_seq,
            origin: entry.origin,
            command_text: entry.command_text.clone(),
        });
    }

    let persisted = PersistedTranscript {
        schema_version: CURRENT_TRANSCRIPT_SCHEMA_VERSION.to_string(),
        session_incarnation_id: incarnation_id.to_string(),
        session_id: session_id.to_string(),
        working_directory: working_directory.to_path_buf(),
        entries,
    };

    write_transcript_atomic(&sessions_root, &persisted)
}

fn acquire_session_lock(sessions_root: &Path, session_id: &str) -> Result<fs::File, SessionError> {
    let lock_path = sessions_root.join(format!("{session_id}.lock"));
    let lock_file = OpenOptions::new()
        .create(true)
        .read(true)
        .write(true)
        .truncate(false)
        .open(&lock_path)
        .map_err(|err| SessionError::IoError {
            message: format!("failed to open session lock {}: {err}", lock_path.display()),
            rc: 603,
        })?;
    lock_file.lock().map_err(|err| SessionError::IoError {
        message: format!(
            "failed to lock session transcript {}: {err}",
            lock_path.display()
        ),
        rc: 603,
    })?;
    Ok(lock_file)
}

fn write_transcript_atomic(
    sessions_root: &Path,
    transcript: &PersistedTranscript,
) -> Result<PathBuf, SessionError> {
    let path = sessions_root.join(format!("{}.json", transcript.session_id));
    let seq = NEXT_TMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let tmp_path = sessions_root.join(format!(
        "{}.json.{}.{}.tmp",
        transcript.session_id,
        std::process::id(),
        seq
    ));
    let payload = serde_json::to_vec_pretty(transcript).map_err(|err| SessionError::IoError {
        message: format!(
            "failed to serialize session transcript {}: {err}",
            transcript.session_id
        ),
        rc: 603,
    })?;
    fs::write(&tmp_path, payload).map_err(|err| SessionError::IoError {
        message: format!(
            "failed to write session transcript {}: {err}",
            tmp_path.display()
        ),
        rc: 603,
    })?;
    if let Err(err) = fs::rename(&tmp_path, &path) {
        let _ = fs::remove_file(&tmp_path);
        return Err(SessionError::IoError {
            message: format!(
                "failed to finalize session transcript {}: {err}",
                path.display()
            ),
            rc: 603,
        });
    }
    Ok(path)
}
