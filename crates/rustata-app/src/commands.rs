//! The desktop IPC layer: the Tauri commands, the event pump and the file-open dispatcher.
//!
//! Everything here except the three `#[tauri::command]` wrappers is plain Rust over a
//! [`ProtocolSession`], so tests drive it without a window, a display server or an event loop.
//!
//! The wire names are those of `ui/src/protocol/tauri.ts`:
//!
//! | Name | Direction | Payload |
//! |---|---|---|
//! | [`RPC_COMMAND`] | webview → shell | `{ request }`, one JSON-RPC 2.0 request (object or JSON text); returns the response object |
//! | [`EVENT_NAME`] | shell → webview | [`rustata_protocol::Event::to_notification`] |
//! | [`OPEN_FILE_EVENT`] | shell → webview | [`OpenFilePayload`] `{ path, kind }` |
//! | [`PENDING_OPEN_FILES_COMMAND`] | webview → shell | none; drains the [`PendingOpenFiles`] queue |
//! | [`MENU_ACTION_EVENT`] | shell → webview | `{ action, checked? }` (see [`crate::menu`]) |
//! | [`MENU_STATE_COMMAND`] | webview → shell | `{ state }`, a [`MenuState`] |
//!
//! The commands and the event for updating the app are in [`crate::update`].
//!
//! # Opening files
//!
//! A `.dta` or do-file reaches the shell four ways: on the launch command line
//! ([`parse_launch_open_files`]), from a second launch or the OS while the app runs, from the
//! File menu's native dialog, or dropped on the window ([`handle_open_file_event`]). The shell
//! validates and canonicalizes the path, grants that one file to the session when it lies
//! outside the workspace root, and hands `{ path, kind }` to the webview: queued in
//! [`PendingOpenFiles`] until the
//! webview drains the queue, emitted as [`OPEN_FILE_EVENT`] after that. The webview then opens
//! it with `files.open_dta` / `files.read_do` (`store.openDesktopFile`), exactly the request
//! [`open_file_request`] builds, so each file is loaded once and appears in the results stream
//! like any other command.
//!
//! # Desktop workspace root
//!
//! The desktop session is confined like a `rustata-cli serve` session: every RPC path and every
//! path an evaluated command reaches must resolve beneath one canonical root, so `..` and
//! symbolic-link escapes are refused with `WORKSPACE_DENIED` (r(603) from commands). The root is
//! the user's home directory (the process directory when there is none) and it never changes:
//! opening a file never widens it, so every root-relative path handed out earlier keeps naming
//! the same file.
//!
//! A file the user explicitly opens must never be refused, so a file outside the root is
//! granted individually ([`WorkspaceRootPolicy::grant_file`](rustata_kernel::WorkspaceRootPolicy::grant_file)):
//! that exact canonical file becomes readable and writable from RPC and from commands, while its
//! folder, its siblings and every other path outside the root stay denied.
//!
//! - files passed at launch are granted before the webview sees them;
//! - the session starts in the first launch file's folder that lies inside the root, as Stata
//!   does for a double-clicked do-file (else the process directory when it lies inside the root,
//!   else the root);
//! - a file opened later outside the root is granted in the running session, after any request
//!   already running. Data, results and the working directory are kept.
//!
//! Payload paths are absolute canonical host paths: the desktop webview is the app's own bundled
//! UI, not a remote client, and a granted file has no root-relative name.
//!
//! # Installing packages
//!
//! `ssc install` and `net install` work as in `rustata-cli run`: they fetch over HTTPS
//! (`NetworkPolicy::Allowed`, still off under `RUSTATA_OFFLINE`, never to loopback or private
//! addresses) and install into the user's Rustata `PLUS`, `~/.rustata/ado/plus` unless
//! `RUSTATA_ADO_HOME` or `XDG_DATA_HOME` moves it. The CLI and the app share that directory. When
//! it lies outside the workspace root
//! ([`WorkspaceRootPolicy::grant_ado_dirs`](rustata_kernel::WorkspaceRootPolicy::grant_ado_dirs)),
//! commands read and autoload from it, only package commands change it, and Mata's file functions
//! (`fopen()`, `unlink()`, ...) have no access.

use std::ffi::OsStr;
use std::fmt;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread::JoinHandle;
use std::time::Duration;

