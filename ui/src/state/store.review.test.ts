/**
 * Regressions of the workbench store: a reconnect into another
 * session, a cancel that missed, the transcript on the desktop whichever of event and reply
 * arrives first, files the desktop shell asks to open while the session is busy, saves that
 * finish after the do-file was replaced, unsaved changes, and commands of other clients.
 */

import { afterEach, describe, expect, it, vi } from "vitest";

import { TAURI_EVENT_NAME, TAURI_OPEN_FILE_EVENT } from "../protocol/tauri";
import type { ExecResult, RpcId, SessionEvent } from "../protocol/types";
import { flush, notification } from "../test/fakeServe";
import {
  RpcFailure,
  deferred,
  execResult,
  fixtureResult,
  fixtureSession,
  interrupted,
} from "../test/session";
import {
  connectedDesktopWorkbench,
  connectedWorkbench,
  createDesktopWorkbench,
  disposeWorkbenches,
  type DesktopWorkbench,
} from "../test/workbench";
import { STARTER_DO, transcriptOf } from "./store";

afterEach(() => {
  disposeWorkbenches();
});

const output = (seq: number, requestId: RpcId, text: string): SessionEvent => ({
  seq,
  request_id: requestId,
  kind: "output",
  data: { text },
});

const stateChanged = (seq: number, requestId: RpcId): SessionEvent =>
  ({
    seq,
    request_id: requestId,
    kind: "state_changed",
    data: {
      changes: ["dataset"],
      dataset_revision: 9,
      structural_revision: 2,
      n_obs: 3,
      n_vars: 3,
      estimation_generation: 0,
      working_directory: ".",
    },
  }) as SessionEvent;

const opened = (path: string) => ({ path, n_obs: 74, n_vars: 12 });

describe("a reconnect into another session (P1 #9)", () => {
  it("drops what was read from the old session and reads the new one from its first event", async () => {
    const { store, server, script, transport } = await connectedWorkbench();
    expect(store.getState().sessionId).toBe("session-1");
    expect(transport.sessionId).toBe("session-1");

    // The old session got as far as event 38.
    for (let seq = 1; seq <= 38; seq += 1) server.push(output(seq, "old-1", `old ${seq}\n`));
    await flush();
    const oldMeta = store.getState().meta;
    expect(oldMeta).not.toBeNull();
    const metas = script.calls("dataset.meta").length;
    const seen: Array<{ sessionId: string | null; meta: unknown }> = [];
    store.subscribe(() => {
      const { sessionId, meta } = store.getState();
      seen.push({ sessionId, meta });
    });

    // `rustata serve` restarts: same schema, same revisions, another session, events from 1.
    server.restart("session-2");
    server.record(output(1, "new-1", "from session 2\n"));

    await vi.waitFor(() => expect(store.getState().sessionId).toBe("session-2"));
    await vi.waitFor(() => expect(store.getState().meta).not.toBeNull());
    await flush();

    // The dataset description was dropped with the session, never carried into the new one...
    const inNew = seen.filter((item) => item.sessionId === "session-2");
    expect(inNew[0].meta).toBeNull();
    expect(inNew.some((item) => item.meta === oldMeta)).toBe(false);
    // ...and read again from the new session.
    expect(script.calls("dataset.meta").length).toBeGreaterThan(metas);
    expect(store.getState().session?.session_id).toBe("session-2");

    // Event 1 of the new session is not lost behind the old cursor (38).
    const entry = store.getState().entries.find((item) => item.requestId === "new-1");
    expect(entry).toMatchObject({ status: "running", output: "from session 2\n" });
    // Nothing of the session that is gone is still shown as running.
    const old = store.getState().entries.find((item) => item.requestId === "old-1");
    expect(old?.status).toBe("ok");
    expect(old?.output.endsWith("old 38\n")).toBe(true);
  });

  it("keeps everything across a reconnect into the same session", async () => {
    const { store, server, script } = await connectedWorkbench();
    await flush();
    const seen: Array<string | null> = [];
    store.subscribe(() => seen.push(store.getState().sessionId));

    server.dropSockets();
    await vi.waitFor(() => expect(store.getState().connection.state).toBe("reconnecting"));
    await vi.waitFor(() => expect(store.getState().connection.state).toBe("connected"));
    await flush();

    expect(new Set(seen)).toEqual(new Set(["session-1"]));
    expect(store.getState().meta).not.toBeNull();
    expect(script.calls("dataset.meta").length).toBeGreaterThan(0);
  });

  it("the desktop session keeps one identity", async () => {
    const desk = await connectedDesktopWorkbench();
    expect(desk.transport.sessionId).toBe("session-1");
    expect(desk.store.getState().sessionId).toBe("session-1");
  });
});

