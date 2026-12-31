/**
 * Browser WebAssembly transport (`kind: "wasm"`, `channel: "worker"`).
 *
 * Hosts `crates/rustata-wasm` inside a dedicated module Web Worker so the main UI thread never
 * blocks during estimation or Mata loops, and requires zero COOP/COEP SharedArrayBuffer headers.
 *
 * Cancellation (`cancel()`):
 * - When idle: returns `{ requested: false, request_id: null }`.
 * - While a command is executing synchronously inside WASM: terminates the busy worker
 *   immediately, settles the in-flight execution request as cancelled (`rc: 1`,
 *   `cancelled: true`) alongside a matching `cancelled` session event, spawns a fresh worker,
 *   restores the cached virtual workspace files, and notifies `onSessionChange`.
 *
 * To make that possible the page keeps a copy of the session, renewed after every command that
 * can change it. The datasets in it are named byte arrays: the engine sends one only when the page
 * does not have it, so a command that leaves the data alone costs the same for any amount of data.
 * It keeps the compiled engine too: the next worker starts from it and downloads only its scripts.
 */

import { PROTOCOL_VERSION } from "./constants";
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
  type ConnectionStatus,
  type ProtocolTransport,
  type RequestOptions,
  type Unsubscribe,
  type WorkspaceFileSummary,
  type WorkspaceUploadFile,
} from "./transport";
import type { CancelResult, ExecResult, RpcId, SessionEvent, SessionInfo } from "./types";
import type {
  RestoredCheckpointSummary,
  SessionPart,
  SessionSnapshot,
  WorkerInboundMessage,
  WorkerOutboundMessage,
} from "./wasm.worker";

export interface WorkerLike {
  postMessage(message: WorkerInboundMessage, transfer?: Transferable[]): void;
  terminate(): void;
  onmessage: ((event: MessageEvent<WorkerOutboundMessage>) => void) | null;
  onerror: ((event: ErrorEvent) => void) | null;
}

export interface WasmWorkerTransportOptions {
  /** Base URL where `rustata_wasm.js` and `rustata_wasm_bg.wasm` are served. Defaults to `./wasm/`. */
  wasmBaseUrl?: string;
  /** Seed the 3 built-in synthetic econ tutorials on first boot (default `true`). */
  seedTutorials?: boolean;
  /** Custom worker constructor for tests. */
  workerFactory?: () => WorkerLike;
  /** Pauses between the attempts to load the engine; after the last one the user has to ask. */
  retryDelaysMs?: readonly number[];
  fetch?: typeof fetch;
}

/** True when the page explicitly requests the in-browser WASM playground. */
export function isWasmRuntime(scope: Record<string, unknown> = globalThis as Record<string, unknown>): boolean {
  if (scope.__RUSTATA_WASM_MODE__ === true) return true;
  if (import.meta.env?.VITE_RUSTATA_TRANSPORT === "wasm") return true;
  const loc = scope.location as { search?: string } | undefined;
  if (loc && typeof loc.search === "string") {
    const params = new URLSearchParams(loc.search);
    if (params.get("mode") === "wasm") return true;
  }
  return false;
}

function defaultWasmBaseUrl(): string {
  if (typeof window !== "undefined" && window.location) {
    return new URL("wasm/", window.location.href).href;
  }
  return "./wasm/";
}

function defaultWorkerFactory(): WorkerLike {
  return new Worker(new URL("./wasm.worker.ts", import.meta.url), { type: "module" });
}

const SESSION_LOST =
  "The browser engine restarted and could not bring back your data and results. " +
  "Your files are still in the workspace: open your data again and rerun your do-file.";

function undoneNotice(runs: number): string {
  return runs === 1
    ? "The browser engine restarted and your last command is undone. Run it again."
    : `The browser engine restarted and your last ${runs} commands are undone. Run them again.`;
}

const NOT_KEPT =
  "The browser could not back up your session after the last command. " +
  "If you cancel a command now, everything since the last backup is undone. " +
  "Save your data to keep it.";

/** The new engine works, but it could not load the session the page kept. */
class SessionRestoreError extends TransportError {}

/** There is no new engine. */
class EngineStartError extends Error {
  /** `again`: another attempt can go better. */
  constructor(
    message: string,
    readonly again: boolean,
  ) {
    super(message);
  }
}