use rustata_kernel::NetworkPolicy;
use rustata_kernel::session::AdoSysdirs;
use rustata_protocol::files::DO_EXTENSIONS;
use rustata_protocol::{
    JSONRPC_VERSION, PROTOCOL_VERSION, ProtocolConfig, ProtocolSession, RpcError, RpcResponse,
    codes,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tauri::{AppHandle, Emitter, Runtime, State};

use crate::menu::{self, MenuState};
use crate::telemetry::{DesktopTelemetry, TelemetryStateSnapshot};
use crate::update::{
    DesktopUpdates, INSTALLING, UPDATE_AUTOMATIC_COMMAND, UPDATE_RESTART_COMMAND,
    UPDATE_START_COMMAND, UPDATE_STATE_COMMAND, UpdateOptions,
};

/// Tauri command executing one JSON-RPC request (`TAURI_RPC_COMMAND`).
pub const RPC_COMMAND: &str = "rustata_rpc";
/// Tauri event carrying one session event notification (`TAURI_EVENT_NAME`).
pub const EVENT_NAME: &str = "rustata://event";
/// Tauri event asking the workbench to open a `.dta` or do-file (`TAURI_OPEN_FILE_EVENT`).
pub const OPEN_FILE_EVENT: &str = "rustata://open-file";
/// Tauri command draining the files queued before the webview listened
/// (`TAURI_PENDING_OPEN_FILES_COMMAND`).
pub const PENDING_OPEN_FILES_COMMAND: &str = "rustata_pending_open_files";
/// Tauri event routing a native menu click to the webview.
pub const MENU_ACTION_EVENT: &str = "rustata://menu-action";
/// Tauri command reporting the webview's menu-relevant state to the shell.
pub const MENU_STATE_COMMAND: &str = "rustata_menu_state";
/// Tauri command ending the app, for the webview once unsaved changes are settled.
pub const QUIT_COMMAND: &str = "rustata_quit";
/// Tauri command returning current desktop opt-out telemetry state.
pub const TELEMETRY_STATE_COMMAND: &str = "rustata_telemetry_state";
/// Tauri command updating persisted desktop telemetry opt-out / notice state.
pub const TELEMETRY_SET_COMMAND: &str = "rustata_telemetry_set";
/// Tauri command enqueueing one sanitized telemetry event asynchronously from Rust.
pub const TELEMETRY_EMIT_COMMAND: &str = "rustata_telemetry_emit";
/// Every command the webview may invoke; `build.rs` generates one ACL permission for each and
/// `capabilities/default.json` grants exactly these.
pub const IPC_COMMANDS: [&str; 11] = [
    RPC_COMMAND,
    PENDING_OPEN_FILES_COMMAND,
    MENU_STATE_COMMAND,
    QUIT_COMMAND,
    TELEMETRY_STATE_COMMAND,
    TELEMETRY_SET_COMMAND,
    TELEMETRY_EMIT_COMMAND,
    UPDATE_STATE_COMMAND,
    UPDATE_START_COMMAND,
    UPDATE_RESTART_COMMAND,
    UPDATE_AUTOMATIC_COMMAND,
];

/// Session id of the desktop protocol session.
pub const DESKTOP_SESSION_ID: &str = "desktop";
/// Largest batch of events the pump forwards per wake-up.
pub const PUMP_BATCH: usize = 256;
/// How long the pump waits for new events before re-checking its stop flag.
pub const PUMP_WAIT: Duration = Duration::from_millis(100);

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

// --- rustata_rpc ---------------------------------------------------------------------------------

/// Execute one IPC request on the session and return the JSON-RPC response object.
///
/// `request` is the protocol request object (validated by
/// [`ProtocolSession::handle_value`]) or the same request as JSON text (decoded by
/// [`ProtocolSession::handle_json`], so malformed text gets the protocol's parse error). Worker
/// methods block until they finish; `session.cancel`, `session.info` and `events.poll` answer
/// immediately, so a cancel sent while an `eval` runs is never queued behind it.
#[must_use]
pub fn handle_rpc(session: &ProtocolSession, request: Value) -> Value {
    match request {
        Value::String(text) => {
            let response = session.handle_json(&text);
            serde_json::from_str(&response).unwrap_or_else(|err| {
                RpcResponse::failure(
                    Value::Null,
                    RpcError::internal(format!("response is not JSON: {err}")),
                )
                .to_value()
            })
        }
        value => session.handle_value(value),
    }
}

/// Whether `request` is answered without the session's worker, so that it changes nothing.
fn answered_at_once(request: &Value) -> bool {
    matches!(
        request["method"].as_str(),
        Some("session.cancel" | "session.info" | "events.poll")
    )
}

/// The request id of `request`, when it is a request object that carries one.
fn request_id(request: &Value) -> Value {
    request.get("id").cloned().unwrap_or(Value::Null)
}

/// `invoke("rustata_rpc", { request })`.
///
/// Runs on a blocking thread so a long `session.eval` never holds the main thread or an async
/// worker, and so concurrent invocations (a cancel during an eval) proceed independently.
///
/// While an update is being installed the session takes no more work: the restart would lose it.
#[tauri::command]
pub async fn rustata_rpc(
    desktop: State<'_, DesktopState>,
    request: Value,
) -> Result<Value, String> {
    let session = Arc::clone(desktop.session());
    let id = request_id(&request);
    if desktop.updates().installing() && !answered_at_once(&request) {
        let refused = RpcError::new(codes::SESSION_CLOSED, INSTALLING);
        return Ok(RpcResponse::failure(id, refused).to_value());
    }
    let joined = tauri::async_runtime::spawn_blocking(move || handle_rpc(&session, request)).await;
    Ok(joined.unwrap_or_else(|err| {
        RpcResponse::failure(
            id,
            RpcError::internal(format!("desktop shell request failed: {err}")),
        )
        .to_value()
    }))
}

// --- events --------------------------------------------------------------------------------------

/// Somewhere the shell emits webview events (the Tauri app handle, or a recorder in tests).
pub trait EventSink: Send + Sync {
    fn emit_json(&self, event: &str, payload: Value);
}

impl<R: Runtime> EventSink for AppHandle<R> {
    fn emit_json(&self, event: &str, payload: Value) {
        if let Err(err) = self.emit(event, payload) {
            eprintln!("rustata-app: cannot emit {event}: {err}");
        }
    }
}

/// Forward the events after `after` (waiting up to `wait` for the first) as
/// [`EVENT_NAME`] notifications; returns the cursor to continue from.
pub fn forward_events(
    session: &ProtocolSession,
    after: u64,
    sink: &dyn EventSink,
    wait: Duration,
) -> u64 {
    let batch = if wait.is_zero() {
        session.events().since(after, PUMP_BATCH)
    } else {
        session.events().wait_since(after, PUMP_BATCH, wait)
    };
    for event in &batch.events {
        sink.emit_json(EVENT_NAME, event.to_notification());
    }
    batch.next_after
}

/// A background thread streaming session events to the webview.
pub struct EventPump {
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl EventPump {
    /// Start forwarding every event published after this call.
    pub fn spawn(session: Arc<ProtocolSession>, sink: Arc<dyn EventSink>) -> io::Result<Self> {
        let stop = Arc::new(AtomicBool::new(false));
        let flag = Arc::clone(&stop);
        // Capture the baseline sequence BEFORE spawning so events published immediately after
        // `spawn()` returns are never skipped if the OS schedules the pump thread later.
        let mut cursor = session.events().last_seq();
        let thread = std::thread::Builder::new()
            .name("rustata-event-pump".to_string())
            .spawn(move || {
                while !flag.load(Ordering::Acquire) {
                    cursor = forward_events(&session, cursor, sink.as_ref(), PUMP_WAIT);
                }
            })?;
        Ok(Self {
            stop,
            thread: Some(thread),
        })
    }

    /// Stop the thread and wait for it (at most one [`PUMP_WAIT`]).
    pub fn stop(&mut self) {
        self.stop.store(true, Ordering::Release);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

impl Drop for EventPump {
    fn drop(&mut self) {
        self.stop();
    }
}

// --- open files ----------------------------------------------------------------------------------

/// What the workbench does with an opened file.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum OpenFileKind {
    /// A Stata dataset, loaded with `files.open_dta`.
    Dta,
    /// A do-file (`.do`, `.ado`, `.doh`), loaded into the editor with `files.read_do`.
    Do,
}

impl OpenFileKind {
    /// The kind a path's extension selects (case-insensitive), if any.
    #[must_use]
    pub fn from_path(path: &Path) -> Option<Self> {
        let ext = path.extension()?.to_str()?.to_ascii_lowercase();
        if ext == "dta" {
            Some(Self::Dta)
        } else if DO_EXTENSIONS.contains(&ext.as_str()) {
            Some(Self::Do)
        } else {
            None
        }
    }

    /// The protocol method the workbench opens this kind with.
    #[must_use]
    pub const fn method(self) -> &'static str {
        match self {
            Self::Dta => "files.open_dta",
            Self::Do => "files.read_do",
        }
    }
}

/// The `rustata://open-file` payload, also returned by `rustata_pending_open_files`.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct OpenFilePayload {
    /// Absolute canonical host path.
    pub path: String,
    pub kind: OpenFileKind,
}

/// A validated file to open: an existing regular `.dta` or do-file, canonicalized.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OpenFile {
    path: PathBuf,
    kind: OpenFileKind,
}

