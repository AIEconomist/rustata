export * from "./constants";
export * from "./types";
export * from "./transport";
export * from "./auth";
export * from "./client";
export { WebSocketTransport, type WebSocketTransportOptions } from "./websocket";
export {
  TauriIpcTransport,
  isTauriRuntime,
  parseMenuAction,
  parseOpenFile,
  TAURI_EVENT_NAME,
  TAURI_MENU_ACTION_EVENT,
  TAURI_MENU_STATE_COMMAND,
  TAURI_OPEN_FILE_EVENT,
  TAURI_PENDING_OPEN_FILES_COMMAND,
  TAURI_RPC_COMMAND,
  type TauriApi,
  type TauriIpcTransportOptions,
} from "./tauri";

export {
  WasmWorkerTransport,
  isWasmRuntime,
  type WasmWorkerTransportOptions,
  type WorkerLike,
} from "./wasmWorker";

import { TauriIpcTransport, isTauriRuntime } from "./tauri";
import type { ProtocolTransport } from "./transport";
import { WasmWorkerTransport, isWasmRuntime } from "./wasmWorker";
import { WebSocketTransport } from "./websocket";

/** The transport for the runtime the workbench is loaded in: Tauri IPC, Browser WASM Worker, or WebSocket. */
export function createTransport(): ProtocolTransport {
  if (isTauriRuntime()) return new TauriIpcTransport();
  if (isWasmRuntime()) return new WasmWorkerTransport();
  return new WebSocketTransport();
}
