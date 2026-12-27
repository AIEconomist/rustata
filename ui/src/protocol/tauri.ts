/**
 * Desktop transport for the Tauri v2 shell (`crates/rustata-app`).
 *
 * The shell hosts a `rustata-protocol` session in-process. This transport moves the same
 * JSON-RPC 2.0 envelopes over Tauri IPC instead of a socket:
 *
 * - requests: `invoke(RPC_COMMAND, { request })`, where `request` is the protocol 1.0 request
 *   object and the command returns the response object `ProtocolSession::handle_value`
 *   produced (a JSON string is accepted too);
 * - events: `listen(EVENT_NAME)`, whose payload is the notification envelope
 *   `Event::to_notification()` builds (`{"jsonrpc":"2.0","method":"event","params":{...}}`);
 * - file opens: `listen(OPEN_FILE_EVENT)` with `{ path, kind? }` for files the OS hands to an
 *   already-running app, plus `invoke(PENDING_OPEN_FILES_COMMAND)` once at startup to drain
 *   files passed on the launch command line before the webview was listening;
 * - native menu: `listen(MENU_ACTION_EVENT)` with `{ action, checked? }` for the menu items the
 *   shell routes to the workbench, and `invoke(MENU_STATE_COMMAND, { state })` so the shell can
 *   enable, disable and check its items;
 * - updates of the app: `listen(UPDATE_EVENT)` with what the shell knows about a newer version
 *   (`invoke(UPDATE_STATE_COMMAND)` reads it once at startup), `invoke(UPDATE_START_COMMAND)` to
 *   download it and `invoke(UPDATE_RESTART_COMMAND)` to install it and restart.
 *
 * `invoke` calls are independent, so `session.cancel` is out of band by construction.
 */

import { DO_EXTENSIONS, PROTOCOL_VERSION } from "./constants";
import {
  EventHub,
  SessionHub,
  StatusHub,
  TransportError,
  buildRequest,
  createIdPrefix,
  parseEvent,
  parseResponse,
  unwrapResponse,
  type AppUpdate,
  type ConnectionStatus,
  type MenuActionEvent,
  type MenuState,
  type OpenFileRequest,
  type ProtocolTransport,
  type RequestOptions,
  type Unsubscribe,
} from "./transport";
import type { CancelResult, RpcId, SessionEvent, SessionInfo } from "./types";

/** Tauri command that executes one JSON-RPC request. */
export const TAURI_RPC_COMMAND = "rustata_rpc";
/** Tauri event carrying one session event notification. */
export const TAURI_EVENT_NAME = "rustata://event";
/** Tauri event asking the workbench to open a `.dta` or `.do` file. */
export const TAURI_OPEN_FILE_EVENT = "rustata://open-file";
/** Tauri command returning the files queued before the webview attached its listeners. */
export const TAURI_PENDING_OPEN_FILES_COMMAND = "rustata_pending_open_files";
/** Tauri event routing a click on a native menu item to the workbench. */
export const TAURI_MENU_ACTION_EVENT = "rustata://menu-action";
/** Tauri command reporting the workbench's menu-relevant state to the shell. */
export const TAURI_MENU_STATE_COMMAND = "rustata_menu_state";
/** Tauri command ending the app. */
export const TAURI_QUIT_COMMAND = "rustata_quit";
/** Tauri event carrying what the shell knows about a newer version, after every change. */
export const TAURI_UPDATE_EVENT = "rustata://update";
/** Tauri command returning the same, for a window that has just started. */
export const TAURI_UPDATE_STATE_COMMAND = "rustata_update_state";
/** Tauri command downloading the newer version (or opening the downloads page). */
export const TAURI_UPDATE_START_COMMAND = "rustata_update_start";
/** Tauri command installing the downloaded version and restarting the app. */
export const TAURI_UPDATE_RESTART_COMMAND = "rustata_update_restart";
/** Tauri command turning the checks for a newer version on or off. */
export const TAURI_UPDATE_AUTOMATIC_COMMAND = "rustata_update_automatic";

