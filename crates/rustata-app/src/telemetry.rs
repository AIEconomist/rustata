//! Privacy-preserving, opt-out desktop telemetry routed through Rust (never WebView network).
//!
//! Design & privacy guarantees:
//! - Keeping outbound HTTP inside Rust preserves `tauri.conf.json`'s strict WebView CSP
//!   (`connect-src: 'self' ipc: http://ipc.localhost`).
//! - Defaults to **opt-out** during the beta (`enabled: true` in `telemetry.json`), with a
//!   hard environment kill-switch (`RUSTATA_TELEMETRY=0` / `false` / `off` / `no`) and an
//!   in-app toggle persisted in the OS app-config directory.
//! - Completely dormant (zero network activity) whenever no public PostHog project token
//!   (`RUSTATA_POSTHOG_KEY`) was compiled in or provided.
//! - Defense-in-depth sanitizer enforces an explicit event allowlist, drops forbidden PII/data
//!   property keys, and reduces error text to a fixed list of words before batching.

use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, RecvTimeoutError, SyncSender};
use std::sync::{Arc, LazyLock, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

/// Default first-party PostHog batch endpoint on `rustata.org`.
pub const DEFAULT_INGEST_BATCH_URL: &str = "https://rustata.org/ingest/batch/";

const ALLOWED_EVENTS: &[&str] = &[
    "workbench_loaded",
    "command_executed",
    "dataset_opened",
    "export_clicked",
    "cancel_clicked",
    "workbench_exception",
    "telemetry_preference_changed",
];

const FORBIDDEN_KEYS: &[&str] = &[
    "email",
    "raw_email",
    "user_email",
    "code",
    "do_source",
    "source_text",
    "command_args",
    "command_text",
    "raw_command",
    "file_path",
    "filepath",
    "filename",
    "file_name",
    "varname",
    "var_name",
    "variable_name",
    "column_name",
    "cell_value",
    "stdout",
    "stderr",
    "console_text",
    "output_text",
    "token",
    "api_key",
    "password",
    "secret",
];

/// The only words of an error message that are sent. Same text as `DIAGNOSTIC_WORDS` in
/// `ui/src/lib/telemetry.ts`.
const DIAGNOSTIC_WORDS: &str = "
  a abort aborted aborterror access after allocate allowed already an and argument array as at
  attempted attempting be because been before bounds buffer but by call can cannot closed completed
  connection constructor could create defined denied destructure directory does domexception
  dynamically element end error evaluating exceeded execute executed exhausted exist exists expected
  failed fetch file files folder for found from function has import imported importing in
  initialization input instance invalid is it iterable json larger length limit list load loading
  loop maximum memory minified mismatch missing module must near network networkerror no not
  notallowederror notfounderror notifications null number object of on open operation or os out
  outside parameter parse path permission promise properties property quotaexceedederror rangeerror
  react read reading recursion referenceerror rejection request requested resizeobserver resolves
  resource response root save script securityerror setting signal signature size stack string such
  syntaxerror than that the this timed timeout to token too type typeerror unable uncaught undefined
  undelivered unexpected unhandled unreachable unsupported use user valid value was wasm when while
  window with without worker workspace write
  ";
const REDACTED: &str = "<redacted>";
const MAX_TEXT: usize = 160;

/// The properties whose text is a code the workbench chose, not a message. Text under any other
/// key is scrubbed. Same list as in `ui/src/lib/telemetry.ts`.
const CODE_KEYS: &[&str] = &[
    "command_verb",
    "error_category",
    "error_type",
    "failed_command",
    "format",
    "kind",
    "n_obs_bucket",
    "n_vars_bucket",
    "source",
    "surface",
    "theme",
];

const QUEUE_CAPACITY: usize = 256;
const FLUSH_BATCH_SIZE: usize = 20;
const FLUSH_INTERVAL: Duration = Duration::from_secs(10);
const HTTP_TIMEOUT: Duration = Duration::from_secs(4);

#[derive(Debug, Clone, Serialize, Deserialize)]
struct PersistedTelemetry {
    enabled: bool,
    notice_dismissed: bool,
    distinct_id: String,
}

/// Snapshot returned to the desktop UI over `rustata_telemetry_state` / `rustata_telemetry_set`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TelemetryStateSnapshot {
    pub enabled: bool,
    pub env_disabled: bool,
    pub notice_dismissed: bool,
    pub configured: bool,
}