interface PendingCall {
  kind: "rpc" | "upload" | "download" | "delete" | "list_files" | "snapshot" | "import_data";
  method?: string;
  rpcId?: RpcId;
  startedAt: number;
  resolve: (value: unknown) => void;
  reject: (err: unknown) => void;
}

export class WasmWorkerTransport implements ProtocolTransport {
  readonly kind = "wasm" as const;

  private readonly wasmBaseUrl: string;
  private readonly seedTutorials: boolean;
  private readonly workerFactory: () => WorkerLike;
  private readonly retryDelaysMs: readonly number[];
  private readonly fetch: typeof fetch;
  private readonly statusHub = new StatusHub();
  private readonly eventHub = new EventHub();
  private readonly sessionHub = new SessionHub();
  private readonly idPrefix = createIdPrefix();
  private idCounter = 0;
  private callCounter = 0;
  private generation = 0;
  private syntheticEventSeq = 100_000;
  /** The worker whose engine runs; null while one starts. */
  private worker: WorkerLike | null = null;
  private engine: WebAssembly.Module | null = null;
  private pending = new Map<number, PendingCall>();
  private activeRpc: { callId: number; rpcId: RpcId; method: string; startedAt: number } | null = null;
  private cachedFiles = new Map<string, Uint8Array>();
  private savedSession: { state: string; parts: Map<string, Uint8Array> } | null = null;
  /** Commands that finished after `savedSession` was taken: a new engine does not have them. */
  private unsavedRuns = 0;
  /** The user knows that `savedSession` is behind. */
  private toldNotKept = false;
  private readonly noticeListeners = new Set<(message: string) => void>();
  private currentSessionId: string | null = null;
  private closed = false;
  /** The start in progress, whatever asked for it: there is never a second one beside it. */
  private connecting: Promise<unknown> | null = null;
  /** Ends the start in progress. */
  private abortStart: ((reason: Error) => void) | null = null;

  constructor(options: WasmWorkerTransportOptions = {}) {
    this.wasmBaseUrl = options.wasmBaseUrl ?? defaultWasmBaseUrl();
    this.seedTutorials = options.seedTutorials ?? true;
    this.workerFactory = options.workerFactory ?? defaultWorkerFactory;
    this.retryDelaysMs = options.retryDelaysMs ?? [1_000, 3_000, 9_000];
    this.fetch = options.fetch ?? ((...args) => globalThis.fetch(...args));
  }

  get status(): ConnectionStatus {
    return this.statusHub.value;
  }

  get sessionId(): string | null {
    return this.currentSessionId;
  }

  nextId(): RpcId {
    this.idCounter += 1;
    return `${this.idPrefix}-${this.idCounter}`;
  }

  onEvent(listener: (event: SessionEvent) => void): Unsubscribe {
    return this.eventHub.subscribe(listener);
  }

  onStatus(listener: (status: ConnectionStatus) => void): Unsubscribe {
    return this.statusHub.subscribe(listener);
  }

  onSessionChange(listener: (sessionId: string) => void): Unsubscribe {
    return this.sessionHub.subscribe(listener);
  }

  onNotice(listener: (message: string) => void): Unsubscribe {
    this.noticeListeners.add(listener);
    return () => {
      this.noticeListeners.delete(listener);
    };
  }

  async connect(): Promise<void> {
    if (this.closed) {
      throw new TransportError("closed", "WASM transport is closed");
    }
    if (this.worker && this.status.state === "connected") return;
    if (this.connecting) {
      await this.connecting;
      return;
    }

    this.statusHub.set({ state: "connecting" });
    try {
      // After a restart that failed the page still has everything: go on from there.
      const { restoredSummary, notice } = await this.starting(
        this.holdsSession() ? this.recover() : this.boot(),
      );
      await this.announceSession(restoredSummary !== null, notice);
    } catch (err) {
      const message = err instanceof Error ? err.message : String(err);
      if (!this.closed) this.statusHub.set({ state: "error", detail: message });
      throw err instanceof TransportError ? err : new TransportError("network", message);
    }
  }

  close(): void {
    this.closed = true;
    this.abortStart?.(new TransportError("closed", "WASM transport closed"));
    this.failAllPending(new TransportError("closed", "WASM transport closed"));
    if (this.worker) {
      this.worker.terminate();
      this.worker = null;
    }
    this.activeRpc = null;
    this.statusHub.set({ state: "closed" });
  }