impl OpenFile {
    /// Validate `raw` (relative paths are taken relative to `base`).
    pub fn resolve(raw: &Path, base: &Path) -> Result<Self, OpenFileError> {
        let kind =
            OpenFileKind::from_path(raw).ok_or_else(|| OpenFileError::Unsupported(raw.into()))?;
        let absolute = if raw.is_absolute() {
            raw.to_path_buf()
        } else {
            base.join(raw)
        };
        let path = fs::canonicalize(&absolute)
            .ok()
            .filter(|path| path.is_file())
            .ok_or_else(|| OpenFileError::NotFound(absolute.clone()))?;
        // A symbolic link named `x.dta` may point anywhere; the target must qualify too.
        if OpenFileKind::from_path(&path) != Some(kind) {
            return Err(OpenFileError::Unsupported(path));
        }
        if path.to_str().is_none() {
            return Err(OpenFileError::NotUnicode(path));
        }
        Ok(Self { path, kind })
    }

    /// The canonical path.
    #[must_use]
    pub fn path(&self) -> &Path {
        &self.path
    }

    #[must_use]
    pub const fn kind(&self) -> OpenFileKind {
        self.kind
    }

    /// The canonical folder holding the file.
    #[must_use]
    pub fn folder(&self) -> &Path {
        self.path.parent().unwrap_or(&self.path)
    }

