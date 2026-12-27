/**
 * In-memory stand-ins for the two transport backends, used by the Vitest suites:
 *
 * - {@link FakeServe} models `rustata-cli serve`: the token exchange that sets a session
 *   cookie, cookie-gated `POST /api/rpc`, and a cookie-gated `/ws` upgrade that rejects query
 *   strings, plus event push.
 * - {@link FakeTauri} models the Tauri shell's `invoke` / `listen` surface.
 *
 * Both hand requests to a {@link Responder}, so one fixture replay drives either transport.
 */

import type { TauriApi } from "../protocol/tauri";
import type { RpcId, RpcRequest, SessionEvent } from "../protocol/types";

export type WireResponse = object;

/** Answers one decoded request. Return `undefined` to leave it pending. */
export type Responder = (
  request: RpcRequest,
  channel: "http" | "ws" | "ipc",
) => WireResponse | undefined | Promise<WireResponse | undefined>;

export function ok(id: RpcId, result: unknown): WireResponse {
  return { jsonrpc: "2.0", protocol_version: "1.0", id, result };
}

export function fail(id: RpcId, code: number, message: string, data?: unknown): WireResponse {
  const error: Record<string, unknown> = { code, message };
  if (data !== undefined) error.data = data;
  return { jsonrpc: "2.0", protocol_version: "1.0", id, error };
}

/** The notification envelope `Event::to_notification()` produces. */
export function notification(event: SessionEvent): WireResponse {
  return {
    jsonrpc: "2.0",
    method: "event",
    params: {
      protocol_version: "1.0",
      seq: event.seq,
      request_id: event.request_id,
      kind: event.kind,
      data: event.data,
    },
  };
}

export const SESSION_INFO = {
  protocol_version: "1.0",
  session_id: "session-1",
  workspace: "project",
  busy: false,
  request_id: null,
  last_event_seq: 0,
  event_capacity: 1024,
  methods: [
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
  ],
};

export interface FetchCall {
  url: string;
  path: string;
  init: RequestInit;
  headers: Record<string, string>;
  body: unknown;
}

export interface SentFrame {
  channel: "http" | "ws" | "ipc";
  request: RpcRequest;
}

function headerMap(init: RequestInit): Record<string, string> {
  const out: Record<string, string> = {};
  new Headers(init.headers).forEach((value, key) => {
    out[key.toLowerCase()] = value;
  });
  return out;
}

function json(status: number, body: unknown): Response {
  return new Response(JSON.stringify(body), {
    status,
    headers: { "Content-Type": "application/json" },
  });
}

/** A browser WebSocket as the transport sees it. */
export class FakeSocket {
  static readonly CONNECTING = 0;
  static readonly OPEN = 1;
  static readonly CLOSING = 2;
  static readonly CLOSED = 3;

  readyState = FakeSocket.CONNECTING;
  onopen: ((event: unknown) => void) | null = null;
  onmessage: ((event: { data: unknown }) => void) | null = null;
  onerror: ((event: unknown) => void) | null = null;
  onclose: ((event: { code: number; reason: string }) => void) | null = null;
  readonly sent: string[] = [];

  constructor(
    readonly url: string,
    private readonly server: FakeServe,
  ) {
    queueMicrotask(() => {
      this.server.acceptSocket(this);
    });
  }

  send(text: string): void {
    if (this.readyState !== FakeSocket.OPEN) throw new Error("socket is not open");
    this.sent.push(text);
    this.server.onSocketMessage(this, text);
  }

  close(code = 1000, reason = ""): void {
    this.serverClose(code, reason);
  }

  /** Deliver one frame to the client. */
  receive(frame: unknown): void {
    if (this.readyState !== FakeSocket.OPEN) return;
    this.onmessage?.({ data: typeof frame === "string" ? frame : JSON.stringify(frame) });
  }

  serverOpen(): void {
    this.readyState = FakeSocket.OPEN;
    this.onopen?.({});
  }

