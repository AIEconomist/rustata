//! Transport-neutral JSON-RPC 2.0 protocol over one serialized Rustata kernel session.
//!
//! The crate owns everything between a decoded request and the kernel: a per-session worker
//! thread that executes requests one at a time, out-of-band cancellation through the kernel
//! [`rustata_kernel::CancelToken`], a bounded sequence-numbered event ring, dataset paging,
//! session inspection, file access (confined to a workspace unless the host opens it, see
//! [`FileAccess`]) and estimation cards. It deliberately has no HTTP, WebSocket or desktop-shell
//! dependency: transports (`rustata serve`, the Tauri workbench) only move JSON text in and out
//! of [`ProtocolSession`].

pub mod auth;
pub mod card;
pub mod dataset_view;
pub mod events;
pub mod files;
pub mod fixture;
mod handlers;
pub mod inspect;
pub mod paths;
pub mod rpc;
mod worker;

pub use card::{CardCoefficient, CardStat, EstimationCard, ExportFormat};
pub use events::{Event, EventBatch, EventKind, EventRing};
pub use rpc::{RpcError, RpcRequest, RpcResponse};
pub use rustata_kernel::heap;
pub use worker::{
    DirectProtocolSession, EventCallback, FileAccess, PendingResponse, ProtocolConfig,
    ProtocolSession,
};

/// Wire protocol version every request may carry and every response and event reports.
pub const PROTOCOL_VERSION: &str = "1.0";
/// JSON-RPC envelope version.
pub const JSONRPC_VERSION: &str = "2.0";
/// Largest `dataset.page` window (`limit`); larger requests fail with invalid params.
pub const MAX_PAGE_LIMIT: usize = 500;
/// Default `dataset.page` window when `limit` is omitted.
pub const DEFAULT_PAGE_LIMIT: usize = 100;
/// Default capacity of the per-session event ring.
pub const DEFAULT_EVENT_CAPACITY: usize = 1024;
/// Largest `output` text returned inline in a `session.eval` / `session.run_file` result.
pub const DEFAULT_MAX_OUTPUT_BYTES: usize = 256 * 1024;
/// Largest file `files.read_do` returns.
pub const MAX_READ_DO_BYTES: u64 = 4 * 1024 * 1024;
/// Largest content `files.write_do` accepts.
pub const MAX_WRITE_DO_BYTES: usize = 4 * 1024 * 1024;

/// JSON-RPC 2.0 standard and Rustata application error codes.
pub mod codes {
    /// Request text is not valid JSON.
    pub const PARSE_ERROR: i64 = -32700;
    /// JSON is not a valid request object (wrong `jsonrpc`, missing `id`/`method`, batches).
    pub const INVALID_REQUEST: i64 = -32600;
    /// Unknown method.
    pub const METHOD_NOT_FOUND: i64 = -32601;
    /// Method parameters are missing, mistyped or out of range.
    pub const INVALID_PARAMS: i64 = -32602;
    /// Unexpected failure inside the protocol layer.
    pub const INTERNAL_ERROR: i64 = -32603;
    /// A path resolved outside the session's confined workspace root.
    pub const WORKSPACE_DENIED: i64 = -32001;
    /// A confined file operation failed (missing file, refusing to overwrite, I/O error).
    pub const FILE_ERROR: i64 = -32002;
    /// The request named a `protocol_version` this server does not speak.
    pub const UNSUPPORTED_PROTOCOL_VERSION: i64 = -32003;
    /// The session worker has shut down.
    pub const SESSION_CLOSED: i64 = -32004;
    /// The method needs active estimation results and there are none.
    pub const NO_ESTIMATES: i64 = -32005;
}
