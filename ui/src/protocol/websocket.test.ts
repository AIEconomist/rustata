import { afterEach, describe, expect, it, vi } from "vitest";

import { FakeServe, flush, ok } from "../test/fakeServe";
import {
  loadFixture,
  materialize,
  mismatch,
  responseFor,
  rpcFixtures,
  type FixtureStep,
  type RpcFixture,
} from "../test/fixtures";
import { expectEnvelope, replayRaw, replayTyped, type ReplayBackend } from "../test/replay";
import { endpointUrl, exchangeToken, takeTokenFromUrl, webSocketUrl } from "./auth";
import { RustataClient } from "./client";
import { ENDPOINTS, LIMITS, METHODS, SESSION_COOKIE_NAME } from "./constants";
import { RpcError, TransportError, type ConnectionStatus } from "./transport";
import type { CancelResult, EventBatch, ExecResult, SessionEvent } from "./types";
import { WebSocketTransport } from "./websocket";

interface AuthContract {
  endpoints: { auth_session: string; rpc: string; ws: string };
  cookie: { name: string; attributes: string[] };
  limits: {
    max_rpc_body_bytes: number;
    max_ws_message_bytes: number;
    ws_close_message_too_big: number;
    min_token_bytes: number;
  };
  rules: string[];
  cases: Array<{
    name: string;
    request: { method: string; path: string; headers: Record<string, string>; body: unknown };
    expect: { status?: number; set_cookie?: boolean };
  }>;
  rpc_probe: { request: Record<string, unknown>; response: { result: unknown } };
}

const contract = loadFixture<AuthContract>("auth_contract.json");
const transports: WebSocketTransport[] = [];

function createTransport(server: FakeServe, extra: object = {}): WebSocketTransport {
  const transport = new WebSocketTransport({
    baseUrl: server.pageUrl,
    fetch: server.fetch,
    WebSocket: server.WebSocket,
    reconnect: { initialDelayMs: 5, maxDelayMs: 20, factor: 2 },
    ...extra,
  });
  transports.push(transport);
  return transport;
}

async function connected(extra: object = {}): Promise<{
  server: FakeServe;
  transport: WebSocketTransport;
  backend: ReplayBackend;
}> {
  const server = new FakeServe();
  const transport = createTransport(server, extra);
  await transport.authenticate(server.token);
  await flush();
  const backend: ReplayBackend = {
    setResponder: (responder) => server.script(responder),
    userFrames: () => server.userFrames,
  };
  return { server, transport, backend };
}

afterEach(() => {
  for (const transport of transports.splice(0)) transport.close();
  window.history.replaceState(null, "", "/");
});

describe("auth contract constants", () => {
  it("match tests/protocol_fixtures/auth_contract.json", () => {
    expect(ENDPOINTS.authSession).toBe(contract.endpoints.auth_session);
    expect(ENDPOINTS.rpc).toBe(contract.endpoints.rpc);
    expect(ENDPOINTS.ws).toBe(contract.endpoints.ws);
    expect(SESSION_COOKIE_NAME).toBe(contract.cookie.name);
    expect(LIMITS.maxRpcBodyBytes).toBe(contract.limits.max_rpc_body_bytes);
    expect(LIMITS.maxWsMessageBytes).toBe(contract.limits.max_ws_message_bytes);
    expect(LIMITS.wsCloseMessageTooBig).toBe(contract.limits.ws_close_message_too_big);
    expect(LIMITS.minTokenBytes).toBe(contract.limits.min_token_bytes);
    // The cookie is HttpOnly: the UI must never try to read or write it.
    expect(contract.cookie.attributes).toEqual(["HttpOnly", "SameSite=Strict", "Path=/"]);
    expect(contract.rules).toContain("Tokens are never accepted in query strings.");
  });

  it("lists the protocol methods exactly as session.info reports them", () => {
    const probe = contract.rpc_probe.response.result as { methods: string[] };
    expect([...METHODS]).toEqual(probe.methods);
  });
});