/** The slice of `@tauri-apps/api` this transport uses (injectable for tests). */
export interface TauriApi {
  invoke<T>(command: string, args?: Record<string, unknown>): Promise<T>;
  listen<T>(event: string, handler: (event: { payload: T }) => void): Promise<() => void>;
}

export interface TauriIpcTransportOptions {
  /** The Tauri API, or a loader for it. Defaults to `@tauri-apps/api` (`core` + `event`). */
  api?: TauriApi | (() => Promise<TauriApi>);
  rpcCommand?: string;
  eventName?: string;
  openFileEvent?: string;
  pendingOpenFilesCommand?: string;
  menuActionEvent?: string;
  menuStateCommand?: string;
}

/** True inside a Tauri v2 webview. */
export function isTauriRuntime(scope: object = globalThis): boolean {
  return "__TAURI_INTERNALS__" in scope || "isTauri" in scope;
}

async function loadTauriApi(): Promise<TauriApi> {
  const [core, event] = await Promise.all([
    import("@tauri-apps/api/core"),
    import("@tauri-apps/api/event"),
  ]);
  return {
    invoke: (command, args) => core.invoke(command, args),
    listen: (name, handler) => event.listen(name, handler),
  };
}

/** Decode an open-file payload: a path string, or `{ path, kind? }`. */
export function parseOpenFile(payload: unknown): OpenFileRequest | null {
  let path: unknown;
  let kind: unknown;
  if (typeof payload === "string") {
    path = payload;
  } else if (payload && typeof payload === "object") {
    path = (payload as { path?: unknown }).path;
    kind = (payload as { kind?: unknown }).kind;
  }
  if (typeof path !== "string" || path.length === 0) return null;
  if (kind === "dta" || kind === "do") return { path, kind };
  const extension = /\.([A-Za-z0-9]+)$/.exec(path)?.[1]?.toLowerCase() ?? "";
  if (extension === "dta") return { path, kind: "dta" };
  if ((DO_EXTENSIONS as readonly string[]).includes(extension)) return { path, kind: "do" };
  return null;
}

/** Decode a menu-action payload: `{ action, checked? }`, as an object or as JSON text. */
export function parseMenuAction(payload: unknown): MenuActionEvent | null {
  let decoded = payload;
  if (typeof payload === "string") {
    try {
      decoded = JSON.parse(payload);
    } catch {
      return null;
    }
  }
  if (!decoded || typeof decoded !== "object") return null;
  const { action, checked } = decoded as { action?: unknown; checked?: unknown };
  if (typeof action !== "string" || action.length === 0) return null;
  return typeof checked === "boolean" ? { action, checked } : { action };
}

const UPDATE_PHASES: readonly unknown[] = [
  "none",
  "available",
  "downloading",
  "ready",
  "installing",
] satisfies AppUpdate["phase"][];

/** Decode an update payload, as an object or as JSON text. */
export function parseUpdate(payload: unknown): AppUpdate | null {
  let decoded = payload;
  if (typeof payload === "string") {
    try {
      decoded = JSON.parse(payload);
    } catch {
      return null;
    }
  }
  if (!decoded || typeof decoded !== "object") return null;
  const { phase, version, current, percent, installs, error, automatic, off } = decoded as Record<
    string,
    unknown
  >;
  if (!UPDATE_PHASES.includes(phase) || typeof current !== "string") return null;
  return {
    phase: phase as AppUpdate["phase"],
    version: typeof version === "string" ? version : null,
    current,
    percent: typeof percent === "number" ? percent : null,
    installs: installs === true,
    error: typeof error === "string" ? error : null,
    automatic: automatic === true,
    off: typeof off === "string" ? off : null,
  };
}

export class TauriIpcTransport implements ProtocolTransport {
  readonly kind = "tauri" as const;

  private readonly apiSource: TauriApi | (() => Promise<TauriApi>);
  private readonly rpcCommand: string;
  private readonly eventName: string;
  private readonly openFileEvent: string;
  private readonly pendingOpenFilesCommand: string;
  private readonly menuActionEvent: string;
  private readonly menuStateCommand: string;
  private readonly idPrefix = createIdPrefix();