  async request<T = unknown>(
    method: string,
    params?: Record<string, unknown>,
    options?: RequestOptions,
  ): Promise<T> {
    if (this.closed) throw new TransportError("closed", "WASM transport is closed");
    if (!this.worker) await this.connect();
    const id = options?.id ?? this.nextId();
    const envelope = buildRequest(id, method, params);
    const callId = ++this.callCounter;
    const startedAt = Date.now();
    const isExec = method === "session.eval" || method === "session.run_file";
    if (isExec) {
      this.activeRpc = { callId, rpcId: id, method, startedAt };
    }

    const result = await new Promise<T>((resolve, reject) => {
      this.pending.set(callId, {
        kind: "rpc",
        method,
        rpcId: id,
        startedAt,
        resolve: resolve as (v: unknown) => void,
        reject,
      });
      this.worker!.postMessage({
        type: "rpc",
        callId,
        requestJson: JSON.stringify(envelope),
      });
    }).finally(() => {
      if (this.activeRpc?.callId === callId) {
        this.activeRpc = null;
      }
    });

    const resultObj =
      result && typeof result === "object" ? (result as unknown as Record<string, unknown>) : null;

    // Implement non-blocking JS wait for timed `events.poll` since WASM cannot park/block threads.
    if (
      method === "events.poll" &&
      params &&
      typeof params.timeout_ms === "number" &&
      params.timeout_ms > 0 &&
      resultObj &&
      Array.isArray(resultObj.events) &&
      resultObj.events.length === 0
    ) {
      await this.waitForEventOrTimeout(Math.min(params.timeout_ms, 30_000));
      if (!this.closed && this.worker) {
        return this.request<T>("events.poll", { ...params, timeout_ms: 0 });
      }
    }

    // Keep cachedFiles + savedSession synchronously committed BEFORE returning to caller so
    // an immediate subsequent Cancel-restart never drops acknowledged files or session state.
    if (method === "files.write_do" && params && typeof params.content === "string") {
      const canonicalPath =
        resultObj && typeof resultObj.path === "string"
          ? resultObj.path
          : typeof params.path === "string"
            ? params.path
            : null;
      if (canonicalPath) {
        this.cachedFiles.set(canonicalPath, new TextEncoder().encode(params.content));
      }
    } else if (method === "files.save_dta") {
      if (!this.closed && this.worker) {
        await this.syncWorkspaceCache();
      }
    } else if (
      (isExec || method === "files.open_dta" || method === "files.import_data") &&
      !this.closed &&
      this.worker
    ) {
      this.unsavedRuns += 1;
      await this.syncWorkspaceCache();
    }
    return result;
  }

  async cancel(): Promise<CancelResult> {
    const running = this.activeRpc;
    if (!running || !this.worker) {
      return { requested: false, request_id: null };
    }

    // Terminate the busy worker immediately so the UI unlocks without needing SharedArrayBuffer.
    const pendingCall = this.pending.get(running.callId);
    this.pending.delete(running.callId);
    this.activeRpc = null;

    this.worker.terminate();
    this.worker = null;

    // Reject any other queued calls with closed, then respawn and restore last committed checkpoint.
    this.failAllPending(new TransportError("closed", "worker restarted after cancel"));

    this.statusHub.set({ state: "reconnecting", detail: "Restarting browser engine after cancel" });
    let restoredSummary: RestoredCheckpointSummary | null = null;
    let notice: string | null = null;
    try {
      ({ restoredSummary, notice } = await this.starting(
        this.recover(JSON.stringify(running.rpcId)),
      ));
    } catch (err) {
      // ALWAYS settle the interrupted execution call even if worker respawn fails (e.g. expired
      // auth cookie or offline network), so caller promises never dangle indefinitely.
      const detail = err instanceof Error ? err.message : String(err);
      if (!this.closed) this.statusHub.set({ state: "error", detail });
      if (pendingCall) {
        pendingCall.reject(
          err instanceof TransportError
            ? err
            : new TransportError("network", `Failed to restart WASM worker after cancel: ${detail}`),
        );
      }
      throw err;
    }

    if (!restoredSummary?.cancelled_seq) {
      const seq = ++this.syntheticEventSeq;
      this.eventHub.dispatch({
        seq,
        request_id: running.rpcId,
        kind: "cancelled",
        data: { rc: 1, message: "--Break--" },
      });
    }

    if (pendingCall) {
      const cancelledResult: ExecResult = {
        rc: 1,
        ok: false,
        cancelled: true,
        output: "",
        output_truncated: false,
        error: { rc: 1, message: "--Break--" },
        dataset_revision: restoredSummary?.dataset_revision ?? 0,
        structural_revision: restoredSummary?.structural_revision ?? 0,
        n_obs: restoredSummary?.n_obs ?? 0,
        n_vars: restoredSummary?.n_vars ?? 0,
        estimation_changed: false,
        estimation_card: null,
        plots_added: [],
        windows: [],
        duration_ms: Math.max(0, Date.now() - running.startedAt),
      };
      pendingCall.resolve(cancelledResult);
    }

    await this.announceSession(restoredSummary !== null, notice);
    return { requested: true, request_id: running.rpcId };
  }