    /// The payload handed to the webview.
    #[must_use]
    pub fn payload(&self) -> OpenFilePayload {
        OpenFilePayload {
            path: self.path.to_string_lossy().into_owned(),
            kind: self.kind,
        }
    }
}

/// Why a path was not opened.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OpenFileError {
    /// Not a `.dta`, `.do`, `.ado` or `.doh` file.
    Unsupported(PathBuf),
    /// Missing, or not a regular file.
    NotFound(PathBuf),
    /// The path cannot be passed to the webview as text.
    NotUnicode(PathBuf),
    /// The session could not be granted access to it.
    Workspace(String),
}

impl fmt::Display for OpenFileError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Unsupported(path) => write!(
                f,
                "{} is not a Stata dataset (.dta) or do-file (.do, .ado, .doh)",
                path.display()
            ),
            Self::NotFound(path) => write!(f, "{} is not an existing file", path.display()),
            Self::NotUnicode(path) => write!(f, "{} is not a valid Unicode path", path.display()),
            Self::Workspace(message) => write!(f, "cannot grant access to the file: {message}"),
        }
    }
}

impl std::error::Error for OpenFileError {}

/// The path a launch argument names: plain paths and `file://` URIs; flags (`-x`, `--x`, the
/// macOS `-psn_…` process serial number) are skipped.
fn launch_arg_path(arg: &OsStr) -> Option<PathBuf> {
    if let Some(text) = arg.to_str() {
        if text.is_empty() || text.starts_with('-') {
            return None;
        }
        if text.starts_with("file://") {
            return tauri::Url::parse(text).ok()?.to_file_path().ok();
        }
    }
    Some(PathBuf::from(arg))
}

/// The `.dta` and do-files named by launch arguments (without the executable), in order and
/// without duplicates. Relative paths are taken relative to `cwd`; flags, URIs that are not
/// `file://`, missing files, directories and other extensions are skipped.
pub fn parse_launch_open_files<I, S>(args: I, cwd: &Path) -> Vec<OpenFile>
where
    I: IntoIterator<Item = S>,
    S: AsRef<OsStr>,
{
    let mut files: Vec<OpenFile> = Vec::new();
    for arg in args {
        let Some(path) = launch_arg_path(arg.as_ref()) else {
            continue;
        };
        if let Ok(file) = OpenFile::resolve(&path, cwd)
            && !files.contains(&file)
        {
            files.push(file);
        }
    }
    files
}