describe("a cancel that missed (P1 #18)", () => {
  it("leaves Cancel usable after requested: false, and the retry interrupts the command", async () => {
    const script = fixtureSession();
    const gate = deferred<ExecResult>();
    script.on("session.eval", () => gate.promise);
    // The first cancel arrives before the session started on the eval: nothing to interrupt.
    const replies: object[] = [{ requested: false, request_id: null }];
    script.on(
      "session.cancel",
      () =>
        replies.shift() ?? {
          requested: true,
          request_id: store.getState().running?.requestId ?? null,
        },
    );
    const { store } = await connectedWorkbench(script);
    const done = store.run("sleep 60000", "console");
    await vi.waitFor(() => expect(script.calls("session.eval")).toHaveLength(1));

    const first = store.cancel();
    // While the cancel is on its way, it shows as requested.
    expect(store.getState().running?.cancelRequested).toBe(true);
    await first;
    expect(script.calls("session.cancel")).toHaveLength(1);
    // It interrupted nothing and the command is still running: Cancel works again.
    expect(store.getState().running).toMatchObject({ cancelRequested: false });
    expect(store.getState().entries[0].status).toBe("running");
    expect(store.getState().banner).toBeNull();

    await store.cancel();
    expect(script.calls("session.cancel")).toHaveLength(2);
    expect(store.getState().running?.cancelRequested).toBe(true);

    gate.resolve(fixtureResult<ExecResult>("session_cancel.json", "cancel_mata_infinite_loop"));
    await done;
    expect(store.getState().entries[0]).toMatchObject({ status: "cancelled", rc: 1 });
    expect(store.getState().running).toBeNull();
  });

  it("does not take the interruption of another request for its own", async () => {
    const script = fixtureSession();
    const gate = deferred<ExecResult>();
    script.on("session.eval", () => gate.promise);
    // Another client's command was executing; ours is still waiting behind it.
    script.on("session.cancel", () => ({ requested: true, request_id: "other-client-4" }));
    const { store } = await connectedWorkbench(script);
    const done = store.run("sleep 60000", "console");
    await vi.waitFor(() => expect(store.getState().running).not.toBeNull());

    await store.cancel();
    expect(store.getState().running).toMatchObject({ cancelRequested: false });

    gate.resolve(execResult());
    await done;
  });

  it("leaves Cancel usable when the cancel request itself fails", async () => {
    const script = fixtureSession();
    const gate = deferred<ExecResult>();
    script.on("session.eval", () => gate.promise);
    script.on("session.cancel", () => {
      throw new RpcFailure(-32603, "internal error");
    });
    const { store } = await connectedWorkbench(script);
    const done = store.run("sleep 60000", "console");
    await vi.waitFor(() => expect(store.getState().running).not.toBeNull());

    await store.cancel();
    expect(store.getState().running).toMatchObject({ cancelRequested: false });
    expect(store.getState().banner).toMatchObject({ tone: "error", message: "internal error" });

    gate.resolve(execResult());
    await done;
  });

  it("only the newest cancel's reply decides", async () => {
    const script = fixtureSession();
    const gate = deferred<ExecResult>();
    script.on("session.eval", () => gate.promise);
    const slow = deferred<object>();
    let calls = 0;
    script.on("session.cancel", () => {
      calls += 1;
      return calls === 1
        ? slow.promise
        : { requested: true, request_id: store.getState().running?.requestId ?? null };
    });
    const { store } = await connectedWorkbench(script);
    const done = store.run("sleep 60000", "console");
    await vi.waitFor(() => expect(store.getState().running).not.toBeNull());

    const first = store.cancel();
    await store.cancel();
    expect(store.getState().running?.cancelRequested).toBe(true);
    // The first cancel's "nothing to interrupt" arrives last: the second one did interrupt.
    slow.resolve({ requested: false, request_id: null });
    await first;
    expect(store.getState().running?.cancelRequested).toBe(true);

    gate.resolve(execResult());
    await done;
  });

  it("does not take the interruption of a task of the shell (no request id) for its own", async () => {
    const script = fixtureSession();
    const gate = deferred<ExecResult>();
    script.on("session.eval", () => gate.promise);
    // The session was busy with work that has no request id; ours is still waiting behind it.
    const replies: object[] = [{ requested: true, request_id: null }];
    script.on("session.cancel", (params, request) => replies.shift() ?? interrupted(script)(params, request));
    const { store } = await connectedWorkbench(script);
    const done = store.run("sleep 60000", "console");
    await vi.waitFor(() => expect(store.getState().running).not.toBeNull());

    await store.cancel();
    expect(store.getState().running).toMatchObject({ cancelRequested: false });

    // Once the session is on our command, the reply names it.
    await store.cancel();
    expect(store.getState().running?.cancelRequested).toBe(true);
    gate.resolve(execResult());
    await done;
  });
});