  async uploadFiles(files: ReadonlyArray<WorkspaceUploadFile>): Promise<string[]> {
    if (this.closed) throw new TransportError("closed", "WASM transport is closed");
    if (!this.worker) await this.connect();
    const uploaded: string[] = [];
    for (const file of files) {
      const copyForCache = new Uint8Array(file.bytes);
      const copyForWorker = new Uint8Array(file.bytes);
      const callId = ++this.callCounter;
      const relPath = await new Promise<string>((resolve, reject) => {
        this.pending.set(callId, {
          kind: "upload",
          startedAt: Date.now(),
          resolve: resolve as (v: unknown) => void,
          reject,
        });
        this.worker!.postMessage(
          { type: "upload", callId, path: file.path, bytes: copyForWorker },
          [copyForWorker.buffer],
        );
      });
      this.cachedFiles.set(relPath, copyForCache);
      uploaded.push(relPath);
    }
    return uploaded;
  }

  async downloadFile(path: string): Promise<Uint8Array> {
    if (this.closed) throw new TransportError("closed", "WASM transport is closed");
    if (!this.worker) await this.connect();
    const callId = ++this.callCounter;
    return new Promise<Uint8Array>((resolve, reject) => {
      this.pending.set(callId, {
        kind: "download",
        startedAt: Date.now(),
        resolve: resolve as (v: unknown) => void,
        reject,
      });
      this.worker!.postMessage({ type: "download", callId, path });
    });
  }

  async deleteFile(path: string): Promise<void> {
    if (this.closed) throw new TransportError("closed", "WASM transport is closed");
    if (!this.worker) await this.connect();
    const callId = ++this.callCounter;
    const canonicalPath = await new Promise<string | undefined>((resolve, reject) => {
      this.pending.set(callId, {
        kind: "delete",
        startedAt: Date.now(),
        resolve: resolve as (v: unknown) => void,
        reject,
      });
      this.worker!.postMessage({ type: "delete", callId, path });
    });
    this.cachedFiles.delete(canonicalPath ?? path);
  }

  async listWorkspaceFiles(): Promise<WorkspaceFileSummary[]> {
    if (this.closed) throw new TransportError("closed", "WASM transport is closed");
    if (!this.worker) await this.connect();
    const callId = ++this.callCounter;
    return new Promise<WorkspaceFileSummary[]>((resolve, reject) => {
      this.pending.set(callId, {
        kind: "list_files",
        startedAt: Date.now(),
        resolve: resolve as (v: unknown) => void,
        reject,
      });
      this.worker!.postMessage({ type: "list_files", callId });
    });
  }

  private async probeSession(): Promise<SessionInfo> {
    const info = await this.request<SessionInfo>("session.info");
    if (info.protocol_version !== PROTOCOL_VERSION) {
      throw new TransportError(
        "protocol",
        `WASM engine speaks protocol ${info.protocol_version}; expected ${PROTOCOL_VERSION}`,
      );
    }
    return info;
  }

  /**
   * Report the engine that just started as a session of its own: also after a recovery, since
   * revisions can repeat there with other data. `continued`: it numbers its events from where the
   * engine before it stopped.
   */
  private async announceSession(continued: boolean, notice: string | null = null): Promise<void> {
    const info = await this.probeSession();
    const sessionKey = `${info.session_id}-gen-${this.generation}`;
    this.currentSessionId = sessionKey;
    if (!continued) this.eventHub.reset(0);
    this.sessionHub.enter(sessionKey);
    this.sessionHub.announce();
    this.statusHub.set({ state: "connected", channel: "worker" });
    if (notice) this.tell(notice);
  }

  private tell(notice: string): void {
    for (const listener of [...this.noticeListeners]) listener(notice);
  }