describe("endpoint resolution", () => {
  it("uses the contract paths at the server root", () => {
    expect(endpointUrl(ENDPOINTS.authSession, "http://127.0.0.1:8787/")).toBe(
      "http://127.0.0.1:8787/api/auth/session",
    );
    expect(endpointUrl(ENDPOINTS.rpc, "http://127.0.0.1:8787/index.html")).toBe(
      "http://127.0.0.1:8787/api/rpc",
    );
    expect(webSocketUrl("http://127.0.0.1:8787/")).toBe("ws://127.0.0.1:8787/ws");
  });

  it("upgrades to wss on https and follows a path-prefixing proxy", () => {
    expect(webSocketUrl("https://hpc.example.org/")).toBe("wss://hpc.example.org/ws");
    expect(endpointUrl(ENDPOINTS.rpc, "https://hub.example.org/user/ada/proxy/8787/")).toBe(
      "https://hub.example.org/user/ada/proxy/8787/api/rpc",
    );
    expect(webSocketUrl("https://hub.example.org/user/ada/proxy/8787/")).toBe(
      "wss://hub.example.org/user/ada/proxy/8787/ws",
    );
  });

  it("never carries a query string, fragment or credentials into the socket URL", () => {
    const url = webSocketUrl("http://user:pw@127.0.0.1:8787/?token=SECRET&x=1#token=SECRET");
    expect(url).toBe("ws://127.0.0.1:8787/ws");
  });
});

describe("#token= bootstrap", () => {
  it("bootstraps a session end to end without the token ever entering a URL", async () => {
    const server = new FakeServe();
    window.history.replaceState(null, "", `/#token=${server.token}`);

    const token = takeTokenFromUrl();
    expect(token).toBe(server.token);
    expect(window.location.href).not.toContain(server.token);

    const transport = createTransport(server);
    await transport.authenticate(token as string);
    await flush();

    // 1. The token went to POST /api/auth/session as a bearer header, same-origin.
    const exchange = server.fetchCalls[0];
    expect(exchange.path).toBe(contract.endpoints.auth_session);
    expect(exchange.init.method).toBe("POST");
    expect(exchange.init.credentials).toBe("same-origin");
    expect(exchange.headers.authorization).toBe(`Bearer ${server.token}`);
    expect(exchange.init.body).toBeUndefined();

    // 2. Only then was the socket opened, at /ws, authenticated by the cookie alone.
    expect(server.sockets).toHaveLength(1);
    expect(server.sockets[0].url).toBe("ws://127.0.0.1:8787/ws");
    expect(transport.socketUrl).toBe("ws://127.0.0.1:8787/ws");
    expect(transport.status).toEqual({ state: "connected", channel: "ws" });

    // 3. The token appears in no URL and in no message after the exchange.
    for (const socket of server.sockets) {
      expect(socket.url).not.toContain(server.token);
      expect(socket.url).not.toContain("token");
      expect(socket.url).not.toContain("?");
      for (const frame of socket.sent) expect(frame).not.toContain(server.token);
    }
    for (const call of server.fetchCalls) {
      expect(call.url).not.toContain(server.token);
      expect(call.url).not.toContain("?");
    }
    for (const call of server.fetchCalls.slice(1)) {
      expect(call.headers.authorization).toBeUndefined();
      expect(JSON.stringify(call.body)).not.toContain(server.token);
      expect(call.init.credentials).toBe("same-origin");
    }
  });
});

