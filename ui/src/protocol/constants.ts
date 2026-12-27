/**
 * Constants of rustata-protocol 1.0, mirrored from `crates/rustata-protocol/src/{lib,auth,worker}.rs`
 * and pinned by `tests/protocol_fixtures/` (see `fixtures.test.ts`).
 */

/** Wire protocol version every request carries and every response and event reports. */
export const PROTOCOL_VERSION = "1.0";
/** JSON-RPC envelope version. */
export const JSONRPC_VERSION = "2.0";

/** Largest `dataset.page` window (`limit`); larger requests fail with invalid params. */
export const MAX_PAGE_LIMIT = 500;
/** Default `dataset.page` window when `limit` is omitted. */
export const DEFAULT_PAGE_LIMIT = 100;
/** Largest `events.poll` batch. */
export const MAX_POLL_EVENTS = 1024;
/** Longest `events.poll` wait. */
export const MAX_POLL_TIMEOUT_MS = 30_000;

/** HTTP and WebSocket endpoints of `rustata-cli serve`. */
export const ENDPOINTS = {
  /** Token exchange: `POST` a bearer token, receive the session cookie. */
  authSession: "/api/auth/session",
  /** JSON-RPC over HTTP. */
  rpc: "/api/rpc",
  /** JSON-RPC and event push over WebSocket. */
  ws: "/ws",
} as const;

/** Cookie set by the token exchange (`HttpOnly; SameSite=Strict; Path=/`, so never readable here). */
export const SESSION_COOKIE_NAME = "rustata_session";

/** Transport size limits the server enforces (HTTP 413, WebSocket close 1009). */
export const LIMITS = {
  maxRpcBodyBytes: 1_048_576,
  maxWsMessageBytes: 1_048_576,
  wsCloseMessageTooBig: 1009,
  minTokenBytes: 32,
} as const;

/** JSON-RPC 2.0 standard and Rustata application error codes. */
export const ErrorCodes = {
  PARSE_ERROR: -32700,
  INVALID_REQUEST: -32600,
  METHOD_NOT_FOUND: -32601,
  INVALID_PARAMS: -32602,
  INTERNAL_ERROR: -32603,
  /** A path resolved outside the session's confined workspace root. */
  WORKSPACE_DENIED: -32001,
  /** A confined file operation failed (missing file, refusing to overwrite, I/O error). */
  FILE_ERROR: -32002,
  UNSUPPORTED_PROTOCOL_VERSION: -32003,
  SESSION_CLOSED: -32004,
  /** The method needs active estimation results and there are none. */
  NO_ESTIMATES: -32005,
} as const;

/** Every protocol 1.0 method, sorted as `session.info` reports them. */
export const METHODS = [
  "dataset.first_panel_gap",
  "dataset.merge_counts",
  "dataset.meta",
  "dataset.page",
  "dataset.summary",
  "estimation.card",
  "estimation.export",
  "events.poll",
  "files.import_data",
  "files.list",
  "files.open_dta",
  "files.read_do",
  "files.save_dta",
  "files.write_do",
  "plots.get",
  "plots.list",
  "session.cancel",
  "session.eval",
  "session.info",
  "session.inspect",
  "session.run_file",
] as const;

export type MethodName = (typeof METHODS)[number];

/** Method name of the server-pushed event notification envelope. */
export const EVENT_METHOD = "event";

/** Extensions `files.read_do` / `files.write_do` accept (a missing extension means `.do`). */
export const DO_EXTENSIONS = ["do", "ado", "doh"] as const;