/// How an open-file payload reached the webview.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Delivery {
    /// Queued until the webview drains `rustata_pending_open_files`.
    Queued,
    /// Emitted as `rustata://open-file`.
    Emitted,
}

#[derive(Debug, Default)]
struct PendingInner {
    queue: Vec<OpenFilePayload>,
    /// True once the current page drained the queue (its listeners are attached by then).
    listening: bool,
}

/// Open-file requests the webview has not seen yet.
///
/// `TauriIpcTransport.connect()` attaches its `rustata://open-file` listener, then calls
/// `session.info`, then drains this queue. Until the first drain a payload is queued (an emit
/// could arrive before the listener and be lost); after it, payloads are emitted (queueing
/// would strand them). A page (re)load resets the state ([`Self::reset_listener`]).
#[derive(Debug, Default)]
pub struct PendingOpenFiles {
    inner: Mutex<PendingInner>,
}

impl PendingOpenFiles {
    /// Queue `payload` (once) without emitting.
    pub fn queue(&self, payload: OpenFilePayload) {
        let mut inner = lock(&self.inner);
        if !inner.queue.contains(&payload) {
            inner.queue.push(payload);
        }
    }

    /// Queue `payload`, or emit it when the webview is already listening.
    pub fn deliver(&self, payload: OpenFilePayload, sink: &dyn EventSink) -> Delivery {
        let mut inner = lock(&self.inner);
        if inner.listening {
            drop(inner);
            sink.emit_json(OPEN_FILE_EVENT, json!(payload));
            Delivery::Emitted
        } else {
            if !inner.queue.contains(&payload) {
                inner.queue.push(payload);
            }
            Delivery::Queued
        }
    }

    /// Take every queued payload; later payloads are emitted. A second call returns `[]`.
    pub fn drain(&self) -> Vec<OpenFilePayload> {
        let mut inner = lock(&self.inner);
        inner.listening = true;
        std::mem::take(&mut inner.queue)
    }

    /// A new page is loading: queue again until it drains.
    pub fn reset_listener(&self) {
        lock(&self.inner).listening = false;
    }

    /// Whether the current page has drained the queue.
    #[must_use]
    pub fn is_listening(&self) -> bool {
        lock(&self.inner).listening
    }

    /// A copy of the queue.
    #[must_use]
    pub fn queued(&self) -> Vec<OpenFilePayload> {
        lock(&self.inner).queue.clone()
    }
}

/// The JSON-RPC request the workbench sends for `payload` (`store.openDesktopFile` in
/// `ui/src/state/store.ts`): `files.open_dta { path }` or `files.read_do { path }`.
#[must_use]
pub fn open_file_request(payload: &OpenFilePayload, id: impl Into<Value>) -> Value {
    json!({
        "jsonrpc": JSONRPC_VERSION,
        "protocol_version": PROTOCOL_VERSION,
        "id": id.into(),
        "method": payload.kind.method(),
        "params": { "path": payload.path },
    })
}

/// Send [`open_file_request`] for `payload` through [`handle_rpc`].
#[must_use]
pub fn dispatch_open_file(
    session: &ProtocolSession,
    payload: &OpenFilePayload,
    id: impl Into<Value>,
) -> Value {
    handle_rpc(session, open_file_request(payload, id))
}

/// What [`handle_open_file_event`] did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OpenFileOutcome {
    pub payload: OpenFilePayload,
    pub delivery: Delivery,
    /// The canonical path granted to the session, when the file lies outside the workspace
    /// root (which never changes).
    pub granted: Option<PathBuf>,
}

/// Open a file named while the app runs (second launch, OS open event, File menu dialog, drop):
/// validate it, grant exactly that file when it lies outside the workspace root, then queue or
/// emit `rustata://open-file`. A relative `path` is taken relative to the workspace root.
pub fn handle_open_file_event(
    state: &DesktopState,
    path: &Path,
    sink: &dyn EventSink,
) -> Result<OpenFileOutcome, OpenFileError> {
    let file = OpenFile::resolve(path, state.workspace_root())?;
    open_file(state, &file, sink)
}