describe("POST /api/auth/session", () => {
  const exchangeCase = (name: string) => {
    const found = contract.cases.find((entry) => entry.name === name);
    if (!found) throw new Error(`auth contract case ${name} is missing`);
    return found;
  };

  it("sends the bearer header form of the contract (exchange_bearer_header)", async () => {
    const server = new FakeServe();
    const expected = exchangeCase("exchange_bearer_header");
    await exchangeToken(server.token, { fetch: server.fetch, baseUrl: server.pageUrl });

    const call = server.fetchCalls[0];
    expect(call.init.method).toBe(expected.request.method);
    expect(call.path).toBe(expected.request.path);
    expect(call.headers.authorization).toBe(
      expected.request.headers.Authorization.replace("{token}", server.token),
    );
    expect(call.init.body ?? null).toBe(expected.request.body);
    expect(server.hasCookie).toBe(expected.expect.set_cookie);
  });

  it("sends the JSON body form of the contract (exchange_json_token)", async () => {
    const server = new FakeServe();
    const expected = exchangeCase("exchange_json_token");
    await exchangeToken(server.token, {
      fetch: server.fetch,
      baseUrl: server.pageUrl,
      via: "json",
    });

    const call = server.fetchCalls[0];
    expect(call.path).toBe(expected.request.path);
    expect(call.headers["content-type"]).toBe(expected.request.headers["Content-Type"]);
    expect(call.headers.authorization).toBeUndefined();
    expect(call.body).toEqual(
      JSON.parse(JSON.stringify(expected.request.body).replace("{token}", server.token)),
    );
    expect(server.hasCookie).toBe(true);
  });

  it("supports the JSON form through the transport option", async () => {
    const server = new FakeServe();
    const transport = createTransport(server, { tokenVia: "json" });
    await transport.authenticate(server.token);
    expect(server.fetchCalls[0].body).toEqual({ token: server.token });
    expect(transport.status.state).toBe("connected");
  });

  it("rejects an invalid token with 401 and opens no socket (exchange_invalid_token)", async () => {
    const server = new FakeServe();
    const transport = createTransport(server);
    const error = await transport.authenticate("wrong-token").catch((reason: unknown) => reason);

    expect(error).toBeInstanceOf(TransportError);
    expect((error as TransportError).kind).toBe("unauthenticated");
    expect((error as TransportError).status).toBe(
      exchangeCase("exchange_invalid_token").expect.status,
    );
    expect(server.hasCookie).toBe(false);
    expect(server.sockets).toHaveLength(0);
  });

  it("refuses to send an empty token", async () => {
    const server = new FakeServe();
    await expect(
      exchangeToken("   ", { fetch: server.fetch, baseUrl: server.pageUrl }),
    ).rejects.toMatchObject({ kind: "unauthenticated" });
    expect(server.fetchCalls).toHaveLength(0);
  });
});