  /** Whether a reload of the page would lose something. */
  private holdsSession(): boolean {
    return this.savedSession !== null || this.cachedFiles.size > 0;
  }

  /** Let everything that needs an engine wait for this start. */
  private async starting<T>(start: Promise<T>): Promise<T> {
    this.connecting = start;
    try {
      return await start;
    } finally {
      this.connecting = null;
    }
  }

  /** Start the first engine of the page. */
  private async boot(): Promise<{ restoredSummary: null; notice: null }> {
    await this.startEngine(false);
    return { restoredSummary: null, notice: null };
  }

  async importWorkspaceData(path: string): Promise<{
    path: string;
    n_obs: number;
    n_vars: number;
    dataset_revision: number;
    structural_revision: number;
  }> {
    if (this.closed) throw new TransportError("closed", "WASM transport is closed");
    if (!this.worker) await this.connect();
    const callId = ++this.callCounter;
    const raw = await new Promise<string>((resolve, reject) => {
      this.pending.set(callId, {
        kind: "import_data",
        startedAt: Date.now(),
        resolve: resolve as (v: unknown) => void,
        reject,
      });
      this.worker!.postMessage({ type: "import_data", callId, path });
    });
    const parsed = JSON.parse(raw) as {
      path: string;
      n_obs: number;
      n_vars: number;
      dataset_revision: number;
      structural_revision: number;
    };
    if (!this.closed && this.worker) {
      this.unsavedRuns += 1;
      await this.syncWorkspaceCache();
    }
    return parsed;
  }

  private waitForEventOrTimeout(timeoutMs: number): Promise<void> {
    return new Promise((resolve) => {
      let done = false;
      const finish = () => {
        if (done) return;
        done = true;
        clearTimeout(timer);
        unsub();
        resolve();
      };
      const unsub = this.eventHub.subscribe(() => finish());
      const timer = setTimeout(finish, timeoutMs);
    });
  }

  /**
   * Start a new engine with the files and the session the page kept. `notice` says what is
   * missing in it. A session that cannot be loaded is given up: an empty engine the user knows to
   * be empty is better than none.
   */
  private async recover(
    cancelledRequestIdJson?: string,
  ): Promise<{ restoredSummary: RestoredCheckpointSummary | null; notice: string | null }> {
    let restoredSummary: RestoredCheckpointSummary | null = null;
    let notice = this.unsavedRuns > 0 ? undoneNotice(this.unsavedRuns) : null;
    try {
      restoredSummary = await this.startEngine(true, cancelledRequestIdJson);
    } catch (err) {
      if (!(err instanceof SessionRestoreError)) throw err;
      this.savedSession = null;
      notice = SESSION_LOST;
      await this.startEngine(true);
    }
    this.unsavedRuns = 0;
    this.toldNotKept = false;
    return { restoredSummary, notice };
  }

  /**
   * Start an engine. When there is none (a file did not arrive, say) try again a few times, with
   * a longer pause each time, but not when the server refuses this user.
   */
  private async startEngine(
    restoreFromCache: boolean,
    cancelledRequestIdJson?: string,
  ): Promise<RestoredCheckpointSummary | null> {
    for (let attempt = 0; ; attempt += 1) {
      try {
        const summary = await this.spawnWorker(restoreFromCache, cancelledRequestIdJson);
        if (!restoreFromCache && this.seedTutorials) await this.syncWorkspaceCache();
        return summary;
      } catch (err) {
        if (!(err instanceof EngineStartError)) throw err;
        const refused = err.again && (await this.signInRefused());
        if (this.closed) throw new TransportError("closed", "WASM transport closed");
        if (refused || !err.again || attempt >= this.retryDelaysMs.length) {
          throw new TransportError("network", this.startFailure(refused, err));
        }
        this.statusHub.set({ state: "reconnecting", attempt: attempt + 1, detail: err.message });
        await this.pause(this.retryDelaysMs[attempt]);
      }
    }
  }

  /** Neither a worker nor an import says why it did not load, so ask for one of the files. */
  private async signInRefused(): Promise<boolean> {
    try {
      const { status } = await this.fetch(`${this.wasmBaseUrl}rustata_wasm.js`, {
        method: "HEAD",
        signal: AbortSignal.timeout(10_000),
      });
      return status === 401 || status === 403;
    } catch {
      return false;
    }
  }