describe("the transcript on the desktop, whichever arrives first (P1 #19)", () => {
  const emit = (desk: DesktopWorkbench, event: SessionEvent) =>
    desk.tauri.emit(TAURI_EVENT_NAME, notification(event));
  const entries = (desk: DesktopWorkbench) => desk.store.getState().entries;

  it("event before reply: the output is shown once", async () => {
    const script = fixtureSession();
    const gate = deferred<ExecResult>();
    script.on("session.eval", () => gate.promise);
    const desk = await connectedDesktopWorkbench(script);
    const done = desk.store.run("display 1+1", "console");
    await vi.waitFor(() => expect(script.calls("session.eval")).toHaveLength(1));
    const id = desk.store.getState().running!.requestId;

    emit(desk, output(1, id, "2\n"));
    await flush();
    expect(entries(desk)[0]).toMatchObject({ status: "running", output: "2\n" });

    gate.resolve(execResult({ output: "2\n" }));
    await done;
    await flush();
    expect(entries(desk)).toHaveLength(1);
    expect(entries(desk)[0]).toMatchObject({ status: "ok", output: "2\n" });
  });

  it("reply before event: the output is shown once", async () => {
    const script = fixtureSession();
    script.on("session.eval", () => execResult({ output: "2\n" }));
    const desk = await connectedDesktopWorkbench(script);

    await desk.store.run("display 1+1", "console");
    expect(entries(desk)[0]).toMatchObject({ status: "ok", output: "2\n" });
    const id = entries(desk)[0].requestId;

    // The same text, streamed: it reaches the webview after the invoke already resolved.
    emit(desk, output(1, id, "2\n"));
    await flush();
    expect(entries(desk)).toHaveLength(1);
    expect(entries(desk)[0]).toMatchObject({ status: "ok", output: "2\n" });
  });

  it("the reply between two pieces of the stream: each line once", async () => {
    const script = fixtureSession();
    const gate = deferred<ExecResult>();
    script.on("session.eval", () => gate.promise);
    const desk = await connectedDesktopWorkbench(script);
    const done = desk.store.run("display 1\ndisplay 2", "console");
    await vi.waitFor(() => expect(script.calls("session.eval")).toHaveLength(1));
    const id = desk.store.getState().running!.requestId;

    emit(desk, output(1, id, "1\n"));
    await flush();
    gate.resolve(execResult({ output: "1\n2\n" }));
    await done;
    emit(desk, output(2, id, "2\n"));
    await flush();

    expect(entries(desk)[0]).toMatchObject({ status: "ok", output: "1\n2\n" });
  });

  it("a truncated reply is completed by the stream, before or after it", async () => {
    const script = fixtureSession();
    script.on("session.eval", () => execResult({ output: "a long", output_truncated: true }));
    const desk = await connectedDesktopWorkbench(script);

    await desk.store.run("list", "console");
    expect(entries(desk)[0]).toMatchObject({ output: "a long", outputTruncated: true });
    const id = entries(desk)[0].requestId;

    emit(desk, output(1, id, "a long "));
    emit(desk, output(2, id, "transcript\n"));
    await flush();
    expect(entries(desk)[0]).toMatchObject({
      status: "ok",
      output: "a long transcript\n",
      outputTruncated: true,
    });
  });

  it("a late event of a cleared command does not come back as another client's", async () => {
    const script = fixtureSession();
    script.on("session.eval", () => execResult({ output: "2\n" }));
    const desk = await connectedDesktopWorkbench(script);
    await desk.store.run("display 1+1", "console");
    const id = entries(desk)[0].requestId;
    desk.store.clearResults();
    expect(entries(desk)).toEqual([]);

    emit(desk, output(1, id, "2\n"));
    await flush();
    expect(entries(desk)).toEqual([]);
  });

  it("an opened dataset reads the same in both orders", async () => {
    const script = fixtureSession();
    const gate = deferred<object>();
    script.on("files.open_dta", () => gate.promise);
    const desk = await connectedDesktopWorkbench(script);

    // Event first.
    const first = desk.store.openDta("a.dta");
    await vi.waitFor(() => expect(script.calls("files.open_dta")).toHaveLength(1));
    emit(desk, output(1, desk.store.getState().running!.requestId, "(1978 automobile data)\n"));
    await flush();
    gate.resolve(opened("a.dta"));
    await first;

    // Reply first.
    script.on("files.open_dta", () => opened("a.dta"));
    await desk.store.openDta("a.dta");
    emit(desk, output(2, entries(desk)[1].requestId, "(1978 automobile data)\n"));
    await flush();

    expect(entries(desk).map((entry) => entry.output)).toEqual([
      "(1978 automobile data)\n",
      "(1978 automobile data)\n",
    ]);
  });

  it("transcriptOf: a complete reply is the transcript, an incomplete one only a floor", () => {
    expect(transcriptOf({ streamed: "2\n", reply: null })).toBe("2\n");
    expect(transcriptOf({ streamed: "2\n", reply: { output: "2\n", complete: true } })).toBe("2\n");
    expect(transcriptOf({ streamed: "", reply: { output: "2\n", complete: true } })).toBe("2\n");
    expect(transcriptOf({ streamed: "a", reply: { output: "a long", complete: false } })).toBe(
      "a long",
    );
    expect(
      transcriptOf({ streamed: "a long transcript\n", reply: { output: "a long", complete: false } }),
    ).toBe("a long transcript\n");
  });
});