  serverClose(code = 1006, reason = ""): void {
    if (this.readyState === FakeSocket.CLOSED) return;
    this.readyState = FakeSocket.CLOSED;
    this.onclose?.({ code, reason });
  }
}

export class FakeServe {
  /** The per-launch bearer token (43 base64url characters = 32 bytes). */
  readonly token = "tok_0123456789abcdefghijklmnopqrstuvwxyzABC";
  readonly origin: string;

  /** Whether the "browser" holds a valid `rustata_session` cookie. */
  hasCookie = false;
  /** When false, `fetch` rejects as a network failure. */
  httpUp = true;
  /** When false, the `/ws` upgrade fails even with a cookie (a proxy that blocks upgrades). */
  wsUp = true;
  /** The `session_id` the built-in `session.info` reports ({@link restart} replaces it). */
  sessionId = SESSION_INFO.session_id;
  /** The request the built-in `session.info` reports as executing; null when idle. */
  executing: RpcId | null = null;
  lastEventSeq = 0;
  /** Retained events served by `events.poll`. */
  eventLog: SessionEvent[] = [];
  /** When set, `events.poll` reports `dropped: true` once. */
  dropNextPoll = false;

  readonly fetchCalls: FetchCall[] = [];
  readonly sockets: FakeSocket[] = [];
  readonly frames: SentFrame[] = [];
  /** Requests not answered by the built-in `session.info` / `events.poll` handlers. */
  respond: Responder = (request) =>
    fail(request.id, -32601, `method not found: ${request.method}`);
  /** `events.poll` long-polls that are waiting (when `holdLongPolls` is true). */
  readonly heldPolls: Array<{ request: RpcRequest; release: (response: WireResponse) => void }> =
    [];
  holdLongPolls = false;

  constructor(origin = "http://127.0.0.1:8787") {
    this.origin = origin;
  }

  get pageUrl(): string {
    return `${this.origin}/`;
  }

  private scriptedFrom: number | null = null;

  /**
   * Answer every later request with `responder`, including `session.info` and `events.poll`
   * (which the fake otherwise answers itself for the transport's own probe and poll traffic).
   */
  script(responder: Responder): void {
    if (this.scriptedFrom === null) this.scriptedFrom = this.frames.length;
    this.respond = responder;
  }

  /** The requests the client sent, without the transport's own probe and poll traffic. */
  get userFrames(): SentFrame[] {
    if (this.scriptedFrom !== null) return this.frames.slice(this.scriptedFrom);
    return this.frames.filter(
      (frame) => frame.request.method !== "session.info" && frame.request.method !== "events.poll",
    );
  }

  get openSockets(): FakeSocket[] {
    return this.sockets.filter((socket) => socket.readyState === FakeSocket.OPEN);
  }

  readonly WebSocket = (() => {
    const server = this;
    return class extends FakeSocket {
      constructor(url: string) {
        super(url, server);
        server.sockets.push(this);
      }
    } as unknown as new (url: string) => WebSocket;
  })();

  readonly fetch: typeof fetch = async (input, init = {}) => {
    const url = String(input instanceof Request ? input.url : input);
    const path = new URL(url).pathname;
    const headers = headerMap(init);
    let body: unknown = null;
    if (typeof init.body === "string") {
      try {
        body = JSON.parse(init.body);
      } catch {
        body = init.body;
      }
    }
    this.fetchCalls.push({ url, path, init, headers, body });
    if (!this.httpUp) throw new TypeError("Failed to fetch");
    if (init.signal?.aborted) throw new DOMException("aborted", "AbortError");

    if (path.endsWith("/api/auth/session")) {
      const bearer = /^Bearer (.+)$/.exec(headers.authorization ?? "")?.[1];
      const posted = (body as { token?: unknown } | null)?.token;
      if (bearer === this.token || posted === this.token) {
        this.hasCookie = true;
        return new Response(null, { status: 200 });
      }
      return new Response(null, { status: 401 });
    }

    if (path.endsWith("/api/rpc")) {
      if (!this.hasCookie) return new Response(null, { status: 401 });
      const request = body as RpcRequest;
      this.frames.push({ channel: "http", request });
      const response = await this.answer(request, "http", init.signal ?? undefined);
      if (!response) return new Promise<Response>(() => {});
      return json(200, response);
    }
    return new Response(null, { status: 404 });
  };