/// [`handle_open_file_event`] for an already validated file.
pub fn open_file(
    state: &DesktopState,
    file: &OpenFile,
    sink: &dyn EventSink,
) -> Result<OpenFileOutcome, OpenFileError> {
    let granted = state.grant(file)?;
    let payload = file.payload();
    let delivery = state.pending.deliver(payload.clone(), sink);
    Ok(OpenFileOutcome {
        payload,
        delivery,
        granted,
    })
}

/// `invoke("rustata_pending_open_files")`: drain the launch queue.
#[tauri::command]
pub fn rustata_pending_open_files(desktop: State<'_, DesktopState>) -> Vec<OpenFilePayload> {
    desktop.pending().drain()
}

// --- desktop state -------------------------------------------------------------------------------

/// Where desktop telemetry stores its persisted opt-out and notice state.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum TelemetryConfigStorage {
    /// Use the standard OS configuration directory.
    #[default]
    OsDefault,
    /// Store preferences at an explicit file path.
    File(PathBuf),
    /// Keep preferences in memory only without reading or writing disk.
    MemoryOnly,
}

/// How to start the desktop session.
#[derive(Debug, Clone)]
pub struct DesktopConfig {
    /// The workspace root (the user's home directory); it never changes.
    pub default_root: PathBuf,
    /// The process's working directory at launch.
    pub launch_dir: Option<PathBuf>,
    /// Files passed on the command line.
    pub launch_files: Vec<OpenFile>,
    pub session_id: String,
    /// Ado system directories packages install into and load from; `None` uses the same
    /// directories as `rustata-cli run` ([`AdoSysdirs::from_env`]).
    pub ado_sysdirs: Option<AdoSysdirs>,
    /// Persistence backend for desktop telemetry preferences.
    pub telemetry_storage: TelemetryConfigStorage,
    /// Whether and how the app looks for newer versions of itself.
    pub updates: UpdateOptions,
}

impl DesktopConfig {
    /// A session rooted at `default_root` with no launch files, which never looks for updates.
    #[must_use]
    pub fn new(default_root: impl Into<PathBuf>) -> Self {
        Self {
            default_root: default_root.into(),
            launch_dir: None,
            launch_files: Vec::new(),
            session_id: DESKTOP_SESSION_ID.to_string(),
            ado_sysdirs: None,
            telemetry_storage: TelemetryConfigStorage::OsDefault,
            updates: UpdateOptions::off(),
        }
    }

    /// The configuration of this process: home directory, working directory, `argv[1..]`.
    #[must_use]
    pub fn from_process() -> Self {
        let launch_dir = std::env::current_dir().ok();
        let default_root = home_dir()
            .or_else(|| launch_dir.clone())
            .unwrap_or_else(|| PathBuf::from("."));
        let launch_files = parse_launch_open_files(
            std::env::args_os().skip(1),
            launch_dir.as_deref().unwrap_or_else(|| Path::new(".")),
        );
        Self {
            launch_dir,
            launch_files,
            updates: UpdateOptions::from_process(),
            ..Self::new(default_root)
        }
    }
}

fn home_dir() -> Option<PathBuf> {
    let var = if cfg!(windows) { "USERPROFILE" } else { "HOME" };
    std::env::var_os(var)
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
        .filter(|path| path.is_dir())
}

fn rpc_io(error: &RpcError) -> io::Error {
    io::Error::other(error.message.clone())
}

/// Everything the shell shares between commands, menu handlers and the event pump.
pub struct DesktopState {
    session: Arc<ProtocolSession>,
    root: PathBuf,
    pending: PendingOpenFiles,
    menu_state: Mutex<Option<MenuState>>,
    pump: Mutex<Option<EventPump>>,
    telemetry: Arc<DesktopTelemetry>,
    updates: Arc<DesktopUpdates>,
}