  private startFailure(refused: boolean, err: EngineStartError): string {
    const what = refused
      ? "The browser engine could not be loaded because you are no longer signed in. " +
        "Sign in again in another tab, then choose Try again."
      : err.again
        ? "The browser engine could not be loaded. Check your connection, then choose Try again."
        : `The browser engine does not start in this browser (${err.message}).`;
    return this.holdsSession()
      ? `${what} Your data and files are still in this tab: do not close or reload it.`
      : what;
  }

  private pause(ms: number): Promise<void> {
    return new Promise((resolve, reject) => {
      const done = () => {
        this.abortStart = null;
        resolve();
      };
      const timer = setTimeout(done, ms);
      this.abortStart = (reason) => {
        clearTimeout(timer);
        this.abortStart = null;
        reject(reason);
      };
    });
  }

  private spawnWorker(
    restoreFromCache: boolean,
    cancelledRequestIdJson?: string,
  ): Promise<RestoredCheckpointSummary | null> {
    // One that runs but could not be used: the page has a single engine.
    this.worker?.terminate();
    this.worker = null;
    this.generation += 1;
    const worker = this.workerFactory();

    const restoreFiles: Array<{ path: string; bytes: Uint8Array }> = [];
    const transfer: Transferable[] = [];
    if (restoreFromCache && this.cachedFiles.size > 0) {
      for (const [path, bytes] of this.cachedFiles.entries()) {
        const copy = new Uint8Array(bytes);
        restoreFiles.push({ path, bytes: copy });
        transfer.push(copy.buffer);
      }
    }
    let restoreSession: SessionSnapshot | undefined;
    if (restoreFromCache && this.savedSession) {
      const parts: SessionPart[] = [];
      for (const [name, bytes] of this.savedSession.parts) {
        const copy = new Uint8Array(bytes);
        parts.push({ name, bytes: copy });
        transfer.push(copy.buffer);
      }
      restoreSession = { state: this.savedSession.state, parts };
    }

    return new Promise<RestoredCheckpointSummary | null>((resolve, reject) => {
      const fail = (reason: Error) => {
        this.abortStart = null;
        worker.onmessage = null;
        worker.onerror = null;
        worker.terminate();
        reject(reason);
      };
      this.abortStart = fail;
      let kept = false;
      worker.onmessage = (event: MessageEvent<WorkerOutboundMessage>) => {
        const msg = event.data;
        switch (msg.type) {
          case "engine":
            this.engine = msg.module;
            return;
          case "ready":
            this.abortStart = null;
            this.worker = worker;
            worker.onmessage = (ev) => this.handleMessage(ev.data);
            worker.onerror = (err) => this.dropWorker(err.message || "WASM worker crashed");
            resolve(msg.restoredSummary ?? null);
            return;
          case "init_error":
            if (msg.stage === "session") {
              fail(new SessionRestoreError("network", msg.message));
              return;
            }
            // An engine the page kept gets a second chance as a new download, that one does not.
            if (msg.stage === "engine") this.engine = null;
            fail(new EngineStartError(msg.message, msg.stage === "load" || kept));
            return;
          default:
            this.handleMessage(msg);
        }
      };
      // An error event for a script that did not load has no message.
      worker.onerror = (err: ErrorEvent) =>
        fail(new EngineStartError(err.message || "a script did not load", true));

      const init: WorkerInboundMessage = {
        type: "init",
        wasmBaseUrl: this.wasmBaseUrl,
        seedTutorials: !restoreFromCache && this.seedTutorials,
        restoreFiles: restoreFromCache ? restoreFiles : undefined,
        restoreSession,
        cancelledRequestIdJson: restoreFromCache ? cancelledRequestIdJson : undefined,
      };
      if (this.engine) {
        try {
          worker.postMessage({ ...init, engine: this.engine }, transfer);
          kept = true;
          return;
        } catch {
          // A module that cannot be posted. Nothing was transferred: go on without it.
          this.engine = null;
        }
      }
      worker.postMessage(init, transfer);
    });
  }

  /** The running worker is broken. The next start continues from what the page kept. */
  private dropWorker(message: string): void {
    this.worker?.terminate();
    this.worker = null;
    this.activeRpc = null;
    this.failAllPending(new TransportError("closed", message));
    this.statusHub.set({ state: "error", detail: message });
  }

