/**
 * Browser transport for `rustata-cli serve`.
 *
 * Authentication is cookie based: the bearer token is exchanged at `POST /api/auth/session`
 * (see `auth.ts`) and the browser then presents the `HttpOnly; SameSite=Strict` session cookie
 * on `POST /api/rpc` and on the `/ws` upgrade. The WebSocket URL never carries a token.
 *
 * Requests go over the WebSocket while it is open and fall back to `POST /api/rpc` otherwise.
 * Events are pushed over the socket; while it is down they are long-polled over HTTP, and after
 * every (re)connect a catch-up poll closes any gap, so the transcript survives a dropped socket.
 */

import { exchangeToken, endpointUrl, webSocketUrl, type ExchangeOptions } from "./auth";
import { ENDPOINTS, LIMITS, MAX_POLL_EVENTS, PROTOCOL_VERSION } from "./constants";
import {
  EventHub,
  RpcError,
  SessionHub,
  StatusHub,
  TransportError,
  buildRequest,
  byteLength,
  createIdPrefix,
  isEventNotification,
  parseEvent,
  parseResponse,
  unwrapResponse,
  type ConnectionStatus,
  type ProtocolTransport,
  type RequestOptions,
  type Unsubscribe,
} from "./transport";
import type { CancelResult, EventBatch, RpcId, SessionEvent, SessionInfo } from "./types";

type WebSocketCtor = new (url: string) => WebSocket;

export interface ReconnectPolicy {
  initialDelayMs: number;
  maxDelayMs: number;
  factor: number;
}

export interface WebSocketTransportOptions {
  /** Page URL the endpoints resolve against; defaults to `document.baseURI`. */
  baseUrl?: string | URL;
  fetch?: typeof fetch;
  WebSocket?: WebSocketCtor;
  /** How `authenticate` presents the token to `POST /api/auth/session`. */
  tokenVia?: ExchangeOptions["via"];
  /** Backoff for reconnecting; `false` disables automatic reconnects. */
  reconnect?: Partial<ReconnectPolicy> | false;
  /** `timeout_ms` of each `events.poll` long-poll while events flow over HTTP. */
  pollTimeoutMs?: number;
}

interface Pending {
  resolve(value: unknown): void;
  reject(error: Error): void;
}

const DEFAULT_RECONNECT: ReconnectPolicy = { initialDelayMs: 500, maxDelayMs: 15_000, factor: 2 };
const SOCKET_OPEN = 1;
const SESSION_EXPIRED = "Your session expired. Enter the access token again.";

function pendingKey(id: RpcId): string {
  return JSON.stringify(id);
}

function sleep(ms: number, signal: AbortSignal): Promise<void> {
  return new Promise((resolve) => {
    const timer = setTimeout(resolve, ms);
    signal.addEventListener(
      "abort",
      () => {
        clearTimeout(timer);
        resolve();
      },
      { once: true },
    );
  });
}

export class WebSocketTransport implements ProtocolTransport {
  readonly kind = "websocket" as const;

  private readonly fetchFn: typeof fetch;
  private readonly SocketCtor: WebSocketCtor;
  private readonly rpcUrl: string;
  private readonly wsUrl: string;
  private readonly baseUrl: string | URL | undefined;
  private readonly tokenVia: ExchangeOptions["via"];
  private readonly reconnectPolicy: ReconnectPolicy | null;
  private readonly pollTimeoutMs: number;
  private readonly idPrefix = createIdPrefix();

  private readonly events = new EventHub();
  private readonly statusHub = new StatusHub();
  private readonly sessions = new SessionHub();
  private readonly gapListeners = new Set<() => void>();
  private readonly pending = new Map<string, Pending>();

  private socket: WebSocket | null = null;
  private counter = 0;
  private closed = false;
  private everAuthenticated = false;
  private connecting: Promise<void> | null = null;
  private reconnectTimer: ReturnType<typeof setTimeout> | null = null;
  private attempt = 0;
  private pollAbort: AbortController | null = null;
  private catchingUp = false;
  private buffered: SessionEvent[] = [];

  constructor(options: WebSocketTransportOptions = {}) {
    this.fetchFn = options.fetch ?? ((input, init) => globalThis.fetch(input, init));
    this.SocketCtor = options.WebSocket ?? (globalThis.WebSocket as WebSocketCtor);
    this.baseUrl = options.baseUrl;
    this.rpcUrl = endpointUrl(ENDPOINTS.rpc, options.baseUrl);
    this.wsUrl = webSocketUrl(options.baseUrl);
    this.tokenVia = options.tokenVia;
    this.reconnectPolicy =
      options.reconnect === false ? null : { ...DEFAULT_RECONNECT, ...options.reconnect };
    this.pollTimeoutMs = options.pollTimeoutMs ?? 20_000;
  }