impl DesktopState {
    /// Start the protocol session, grant the launch files outside the root and queue them.
    /// A launch file that can no longer be granted (it vanished) is reported and skipped.
    pub fn start(config: DesktopConfig) -> io::Result<Self> {
        let root = fs::canonicalize(&config.default_root)?;
        let mut protocol = ProtocolConfig::new(&root);
        protocol.session_id = config.session_id;
        protocol.ado_sysdirs = config.ado_sysdirs;
        protocol.grant_ado_sysdirs = true;
        protocol.network_policy = NetworkPolicy::Allowed;
        let session = Arc::new(ProtocolSession::start(protocol)?);
        let working_directory = config
            .launch_files
            .iter()
            .map(OpenFile::folder)
            .find(|folder| folder.starts_with(&root))
            .map(Path::to_path_buf)
            .or_else(|| {
                config
                    .launch_dir
                    .as_deref()
                    .and_then(|dir| fs::canonicalize(dir).ok())
                    .filter(|dir| dir.starts_with(&root) && dir.is_dir())
            })
            .unwrap_or_else(|| root.clone());
        if working_directory != root {
            session
                .run_on_session(move |kernel| kernel.set_working_directory(working_directory))
                .map_err(|err| rpc_io(&err))?;
        }
        let state = Self {
            session,
            root,
            pending: PendingOpenFiles::default(),
            menu_state: Mutex::new(None),
            pump: Mutex::new(None),
            telemetry: Arc::new(if cfg!(test) {
                DesktopTelemetry::disabled_for_tests()
            } else {
                match config.telemetry_storage {
                    TelemetryConfigStorage::OsDefault => DesktopTelemetry::from_process(),
                    TelemetryConfigStorage::File(path) => {
                        DesktopTelemetry::from_process_with_config_path(Some(path))
                    }
                    TelemetryConfigStorage::MemoryOnly => {
                        DesktopTelemetry::from_process_with_config_path(None)
                    }
                }
            }),
            updates: Arc::new(DesktopUpdates::new(config.updates)),
        };
        for file in &config.launch_files {
            match state.grant(file) {
                Ok(_) => state.pending.queue(file.payload()),
                Err(err) => eprintln!("rustata-app: cannot open {}: {err}", file.path().display()),
            }
        }
        Ok(state)
    }

    /// The in-process protocol session.
    #[must_use]
    pub fn session(&self) -> &Arc<ProtocolSession> {
        &self.session
    }

    /// The canonical workspace root, fixed for the life of the session.
    #[must_use]
    pub fn workspace_root(&self) -> &Path {
        &self.root
    }

    #[must_use]
    pub fn pending(&self) -> &PendingOpenFiles {
        &self.pending
    }

    /// The last state `rustata_menu_state` reported.
    #[must_use]
    pub fn menu_state(&self) -> Option<MenuState> {
        lock(&self.menu_state).clone()
    }

    pub fn set_menu_state(&self, state: MenuState) {
        *lock(&self.menu_state) = Some(state);
    }

    /// The webview starts over, and what it had reported went with it.
    pub fn forget_menu_state(&self) {
        *lock(&self.menu_state) = None;
    }

    /// Whether the do-file or the dataset has unsaved changes or a command is running, as last
    /// reported.
    #[must_use]
    pub fn would_lose_on_quit(&self) -> bool {
        lock(&self.menu_state)
            .as_ref()
            .is_some_and(|state| state.unsaved || state.data_changed || state.running)
    }

    /// Grant `file` to the session when it lies outside the root, and return the granted
    /// canonical path; a file inside the root needs no grant (`None`). Only that exact file is
    /// authorised: the root, the file's folder and its siblings are unchanged. The grant runs on
    /// the session worker, after any request already running.
    fn grant(&self, file: &OpenFile) -> Result<Option<PathBuf>, OpenFileError> {
        if file.path().starts_with(&self.root) {
            return Ok(None);
        }
        let path = file.path().to_path_buf();
        let granted = self
            .session
            .run_on_session(move |kernel| kernel.grant_workspace_file(&path))
            .map_err(|err| OpenFileError::Workspace(err.message))?
            .map_err(|err| OpenFileError::Workspace(err.to_string()))?;
        Ok(Some(granted))
    }

    /// Start streaming session events to `sink` (replacing an earlier pump).
    pub fn start_event_pump(&self, sink: Arc<dyn EventSink>) -> io::Result<()> {
        let pump = EventPump::spawn(Arc::clone(&self.session), sink)?;
        if let Some(mut old) = lock(&self.pump).replace(pump) {
            old.stop();
        }
        Ok(())
    }

    #[must_use]
    pub fn telemetry(&self) -> &DesktopTelemetry {
        &self.telemetry
    }

    #[must_use]
    pub fn updates(&self) -> &Arc<DesktopUpdates> {
        &self.updates
    }

    /// Close the session before the Windows installer replaces this process.
    pub fn close_for_installer(&self) {
        self.updates.closing_for_installer();
        self.shutdown();
    }