enum WorkerMsg {
    Event(Value),
    Shutdown,
}

/// Thread-safe desktop telemetry coordinator managed inside Tauri `DesktopState`.
pub struct DesktopTelemetry {
    config_path: Option<PathBuf>,
    env_disabled: bool,
    api_key: Option<String>,
    state: Arc<Mutex<PersistedTelemetry>>,
    tx: Option<SyncSender<WorkerMsg>>,
    worker: Mutex<Option<JoinHandle<()>>>,
}

impl DesktopTelemetry {
    /// Initialize desktop telemetry from the process environment and OS config directory.
    #[must_use]
    pub fn from_process() -> Self {
        Self::from_process_with_config_path(default_config_path())
    }

    /// Initialize desktop telemetry from the process environment using an explicit config file path.
    #[must_use]
    pub fn from_process_with_config_path(config_path: Option<PathBuf>) -> Self {
        let env_disabled =
            env_disables_telemetry(std::env::var("RUSTATA_TELEMETRY").ok().as_deref());
        let api_key = option_env!("RUSTATA_POSTHOG_KEY")
            .map(str::to_string)
            .or_else(|| std::env::var("RUSTATA_POSTHOG_KEY").ok())
            .filter(|k| is_valid_posthog_key(k));
        let endpoint = std::env::var("RUSTATA_POSTHOG_INGEST_URL")
            .ok()
            .filter(|u| u.starts_with("https://") || u.starts_with("http://127.0.0.1"))
            .unwrap_or_else(|| DEFAULT_INGEST_BATCH_URL.to_string());
        Self::new(config_path, env_disabled, api_key, endpoint)
    }

    /// Dormant telemetry instance for tests (no config file, no background network thread).
    #[must_use]
    pub fn disabled_for_tests() -> Self {
        Self::new(None, true, None, DEFAULT_INGEST_BATCH_URL.to_string())
    }

    /// Testable constructor with explicit config path, env override, token, and endpoint.
    #[must_use]
    pub fn new(
        config_path: Option<PathBuf>,
        env_disabled: bool,
        api_key: Option<String>,
        endpoint: String,
    ) -> Self {
        let persisted = config_path
            .as_deref()
            .and_then(load_persisted)
            .unwrap_or_else(|| {
                let fresh = PersistedTelemetry {
                    enabled: true,
                    notice_dismissed: false,
                    distinct_id: generate_anon_id(),
                };
                if let Some(path) = config_path.as_deref() {
                    let _ = save_persisted(path, &fresh);
                }
                fresh
            });

        let state = Arc::new(Mutex::new(persisted));
        let (tx, worker) = if let Some(key) = api_key.clone() {
            if env_disabled {
                (None, None)
            } else {
                let (tx, rx) = mpsc::sync_channel::<WorkerMsg>(QUEUE_CAPACITY);
                let handle = thread::Builder::new()
                    .name("rustata-telemetry".into())
                    .spawn(move || run_sender_loop(rx, key, endpoint))
                    .ok();
                (Some(tx), handle)
            }
        } else {
            (None, None)
        };

        Self {
            config_path,
            env_disabled,
            api_key,
            state,
            tx,
            worker: Mutex::new(worker),
        }
    }

    #[must_use]
    pub fn snapshot(&self) -> TelemetryStateSnapshot {
        let guard = self.state.lock().unwrap_or_else(|e| e.into_inner());
        TelemetryStateSnapshot {
            enabled: !self.env_disabled && guard.enabled,
            env_disabled: self.env_disabled,
            notice_dismissed: guard.notice_dismissed,
            configured: self.api_key.is_some(),
        }
    }