describe("files the desktop shell asks to open (P1 #20)", () => {
  const openCalls = (desk: DesktopWorkbench) =>
    desk.script.calls("files.open_dta").map((request) => (request.params as { path: string }).path);

  it("two deliveries back to back are opened one after the other, in order", async () => {
    const script = fixtureSession();
    const gates = [deferred<object>(), deferred<object>()];
    script.on("files.open_dta", () => gates[script.calls("files.open_dta").length - 1].promise);
    const desk = await connectedDesktopWorkbench(script);

    desk.tauri.emit(TAURI_OPEN_FILE_EVENT, { path: "a.dta" });
    desk.tauri.emit(TAURI_OPEN_FILE_EVENT, { path: "b.dta" });
    await vi.waitFor(() => expect(openCalls(desk)).toEqual(["a.dta"]));
    await flush();
    // b.dta waits for a.dta; it is not refused with "A command is still running".
    expect(openCalls(desk)).toEqual(["a.dta"]);
    expect(desk.store.getState().banner).toBeNull();

    gates[0].resolve(opened("a.dta"));
    await vi.waitFor(() => expect(openCalls(desk)).toEqual(["a.dta", "b.dta"]));
    gates[1].resolve(opened("b.dta"));
    await vi.waitFor(() => expect(desk.store.getState().running).toBeNull());
    await flush();

    expect(
      desk.store.getState().entries.map((entry) => [entry.code, entry.status]),
    ).toEqual([
      ['use "a.dta", clear', "ok"],
      ['use "b.dta", clear', "ok"],
    ]);
    expect(desk.store.getState().banner).toBeNull();
  });

  it("every file handed over at launch is opened, in order", async () => {
    const script = fixtureSession();
    script.on("files.open_dta", (params) => opened(String(params.path)));
    const desk = createDesktopWorkbench(script);
    desk.tauri.pendingOpenFiles = [{ path: "one.dta" }, { path: "two.dta" }, "three.dta"];

    await desk.store.start();
    await vi.waitFor(() => expect(openCalls(desk)).toEqual(["one.dta", "two.dta", "three.dta"]));
    await vi.waitFor(() => expect(desk.store.getState().running).toBeNull());
    await flush();

    const loads = desk.store.getState().entries.filter((entry) => entry.code.startsWith("use "));
    expect(loads.map((entry) => [entry.code, entry.status])).toEqual([
      ['use "one.dta", clear', "ok"],
      ['use "two.dta", clear', "ok"],
      ['use "three.dta", clear', "ok"],
    ]);
    expect(desk.store.getState().banner).toBeNull();
  });

  it("a file that arrives while a command runs is opened when the command is over", async () => {
    const script = fixtureSession();
    const gate = deferred<ExecResult>();
    script.on("session.eval", () => gate.promise);
    const desk = await connectedDesktopWorkbench(script);
    const done = desk.store.run("regress y x", "console");
    await vi.waitFor(() => expect(script.calls("session.eval")).toHaveLength(1));

    desk.tauri.emit(TAURI_OPEN_FILE_EVENT, { path: "late.dta" });
    await flush();
    expect(openCalls(desk)).toEqual([]);
    expect(desk.store.getState().banner).toBeNull();

    gate.resolve(execResult());
    await done;
    await vi.waitFor(() => expect(openCalls(desk)).toEqual(["late.dta"]));
    await vi.waitFor(() => expect(desk.store.getState().running).toBeNull());
  });

  it("a failed open does not hold up the files behind it", async () => {
    const script = fixtureSession();
    script.on("files.open_dta", (params) => {
      if (params.path === "broken.dta") throw new RpcFailure(-32002, "file broken.dta not found", { rc: 601 });
      return opened(String(params.path));
    });
    const desk = await connectedDesktopWorkbench(script);

    desk.tauri.emit(TAURI_OPEN_FILE_EVENT, { path: "broken.dta" });
    desk.tauri.emit(TAURI_OPEN_FILE_EVENT, { path: "good.dta" });
    await vi.waitFor(() => expect(openCalls(desk)).toEqual(["broken.dta", "good.dta"]));
    await vi.waitFor(() => expect(desk.store.getState().running).toBeNull());

    expect(desk.store.getState().entries.map((entry) => entry.status)).toEqual(["error", "ok"]);
  });

  it("a do-file waits for the answer about unsaved changes, and so does what is behind it", async () => {
    const script = fixtureSession();
    script.on("files.open_dta", (params) => opened(String(params.path)));
    const desk = await connectedDesktopWorkbench(script);
    desk.store.setDocText("display 1 // not saved\n");

    desk.tauri.emit(TAURI_OPEN_FILE_EVENT, { path: "analysis.do" });
    desk.tauri.emit(TAURI_OPEN_FILE_EVENT, { path: "after.dta" });
    await flush();
    expect(desk.store.getState().discardPrompt).toEqual({
      next: { kind: "open", path: "analysis.do" },
      saving: false,
    });
    expect(script.calls("files.read_do")).toHaveLength(0);
    expect(openCalls(desk)).toEqual([]);
    expect(desk.store.getState().doc.text).toBe("display 1 // not saved\n");

    await desk.store.confirmDiscard();
    expect(desk.store.getState().doc).toMatchObject({ path: "analysis.do", text: "display 2+2\n" });
    await vi.waitFor(() => expect(openCalls(desk)).toEqual(["after.dta"]));
    await vi.waitFor(() => expect(desk.store.getState().running).toBeNull());
  });
});