    /// Stop the update checks and the event pump, flush telemetry best-effort, and shut down the
    /// session worker.
    pub fn shutdown(&self) {
        self.updates.stop();
        if let Some(mut pump) = lock(&self.pump).take() {
            pump.stop();
        }
        self.telemetry.shutdown();
        self.session.shutdown();
    }
}

// --- rustata_menu_state --------------------------------------------------------------------------

/// `invoke("rustata_menu_state", { state })`: enable, disable and check native menu items to
/// match the workbench, and follow its theme choice in the native window.
#[tauri::command]
pub fn rustata_menu_state<R: Runtime>(
    app: AppHandle<R>,
    desktop: State<'_, DesktopState>,
    state: MenuState,
) -> Result<(), String> {
    desktop.set_menu_state(state.clone());
    menu::apply_menu_state(&app, &state).map_err(|err| err.to_string())
}

/// `invoke("rustata_quit")`: end the app. The webview has settled unsaved changes before it asks.
#[tauri::command]
pub fn rustata_quit<R: Runtime>(app: AppHandle<R>) {
    app.exit(0);
}

// --- desktop telemetry (Rust-side async HTTPS; WebView CSP stays strict) ------------------------

/// `invoke("rustata_telemetry_state")`: return current desktop opt-out telemetry status.
#[tauri::command]
pub fn rustata_telemetry_state(desktop: State<'_, DesktopState>) -> TelemetryStateSnapshot {
    desktop.telemetry().snapshot()
}

/// `invoke("rustata_telemetry_set", { enabled?, noticeDismissed? })`: persist opt-out preference.
#[tauri::command]
pub fn rustata_telemetry_set(
    desktop: State<'_, DesktopState>,
    enabled: Option<bool>,
    #[allow(non_snake_case)] noticeDismissed: Option<bool>,
) -> TelemetryStateSnapshot {
    desktop.telemetry().update(enabled, noticeDismissed)
}

/// `invoke("rustata_telemetry_emit", { event, properties })`: enqueue one sanitized event.
#[tauri::command]
pub fn rustata_telemetry_emit(
    desktop: State<'_, DesktopState>,
    event: String,
    properties: Option<Value>,
) {
    desktop
        .telemetry()
        .emit(&event, &properties.unwrap_or_else(|| json!({})));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kinds_follow_extensions_case_insensitively() {
        assert_eq!(
            OpenFileKind::from_path(Path::new("a/B.DTA")),
            Some(OpenFileKind::Dta)
        );
        for name in ["x.do", "x.ADO", "x.doh"] {
            assert_eq!(
                OpenFileKind::from_path(Path::new(name)),
                Some(OpenFileKind::Do)
            );
        }
        for name in ["x.csv", "x", "x.dta.bak", ".do"] {
            assert_eq!(OpenFileKind::from_path(Path::new(name)), None, "{name}");
        }
        assert_eq!(OpenFileKind::Dta.method(), "files.open_dta");
        assert_eq!(OpenFileKind::Do.method(), "files.read_do");
    }

    #[test]
    fn launch_args_skip_flags_and_parse_file_uris() {
        assert_eq!(launch_arg_path(OsStr::new("--flag")), None);
        assert_eq!(launch_arg_path(OsStr::new("-psn_0_1234")), None);
        assert_eq!(launch_arg_path(OsStr::new("")), None);
        assert_eq!(
            launch_arg_path(OsStr::new("data/a.dta")),
            Some(PathBuf::from("data/a.dta"))
        );
        #[cfg(unix)]
        {
            assert_eq!(
                launch_arg_path(OsStr::new("file:///tmp/My%20Data/a.dta")),
                Some(PathBuf::from("/tmp/My Data/a.dta"))
            );
            assert_eq!(
                launch_arg_path(OsStr::new("file://remote-host/x.dta")),
                None
            );
        }
    }

    #[test]
    fn payload_serializes_as_the_transport_expects() {
        let payload = OpenFilePayload {
            path: "/w/a.dta".into(),
            kind: OpenFileKind::Dta,
        };
        assert_eq!(json!(payload), json!({"path": "/w/a.dta", "kind": "dta"}));
        let request = open_file_request(&payload, "r1");
        assert_eq!(request["method"], "files.open_dta");
        assert_eq!(request["params"], json!({"path": "/w/a.dta"}));
        assert_eq!(request["protocol_version"], PROTOCOL_VERSION);
    }
}