    /// Update persisted user preference (`enabled` and/or `notice_dismissed`).
    pub fn update(
        &self,
        enabled: Option<bool>,
        notice_dismissed: Option<bool>,
    ) -> TelemetryStateSnapshot {
        let updated = {
            let mut guard = self.state.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(value) = enabled {
                guard.enabled = value;
            }
            if let Some(value) = notice_dismissed {
                guard.notice_dismissed = value;
            }
            guard.clone()
        };
        if let Some(path) = self.config_path.as_deref() {
            let _ = save_persisted(path, &updated);
        }
        self.snapshot()
    }

    /// Enqueue one sanitized event asynchronously (never blocks the caller).
    pub fn emit(&self, event: &str, properties: &Value) {
        if self.env_disabled || !ALLOWED_EVENTS.contains(&event) {
            return;
        }
        let Some(tx) = &self.tx else {
            return;
        };
        let distinct_id = {
            let guard = self.state.lock().unwrap_or_else(|e| e.into_inner());
            if !guard.enabled {
                return;
            }
            guard.distinct_id.clone()
        };

        let mut clean_props = sanitize_properties(properties);
        clean_props.insert("surface".into(), Value::String("desktop".into()));
        clean_props.insert("os".into(), Value::String(std::env::consts::OS.into()));
        clean_props.insert("arch".into(), Value::String(std::env::consts::ARCH.into()));
        clean_props.insert(
            "app_version".into(),
            Value::String(env!("CARGO_PKG_VERSION").into()),
        );
        clean_props.insert("$process_person_profile".into(), Value::Bool(false));

        let payload = json!({
            "event": event,
            "distinct_id": distinct_id,
            "properties": Value::Object(clean_props),
            "timestamp": iso8601_now(),
        });
        let _ = tx.try_send(WorkerMsg::Event(payload));
    }

    /// Flush queued events best-effort and stop the background thread on app exit.
    pub fn shutdown(&self) {
        if let Some(tx) = &self.tx {
            let _ = tx.try_send(WorkerMsg::Shutdown);
        }
        if let Ok(mut guard) = self.worker.lock()
            && let Some(handle) = guard.take()
        {
            let _ = handle.join();
        }
    }
}

impl Drop for DesktopTelemetry {
    fn drop(&mut self) {
        self.shutdown();
    }
}

pub fn env_disables_telemetry(raw: Option<&str>) -> bool {
    raw.is_some_and(|v| {
        matches!(
            v.trim().to_ascii_lowercase().as_str(),
            "0" | "false" | "off" | "no" | "disabled"
        )
    })
}

fn is_valid_posthog_key(raw: &str) -> bool {
    let trimmed = raw.trim();
    trimmed.starts_with("phc_")
        && trimmed.len() >= 12
        && trimmed.len() <= 132
        && trimmed
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

/// The folder where the app keeps its settings files.
pub(crate) fn config_dir() -> Option<PathBuf> {
    #[cfg(target_os = "macos")]
    let base =
        std::env::var_os("HOME").map(|h| PathBuf::from(h).join("Library/Application Support"));
    #[cfg(target_os = "windows")]
    let base = std::env::var_os("APPDATA").map(PathBuf::from);
    #[cfg(all(not(target_os = "macos"), not(target_os = "windows")))]
    let base = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")));
    base.map(|base| base.join("org.rustata.workbench"))
}

fn default_config_path() -> Option<PathBuf> {
    config_dir().map(|dir| dir.join("telemetry.json"))
}

fn load_persisted(path: &Path) -> Option<PersistedTelemetry> {
    let raw = fs::read_to_string(path).ok()?;
    let mut parsed: PersistedTelemetry = serde_json::from_str(&raw).ok()?;
    if !parsed.distinct_id.starts_with("anon_") || parsed.distinct_id.len() < 12 {
        parsed.distinct_id = generate_anon_id();
    }
    Some(parsed)
}

fn save_persisted(path: &Path, state: &PersistedTelemetry) -> std::io::Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let body = serde_json::to_string_pretty(state).unwrap_or_default();
    fs::write(path, body)
}