describe("a save that finishes late (P1 #21)", () => {
  it("does not name or clean the do-file that New started meanwhile", async () => {
    const script = fixtureSession();
    const gate = deferred<object>();
    script.on("files.write_do", () => gate.promise);
    const { store } = await connectedWorkbench(script);
    store.setDocText("display 1\n");

    const saving = store.saveDoc("first.do");
    await vi.waitFor(() => expect(script.calls("files.write_do")).toHaveLength(1));
    // New while the save is on its way (the text is in flight: the user gives the buffer up).
    expect(store.newDoc({ discard: true })).toBe(true);
    store.setDocText("display 2\n");
    const fresh = store.getState().doc;

    gate.resolve({ path: "first.do", bytes: 10 });
    expect(await saving).toBe(true);

    // The new do-file is still untitled and still unsaved: the reply was about the old one.
    expect(store.getState().doc).toEqual(fresh);
    expect(store.getState().doc).toMatchObject({
      path: null,
      text: "display 2\n",
      savedText: "",
    });
    // Saving it now asks for a name instead of overwriting first.do.
    expect(await store.saveDoc()).toBe(false);
    expect(script.calls("files.write_do")).toHaveLength(1);
  });

  it("does not name or clean the do-file that Open loaded meanwhile", async () => {
    const script = fixtureSession();
    const gate = deferred<object>();
    script.on("files.write_do", () => gate.promise);
    const { store } = await connectedWorkbench(script);
    store.setDocText("display 1\n");

    const saving = store.saveDoc("first.do");
    await vi.waitFor(() => expect(script.calls("files.write_do")).toHaveLength(1));
    expect(await store.openDo("analysis.do", { discard: true })).toBe(true);

    gate.resolve({ path: "first.do", bytes: 10 });
    await saving;
    expect(store.getState().doc).toMatchObject({
      path: "analysis.do",
      text: "display 2+2\n",
      savedText: "display 2+2\n",
    });
  });

  it("keeps text typed while the save was on its way unsaved", async () => {
    const script = fixtureSession();
    const gate = deferred<object>();
    script.on("files.write_do", () => gate.promise);
    const { store } = await connectedWorkbench(script);
    await store.openDo("analysis.do");
    store.setDocText("display 3\n");

    const saving = store.saveDoc();
    await vi.waitFor(() => expect(script.calls("files.write_do")).toHaveLength(1));
    store.setDocText("display 3\ndisplay 4\n");
    gate.resolve({ path: "analysis.do", bytes: 10 });
    await saving;

    expect(store.getState().doc).toMatchObject({
      path: "analysis.do",
      text: "display 3\ndisplay 4\n",
      savedText: "display 3\n",
    });
  });

  it("of two saves of one do-file, the later one says what is on disk", async () => {
    const script = fixtureSession();
    const gates = [deferred<object>(), deferred<object>()];
    script.on("files.write_do", () => gates[script.calls("files.write_do").length - 1].promise);
    const { store } = await connectedWorkbench(script);
    await store.openDo("analysis.do");

    store.setDocText("one\n");
    const first = store.saveDoc();
    store.setDocText("one\ntwo\n");
    const second = store.saveDoc();
    await vi.waitFor(() => expect(script.calls("files.write_do")).toHaveLength(1));
    await flush();
    // The later save is not sent while the earlier one is being written: sent together, the
    // two could finish in either order (Review #2 P1 #1, `store.review2.test.ts`).
    expect(script.calls("files.write_do")).toHaveLength(1);

    gates[0].resolve({ path: "analysis.do", bytes: 4 });
    await first;
    expect(store.getState().doc).toMatchObject({ text: "one\ntwo\n", savedText: "one\n" });
    await vi.waitFor(() => expect(script.calls("files.write_do")).toHaveLength(2));
    gates[1].resolve({ path: "analysis.do", bytes: 8 });
    await second;

    expect(store.getState().doc).toMatchObject({ text: "one\ntwo\n", savedText: "one\ntwo\n" });
  });
});