describe("connection", () => {
  it("probes with the contract's rpc_probe and reports unauthenticated without a cookie", async () => {
    const server = new FakeServe();
    const transport = createTransport(server);
    const statuses: ConnectionStatus[] = [];
    transport.onStatus((status) => statuses.push(status));

    const error = await transport.connect().catch((reason: unknown) => reason);

    expect((error as TransportError).kind).toBe("unauthenticated");
    expect(transport.status.state).toBe("unauthenticated");
    expect(statuses.map((status) => status.state)).toEqual(["connecting", "unauthenticated"]);
    // rpc_without_credentials: the probe is a plain session.info POST and got 401.
    const probe = server.fetchCalls[0];
    expect(probe.path).toBe(contract.endpoints.rpc);
    expect(probe.headers["content-type"]).toBe("application/json");
    const { id: _id, ...sent } = probe.body as Record<string, unknown>;
    const { id: _probeId, ...expected } = contract.rpc_probe.request;
    expect(sent).toEqual(expected);
    // No cookie, so no WebSocket was even attempted.
    expect(server.sockets).toHaveLength(0);
  });

  it("reuses an existing session cookie without asking for a token", async () => {
    const server = new FakeServe();
    server.hasCookie = true;
    const transport = createTransport(server);
    await transport.connect();
    expect(transport.status).toEqual({ state: "connected", channel: "ws" });
    expect(server.fetchCalls.every((call) => call.path === "/api/rpc")).toBe(true);
  });

  it("reports a protocol version it does not speak", async () => {
    const server = new FakeServe();
    server.hasCookie = true;
    const original = server.fetch;
    const transport = createTransport(server, {
      fetch: (async (input: RequestInfo | URL, init?: RequestInit) => {
        const response = await original(input, init);
        const body = (await response.json()) as { id: unknown; result: Record<string, unknown> };
        return new Response(
          JSON.stringify(ok(body.id as string, { ...body.result, protocol_version: "2.0" })),
          { status: 200 },
        );
      }) as typeof fetch,
    });
    await expect(transport.connect()).rejects.toMatchObject({ kind: "protocol" });
    expect(transport.status.state).toBe("error");
    expect(server.sockets).toHaveLength(0);
  });

  it("falls back to HTTP requests and event polling when the upgrade is blocked", async () => {
    const server = new FakeServe();
    server.wsUp = false;
    server.holdLongPolls = true;
    const transport = createTransport(server, { reconnect: false });
    const events: SessionEvent[] = [];
    transport.onEvent((event) => events.push(event));

    await transport.authenticate(server.token);
    await flush();

    expect(transport.status.state).toBe("connected");
    expect(transport.status.channel).toBe("http");
    server.respond = (request) => ok(request.id, { requested: false, request_id: null });
    await expect(transport.request("session.cancel")).resolves.toEqual({
      requested: false,
      request_id: null,
    });
    expect(server.userFrames.at(-1)?.channel).toBe("http");

    // Events still arrive, long-polled over HTTP.
    server.record({ seq: 1, request_id: "r1", kind: "output", data: { text: "polled\n" } });
    await flush();
    expect(events).toEqual([
      { seq: 1, request_id: "r1", kind: "output", data: { text: "polled\n" } },
    ]);
    const poll = server.frames.find((frame) => frame.request.method === "events.poll");
    expect(poll?.channel).toBe("http");
    expect(poll?.request.params).toMatchObject({ after: 0 });
  });

  it("reconnects after the socket drops and catches up on missed events", async () => {
    const { server, transport } = await connected();
    const events: SessionEvent[] = [];
    const statuses: string[] = [];
    transport.onEvent((event) => events.push(event));
    transport.onStatus((status) => statuses.push(status.state));

    server.push({ seq: 1, request_id: "a", kind: "output", data: { text: "one\n" } });
    server.dropSockets();
    expect(transport.status.state).toBe("reconnecting");
    // Produced while the socket was down: only the catch-up poll can deliver these.
    server.record({ seq: 2, request_id: "a", kind: "output", data: { text: "two\n" } });
    server.record({ seq: 3, request_id: "a", kind: "error", data: { rc: 199, message: "x" } });

    await vi.waitFor(() => {
      expect(transport.status).toEqual({ state: "connected", channel: "ws" });
    });
    await flush();

    expect(statuses).toContain("reconnecting");
    expect(server.sockets).toHaveLength(2);
    expect(server.sockets[1].url).toBe("ws://127.0.0.1:8787/ws");
    expect(events.map((event) => event.seq)).toEqual([1, 2, 3]);
    const catchUp = server.frames.filter((frame) => frame.request.method === "events.poll").at(-1);
    expect(catchUp?.request.params).toMatchObject({ after: 1 });
  });

  it("reads a replacement session from its first event (old cursor 38, new event 1)", async () => {
    const { server, transport } = await connected();
    const events: SessionEvent[] = [];
    const sessions: string[] = [];
    transport.onEvent((event) => events.push(event));
    transport.onSessionChange((sessionId) => sessions.push(sessionId));
    expect(transport.sessionId).toBe("session-1");

    for (let seq = 1; seq <= 38; seq += 1) {
      server.push({ seq, request_id: "old", kind: "output", data: { text: `old ${seq}\n` } });
    }
    expect(events).toHaveLength(38);

    // `rustata serve` is restarted: a new session, whose events count from 1 again.
    server.restart("session-2");
    expect(transport.status.state).toBe("reconnecting");
    // Its first event happens before the socket is back: only the catch-up poll can deliver it.
    server.record({ seq: 1, request_id: "new", kind: "output", data: { text: "new 1\n" } });

    await vi.waitFor(() => {
      expect(transport.status).toEqual({ state: "connected", channel: "ws" });
    });
    await flush();

    expect(transport.sessionId).toBe("session-2");
    expect(sessions).toEqual(["session-2"]);
    // Not discarded as "already seen" by the cursor of the session that is gone.
    expect(events.slice(38)).toEqual([
      { seq: 1, request_id: "new", kind: "output", data: { text: "new 1\n" } },
    ]);
    const catchUp = server.frames.filter((frame) => frame.request.method === "events.poll").at(-1);
    expect(catchUp?.request.params).toMatchObject({ after: 0 });

    // Pushed events of the new session are taken from where it is, not from 38.
    server.push({ seq: 2, request_id: "new", kind: "output", data: { text: "new 2\n" } });
    expect(events.map((event) => event.seq).slice(38)).toEqual([1, 2]);
  });

  it("keeps its cursor across a reconnect to the same session", async () => {
    const { server, transport } = await connected();
    const events: SessionEvent[] = [];
    const sessions: string[] = [];
    transport.onEvent((event) => events.push(event));
    transport.onSessionChange((sessionId) => sessions.push(sessionId));
    for (let seq = 1; seq <= 38; seq += 1) {
      server.push({ seq, request_id: "a", kind: "output", data: { text: `${seq}\n` } });
    }

    server.dropSockets();
    await vi.waitFor(() => {
      expect(transport.status).toEqual({ state: "connected", channel: "ws" });
    });
    await flush();

    expect(transport.sessionId).toBe("session-1");
    expect(sessions).toEqual([]);
    // Nothing is replayed: the catch-up asks for what follows 38.
    expect(events).toHaveLength(38);
    const catchUp = server.frames.filter((frame) => frame.request.method === "events.poll").at(-1);
    expect(catchUp?.request.params).toMatchObject({ after: 38 });
  });

  it("drops the old cursor when HTTP polling finds a replacement session", async () => {
    const server = new FakeServe();
    server.wsUp = false;
    const transport = createTransport(server);
    const events: SessionEvent[] = [];
    transport.onEvent((event) => events.push(event));
    await transport.authenticate(server.token);
    await flush();
    expect(transport.status).toMatchObject({ state: "connected", channel: "http" });

    server.record({ seq: 38, request_id: "old", kind: "output", data: { text: "old\n" } });
    await vi.waitFor(() => expect(events.map((event) => event.seq)).toEqual([38]));

    // The restart replaces the session; the next reconnect probe is how the transport learns.
    server.restart("session-2");
    server.record({ seq: 1, request_id: "new", kind: "output", data: { text: "new\n" } });

    await vi.waitFor(() => expect(transport.sessionId).toBe("session-2"));
    await vi.waitFor(() =>
      expect(events.map((event) => [event.seq, event.request_id])).toEqual([
        [38, "old"],
        [1, "new"],
      ]),
    );
  });

  it("asks for the token again when the session expires", async () => {
    const { server, transport } = await connected();
    server.hasCookie = false;
    server.dropSockets();
    await vi.waitFor(() => {
      expect(transport.status.state).toBe("unauthenticated");
    });
    expect(transport.status.detail).toMatch(/expired/i);

    await transport.authenticate(server.token);
    expect(transport.status).toEqual({ state: "connected", channel: "ws" });
  });

  it("keeps retrying while the server is unreachable", async () => {
    const { server, transport } = await connected();
    server.httpUp = false;
    server.dropSockets();
    await flush(4);
    expect(transport.status.state).toBe("reconnecting");
    expect(transport.status.attempt).toBeGreaterThanOrEqual(1);

    server.httpUp = true;
    await vi.waitFor(() => {
      expect(transport.status.state).toBe("connected");
    });
  });

  it("rejects requests that were in flight when the socket dropped", async () => {
    const { server, transport } = await connected();
    server.respond = () => undefined;
    const pending = transport.request("session.eval", { code: "sleep 100000" });
    await flush(1);
    server.dropSockets();
    await expect(pending).rejects.toMatchObject({ kind: "closed" });
  });

  it("closes cleanly", async () => {
    const { server, transport } = await connected();
    transport.close();
    expect(transport.status.state).toBe("closed");
    expect(server.openSockets).toHaveLength(0);
    await expect(transport.request("session.info")).rejects.toMatchObject({ kind: "closed" });
  });
});

