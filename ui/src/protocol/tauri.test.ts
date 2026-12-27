import { readFileSync } from "node:fs";
import { dirname, resolve } from "node:path";
import { fileURLToPath } from "node:url";

import { afterEach, describe, expect, it } from "vitest";

import { FakeTauri, flush, notification, ok } from "../test/fakeServe";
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
import { RustataClient } from "./client";
import { METHODS } from "./constants";
import {
  TAURI_EVENT_NAME,
  TAURI_MENU_ACTION_EVENT,
  TAURI_MENU_STATE_COMMAND,
  TAURI_OPEN_FILE_EVENT,
  TAURI_PENDING_OPEN_FILES_COMMAND,
  TAURI_RPC_COMMAND,
  TAURI_UPDATE_EVENT,
  TAURI_QUIT_COMMAND,
  TAURI_UPDATE_AUTOMATIC_COMMAND,
  TAURI_UPDATE_RESTART_COMMAND,
  TAURI_UPDATE_START_COMMAND,
  TAURI_UPDATE_STATE_COMMAND,
  TauriIpcTransport,
  isTauriRuntime,
  parseMenuAction,
  parseOpenFile,
  parseUpdate,
} from "./tauri";
import {
  RpcError,
  type AppUpdate,
  type MenuActionEvent,
  type MenuState,
  type OpenFileRequest,
} from "./transport";
import type { CancelResult, EventBatch, ExecResult, SessionEvent } from "./types";

const transports: TauriIpcTransport[] = [];

/** A report in which no two neighbouring fields agree, so a swapped name cannot hide. */
const MENU_STATE: MenuState = {
  connected: true,
  running: true,
  canSave: false,
  unsaved: false,
  dataChanged: true,
  docEmpty: false,
  hasEstimates: true,
  hasEsample: true,
  valueLabels: false,
  esampleHighlight: true,
  theme: "dark",
};

/** A file of this repository, by its path from the repository root. */
const repoFile = (path: string) =>
  readFileSync(resolve(dirname(fileURLToPath(import.meta.url)), "../../..", path), "utf8");

async function connected(setup?: (tauri: FakeTauri) => void): Promise<{
  tauri: FakeTauri;
  transport: TauriIpcTransport;
  backend: ReplayBackend;
}> {
  const tauri = new FakeTauri();
  setup?.(tauri);
  const transport = new TauriIpcTransport({ api: tauri.api });
  transports.push(transport);
  await transport.connect();
  const backend: ReplayBackend = {
    setResponder: (responder) => tauri.script(responder),
    userFrames: () => tauri.userFrames,
  };
  return { tauri, transport, backend };
}

afterEach(() => {
  for (const transport of transports.splice(0)) transport.close();
});