describe("unsaved changes are never replaced unasked (P1 #21)", () => {
  it("New asks first; Cancel keeps the text, Discard replaces it", async () => {
    const { store } = await connectedWorkbench();
    store.setDocText("display 1 // not saved\n");
    const dirty = store.getState().doc;

    expect(store.newDoc()).toBe(false);
    expect(store.getState().discardPrompt).toEqual({ next: { kind: "new" }, saving: false });
    expect(store.getState().doc).toBe(dirty);

    store.cancelDiscard();
    expect(store.getState().discardPrompt).toBeNull();
    expect(store.getState().doc).toBe(dirty);

    expect(store.newDoc()).toBe(false);
    expect(await store.confirmDiscard()).toBe(true);
    expect(store.getState().discardPrompt).toBeNull();
    expect(store.getState().doc).toEqual({
      path: null,
      text: "",
      savedText: "",
      loadId: dirty.loadId + 1,
    });
  });

  it("Open asks first; nothing is read or replaced until the answer", async () => {
    const { store, script } = await connectedWorkbench();
    store.setDocText("display 1 // not saved\n");
    const dirty = store.getState().doc;

    expect(await store.openDo("analysis.do")).toBe(false);
    expect(store.getState().discardPrompt).toEqual({
      next: { kind: "open", path: "analysis.do" },
      saving: false,
    });
    expect(script.calls("files.read_do")).toHaveLength(0);
    expect(store.getState().doc).toBe(dirty);

    store.cancelDiscard();
    expect(store.getState().doc).toBe(dirty);
    expect(script.calls("files.read_do")).toHaveLength(0);

    // The file list asks the same question.
    await store.openEntry({ path: "analysis.do", kind: "file", extension: "do" });
    expect(store.getState().discardPrompt?.next).toEqual({ kind: "open", path: "analysis.do" });
    expect(store.getState().doc).toBe(dirty);

    expect(await store.confirmDiscard()).toBe(true);
    expect(store.getState().discardPrompt).toBeNull();
    expect(store.getState().doc).toMatchObject({
      path: "analysis.do",
      text: "display 2+2\n",
      savedText: "display 2+2\n",
    });
  });

  it("a do-file without unsaved changes is replaced without a question", async () => {
    const { store } = await connectedWorkbench();
    expect(store.getState().doc.text).toBe(STARTER_DO);
    expect(await store.openDo("analysis.do")).toBe(true);
    expect(store.getState().discardPrompt).toBeNull();
    expect(store.newDoc()).toBe(true);
    expect(store.getState().discardPrompt).toBeNull();
  });

  it("Save & Continue writes the do-file, then carries on", async () => {
    const { store, script } = await connectedWorkbench();
    await store.openDo("analysis.do");
    store.setDocText("display 3+3\n");

    expect(store.newDoc()).toBe(false);
    expect(await store.saveAndContinue()).toBe(true);

    expect(script.calls("files.write_do").at(-1)?.params).toEqual({
      path: "analysis.do",
      content: "display 3+3\n",
    });
    expect(store.getState().discardPrompt).toBeNull();
    expect(store.getState().doc).toMatchObject({ path: null, text: "", savedText: "" });
  });

  it("Save & Continue replaces nothing when the save fails", async () => {
    const script = fixtureSession();
    script.on("files.write_do", () => {
      throw new RpcFailure(-32002, "permission denied", { rc: 608 });
    });
    const { store } = await connectedWorkbench(script);
    await store.openDo("analysis.do");
    store.setDocText("display 3+3\n");
    const dirty = store.getState().doc;

    expect(await store.openDo("analysis.do")).toBe(false);
    const saving = store.saveAndContinue();
    expect(store.getState().discardPrompt).toMatchObject({ saving: true });
    expect(await saving).toBe(false);

    expect(store.getState().doc).toBe(dirty);
    expect(store.getState().discardPrompt).toBeNull();
    expect(store.getState().banner).toMatchObject({ tone: "error", rc: 608 });
    expect(script.calls("files.read_do")).toHaveLength(1);
  });

  it("Save & Continue is not offered to a do-file that was never named", async () => {
    const { store, script } = await connectedWorkbench();
    store.setDocText("display 1\n");
    expect(store.newDoc()).toBe(false);
    expect(await store.saveAndContinue()).toBe(false);
    expect(script.calls("files.write_do")).toHaveLength(0);
    expect(store.getState().discardPrompt).toEqual({ next: { kind: "new" }, saving: false });
    expect(store.getState().doc.text).toBe("display 1\n");
  });

  it("text typed while the file was being read is asked about, not replaced", async () => {
    const script = fixtureSession();
    const gate = deferred<object>();
    script.on("files.read_do", () => gate.promise);
    const { store } = await connectedWorkbench(script);

    const opening = store.openDo("analysis.do");
    await vi.waitFor(() => expect(script.calls("files.read_do")).toHaveLength(1));
    store.setDocText("typed in the meantime\n");
    gate.resolve({ path: "analysis.do", content: "display 2+2\n", bytes: 12, lossy: false });

    expect(await opening).toBe(false);
    expect(store.getState().doc.text).toBe("typed in the meantime\n");
    expect(store.getState().discardPrompt?.next).toEqual({ kind: "open", path: "analysis.do" });
  });

  it("only the newest of New and Open is carried out", async () => {
    const script = fixtureSession();
    const gate = deferred<object>();
    script.on("files.read_do", () => gate.promise);
    const { store } = await connectedWorkbench(script);

    const opening = store.openDo("analysis.do");
    await vi.waitFor(() => expect(script.calls("files.read_do")).toHaveLength(1));
    expect(store.newDoc()).toBe(true);
    store.setDocText("the new do-file\n");
    gate.resolve({ path: "analysis.do", content: "display 2+2\n", bytes: 12, lossy: false });

    expect(await opening).toBe(false);
    expect(store.getState().doc).toMatchObject({ path: null, text: "the new do-file\n" });
    expect(store.getState().discardPrompt).toBeNull();
  });
});