describe("wire fixtures over the WebSocket", () => {
  for (const { file, fixture } of rpcFixtures()) {
    it(`${file}: request/response correlation and decoding`, async () => {
      const { server, transport, backend } = await connected();
      // A null response id cannot be correlated on a socket; those run over HTTP below.
      const replayed = await replayRaw(
        transport,
        backend,
        fixture,
        (step) => step.response.id !== null,
      );
      expect(replayed).toBeGreaterThan(0);
      expect(server.userFrames.every((frame) => frame.channel === "ws")).toBe(true);
    });
  }
});

describe("wire fixtures over the HTTP fallback", () => {
  for (const { file, fixture } of rpcFixtures()) {
    it(`${file}: POST /api/rpc with the session cookie`, async () => {
      const server = new FakeServe();
      server.wsUp = false;
      server.holdLongPolls = true;
      const transport = createTransport(server, { reconnect: false });
      await transport.authenticate(server.token);
      await flush();
      const backend: ReplayBackend = {
        setResponder: (responder) => server.script(responder),
        userFrames: () => server.userFrames,
      };

      const replayed = await replayRaw(transport, backend, fixture);
      expect(replayed).toBeGreaterThan(0);
      expect(server.userFrames.every((frame) => frame.channel === "http")).toBe(true);
      const rpcCalls = server.fetchCalls.filter((call) => call.path === "/api/rpc");
      for (const call of rpcCalls) {
        expect(call.init.method).toBe("POST");
        expect(call.init.credentials).toBe("same-origin");
        expect(call.headers["content-type"]).toBe("application/json");
        expect(call.headers.authorization).toBeUndefined();
      }
    });
  }

  it("decodes envelope errors whose id is null (parse error, batch, missing id)", async () => {
    const errors = loadFixture<RpcFixture>("errors.json");
    const nullId = errors.steps.filter((step) => step.response.id === null);
    expect(nullId.map((step) => step.name)).toEqual([
      "parse_error",
      "batch_rejected",
      "missing_id",
    ]);
    const server = new FakeServe();
    server.wsUp = false;
    const transport = createTransport(server, { reconnect: false });
    await transport.authenticate(server.token);

    for (const step of nullId) {
      server.script((request) => responseFor(step, request.id));
      const rpc = await transport.request("session.info").catch((reason: unknown) => reason);
      expect(rpc).toBeInstanceOf(RpcError);
      expect(
        mismatch(step.response.error, {
          code: (rpc as RpcError).code,
          message: (rpc as RpcError).message,
        }),
        step.name,
      ).toBeNull();
    }
  });

  it("ignores socket frames it cannot correlate instead of failing a pending request", async () => {
    const { server, transport } = await connected();
    const errors = loadFixture<RpcFixture>("errors.json");
    const parseError = errors.steps.find((step) => step.name === "parse_error") as FixtureStep;
    let release: (() => void) | undefined;
    server.respond = (request) =>
      new Promise((resolve) => {
        release = () => resolve(ok(request.id, { fine: true }));
      });
    const pending = transport.request("session.inspect");
    await flush(1);
    server.openSockets[0].receive(materialize(parseError.response));
    server.openSockets[0].receive("not json at all");
    server.openSockets[0].receive({ jsonrpc: "2.0", id: "someone-else", result: 1 });
    release?.();
    await expect(pending).resolves.toEqual({ fine: true });
  });
});