describe("TauriIpcTransport: IPC contract", () => {
  it("pins the command and event names the desktop shell implements", () => {
    expect(TAURI_RPC_COMMAND).toBe("rustata_rpc");
    expect(TAURI_EVENT_NAME).toBe("rustata://event");
    expect(TAURI_OPEN_FILE_EVENT).toBe("rustata://open-file");
    expect(TAURI_PENDING_OPEN_FILES_COMMAND).toBe("rustata_pending_open_files");
    expect(TAURI_MENU_ACTION_EVENT).toBe("rustata://menu-action");
    expect(TAURI_MENU_STATE_COMMAND).toBe("rustata_menu_state");
    expect(TAURI_QUIT_COMMAND).toBe("rustata_quit");
    // Tauri v2 event names allow only alphanumerics, `-`, `/`, `:` and `_`.
    expect(TAURI_UPDATE_EVENT).toBe("rustata://update");
    expect(TAURI_UPDATE_STATE_COMMAND).toBe("rustata_update_state");
    expect(TAURI_UPDATE_START_COMMAND).toBe("rustata_update_start");
    expect(TAURI_UPDATE_RESTART_COMMAND).toBe("rustata_update_restart");
    expect(TAURI_UPDATE_AUTOMATIC_COMMAND).toBe("rustata_update_automatic");
    for (const name of [
      TAURI_EVENT_NAME,
      TAURI_OPEN_FILE_EVENT,
      TAURI_MENU_ACTION_EVENT,
      TAURI_UPDATE_EVENT,
    ]) {
      expect(name).toMatch(/^[A-Za-z0-9\-/:_]+$/);
    }
  });

  it("connects by listening first, then probing session.info through invoke", async () => {
    const { tauri, transport } = await connected();

    expect(transport.kind).toBe("tauri");
    expect(transport.status).toEqual({ state: "connected", channel: "ipc" });
    expect([...tauri.listeners.keys()].sort()).toEqual([
      TAURI_EVENT_NAME,
      TAURI_MENU_ACTION_EVENT,
      TAURI_OPEN_FILE_EVENT,
      TAURI_UPDATE_EVENT,
    ]);
    // Connecting reports nothing by itself: the workbench decides when the menu has news.
    expect(tauri.invocations.map((call) => call.command)).not.toContain(TAURI_MENU_STATE_COMMAND);

    const probe = tauri.invocations[0];
    expect(probe.command).toBe(TAURI_RPC_COMMAND);
    expect(Object.keys(probe.args ?? {})).toEqual(["request"]);
    const request = probe.args?.request as Record<string, unknown>;
    expect(request.method).toBe("session.info");
    expectEnvelope(request as never);
  });

  it("accepts responses encoded as JSON text", async () => {
    const { tauri, transport } = await connected((fake) => {
      fake.respondWithText = true;
    });
    tauri.respond = (request) => ok(request.id, { requested: false, request_id: null });
    await expect(transport.cancel()).resolves.toEqual({ requested: false, request_id: null });
  });

  it("reports a shell that speaks another protocol version", async () => {
    const tauri = new FakeTauri();
    tauri.script((request) => ok(request.id, { protocol_version: "2.0" }));
    const transport = new TauriIpcTransport({ api: tauri.api });
    transports.push(transport);
    await expect(transport.connect()).rejects.toMatchObject({ kind: "protocol" });
    expect(transport.status.state).toBe("error");
  });

  it("surfaces a failed invoke as a transport error", async () => {
    const { tauri, transport } = await connected();
    tauri.api.invoke = () => Promise.reject("ipc channel closed");
    await expect(transport.request("session.inspect")).rejects.toMatchObject({
      name: "TransportError",
      kind: "network",
    });
  });

  it("honours custom command and event names", async () => {
    const tauri = new FakeTauri();
    const calls: string[] = [];
    const transport = new TauriIpcTransport({
      api: {
        invoke: (command, args) => {
          calls.push(command);
          return tauri.api.invoke(command === "custom_rpc" ? "rustata_rpc" : command, args);
        },
        listen: tauri.api.listen,
      },
      rpcCommand: "custom_rpc",
      eventName: "custom://event",
      openFileEvent: "custom://open",
      menuActionEvent: "custom://menu",
      menuStateCommand: "custom_menu_state",
    });
    transports.push(transport);
    await transport.connect();
    expect(calls[0]).toBe("custom_rpc");
    expect([...tauri.listeners.keys()].sort()).toEqual([
      "custom://event",
      "custom://menu",
      "custom://open",
      TAURI_UPDATE_EVENT,
    ]);
    await transport.reportMenuState(MENU_STATE);
    expect(calls.at(-1)).toBe("custom_menu_state");
  });

  describe("updates of the app", () => {
    const UPDATE: AppUpdate = {
      phase: "available",
      version: "0.2.0-beta.7",
      current: "0.2.0-beta.6",
      percent: null,
      installs: true,
      error: null,
      automatic: true,
      off: null,
    };

    it("passes on what the shell knew at startup, then every change", async () => {
      const { tauri, transport } = await connected((fake) => {
        fake.update = UPDATE;
      });
      await flush();
      const seen: AppUpdate[] = [];
      const stop = transport.onUpdate((update) => seen.push(update));
      const downloading: AppUpdate = { ...UPDATE, phase: "downloading", percent: 42 };
      tauri.emit(TAURI_UPDATE_EVENT, downloading);
      tauri.emit(TAURI_UPDATE_EVENT, { phase: "later" });
      stop();
      tauri.emit(TAURI_UPDATE_EVENT, UPDATE);
      expect(seen).toEqual([UPDATE, downloading]);
    });

    it("never replaces an event by an older answer", async () => {
      const tauri = new FakeTauri();
      let answer: (value: unknown) => void = () => {};
      tauri.update = new Promise((resolve) => {
        answer = resolve;
      });
      const transport = new TauriIpcTransport({ api: tauri.api });
      transports.push(transport);
      await transport.connect();
      const seen: Array<AppUpdate["phase"]> = [];
      transport.onUpdate((update) => seen.push(update.phase));
      tauri.emit(TAURI_UPDATE_EVENT, { ...UPDATE, phase: "ready" });
      answer(UPDATE);
      await flush();
      expect(seen).toEqual(["ready"]);
    });

    it("connects to a shell that predates updates", async () => {
      const { transport } = await connected();
      const listener = () => expect.unreachable();
      transport.onUpdate(listener);
      await flush();
      expect(transport.status.state).toBe("connected");
    });

    it("rejects with the shell's own reason", async () => {
      const { transport } = await connected((fake) => {
        fake.onUpdateRestart = () => Promise.reject("A command is still running.");
      });
      await expect(transport.startUpdate()).resolves.toBeNull();
      await expect(transport.restartToUpdate()).rejects.toThrow("A command is still running.");
    });

    it("reads objects and JSON text, and nothing else", () => {
      expect(parseUpdate(UPDATE)).toEqual(UPDATE);
      expect(parseUpdate(JSON.stringify(UPDATE))).toEqual(UPDATE);
      for (const wrong of [null, "", "{", 3, {}, { phase: "ready" }, { ...UPDATE, phase: "x" }]) {
        expect(parseUpdate(wrong)).toBeNull();
      }
    });
  });

  it("detects the Tauri runtime", () => {
    expect(isTauriRuntime({})).toBe(false);
    expect(isTauriRuntime({ __TAURI_INTERNALS__: {} })).toBe(true);
  });
});