fn generate_anon_id() -> String {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let pid = std::process::id() as u128;
    // Mix process ID, wall-clock nanos, and stack address entropy into an opaque hex token.
    let addr = (&now as *const u128 as usize) as u128;
    let hi = now ^ (pid.rotate_left(37));
    let lo = (now.wrapping_mul(0x9E37_79B9_7F4A_7C15)) ^ addr.rotate_left(19);
    format!("anon_{hi:016x}{lo:016x}")
}

fn iso8601_now() -> String {
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs();
    // Convert Unix timestamp to UTC YYYY-MM-DDTHH:MM:SSZ using Howard Hinnant's civil algorithm.
    let days = (secs / 86_400) as i64;
    let rem = secs % 86_400;
    let hour = rem / 3600;
    let min = (rem % 3600) / 60;
    let sec = rem % 60;

    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = (yoe as i64) + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = y + i64::from(m <= 2);
    format!("{year:04}-{m:02}-{d:02}T{hour:02}:{min:02}:{sec:02}Z")
}

/// Whether `word`, without the punctuation around it, is one of [`DIAGNOSTIC_WORDS`].
fn is_diagnostic_word(word: &str) -> bool {
    static WORDS: LazyLock<HashSet<&str>> =
        LazyLock::new(|| DIAGNOSTIC_WORDS.split_whitespace().collect());
    let bare = word.trim_matches(|c: char| "\"'`()[]{},;:.!?".contains(c));
    WORDS.contains(bare.to_ascii_lowercase().as_str())
}

/// The number of a React production error, which stands for its message.
fn is_react_code(word: &str) -> bool {
    word.strip_suffix(';')
        .unwrap_or(word)
        .strip_prefix('#')
        .is_some_and(|n| matches!(n.len(), 1..=4) && n.bytes().all(|b| b.is_ascii_digit()))
}

fn is_code(value: &str) -> bool {
    matches!(value.len(), 1..=64)
        && value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"_+-".contains(&b))
}

/// Reduce an error message to the words in [`DIAGNOSTIC_WORDS`]; each run of other words becomes
/// `<redacted>`. A file name can hold spaces and quotes or be a plain word, so nothing in the text
/// tells where one starts or ends: `file Smith Family.dta not found` is sent as
/// `file <redacted> not found`. The number in `Minified React error #185` is kept too.
///
/// `scrubErrorText` in `ui/src/lib/telemetry.ts` follows the same rules.
pub fn scrub_text(input: &str) -> String {
    let mut kept: Vec<&str> = Vec::new();
    let mut length = 0;
    // JavaScript counts the byte order mark as white space.
    for word in input.split(|c: char| c.is_whitespace() || c == '\u{feff}') {
        if word.is_empty() {
            continue;
        }
        let known = is_diagnostic_word(word)
            || (is_react_code(word) && kept.ends_with(&["Minified", "React", "error"]));
        if !known && kept.last() == Some(&REDACTED) {
            continue;
        }
        let next = if known { word } else { REDACTED };
        length += next.len() + usize::from(!kept.is_empty());
        if length > MAX_TEXT {
            break;
        }
        kept.push(next);
    }
    kept.join(" ")
}