  get status(): ConnectionStatus {
    return this.statusHub.value;
  }

  /** The WebSocket endpoint this transport connects to (never contains credentials). */
  get socketUrl(): string {
    return this.wsUrl;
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

  /** Called when the server evicted events before this client read them. */
  onGap(listener: () => void): Unsubscribe {
    this.gapListeners.add(listener);
    return () => {
      this.gapListeners.delete(listener);
    };
  }

  /** Exchange `token` for the session cookie, then connect. */
  async authenticate(token: string): Promise<void> {
    await exchangeToken(token, {
      fetch: this.fetchFn,
      baseUrl: this.baseUrl,
      via: this.tokenVia,
    });
    await this.connect();
  }

  connect(): Promise<void> {
    if (this.connecting) return this.connecting;
    this.closed = false;
    this.clearReconnectTimer();
    if (this.statusHub.value.state !== "connected") {
      this.statusHub.set(
        this.attempt > 0
          ? { state: "reconnecting", attempt: this.attempt }
          : { state: "connecting" },
      );
    }
    this.connecting = this.establish().finally(() => {
      this.connecting = null;
    });
    return this.connecting;
  }

  close(): void {
    this.closed = true;
    this.clearReconnectTimer();
    this.stopPolling();
    const socket = this.socket;
    this.socket = null;
    if (socket) {
      try {
        socket.close(1000, "client closed");
      } catch {
        // already closing
      }
    }
    this.rejectPending(new TransportError("closed", "The connection was closed."));
    this.statusHub.set({ state: "closed" });
  }

  async request<T = unknown>(
    method: string,
    params?: Record<string, unknown>,
    options: RequestOptions = {},
  ): Promise<T> {
    if (this.closed) throw new TransportError("closed", "The connection is closed.");
    const id = options.id ?? this.nextId();
    const socket = this.socket;
    if (socket && socket.readyState === SOCKET_OPEN) {
      return this.socketRequest<T>(socket, id, method, params);
    }
    try {
      return await this.httpRequest<T>(id, method, params);
    } catch (error) {
      this.noteHttpFailure(error);
      throw error;
    }
  }

  /**
   * `session.cancel`. Sent over HTTP first: a separate request cannot be head-of-line blocked
   * by the socket that is waiting on the running command. Falls back to the socket when the
   * HTTP request itself fails.
   */
  async cancel(): Promise<CancelResult> {
    this.counter += 1;
    const id = `${this.idPrefix}-cancel-${this.counter}`;
    try {
      return await this.httpRequest<CancelResult>(id, "session.cancel");
    } catch (error) {
      if (error instanceof RpcError) throw error;
      const socket = this.socket;
      if (socket && socket.readyState === SOCKET_OPEN) {
        return this.socketRequest<CancelResult>(socket, id, "session.cancel");
      }
      this.noteHttpFailure(error);
      throw error;
    }
  }

  // -------------------------------------------------------------------------------------------
  // connection lifecycle
  // -------------------------------------------------------------------------------------------

  private async establish(): Promise<void> {
    // 1. Probe over HTTP: is there a valid session cookie, and does the server speak 1.0?
    let info: SessionInfo;
    try {
      info = await this.httpRequest<SessionInfo>(this.nextId(), "session.info");
    } catch (error) {
      this.failConnect(error);
      throw error;
    }
    if (info.protocol_version !== PROTOCOL_VERSION) {
      const error = new TransportError(
        "protocol",
        `The server speaks protocol ${String(info.protocol_version)}; this workbench needs ${PROTOCOL_VERSION}.`,
      );
      this.statusHub.set({ state: "error", detail: error.message });
      throw error;
    }
    this.everAuthenticated = true;
    this.enterSession(info);
    if (this.closed) return;

    // 2. Upgrade to the WebSocket; the browser attaches the session cookie itself.
    this.catchingUp = true;
    try {
      await this.openSocket();
    } catch {
      this.catchingUp = false;
      this.flushBuffered();
      if (this.closed) return;
      // HTTP works but the socket does not (some proxies block upgrades): stay usable over
      // HTTP, keep polling for events, and keep trying to upgrade in the background.
      this.statusHub.set({
        state: "connected",
        channel: "http",
        detail: "WebSocket unavailable; polling over HTTP",
      });
      this.startPolling();
      this.scheduleReconnect();
      return;
    }
    this.attempt = 0;
    this.stopPolling();
    this.statusHub.set({ state: "connected", channel: "ws" });
    await this.catchUp();
  }

  /**
   * Note which session the probe found. The event cursor belongs to a session: the first one
   * is joined at its newest event, and a replacement (the server restarted) is read from its
   * start, because the cursor of the session before it would discard everything it says.
   */
  private enterSession(info: SessionInfo): void {
    const change = this.sessions.enter(info.session_id);
    if (change === "same") return;
    if (change === "first") {
      // Events that predate this client are not replayed into a fresh transcript.
      this.events.seed(info.last_event_seq);
    } else {
      // A poll still in flight carries the old cursor: its reply must not be applied.
      this.stopPolling();
      this.buffered = [];
      this.events.reset();
    }
    this.sessions.announce();
  }

  private failConnect(error: unknown): void {
    if (this.closed) return;
    if (error instanceof TransportError) {
      if (error.kind === "unauthenticated") {
        this.stopPolling();
        this.statusHub.set({
          state: "unauthenticated",
          detail: this.everAuthenticated ? SESSION_EXPIRED : undefined,
        });
        return;
      }
      if (error.kind === "forbidden" || error.kind === "protocol") {
        this.statusHub.set({ state: "error", detail: error.message });
        return;
      }
    }
    if (this.reconnectPolicy) {
      this.scheduleReconnect();
      this.statusHub.set({
        state: "reconnecting",
        attempt: this.attempt,
        detail: "The Rustata server is not reachable.",
      });
    } else {
      this.statusHub.set({ state: "error", detail: "The Rustata server is not reachable." });
    }
  }

  private openSocket(): Promise<void> {
    return new Promise((resolve, reject) => {
      let socket: WebSocket;
      try {
        socket = new this.SocketCtor(this.wsUrl);
      } catch {
        reject(new TransportError("network", "The WebSocket could not be opened."));
        return;
      }
      let opened = false;
      socket.onopen = () => {
        opened = true;
        this.socket = socket;
        resolve();
      };
      socket.onmessage = (message: MessageEvent) => {
        this.onFrame(message.data);
      };
      socket.onerror = () => {
        // A close event always follows; it carries the outcome.
      };
      socket.onclose = (event: CloseEvent) => {
        if (!opened) {
          reject(new TransportError("network", "The WebSocket could not be opened."));
          return;
        }
        if (this.socket === socket) this.socket = null;
        this.onSocketClosed(event);
      };
    });
  }

  private onSocketClosed(event: CloseEvent): void {
    const tooBig = event.code === LIMITS.wsCloseMessageTooBig;
    this.rejectPending(
      tooBig
        ? new TransportError(
            "too_large",
            "The server closed the connection: a message exceeded the 1 MiB limit.",
          )
        : new TransportError("closed", "The connection dropped before the response arrived."),
    );
    this.catchingUp = false;
    this.flushBuffered();
    if (this.closed) return;
    this.scheduleReconnect();
    this.statusHub.set({ state: "reconnecting", attempt: this.attempt });
  }

  private scheduleReconnect(): void {
    if (this.closed || !this.reconnectPolicy || this.reconnectTimer) return;
    const { initialDelayMs, maxDelayMs, factor } = this.reconnectPolicy;
    const delay = Math.min(maxDelayMs, initialDelayMs * factor ** this.attempt);
    this.attempt += 1;
    this.reconnectTimer = setTimeout(() => {
      this.reconnectTimer = null;
      this.connect().catch(() => {
        // The status reflects the failure; the next attempt is already scheduled.
      });
    }, delay);
  }

  private clearReconnectTimer(): void {
    if (this.reconnectTimer) {
      clearTimeout(this.reconnectTimer);
      this.reconnectTimer = null;
    }
  }

  private noteHttpFailure(error: unknown): void {
    if (this.closed || !(error instanceof TransportError)) return;
    if (error.kind === "unauthenticated") {
      this.stopPolling();
      this.statusHub.set({ state: "unauthenticated", detail: SESSION_EXPIRED });
    } else if (error.kind === "network" && this.statusHub.value.state === "connected") {
      this.stopPolling();
      this.scheduleReconnect();
      this.statusHub.set({ state: "reconnecting", attempt: this.attempt });
    }
  }

  // -------------------------------------------------------------------------------------------
  // requests
  // -------------------------------------------------------------------------------------------

  private socketRequest<T>(
    socket: WebSocket,
    id: RpcId,
    method: string,
    params?: Record<string, unknown>,
  ): Promise<T> {
    const text = JSON.stringify(buildRequest(id, method, params));
    if (text.length * 3 > LIMITS.maxWsMessageBytes && byteLength(text) > LIMITS.maxWsMessageBytes) {
      return Promise.reject(
        new TransportError("too_large", "This request is larger than the 1 MiB message limit."),
      );
    }
    const key = pendingKey(id);
    const promise = new Promise<T>((resolve, reject) => {
      this.pending.set(key, { resolve: resolve as (value: unknown) => void, reject });
    });
    try {
      socket.send(text);
    } catch {
      this.pending.delete(key);
      return this.httpRequest<T>(id, method, params);
    }
    return promise;
  }

  private async httpRequest<T>(
    id: RpcId,
    method: string,
    params?: Record<string, unknown>,
    signal?: AbortSignal,
  ): Promise<T> {
    const body = JSON.stringify(buildRequest(id, method, params));
    if (body.length * 3 > LIMITS.maxRpcBodyBytes && byteLength(body) > LIMITS.maxRpcBodyBytes) {
      throw new TransportError("too_large", "This request is larger than the 1 MiB body limit.");
    }
    let response: Response;
    try {
      response = await this.fetchFn(this.rpcUrl, {
        method: "POST",
        credentials: "same-origin",
        cache: "no-store",
        referrerPolicy: "no-referrer",
        headers: { "Content-Type": "application/json" },
        body,
        signal,
      });
    } catch {
      if (signal?.aborted) throw new TransportError("closed", "The request was cancelled.");
      throw new TransportError("network", "Could not reach the Rustata server.");
    }
    if (response.status === 401) {
      throw new TransportError("unauthenticated", "Authentication is required.", 401);
    }
    if (response.status === 403) {
      throw new TransportError(
        "forbidden",
        "The server refused this browser origin or host.",
        403,
      );
    }
    if (response.status === 413) {
      throw new TransportError("too_large", "The server rejected the request as too large.", 413);
    }
    let decoded: unknown;
    try {
      decoded = await response.json();
    } catch {
      throw new TransportError(
        response.ok ? "protocol" : "network",
        `Unexpected HTTP ${response.status} from the Rustata server.`,
        response.status,
      );
    }
    return unwrapResponse<T>(parseResponse(decoded));
  }

  private rejectPending(error: Error): void {
    const pending = [...this.pending.values()];
    this.pending.clear();
    for (const entry of pending) entry.reject(error);
  }

  // -------------------------------------------------------------------------------------------
  // events
  // -------------------------------------------------------------------------------------------

  private onFrame(data: unknown): void {
    if (typeof data !== "string") return;
    let decoded: unknown;
    try {
      decoded = JSON.parse(data);
    } catch {
      return;
    }
    if (isEventNotification(decoded)) {
      const event = parseEvent(decoded);
      if (!event) return;
      if (this.catchingUp) this.buffered.push(event);
      else this.events.dispatch(event);
      return;
    }
    let response;
    try {
      response = parseResponse(decoded);
    } catch {
      return;
    }
    const key = pendingKey(response.id);
    const pending = this.pending.get(key);
    if (!pending) return;
    this.pending.delete(key);
    if (response.error) pending.reject(new RpcError(response.error));
    else pending.resolve(response.result);
  }

  /** Read everything after the cursor, then release events that were pushed meanwhile. */
  private async catchUp(): Promise<void> {
    this.catchingUp = true;
    try {
      for (let round = 0; round < 16; round += 1) {
        const batch = await this.request<EventBatch>("events.poll", {
          after: this.events.lastSeq,
          max: MAX_POLL_EVENTS,
        });
        this.deliver(batch);
        if (batch.events.length < MAX_POLL_EVENTS) break;
      }
    } catch {
      // Best effort: pushed events still flow.
    } finally {
      this.catchingUp = false;
      this.flushBuffered();
    }
  }

  private flushBuffered(): void {
    if (this.buffered.length === 0) return;
    const events = this.buffered.sort((a, b) => a.seq - b.seq);
    this.buffered = [];
    for (const event of events) this.events.dispatch(event);
  }

  private deliver(batch: EventBatch): void {
    if (batch.dropped) {
      for (const listener of [...this.gapListeners]) listener();
    }
    for (const raw of batch.events) {
      const event = parseEvent(raw);
      if (event) this.events.dispatch(event);
    }
    this.events.seed(batch.next_after);
  }

  private startPolling(): void {
    if (this.pollAbort || this.closed) return;
    const abort = new AbortController();
    this.pollAbort = abort;
    void this.pollLoop(abort.signal);
  }

  private stopPolling(): void {
    this.pollAbort?.abort();
    this.pollAbort = null;
  }

  private async pollLoop(signal: AbortSignal): Promise<void> {
    while (!signal.aborted) {
      let batch: EventBatch;
      try {
        batch = await this.httpRequest<EventBatch>(
          this.nextId(),
          "events.poll",
          { after: this.events.lastSeq, max: 256, timeout_ms: this.pollTimeoutMs },
          signal,
        );
      } catch (error) {
        if (signal.aborted) return;
        if (this.pollAbort?.signal === signal) this.pollAbort = null;
        this.noteHttpFailure(error);
        if (this.statusHub.value.state === "connected") {
          this.scheduleReconnect();
          this.statusHub.set({ state: "reconnecting", attempt: this.attempt });
        }
        return;
      }
      if (signal.aborted) return;
      this.deliver(batch);
      // A long-poll that returns empty-handed already waited server-side; the pause only
      // guards against a server that answers immediately.
      if (batch.events.length === 0) await sleep(250, signal);
    }
  }
}