describe("typed client conformance", () => {
  it("emits every method and parameter name exactly as the fixtures spell them", async () => {
    const { transport, backend } = await connected();
    const covered = new Set<string>();
    for (const { fixture } of rpcFixtures()) {
      for (const method of await replayTyped(transport, backend, fixture)) covered.add(method);
    }
    // session.info is pinned by the auth contract's rpc_probe.
    const client = new RustataClient(transport);
    backend.setResponder((request) => ({
      ...(materialize(contract.rpc_probe.response) as Record<string, unknown>),
      id: request.id,
    }));
    const info = await client.info();
    const { id: _id, ...probe } = backend.userFrames().at(-1)!.request;
    const { id: _probeId, ...expectedProbe } = contract.rpc_probe.request;
    expect(probe).toEqual(expectedProbe);
    expect(mismatch(contract.rpc_probe.response.result, info)).toBeNull();
    covered.add("session.info");

    expect([...covered].sort()).toEqual([...METHODS]);
  });

  it("sends value_labels and esample for the data browser, verbatim", async () => {
    const { server, transport } = await connected();
    const fixture = loadFixture<RpcFixture>("dataset_page.json");
    const client = new RustataClient(transport);

    const labelled = fixture.steps[0];
    server.respond = (request) => responseFor(labelled, request.id);
    await client.datasetPage({ offset: 0, limit: 10, esample: true });
    expect(server.userFrames.at(-1)?.request.params).toEqual(labelled.request?.params);

    const unlabelled = fixture.steps[1];
    server.respond = (request) => responseFor(unlabelled, request.id);
    await client.datasetPage({ offset: 1, limit: 2, vars: ["s", "b"], value_labels: false });
    expect(server.userFrames.at(-1)?.request.params).toEqual(unlabelled.request?.params);
  });

  it("never asks for a page above the 500-row limit", async () => {
    const { server, transport } = await connected();
    const client = new RustataClient(transport);
    const before = server.userFrames.length;
    await expect(client.datasetPage({ limit: 501 })).rejects.toBeInstanceOf(RangeError);
    await expect(client.datasetPage({ limit: 0 })).rejects.toBeInstanceOf(RangeError);
    expect(server.userFrames).toHaveLength(before);
  });
});