describe("TauriIpcTransport: wire fixtures over invoke", () => {
  for (const { file, fixture } of rpcFixtures()) {
    it(`${file}: request envelopes and decoding`, async () => {
      const { tauri, transport, backend } = await connected();
      const replayed = await replayRaw(transport, backend, fixture);
      expect(replayed).toBeGreaterThan(0);
      for (const call of tauri.invocations) {
        if (call.command !== TAURI_RPC_COMMAND) continue;
        expect(Object.keys(call.args ?? {})).toEqual(["request"]);
      }
    });
  }

  it("decodes envelope errors whose id is null", async () => {
    const { tauri, transport } = await connected();
    const errors = loadFixture<RpcFixture>("errors.json");
    for (const step of errors.steps.filter((entry) => entry.response.id === null)) {
      tauri.script((request) => responseFor(step, request.id));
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

  it("emits every method and parameter name exactly as the fixtures spell them", async () => {
    const { transport, backend } = await connected();
    const covered = new Set<string>(["session.info"]); // exercised by connect()
    for (const { fixture } of rpcFixtures()) {
      for (const method of await replayTyped(transport, backend, fixture)) covered.add(method);
    }
    expect([...covered].sort()).toEqual([...METHODS]);
  });
});

describe("TauriIpcTransport: events", () => {
  const pollEvents = (file: string, stepName: string): SessionEvent[] => {
    const step = loadFixture<RpcFixture>(file).steps.find((entry) => entry.name === stepName);
    return (materialize(step?.response.result) as EventBatch).events;
  };

  it("dispatches the rustata-protocol notification envelope for every event kind", async () => {
    const { tauri, transport } = await connected();
    const received: SessionEvent[] = [];
    transport.onEvent((event) => received.push(event));

    const all = [
      ...pollEvents("events.json", "poll_first_page"),
      ...pollEvents("events.json", "poll_rest"),
      ...pollEvents("session_cancel.json", "cancelled_event_recorded")
        .slice(0, 1)
        .map((event) => ({ ...event, seq: 6 })),
      ...pollEvents("plot_spec.json", "plot_added_event").map((event) => ({ ...event, seq: 7 })),
    ];
    for (const event of all) tauri.emit(TAURI_EVENT_NAME, notification(event));
    // A replayed envelope is ignored.
    tauri.emit(TAURI_EVENT_NAME, notification(all[0]));

    expect(received).toEqual(all);
    expect(new Set(received.map((event) => event.kind))).toEqual(
      new Set(["output", "state_changed", "error", "cancelled", "plot_added"]),
    );
  });

  it("accepts bare events and JSON text payloads", async () => {
    const { tauri, transport } = await connected();
    const received: SessionEvent[] = [];
    transport.onEvent((event) => received.push(event));
    tauri.emit(TAURI_EVENT_NAME, {
      seq: 1,
      request_id: "a",
      kind: "output",
      data: { text: "bare\n" },
    });
    tauri.emit(
      TAURI_EVENT_NAME,
      JSON.stringify(
        notification({ seq: 2, request_id: "a", kind: "output", data: { text: "text\n" } }),
      ),
    );
    tauri.emit(TAURI_EVENT_NAME, { nonsense: true });
    tauri.emit(TAURI_EVENT_NAME, "{broken");
    expect(received.map((event) => event.seq)).toEqual([1, 2]);
  });

  it("stops listening when closed", async () => {
    const { tauri, transport } = await connected();
    const received: SessionEvent[] = [];
    transport.onEvent((event) => received.push(event));
    transport.close();
    tauri.emit(TAURI_EVENT_NAME, notification({
      seq: 1,
      request_id: null,
      kind: "output",
      data: { text: "late\n" },
    }));
    expect(received).toEqual([]);
    expect(transport.status.state).toBe("closed");
  });
});

describe("TauriIpcTransport: session.cancel", () => {
  it("interrupts a running request with an independent invoke (session_cancel.json)", async () => {
    const fixture = loadFixture<RpcFixture>("session_cancel.json");
    const running = fixture.steps.find((step) => step.cancel_after_ms !== undefined) as FixtureStep;
    const { tauri, transport } = await connected();
    const client = new RustataClient(transport);

    let finish: (() => void) | undefined;
    let evalId: unknown;
    tauri.respond = (request) => {
      if (request.method === "session.cancel") {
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
    const cancelled = await client.cancel();
    expect(cancelled).toEqual({ requested: true, request_id: evalId });

    const cancelFrame = tauri.userFrames.at(-1)!.request;
    expect(cancelFrame.method).toBe("session.cancel");
    expect("params" in cancelFrame).toBe(false);
    expectEnvelope(cancelFrame);

    const result: ExecResult = await pending;
    expect(mismatch(running.response.result, result)).toBeNull();
    expect(result.cancelled).toBe(true);
  });
});

describe("TauriIpcTransport: desktop file open", () => {
  it("delivers open-file events for .dta and .do files", async () => {
    const { tauri, transport } = await connected();
    const opened: OpenFileRequest[] = [];
    transport.onOpenFile((file) => opened.push(file));

    tauri.emit(TAURI_OPEN_FILE_EVENT, { path: "data/census.dta" });
    tauri.emit(TAURI_OPEN_FILE_EVENT, { path: "analysis.do", kind: "do" });
    tauri.emit(TAURI_OPEN_FILE_EVENT, "programs/helper.ado");
    tauri.emit(TAURI_OPEN_FILE_EVENT, { path: "notes.txt" });
    tauri.emit(TAURI_OPEN_FILE_EVENT, null);

    expect(opened).toEqual([
      { path: "data/census.dta", kind: "dta" },
      { path: "analysis.do", kind: "do" },
      { path: "programs/helper.ado", kind: "do" },
    ]);
  });

  it("drains files passed at launch and replays them to a late listener", async () => {
    const { transport } = await connected((fake) => {
      fake.pendingOpenFiles = [{ path: "launch.dta" }, "launch.do"];
    });
    const opened: OpenFileRequest[] = [];
    transport.onOpenFile((file) => opened.push(file));
    expect(opened).toEqual([
      { path: "launch.dta", kind: "dta" },
      { path: "launch.do", kind: "do" },
    ]);
  });

  it("delivers a file opened during startup after the files passed at launch", async () => {
    const tauri = new FakeTauri();
    tauri.pendingOpenFiles = [{ path: "launch-1.dta" }, { path: "launch-2.dta" }];
    const transport = new TauriIpcTransport({ api: tauri.api });
    transports.push(transport);
    const opened: OpenFileRequest[] = [];
    transport.onOpenFile((file) => opened.push(file));
    // A double-click lands while the webview is still probing the session.
    tauri.script((request) => {
      if (request.method === "session.info") {
        tauri.emit(TAURI_OPEN_FILE_EVENT, { path: "double-clicked.dta" });
        return ok(request.id, { protocol_version: "1.0", session_id: "desktop" });
      }
      return undefined;
    });

    await transport.connect();
    await flush();

    expect(opened.map((file) => file.path)).toEqual([
      "launch-1.dta",
      "launch-2.dta",
      "double-clicked.dta",
    ]);
    // Later requests are delivered as they come.
    tauri.emit(TAURI_OPEN_FILE_EVENT, { path: "later.dta" });
    expect(opened.at(-1)).toEqual({ path: "later.dta", kind: "dta" });
  });

  it("does not lose a file opened during startup when the shell has no launch queue", async () => {
    const tauri = new FakeTauri();
    const transport = new TauriIpcTransport({ api: tauri.api });
    transports.push(transport);
    const opened: OpenFileRequest[] = [];
    transport.onOpenFile((file) => opened.push(file));
    tauri.script((request) => {
      if (request.method === "session.info") {
        tauri.emit(TAURI_OPEN_FILE_EVENT, { path: "early.dta" });
        return ok(request.id, { protocol_version: "1.0", session_id: "desktop" });
      }
      return undefined;
    });

    await transport.connect();
    await flush();
    expect(opened).toEqual([{ path: "early.dta", kind: "dta" }]);
  });

  it("tolerates a shell without a launch queue", async () => {
    const { tauri, transport } = await connected();
    expect(transport.status.state).toBe("connected");
    expect(
      tauri.invocations.some((call) => call.command === TAURI_PENDING_OPEN_FILES_COMMAND),
    ).toBe(true);
  });

  it("classifies paths by extension", () => {
    expect(parseOpenFile("a/b/C.DTA")).toEqual({ path: "a/b/C.DTA", kind: "dta" });
    expect(parseOpenFile({ path: "x.doh" })).toEqual({ path: "x.doh", kind: "do" });
    expect(parseOpenFile({ path: "" })).toBeNull();
    expect(parseOpenFile({ path: "x.csv" })).toBeNull();
    expect(parseOpenFile(42)).toBeNull();
  });
});

describe("TauriIpcTransport: native menu actions", () => {
  it("delivers rustata://menu-action as { action, checked? }", async () => {
    const { tauri, transport } = await connected();
    const received: MenuActionEvent[] = [];
    transport.onMenuAction((event) => received.push(event));

    tauri.emit(TAURI_MENU_ACTION_EVENT, { action: "run.file" });
    tauri.emit(TAURI_MENU_ACTION_EVENT, { action: "view.value_labels", checked: false });
    tauri.emit(TAURI_MENU_ACTION_EVENT, { action: "view.theme.dark", checked: true });
    // JSON text is accepted, like every other shell payload.
    tauri.emit(TAURI_MENU_ACTION_EVENT, JSON.stringify({ action: "file.save" }));

    expect(received).toEqual([
      { action: "run.file" },
      { action: "view.value_labels", checked: false },
      { action: "view.theme.dark", checked: true },
      { action: "file.save" },
    ]);
    // A plain item has no `checked` key at all, so a handler can tell "absent" from `false`.
    expect("checked" in received[0]).toBe(false);
  });

  it("drops payloads that are not menu actions", async () => {
    const { tauri, transport } = await connected();
    const received: MenuActionEvent[] = [];
    transport.onMenuAction((event) => received.push(event));
    for (const payload of [null, 42, "run.file", "{broken", {}, { action: "" }, { action: 7 }, []]) {
      tauri.emit(TAURI_MENU_ACTION_EVENT, payload);
    }
    expect(received).toEqual([]);

    expect(parseMenuAction({ action: "run.cancel", checked: "yes" })).toEqual({
      action: "run.cancel",
    });
    expect(parseMenuAction({ action: "view.esample", checked: true, extra: 1 })).toEqual({
      action: "view.esample",
      checked: true,
    });
  });

  it("never replays a click nobody was listening for, and stops when unsubscribed or closed", async () => {
    const { tauri, transport } = await connected();
    tauri.emit(TAURI_MENU_ACTION_EVENT, { action: "run.file" });
    const received: MenuActionEvent[] = [];
    const off = transport.onMenuAction((event) => received.push(event));
    expect(received).toEqual([]);

    tauri.emit(TAURI_MENU_ACTION_EVENT, { action: "run.cancel" });
    off();
    tauri.emit(TAURI_MENU_ACTION_EVENT, { action: "run.file" });
    expect(received).toEqual([{ action: "run.cancel" }]);

    transport.onMenuAction((event) => received.push(event));
    transport.close();
    tauri.emit(TAURI_MENU_ACTION_EVENT, { action: "file.save" });
    expect(received).toEqual([{ action: "run.cancel" }]);
  });

  it("uses the shell's own names for the event and the command (commands.rs)", () => {
    const source = repoFile("crates/rustata-app/src/commands.rs");
    const constant = (name: string) =>
      new RegExp(`pub const ${name}: &str = "([^"]+)";`).exec(source)?.[1];
    expect(constant("MENU_ACTION_EVENT")).toBe(TAURI_MENU_ACTION_EVENT);
    expect(constant("MENU_STATE_COMMAND")).toBe(TAURI_MENU_STATE_COMMAND);
  });
});

describe("TauriIpcTransport: rustata_menu_state", () => {
  const reports = (tauri: FakeTauri) =>
    tauri.invocations.filter((call) => call.command === TAURI_MENU_STATE_COMMAND);

  it("invokes rustata_menu_state with { state } in the shell's camelCase field names", async () => {
    const { tauri, transport } = await connected();
    await transport.reportMenuState(MENU_STATE);

    const call = tauri.invocations.at(-1)!;
    expect(call.command).toBe("rustata_menu_state");
    // The command's one argument is named `state`.
    expect(Object.keys(call.args ?? {})).toEqual(["state"]);
    expect(call.args?.state).toEqual({
      connected: true,
      running: true,
      canSave: false,
      unsaved: false,
      dataChanged: true,
      docEmpty: false,
      hasEstimates: true,
      hasEsample: true,
      valueLabels: false,
      esampleHighlight: true,
      theme: "dark",
    });
    expect(tauri.menuStates).toEqual([MENU_STATE]);
  });

  it("sends exactly the fields of MenuState in menu.rs, and its three theme names", async () => {
    const source = repoFile("crates/rustata-app/src/menu.rs");
    const struct =
      /#\[serde\(rename_all = "camelCase"\)\]\s*pub struct MenuState \{([\s\S]*?)\n\}/.exec(source);
    expect(struct, "MenuState is serialized with camelCase field names").not.toBeNull();
    const fields = [...struct![1].matchAll(/^\s*pub (\w+):/gm)].map((match) =>
      match[1].replace(/_(\w)/g, (_, letter: string) => letter.toUpperCase()),
    );
    expect(fields).toHaveLength(11);

    const { tauri, transport } = await connected();
    // Anything else on the object stays in the webview.
    await transport.reportMenuState({ ...MENU_STATE, stray: 1 } as MenuState);
    expect(Object.keys(tauri.menuStates[0] as object)).toEqual(fields);

    // `ThemeChoice` is serialized lower-case: system, light, dark.
    const themes = /pub enum ThemeChoice \{([\s\S]*?)\n\}/.exec(source);
    expect(themes).not.toBeNull();
    const names = [...themes![1].matchAll(/^\s*(\w+),/gm)].map((match) => match[1].toLowerCase());
    expect(names).toEqual(["system", "light", "dark"]);
    for (const theme of ["system", "light", "dark"] as const) {
      await transport.reportMenuState({ ...MENU_STATE, theme });
    }
    expect(tauri.menuStates.slice(1).map((state) => (state as MenuState).theme)).toEqual(names);
  });

  it("sends reports in order, and only the newest of those made while one is in flight", async () => {
    const { tauri, transport } = await connected();
    const invoke = tauri.api.invoke;
    const release: Array<() => void> = [];
    tauri.api.invoke = async (command, args) => {
      if (command === TAURI_MENU_STATE_COMMAND) {
        await new Promise<void>((done) => release.push(done));
      }
      return invoke(command, args);
    };

    const first = transport.reportMenuState({ ...MENU_STATE, running: false });
    void transport.reportMenuState({ ...MENU_STATE, canSave: true });
    const last = transport.reportMenuState({ ...MENU_STATE, theme: "light" });
    expect(release).toHaveLength(1);
    release[0]();
    await flush(1);
    expect(release).toHaveLength(2);
    release[1]();
    await Promise.all([first, last]);

    expect(tauri.menuStates).toEqual([
      { ...MENU_STATE, running: false },
      { ...MENU_STATE, theme: "light" },
    ]);
  });

  it("stops asking a shell that has no rustata_menu_state command", async () => {
    const { tauri, transport } = await connected((fake) => {
      fake.menuStateCommand = "missing";
    });

    await expect(transport.reportMenuState(MENU_STATE)).resolves.toBeUndefined();
    expect(reports(tauri)).toHaveLength(1);
    await expect(
      transport.reportMenuState({ ...MENU_STATE, running: false }),
    ).resolves.toBeUndefined();
    expect(reports(tauri)).toHaveLength(1);

    // Everything else keeps working.
    expect(transport.status.state).toBe("connected");
    tauri.respond = (request) => ok(request.id, { requested: false, request_id: null });
    await expect(transport.cancel()).resolves.toEqual({ requested: false, request_id: null });
  });

  it("stops asking when the shell's capability does not grant the command", async () => {
    const { tauri, transport } = await connected();
    const invoke = tauri.api.invoke;
    let refused = 0;
    tauri.api.invoke = (command, args) => {
      if (command !== TAURI_MENU_STATE_COMMAND) return invoke(command, args);
      refused += 1;
      return Promise.reject("Command rustata_menu_state not allowed by ACL");
    };
    await transport.reportMenuState(MENU_STATE);
    await transport.reportMenuState(MENU_STATE);
    expect(refused).toBe(1);
  });

  it("swallows a passing failure and reports again on the next change", async () => {
    const { tauri, transport } = await connected((fake) => {
      fake.menuStateCommand = "failing";
    });
    await expect(transport.reportMenuState(MENU_STATE)).resolves.toBeUndefined();
    expect(tauri.menuStates).toEqual([]);

    tauri.menuStateCommand = "ok";
    await transport.reportMenuState({ ...MENU_STATE, running: false });
    expect(tauri.menuStates).toEqual([{ ...MENU_STATE, running: false }]);
  });

  it("reports nothing once closed", async () => {
    const { tauri, transport } = await connected();
    transport.close();
    await expect(transport.reportMenuState(MENU_STATE)).resolves.toBeUndefined();
    expect(reports(tauri)).toHaveLength(0);
  });
});