  private readonly events = new EventHub();
  private readonly statusHub = new StatusHub();
  private readonly sessions = new SessionHub();
  private readonly openFileListeners = new Set<(file: OpenFileRequest) => void>();
  private queuedOpenFiles: OpenFileRequest[] = [];
  /** False until the files passed at launch were delivered; live requests wait behind them. */
  private launchFilesDelivered = false;
  private earlyOpenFiles: unknown[] = [];
  private readonly menuActionListeners = new Set<(event: MenuActionEvent) => void>();
  private readonly updateListeners = new Set<(update: AppUpdate) => void>();
  private update: AppUpdate | null = null;
  /** False once the shell turned out to have no (or no permitted) menu-state command. */
  private menuStateSupported = true;
  /** The newest state not yet sent. Reports go out one at a time, so the shell sees them in order. */
  private pendingMenuState: MenuState | null = null;
  private menuStateFlush: Promise<void> | null = null;

  private api: TauriApi | null = null;
  private unlisten: Array<() => void> = [];
  private counter = 0;
  private closed = false;
  private connecting: Promise<void> | null = null;

  constructor(options: TauriIpcTransportOptions = {}) {
    this.apiSource = options.api ?? loadTauriApi;
    this.rpcCommand = options.rpcCommand ?? TAURI_RPC_COMMAND;
    this.eventName = options.eventName ?? TAURI_EVENT_NAME;
    this.openFileEvent = options.openFileEvent ?? TAURI_OPEN_FILE_EVENT;
    this.pendingOpenFilesCommand =
      options.pendingOpenFilesCommand ?? TAURI_PENDING_OPEN_FILES_COMMAND;
    this.menuActionEvent = options.menuActionEvent ?? TAURI_MENU_ACTION_EVENT;
    this.menuStateCommand = options.menuStateCommand ?? TAURI_MENU_STATE_COMMAND;
  }

  get status(): ConnectionStatus {
    return this.statusHub.value;
  }

  /** The `session_id` the last connect probe reported; null before the first connect. */
  get sessionId(): string | null {
    return this.sessions.value;
  }

  nextId(): RpcId {
    this.counter += 1;
    return `${this.idPrefix}-${this.counter}`;
  }

  onEvent(listener: (event: SessionEvent) => void): Unsubscribe {
    return this.events.subscribe(listener);
  }

  onStatus(listener: (status: ConnectionStatus) => void): Unsubscribe {
    return this.statusHub.subscribe(listener);
  }

  /** Called with the session id when a connect finds a session other than the last one. */
  onSessionChange(listener: (sessionId: string) => void): Unsubscribe {
    return this.sessions.subscribe(listener);
  }

  /** Files the desktop shell asks to open. Requests that arrived early are replayed. */
  onOpenFile(listener: (file: OpenFileRequest) => void): Unsubscribe {
    this.openFileListeners.add(listener);
    if (this.queuedOpenFiles.length > 0) {
      const queued = this.queuedOpenFiles;
      this.queuedOpenFiles = [];
      for (const file of queued) listener(file);
    }
    return () => {
      this.openFileListeners.delete(listener);
    };
  }

  /**
   * Clicks on the native menu items the shell routes to the workbench. A click nobody is
   * listening for is dropped: a stale "Run" must not fire once the workbench is ready.
   */
  onMenuAction(listener: (event: MenuActionEvent) => void): Unsubscribe {
    this.menuActionListeners.add(listener);
    return () => {
      this.menuActionListeners.delete(listener);
    };
  }

  /**
   * `invoke(MENU_STATE_COMMAND, { state })`. Never rejects: the native menu is a convenience,
   * and a shell that predates the command keeps every item enabled.
   */
  reportMenuState(state: MenuState): Promise<void> {
    const payload: MenuState = {
      connected: state.connected,
      running: state.running,
      canSave: state.canSave,
      unsaved: state.unsaved,
      dataChanged: state.dataChanged,
      docEmpty: state.docEmpty,
      hasEstimates: state.hasEstimates,
      hasEsample: state.hasEsample,
      valueLabels: state.valueLabels,
      esampleHighlight: state.esampleHighlight,
      theme: state.theme,
    };
    this.pendingMenuState = payload;
    if (!this.menuStateFlush) this.menuStateFlush = this.flushMenuState();
    return this.menuStateFlush;
  }