/// Strip forbidden PII/data keys and non-primitive values from an event's property map.
pub fn sanitize_properties(raw: &Value) -> Map<String, Value> {
    let mut out = Map::new();
    let Some(obj) = raw.as_object() else {
        return out;
    };
    for (k, v) in obj {
        let key = k.trim();
        let lower = key.to_ascii_lowercase();
        if key.is_empty() || FORBIDDEN_KEYS.contains(&lower.as_str()) {
            continue;
        }
        if lower.contains("email")
            || lower.contains("password")
            || lower.contains("secret")
            || lower.contains("token")
            || lower.contains("stdout")
            || lower.contains("stderr")
            || lower.contains("file_path")
            || lower.contains("do_source")
            || lower.contains("cell_value")
        {
            continue;
        }
        match v {
            Value::String(s) => {
                let is_code = CODE_KEYS.contains(&key) && is_code(s);
                let text = if is_code { s.clone() } else { scrub_text(s) };
                out.insert(key.into(), Value::String(text));
            }
            Value::Number(_) | Value::Bool(_) | Value::Null => {
                out.insert(key.into(), v.clone());
            }
            Value::Array(_) | Value::Object(_) => {}
        }
    }
    out
}

fn run_sender_loop(rx: mpsc::Receiver<WorkerMsg>, api_key: String, endpoint: String) {
    let config = ureq::Agent::config_builder()
        .timeout_global(Some(HTTP_TIMEOUT))
        .build();
    let agent: ureq::Agent = config.into();
    let mut batch: Vec<Value> = Vec::with_capacity(FLUSH_BATCH_SIZE);

    loop {
        match rx.recv_timeout(FLUSH_INTERVAL) {
            Ok(WorkerMsg::Event(ev)) => {
                batch.push(ev);
                if batch.len() >= FLUSH_BATCH_SIZE {
                    flush_batch(&agent, &api_key, &endpoint, &mut batch);
                }
            }
            Ok(WorkerMsg::Shutdown) => {
                flush_batch(&agent, &api_key, &endpoint, &mut batch);
                break;
            }
            Err(RecvTimeoutError::Timeout) => {
                flush_batch(&agent, &api_key, &endpoint, &mut batch);
            }
            Err(RecvTimeoutError::Disconnected) => {
                flush_batch(&agent, &api_key, &endpoint, &mut batch);
                break;
            }
        }
    }
}