  private handleMessage(msg: WorkerOutboundMessage): void {
    if (msg.type === "event") {
      const parsed = parseEvent(msg.payload);
      if (parsed) {
        this.syntheticEventSeq = Math.max(this.syntheticEventSeq, parsed.seq + 1);
        this.eventHub.dispatch(parsed);
      }
      return;
    }
    if (msg.type === "engine" || msg.type === "ready" || msg.type === "init_error") return;

    const pending = this.pending.get(msg.callId);
    if (!pending) return;
    this.pending.delete(msg.callId);

    if (msg.type === "fatal") {
      pending.reject(new TransportError("protocol", msg.message));
      const broken = this.worker;
      this.worker = null;
      this.activeRpc = null;
      broken?.terminate();
      this.failAllPending(new TransportError("closed", `WASM worker trapped: ${msg.message}`));
      if (!this.closed) {
        this.statusHub.set({ state: "reconnecting", detail: "Recovering browser engine after trap" });
        void this.starting(this.recover())
          .then(({ restoredSummary, notice }) =>
            this.announceSession(restoredSummary !== null, notice),
          )
          .catch((err) => {
            if (this.closed) return;
            const detail = err instanceof Error ? err.message : String(err);
            this.statusHub.set({ state: "error", detail });
          });
      }
      return;
    }

    if (msg.type === "error") {
      pending.reject(new TransportError("protocol", msg.message));
      return;
    }

    switch (msg.type) {
      case "rpc_result": {
        try {
          const decoded = JSON.parse(msg.responseJson);
          const response = parseResponse(decoded);
          pending.resolve(unwrapResponse(response));
        } catch (err) {
          pending.reject(err);
        }
        return;
      }
      case "upload_result":
        pending.resolve(msg.path);
        return;
      case "download_result":
        pending.resolve(msg.bytes);
        return;
      case "delete_result":
        pending.resolve(msg.path);
        return;
      case "list_files_result":
        pending.resolve(msg.files);
        return;
      case "snapshot_result":
        pending.resolve({
          files: msg.files,
          deletedPaths: msg.deletedPaths ?? [],
          delta: msg.delta === true,
          session: msg.session,
        });
        return;
      case "import_data_result":
        pending.resolve(msg.resultJson);
        return;
    }
  }

  private async syncWorkspaceCache(full = false): Promise<void> {
    if (!this.worker || this.activeRpc || this.closed) return;
    const kept = this.savedSession?.parts ?? new Map<string, Uint8Array>();
    try {
      const callId = ++this.callCounter;
      const snap = await new Promise<{
        files: Array<{ path: string; bytes: Uint8Array }>;
        deletedPaths: string[];
        delta: boolean;
        session?: SessionSnapshot & { partNames: string[] };
      }>((resolve, reject) => {
        this.pending.set(callId, {
          kind: "snapshot",
          startedAt: Date.now(),
          resolve: resolve as (v: unknown) => void,
          reject,
        });
        this.worker!.postMessage({
          type: "snapshot",
          callId,
          full: full || undefined,
          haveParts: [...kept.keys()],
        });
      });
      if (snap.delta) {
        for (const deleted of snap.deletedPaths) {
          this.cachedFiles.delete(deleted);
        }
        for (const file of snap.files) {
          this.cachedFiles.set(file.path, file.bytes);
        }
      } else {
        this.cachedFiles.clear();
        for (const file of snap.files) {
          this.cachedFiles.set(file.path, file.bytes);
        }
      }
      if (snap.session) {
        const sent = new Map(snap.session.parts.map((part) => [part.name, part.bytes]));
        const parts = new Map<string, Uint8Array>();
        for (const name of snap.session.partNames) {
          const bytes = sent.get(name) ?? kept.get(name);
          if (!bytes) throw new Error(`the engine did not send session part ${name}`);
          parts.set(name, bytes);
        }
        this.savedSession = { state: snap.session.state, parts };
        this.unsavedRuns = 0;
        this.toldNotKept = false;
        return;
      }
    } catch {
      // The older snapshot stays. `unsavedRuns` remembers what it does not have.
    }
    // An engine that is gone comes back with a notice of its own.
    if (this.worker && this.unsavedRuns > 0 && !this.toldNotKept) {
      this.toldNotKept = true;
      this.tell(NOT_KEPT);
    }
  }

  private failAllPending(error: unknown): void {
    const entries = [...this.pending.values()];
    this.pending.clear();
    for (const pending of entries) {
      pending.reject(error);
    }
  }
}