describe("commands of other clients do not stay running (P2 #3)", () => {
  const external = (store: { getState(): { entries: Array<{ requestId: RpcId; status: string }> } }, id: string) =>
    store.getState().entries.find((entry) => entry.requestId === id);

  it("state_changed of the command settles its entry", async () => {
    const { store, server } = await connectedWorkbench();
    server.push(output(1, "other-7", "from afar\n"));
    await flush();
    expect(external(store, "other-7")?.status).toBe("running");

    server.push(stateChanged(2, "other-7"));
    await flush();
    expect(external(store, "other-7")).toMatchObject({ status: "ok", rc: null });
    expect(external(store, "other-7")).toHaveProperty("durationMs", expect.any(Number));
  });

  it("an event of the next request settles the one before it", async () => {
    const { store, server } = await connectedWorkbench();
    server.push(output(1, "other-7", "first\n"));
    server.push(output(2, "other-8", "second\n"));
    await flush();
    expect(external(store, "other-7")).toMatchObject({ status: "ok", output: "first\n" });
    expect(external(store, "other-8")).toMatchObject({ status: "running", output: "second\n" });
  });

  it("an error or a cancellation reported after that still decides the status", async () => {
    const { store, server } = await connectedWorkbench();
    server.push(output(1, "other-7", "x\n"));
    server.push(stateChanged(2, "other-7"));
    await flush();
    expect(external(store, "other-7")?.status).toBe("ok");

    server.push({ seq: 3, request_id: "other-7", kind: "cancelled", data: { rc: 1, message: "--Break--" } });
    await flush();
    expect(external(store, "other-7")).toMatchObject({ status: "cancelled", rc: 1 });
  });

  it("asks the session when a command ends without any event", async () => {
    const { store, server } = await connectedWorkbench(undefined, { externalProbeMs: 5 });
    const infos = () => server.frames.filter((frame) => frame.request.method === "session.info").length;

    // Still executing: the entry stays running however often the session is asked.
    server.executing = "other-7";
    server.push(output(1, "other-7", "display only\n"));
    await flush();
    const before = infos();
    await vi.waitFor(() => expect(infos()).toBeGreaterThan(before + 1));
    expect(external(store, "other-7")?.status).toBe("running");

    // Over, with nothing to say about it: `session.info` is how the workbench finds out.
    server.executing = null;
    await vi.waitFor(() => expect(external(store, "other-7")?.status).toBe("ok"));
    // And then it stops asking.
    await flush();
    const settled = infos();
    await new Promise((resolve) => setTimeout(resolve, 40));
    expect(infos()).toBe(settled);
  });

  it("the reply to our own command settles what ran before it", async () => {
    const script = fixtureSession();
    const gate = deferred<ExecResult>();
    script.on("session.eval", () => gate.promise);
    const { store, server } = await connectedWorkbench(script, { externalProbeMs: 60_000 });
    server.push(output(1, "other-7", "ahead of us\n"));
    await flush();

    const done = store.run("display 1", "console");
    await vi.waitFor(() => expect(script.calls("session.eval")).toHaveLength(1));
    expect(external(store, "other-7")?.status).toBe("running");
    gate.resolve(execResult());
    await done;

    expect(external(store, "other-7")?.status).toBe("ok");
    expect(store.getState().entries.at(-1)).toMatchObject({ source: "console", status: "ok" });
  });

  it("a reconnect settles what ended while the connection was down", async () => {
    const { store, server } = await connectedWorkbench(undefined, { externalProbeMs: 60_000 });
    server.push(output(1, "other-7", "going\n"));
    await flush();
    expect(external(store, "other-7")?.status).toBe("running");

    server.dropSockets();
    await vi.waitFor(() => expect(store.getState().connection.state).toBe("connected"));
    await vi.waitFor(() => expect(external(store, "other-7")?.status).toBe("ok"));
  });

  it("our own running command is never settled by events", async () => {
    const script = fixtureSession();
    const gate = deferred<ExecResult>();
    script.on("session.eval", () => gate.promise);
    const { store, server } = await connectedWorkbench(script, { externalProbeMs: 5 });
    const done = store.run("sleep 60000", "console");
    await vi.waitFor(() => expect(store.getState().running).not.toBeNull());
    const id = store.getState().running!.requestId;

    server.push(output(1, id, "working\n"));
    server.push(stateChanged(2, id));
    server.push(output(3, "other-9", "someone else\n"));
    await flush();
    await new Promise((resolve) => setTimeout(resolve, 30));
    expect(store.getState().entries[0]).toMatchObject({ requestId: id, status: "running" });

    gate.resolve(execResult());
    await done;
  });
});