  acceptSocket(socket: FakeSocket): void {
    const url = new URL(socket.url);
    const allowed = this.hasCookie && this.wsUp && this.httpUp && url.search === "";
    if (allowed) socket.serverOpen();
    else socket.serverClose(1006);
  }

  onSocketMessage(socket: FakeSocket, text: string): void {
    let request: RpcRequest;
    try {
      request = JSON.parse(text) as RpcRequest;
    } catch {
      socket.receive(fail(null, -32700, "parse error: malformed JSON"));
      return;
    }
    this.frames.push({ channel: "ws", request });
    void Promise.resolve(this.answer(request, "ws")).then((response) => {
      if (response) socket.receive(response);
    });
  }

  /** Push an event to every open socket and retain it for `events.poll`. */
  push(event: SessionEvent): void {
    this.record(event);
    for (const socket of this.openSockets) socket.receive(notification(event));
  }

  /** Retain an event without pushing it (as if it happened while the socket was down). */
  record(event: SessionEvent): void {
    this.eventLog.push(event);
    this.lastEventSeq = Math.max(this.lastEventSeq, event.seq);
    const held = this.heldPolls.splice(0);
    for (const poll of held) poll.release(this.pollResult(poll.request));
  }

  dropSockets(code = 1006): void {
    for (const socket of this.openSockets) socket.serverClose(code);
  }

  /**
   * Restart `rustata serve`: the session is replaced by a new one called `sessionId`. Nothing
   * the old one retained is left and events count from 1 again, exactly like a new process.
   * The cookie stays valid (the same launch token), so a client reconnects without signing in.
   */
  restart(sessionId: string): void {
    this.sessionId = sessionId;
    this.executing = null;
    this.eventLog = [];
    this.lastEventSeq = 0;
    this.dropNextPoll = false;
    this.dropSockets();
  }

  private pollResult(request: RpcRequest): WireResponse {
    const after = Number((request.params as { after?: number } | undefined)?.after ?? 0);
    const events = this.eventLog.filter((event) => event.seq > after);
    const dropped = this.dropNextPoll;
    this.dropNextPoll = false;
    return ok(request.id, {
      events,
      next_after: events.length > 0 ? events[events.length - 1].seq : after,
      oldest_seq: this.eventLog[0]?.seq ?? 0,
      dropped,
    });
  }

  private async answer(
    request: RpcRequest,
    channel: "http" | "ws",
    signal?: AbortSignal,
  ): Promise<WireResponse | undefined> {
    if (this.scriptedFrom !== null) return this.respond(request, channel);
    if (request.method === "session.info") {
      return ok(request.id, {
        ...SESSION_INFO,
        session_id: this.sessionId,
        busy: this.executing !== null,
        request_id: this.executing,
        last_event_seq: this.lastEventSeq,
      });
    }
    if (request.method === "events.poll") {
      const params = (request.params ?? {}) as { after?: number; timeout_ms?: number };
      const pending = this.eventLog.some((event) => event.seq > (params.after ?? 0));
      if (this.holdLongPolls && !pending && (params.timeout_ms ?? 0) > 0) {
        return new Promise<WireResponse | undefined>((resolve) => {
          this.heldPolls.push({ request, release: resolve });
          signal?.addEventListener("abort", () => resolve(undefined), { once: true });
        });
      }
      return this.pollResult(request);
    }
    return this.respond(request, channel);
  }
}