  /** Send the pending state, and whatever replaced it while that was in flight. */
  private async flushMenuState(): Promise<void> {
    try {
      while (this.pendingMenuState) {
        const state = this.pendingMenuState;
        this.pendingMenuState = null;
        await this.sendMenuState(state);
      }
    } finally {
      this.menuStateFlush = null;
    }
  }

  private async sendMenuState(state: MenuState): Promise<void> {
    if (this.closed || !this.menuStateSupported) return;
    try {
      const api = this.api ?? (await this.resolveApi());
      await api.invoke<unknown>(this.menuStateCommand, { state });
    } catch (error) {
      // An older shell has no such command, or does not grant it: stop asking. Any other
      // failure is passing, and the next change reports again.
      if (/not found|not allowed/i.test(describe(error))) this.menuStateSupported = false;
    }
  }

  /** Called with what is known now, if anything, and on every change. */
  onUpdate(listener: (update: AppUpdate) => void): Unsubscribe {
    this.updateListeners.add(listener);
    if (this.update) listener(this.update);
    return () => {
      this.updateListeners.delete(listener);
    };
  }

  /** `invoke(UPDATE_START_COMMAND)`. Its progress arrives through {@link onUpdate}. */
  async startUpdate(): Promise<AppUpdate | null> {
    return parseUpdate(await this.invokeShell(TAURI_UPDATE_START_COMMAND));
  }

  /** `invoke(UPDATE_RESTART_COMMAND)`. Rejects with the shell's reason when it cannot. */
  async restartToUpdate(): Promise<void> {
    await this.invokeShell(TAURI_UPDATE_RESTART_COMMAND);
  }

  /** `invoke(UPDATE_AUTOMATIC_COMMAND, { automatic })`. */
  async setAutomaticUpdates(automatic: boolean): Promise<AppUpdate | null> {
    return parseUpdate(await this.invokeShell(TAURI_UPDATE_AUTOMATIC_COMMAND, { automatic }));
  }

  /** `invoke(QUIT_COMMAND)`. */
  async quit(): Promise<void> {
    await this.invokeShell(TAURI_QUIT_COMMAND);
  }

  private async invokeShell(command: string, args?: Record<string, unknown>): Promise<unknown> {
    const api = this.api ?? (await this.resolveApi());
    try {
      return await api.invoke<unknown>(command, args);
    } catch (error) {
      throw new Error(describe(error));
    }
  }

  private onUpdatePayload(payload: unknown): void {
    const update = parseUpdate(payload);
    if (!update) return;
    this.update = update;
    for (const listener of [...this.updateListeners]) listener(update);
  }

  /** What the shell found before the window could listen. An event that came first is newer. */
  private async readUpdate(api: TauriApi): Promise<void> {
    const before = this.update;
    try {
      const payload = await api.invoke<unknown>(TAURI_UPDATE_STATE_COMMAND);
      if (this.update === before) this.onUpdatePayload(payload);
    } catch {
      // a shell that predates updates
    }
  }

  connect(): Promise<void> {
    if (this.connecting) return this.connecting;
    if (this.statusHub.value.state === "connected") return Promise.resolve();
    this.closed = false;
    this.statusHub.set({ state: "connecting" });
    this.connecting = this.establish().finally(() => {
      this.connecting = null;
    });
    return this.connecting;
  }

  close(): void {
    this.closed = true;
    for (const stop of this.unlisten) {
      try {
        stop();
      } catch {
        // listener already removed
      }
    }
    this.unlisten = [];
    this.statusHub.set({ state: "closed" });
  }