describe("events", () => {
  const pollEvents = (file: string, stepName: string): SessionEvent[] => {
    const step = loadFixture<RpcFixture>(file).steps.find((entry) => entry.name === stepName);
    const batch = materialize(step?.response.result) as EventBatch;
    return batch.events;
  };

  it("dispatches pushed event envelopes of every kind, in order, exactly once", async () => {
    const { server, transport } = await connected();
    const received: SessionEvent[] = [];
    transport.onEvent((event) => received.push(event));

    const output = pollEvents("events.json", "poll_first_page"); // output x2
    const rest = pollEvents("events.json", "poll_rest"); // output, state_changed, error
    const cancelled = pollEvents("session_cancel.json", "cancelled_event_recorded").map(
      (event, index) => ({ ...event, seq: 6 + index }),
    );
    const plot = pollEvents("plot_spec.json", "plot_added_event").map((event) => ({
      ...event,
      seq: 9,
    }));
    const all = [...output, ...rest, ...cancelled, ...plot];

    for (const event of all) server.push(event);
    // Replays and stale frames are ignored.
    server.openSockets[0].receive({
      jsonrpc: "2.0",
      method: "event",
      params: { protocol_version: "1.0", ...all[0] },
    });
    await flush(1);

    expect(received).toEqual(all);
    expect(new Set(received.map((event) => event.kind))).toEqual(
      new Set(["output", "state_changed", "error", "cancelled", "plot_added"]),
    );
    const added = received.find((event) => event.kind === "plot_added");
    expect(added?.kind === "plot_added" && added.data.plot.layers[0].palette_slot).toBe(0);
  });

  it("starts after the events that predate the client", async () => {
    const server = new FakeServe();
    server.record({ seq: 1, request_id: null, kind: "output", data: { text: "old\n" } });
    const transport = createTransport(server);
    const received: SessionEvent[] = [];
    transport.onEvent((event) => received.push(event));
    await transport.authenticate(server.token);
    await flush();
    expect(received).toEqual([]);

    server.push({ seq: 2, request_id: null, kind: "output", data: { text: "new\n" } });
    expect(received.map((event) => event.seq)).toEqual([2]);
  });

  it("reports a gap when the server evicted events before they were read", async () => {
    const { server, transport } = await connected();
    const gaps = vi.fn();
    transport.onGap(gaps);
    server.dropNextPoll = true;
    server.dropSockets();
    await vi.waitFor(() => {
      expect(transport.status.state).toBe("connected");
    });
    await flush();
    expect(gaps).toHaveBeenCalledTimes(1);
  });
});