/** The Tauri `invoke` / `listen` surface, backed by a {@link Responder}. */
export class FakeTauri {
  readonly invocations: Array<{ command: string; args: Record<string, unknown> | undefined }> =
    [];
  readonly frames: SentFrame[] = [];
  readonly listeners = new Map<string, Set<(event: { payload: unknown }) => void>>();
  /** Files the shell queued before the webview was listening. */
  pendingOpenFiles: unknown[] | null = null;
  /** Encode responses as JSON text instead of objects. */
  respondWithText = false;
  /** Every state the workbench reported with `rustata_menu_state`, in order. */
  readonly menuStates: unknown[] = [];
  /**
   * How the shell takes `rustata_menu_state`: it applies the state, it predates the command
   * (Tauri's "not found" rejection), or it fails for some passing reason.
   */
  menuStateCommand: "ok" | "missing" | "failing" = "ok";
  /** What the shell knows about a newer version; null for a shell that predates updates. */
  update: unknown = null;
  /** What `rustata_update_start` and `rustata_update_restart` do; a throw rejects. */
  onUpdateStart: () => unknown = () => {};
  onUpdateRestart: () => void | Promise<void> = () => {};
  /** What `rustata_quit` does; a throw rejects. */
  onQuit: () => void = () => {};
  respond: Responder = (request) =>
    fail(request.id, -32601, `method not found: ${request.method}`);

  readonly api: TauriApi = {
    invoke: async <T>(command: string, args?: Record<string, unknown>): Promise<T> => {
      this.invocations.push({ command, args });
      if (command === "rustata_pending_open_files") {
        if (this.pendingOpenFiles === null) throw new Error("command not found");
        const pending = this.pendingOpenFiles;
        this.pendingOpenFiles = [];
        return pending as T;
      }
      if (command === "rustata_menu_state") {
        // Tauri rejects an unknown command with this text (a string, not an Error).
        if (this.menuStateCommand === "missing") throw "Command rustata_menu_state not found";
        if (this.menuStateCommand === "failing") throw "failed to update the menu";
        this.menuStates.push(structuredClone(args?.state));
        return null as T;
      }
      if (command === "rustata_update_state" && this.update !== null) return this.update as T;
      if (command === "rustata_update_start") return (await this.onUpdateStart()) as T;
      if (command === "rustata_update_restart") return (await this.onUpdateRestart()) as T;
      if (command === "rustata_quit") return this.onQuit() as T;
      if (command === "rustata_update_automatic") {
        this.update = { ...(this.update as object), automatic: args?.automatic };
        return this.update as T;
      }
      if (command !== "rustata_rpc") throw new Error(`command ${command} not found`);
      const request = args?.request as RpcRequest;
      this.frames.push({ channel: "ipc", request });
      const response =
        request.method === "session.info" && this.scriptedFrom === null
          ? ok(request.id, SESSION_INFO)
          : await this.respond(request, "ipc");
      if (!response) return new Promise<T>(() => {});
      return (this.respondWithText ? JSON.stringify(response) : response) as T;
    },
    listen: async <T>(
      event: string,
      handler: (event: { payload: T }) => void,
    ): Promise<() => void> => {
      const set = this.listeners.get(event) ?? new Set();
      set.add(handler as (event: { payload: unknown }) => void);
      this.listeners.set(event, set);
      return () => {
        set.delete(handler as (event: { payload: unknown }) => void);
      };
    },
  };

  private scriptedFrom: number | null = null;

  /** Answer every later request with `responder`, including `session.info`. */
  script(responder: Responder): void {
    if (this.scriptedFrom === null) this.scriptedFrom = this.frames.length;
    this.respond = responder;
  }

  get userFrames(): SentFrame[] {
    if (this.scriptedFrom !== null) return this.frames.slice(this.scriptedFrom);
    return this.frames.filter((frame) => frame.request.method !== "session.info");
  }

  emit(event: string, payload: unknown): void {
    for (const handler of [...(this.listeners.get(event) ?? [])]) handler({ payload });
  }
}

/** Let queued microtasks and zero-delay timers run. */
export async function flush(rounds = 6): Promise<void> {
  for (let i = 0; i < rounds; i += 1) {
    await new Promise<void>((resolve) => {
      setTimeout(resolve, 0);
    });
  }
}