  async request<T = unknown>(
    method: string,
    params?: Record<string, unknown>,
    options: RequestOptions = {},
  ): Promise<T> {
    if (this.closed) throw new TransportError("closed", "The connection is closed.");
    const api = this.api ?? (await this.resolveApi());
    const request = buildRequest(options.id ?? this.nextId(), method, params);
    let raw: unknown;
    try {
      raw = await api.invoke<unknown>(this.rpcCommand, { request });
    } catch (error) {
      throw new TransportError(
        "network",
        `The desktop shell did not answer ${method}: ${describe(error)}`,
      );
    }
    let decoded = raw;
    if (typeof raw === "string") {
      try {
        decoded = JSON.parse(raw);
      } catch {
        throw new TransportError("protocol", "The desktop shell returned malformed JSON.");
      }
    }
    return unwrapResponse<T>(parseResponse(decoded));
  }

  cancel(): Promise<CancelResult> {
    this.counter += 1;
    return this.request<CancelResult>("session.cancel", undefined, {
      id: `${this.idPrefix}-cancel-${this.counter}`,
    });
  }

  private async resolveApi(): Promise<TauriApi> {
    if (!this.api) {
      this.api = typeof this.apiSource === "function" ? await this.apiSource() : this.apiSource;
    }
    return this.api;
  }

  private async establish(): Promise<void> {
    try {
      const api = await this.resolveApi();
      if (this.unlisten.length === 0) {
        this.unlisten.push(
          await api.listen<unknown>(this.eventName, (event) => {
            this.onEventPayload(event.payload);
          }),
          await api.listen<unknown>(this.openFileEvent, (event) => {
            // Opened while the launch queue is still being read: it comes after those files.
            if (this.launchFilesDelivered) this.onOpenFilePayload(event.payload);
            else this.earlyOpenFiles.push(event.payload);
          }),
          await api.listen<unknown>(this.menuActionEvent, (event) => {
            this.onMenuActionPayload(event.payload);
          }),
          await api.listen<unknown>(TAURI_UPDATE_EVENT, (event) => {
            this.onUpdatePayload(event.payload);
          }),
        );
      }
      const info = await this.request<SessionInfo>("session.info");
      if (info.protocol_version !== PROTOCOL_VERSION) {
        throw new TransportError(
          "protocol",
          `The desktop shell speaks protocol ${String(info.protocol_version)}; this workbench needs ${PROTOCOL_VERSION}.`,
        );
      }
      const change = this.sessions.enter(info.session_id);
      if (change !== "same") {
        // Another session numbers its events from 1 again.
        if (change === "replaced") this.events.reset();
        this.sessions.announce();
      }
      this.statusHub.set({ state: "connected", channel: "ipc" });
      void this.readUpdate(api);
      await this.drainPendingOpenFiles(api);
    } catch (error) {
      this.statusHub.set({ state: "error", detail: describe(error) });
      throw error;
    }
  }

  /**
   * Files passed at launch were queued by the shell until the webview could listen. They are
   * delivered first, in the shell's order, then the requests that arrived in the meantime.
   */
  private async drainPendingOpenFiles(api: TauriApi): Promise<void> {
    let pending: unknown = null;
    try {
      pending = await api.invoke<unknown>(this.pendingOpenFilesCommand);
    } catch {
      // the shell has no launch queue
    }
    const early = this.earlyOpenFiles;
    this.earlyOpenFiles = [];
    this.launchFilesDelivered = true;
    if (Array.isArray(pending)) {
      for (const payload of pending) this.onOpenFilePayload(payload);
    }
    for (const payload of early) this.onOpenFilePayload(payload);
  }

  private onEventPayload(payload: unknown): void {
    let decoded = payload;
    if (typeof payload === "string") {
      try {
        decoded = JSON.parse(payload);
      } catch {
        return;
      }
    }
    const event = parseEvent(decoded);
    if (event) this.events.dispatch(event);
  }

  private onOpenFilePayload(payload: unknown): void {
    const file = parseOpenFile(payload);
    if (!file) return;
    if (this.openFileListeners.size === 0) {
      this.queuedOpenFiles.push(file);
      return;
    }
    for (const listener of [...this.openFileListeners]) listener(file);
  }

  private onMenuActionPayload(payload: unknown): void {
    const event = parseMenuAction(payload);
    if (!event) return;
    for (const listener of [...this.menuActionListeners]) listener(event);
  }
}

function describe(error: unknown): string {
  if (error instanceof Error) return error.message;
  if (typeof error === "string") return error;
  return "unknown error";
}