describe("session.cancel", () => {
  it("interrupts a running request out of band (session_cancel.json)", async () => {
    const fixture = loadFixture<RpcFixture>("session_cancel.json");
    const running = fixture.steps.find((step) => step.cancel_after_ms !== undefined) as FixtureStep;
    const { server, transport } = await connected();
    const client = new RustataClient(transport);

    let finish: (() => void) | undefined;
    let evalId: unknown;
    server.respond = (request, channel) => {
      if (request.method === "session.cancel") {
        expect(channel).toBe("http");
        const response = responseFor(
          { name: "cancel", response: running.cancel_response! },
          request.id,
        );
        (response.result as CancelResult).request_id = evalId as string;
        queueMicrotask(() => finish?.());
        return response;
      }
      evalId = request.id;
      return new Promise((resolve) => {
        finish = () => resolve(responseFor(running, request.id));
      });
    };

    const pending = client.eval((running.request?.params as { code: string }).code);
    await flush(1);
    const evalFrame = server.userFrames.at(-1);
    expect(evalFrame?.channel).toBe("ws");
    expect(evalFrame?.request.params).toEqual(running.request?.params);

    // The cancel travels on its own HTTP request while the eval is still pending on the socket.
    const cancelled = await client.cancel();
    expect(cancelled).toEqual({ requested: true, request_id: evalId });
    const cancelFrame = server.userFrames.at(-1);
    expect(cancelFrame?.request.method).toBe("session.cancel");
    expect("params" in (cancelFrame?.request ?? {})).toBe(false);
    expectEnvelope(cancelFrame!.request);
    expect(cancelFrame?.request.id).not.toBe(evalId);

    const result: ExecResult = await pending;
    expect(mismatch(running.response.result, result)).toBeNull();
    expect(result.cancelled).toBe(true);
    expect(result.error).toEqual({ rc: 1, message: "--Break--", command: "mata" });
  });

  it("is a no-op result when the session is idle", async () => {
    const fixture = loadFixture<RpcFixture>("session_cancel.json");
    const idle = fixture.steps[0];
    const { server, transport } = await connected();
    server.respond = (request) => responseFor(idle, request.id);
    await expect(transport.cancel()).resolves.toEqual(idle.response.result);
  });

  it("falls back to the socket when the HTTP channel fails", async () => {
    const { server, transport } = await connected();
    const original = server.fetch;
    let failHttp = false;
    const flaky = createTransport(server, {
      fetch: ((input: RequestInfo | URL, init?: RequestInit) =>
        failHttp ? Promise.reject(new TypeError("Failed to fetch")) : original(input, init)) as typeof fetch,
    });
    transport.close();
    await flaky.connect();
    await flush();
    failHttp = true;
    server.respond = (request) => ok(request.id, { requested: true, request_id: "x" });
    await expect(flaky.cancel()).resolves.toEqual({ requested: true, request_id: "x" });
    expect(server.userFrames.at(-1)?.channel).toBe("ws");
  });
});

describe("size limits", () => {
  it("refuses a message over the 1 MiB WebSocket limit before sending it", async () => {
    const { server, transport } = await connected();
    const before = server.userFrames.length;
    const content = "x".repeat(contract.limits.max_ws_message_bytes + 1);
    await expect(
      transport.request("files.write_do", { path: "big.do", content }),
    ).rejects.toMatchObject({ kind: "too_large" });
    expect(server.userFrames).toHaveLength(before);
    expect(transport.status.state).toBe("connected");
  });

  it("counts UTF-8 bytes, not characters", async () => {
    const { transport } = await connected();
    // 400k three-byte characters: under the limit by length, over it by bytes.
    const content = "€".repeat(400_000);
    await expect(
      transport.request("files.write_do", { path: "euro.do", content }),
    ).rejects.toMatchObject({ kind: "too_large" });
  });

  it("maps HTTP 413 and WebSocket close 1009 to too_large", async () => {
    const server = new FakeServe();
    server.hasCookie = true;
    server.wsUp = false;
    let status = 200;
    const original = server.fetch;
    const transport = createTransport(server, {
      reconnect: false,
      fetch: ((input: RequestInfo | URL, init?: RequestInit) =>
        status === 200
          ? original(input, init)
          : Promise.resolve(new Response(null, { status }))) as typeof fetch,
    });
    await transport.connect();
    status = 413;
    await expect(transport.request("session.inspect")).rejects.toMatchObject({
      kind: "too_large",
      status: 413,
    });
    status = 403;
    await expect(transport.request("session.inspect")).rejects.toMatchObject({
      kind: "forbidden",
      status: 403,
    });

    const { server: live, transport: socketTransport } = await connected();
    live.respond = () => undefined;
    const pending = socketTransport.request("session.inspect");
    await flush(1);
    live.dropSockets(contract.limits.ws_close_message_too_big);
    await expect(pending).rejects.toMatchObject({ kind: "too_large" });
  });
});