fn flush_batch(agent: &ureq::Agent, api_key: &str, endpoint: &str, batch: &mut Vec<Value>) {
    if batch.is_empty() {
        return;
    }
    let payload = json!({
        "api_key": api_key,
        "batch": std::mem::take(batch),
    });
    let _ = agent
        .post(endpoint)
        .header("Content-Type", "application/json")
        .send_json(payload);
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};
    use std::net::TcpListener;

    #[test]
    fn env_kill_switch_parses_disable_values() {
        assert!(env_disables_telemetry(Some("0")));
        assert!(env_disables_telemetry(Some("false")));
        assert!(env_disables_telemetry(Some("OFF")));
        assert!(!env_disables_telemetry(Some("1")));
        assert!(!env_disables_telemetry(None));
    }

    #[test]
    fn sanitizer_strips_pii_keys_and_scrubs_paths_and_emails() {
        let props = json!({
            "command_verb": "reghdfe",
            "rc": 0,
            "email": "alice@mit.edu",
            "do_source": "regress y x",
            "file_path": "/Users/alice/secret.dta",
            "error_message": "cannot read /Users/alice/secret.dta for bob@uni.edu",
            "nested": { "secret": true }
        });
        let clean = sanitize_properties(&props);
        assert_eq!(
            clean.get("command_verb").and_then(Value::as_str),
            Some("reghdfe")
        );
        assert_eq!(clean.get("rc").and_then(Value::as_i64), Some(0));
        assert!(clean.get("email").is_none());
        assert!(clean.get("do_source").is_none());
        assert!(clean.get("file_path").is_none());
        assert!(clean.get("nested").is_none());
        assert_eq!(
            clean.get("error_message").and_then(Value::as_str),
            Some("cannot read <redacted> for <redacted>")
        );
    }

    #[test]
    fn sanitizer_keeps_codes_under_their_own_keys_and_no_other_word() {
        let codes = json!({
            "command_verb": "reghdfe",
            "error_category": "workspace_denied",
            "error_type": "rpc_error",
            "failed_command": "regress",
            "format": "coefplot_tsv",
            "kind": "plot",
            "n_obs_bucket": "101-1k",
            "n_vars_bucket": "1m+",
            "source": "file",
            "surface": "desktop",
            "theme": "dark"
        });
        assert_eq!(Value::Object(sanitize_properties(&codes)), codes);
        let names = sanitize_properties(&json!({
            " error_message": "smith",
            "format": "data/smith",
            "path": "smith",
            " filename": "smith",
            "raw_stdout": 1,
            "userEmail": "smith"
        }));
        assert_eq!(
            Value::Object(names),
            json!({ "error_message": REDACTED, "format": REDACTED, "path": REDACTED })
        );
    }

    /// Same table as in `ui/src/lib/telemetry.test.ts`.
    #[rustfmt::skip]
    const SCRUBBED: &[(&str, &str)] = &[
        ("data/smith.dta", "<redacted>"),
        ("/data/irb/smith.dta", "<redacted>"),
        ("~/irb/smith.dta", "<redacted>"),
        ("file data/smith.dta not found", "file <redacted> not found"),
        ("file /data/irb/smith.dta not found", "file <redacted> not found"),
        ("file ~/irb/smith.dta not found", "file <redacted> not found"),
        ("file smith not found", "file <redacted> not found"),
        ("file Smith Family (2019).dta not found", "file <redacted> not found"),
        ("file /IRB 4471/Smith Family/wave 1.dta already exists", "file <redacted> already exists"),
        ("cannot read C:\\Users\\bob\\Smith Study\\panel.csv", "cannot read <redacted>"),
        ("cannot open D:smith", "cannot open <redacted>"),
        ("cannot open \\\\server\\irb\\smith", "cannot open <redacted>"),
        ("cannot open étude_smith.données", "cannot open <redacted>"),
        ("cannot open path=smith", "cannot open <redacted>"),
        ("cannot open ._smith", "cannot open <redacted>"),
        ("ENOENT: no such entry, stat 'Smith Family'", "<redacted> no such <redacted>"),
        (
            "cannot list dir Smith Family: Permission denied (os error 13)",
            "cannot list <redacted> Permission denied (os error <redacted>",
        ),
        (
            "cannot write smith/x: it resolves outside the workspace root",
            "cannot write <redacted> it resolves outside the workspace root",
        ),
        (
            "SyntaxError: Unexpected token '\"' in file \"Smith Family\"",
            "SyntaxError: Unexpected token <redacted> in file <redacted>",
        ),
        ("cannot open `\"Smith Family\"' or \"irb_study\"", "cannot open <redacted> or <redacted>"),
        ("file\u{85}Smith Family\u{feff}not found", "file <redacted> not found"),
        ("failed to load Bob Smith <bob@uni.edu>", "failed to load <redacted>"),
        ("variable smith_income not found", "<redacted> not found"),
        ("file React error #4471 not found", "file React error <redacted> not found"),
        (
            "Cannot read properties of undefined (reading 'income')",
            "Cannot read properties of undefined (reading <redacted>",
        ),
        (
            "RangeError: WebAssembly.Instance(): Out of memory: Cannot allocate Wasm memory",
            "RangeError: <redacted> Out of memory: Cannot allocate Wasm memory",
        ),
        (
            "Uncaught Error: Minified React error #185; visit https://react.dev/errors/185?args[]=smith",
            "Uncaught Error: Minified React error #185; <redacted>",
        ),
        (
            "ResizeObserver loop completed with undelivered notifications.",
            "ResizeObserver loop completed with undelivered notifications.",
        ),
    ];

    #[test]
    fn scrubber_reduces_messages_to_known_words() {
        for (message, scrubbed) in SCRUBBED {
            assert_eq!(scrub_text(message), *scrubbed, "{message}");
            // The workbench has already scrubbed what arrives here.
            assert_eq!(scrub_text(scrubbed), *scrubbed, "{message}");
        }
        let long = scrub_text(&format!(
            "cannot open smith.dta {}",
            "evaluating ".repeat(30)
        ));
        assert!(long.len() <= MAX_TEXT && long.ends_with(" evaluating"));
        assert_eq!(scrub_text(&long), long);
        for run in ["'", "a", "\"", "' ", "x "] {
            let text = format!("a{}/", run.repeat(400_000));
            assert!(scrub_text(&text).ends_with(REDACTED));
        }
    }

    #[test]
    fn lists_are_the_same_as_in_the_workbench() {
        let workbench = include_str!("../../../ui/src/lib/telemetry.ts");
        assert!(workbench.contains(&format!("`{DIAGNOSTIC_WORDS}`")));
        for (name, keys) in [("CODE_KEYS", CODE_KEYS), ("FORBIDDEN_KEYS", FORBIDDEN_KEYS)] {
            let entries: String = keys.iter().map(|key| format!("  \"{key}\",\n")).collect();
            let list = format!("const {name} = new Set([\n{entries}]);");
            assert!(workbench.contains(&list), "{name}");
        }
    }

    #[test]
    fn opt_out_persists_and_flushes_sanitized_batch_to_local_endpoint() {
        let dir = tempfile::tempdir().unwrap();
        let cfg = dir.path().join("telemetry.json");

        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let captured = Arc::new(Mutex::new(String::new()));
        let captured_srv = Arc::clone(&captured);
        let srv = thread::spawn(move || {
            if let Ok((mut stream, _)) = listener.accept() {
                let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
                let mut raw = Vec::new();
                let mut chunk = [0u8; 1024];
                while let Ok(n) = stream.read(&mut chunk) {
                    if n == 0 {
                        break;
                    }
                    raw.extend_from_slice(&chunk[..n]);
                    if let Some(sep) = raw.windows(4).position(|w| w == b"\r\n\r\n") {
                        let headers = String::from_utf8_lossy(&raw[..sep]);
                        let content_len = headers
                            .lines()
                            .find_map(|l| {
                                let (k, v) = l.split_once(':')?;
                                k.eq_ignore_ascii_case("content-length")
                                    .then(|| v.trim().parse::<usize>().ok())?
                            })
                            .unwrap_or(0);
                        if raw.len() >= sep + 4 + content_len {
                            break;
                        }
                    }
                }
                *captured_srv.lock().unwrap() = String::from_utf8_lossy(&raw).into_owned();
                let _ = stream.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\n{}");
            }
        });

        let tel = DesktopTelemetry::new(
            Some(cfg.clone()),
            false,
            Some("phc_testkey12345678".into()),
            format!("http://{addr}/ingest/batch/"),
        );
        assert!(tel.snapshot().enabled);
        tel.emit(
            "command_executed",
            &json!({ "command_verb": "regress", "rc": 0, "do_source": "DROP ME" }),
        );
        // Opt out and verify subsequent event is ignored and persisted across reloads.
        let snap = tel.update(Some(false), Some(true));
        assert!(!snap.enabled);
        assert!(snap.notice_dismissed);
        tel.emit(
            "command_executed",
            &json!({ "command_verb": "reghdfe", "rc": 0 }),
        );
        tel.shutdown();
        let _ = srv.join();

        let raw_req = captured.lock().unwrap().clone();
        assert!(raw_req.contains("command_executed"), "req={raw_req}");
        assert!(raw_req.contains("regress"), "req={raw_req}");
        assert!(
            !raw_req.contains("reghdfe"),
            "opted-out event leaked: {raw_req}"
        );
        assert!(!raw_req.contains("DROP ME"), "do_source leaked: {raw_req}");

        // Reloading from disk preserves opt-out choice.
        let reloaded =
            DesktopTelemetry::new(Some(cfg), false, None, DEFAULT_INGEST_BATCH_URL.into());
        assert!(!reloaded.snapshot().enabled);
        assert!(reloaded.snapshot().notice_dismissed);
    }
}
