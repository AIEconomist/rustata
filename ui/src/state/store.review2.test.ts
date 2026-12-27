/**
 * More regressions of the workbench store: two saves of one do-file
 * that reached the disk in the wrong order, a request id of a session that is gone taken for
 * one of the session after it, and a file of the desktop shell lost behind one still being read.
 */

import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import { TAURI_EVENT_NAME, TAURI_OPEN_FILE_EVENT } from "../protocol/tauri";
import type { DoFile, RpcId, SessionEvent } from "../protocol/types";
import { DiskWorkspace } from "../test/diskWorkspace";
import { SESSION_INFO, flush, notification, ok } from "../test/fakeServe";
import {
  RpcFailure,
  deferred,
  fixtureSession,
  type Deferred,
  type SessionScript,
} from "../test/session";
import {
  connectedDesktopWorkbench,
  connectedWorkbench,
  createDesktopWorkbench,
  disposeWorkbenches,
  settled,
  type DesktopWorkbench,
  type Workbench,
} from "../test/workbench";

afterEach(() => {
  disposeWorkbenches();
});

const output = (seq: number, requestId: RpcId, text: string): SessionEvent => ({
  seq,
  request_id: requestId,
  kind: "output",
  data: { text },
});

describe("saves reach the disk in the order they were made (Review #2 P1 #1)", () => {
  let disk: DiskWorkspace;
  beforeEach(() => {
    disk = new DiskWorkspace();
  });
  afterEach(() => {
    disk.dispose();
  });

  /** A session whose do-files are on disk, and whose first write is held until `release()`. */
  const slowFirstWrite = (fate: "written" | "refused" = "written") => {
    const script = fixtureSession();
    disk.serve(script);
    const gate = deferred<void>();
    let writes = 0;
    script.on("files.write_do", async (params) => {
      writes += 1;
      if (writes === 1) {
        await gate.promise;
        if (fate === "refused") throw new RpcFailure(-32002, "permission denied", { rc: 608 });
      }
      return disk.write(String(params.path), String(params.content));
    });
    return { script, release: () => gate.resolve() };
  };

  /** The contents of the `files.write_do` requests sent so far, in order. */
  const sent = (script: SessionScript) =>
    script
      .calls("files.write_do")
      .map((request) => (request.params as { content: string }).content);

  it("the disk and the editor both hold the second of two saves when the first is slow", async () => {
    const { script, release } = slowFirstWrite();
    const { store } = await connectedWorkbench(script);

    store.setDocText("first");
    const first = store.saveDoc("analysis.do");
    store.setDocText("second");
    const second = store.saveDoc("analysis.do");

    // Every chance for the second write to be made, and to finish, ahead of the first.
    await flush();
    const sentAheadOfFirst = sent(script).slice(1);
    release();
    expect(await first).toBe(true);
    expect(await second).toBe(true);

    expect(disk.text("analysis.do")).toBe("second");
    expect(store.getState().doc).toMatchObject({
      path: "analysis.do",
      text: "second",
      savedText: "second",
    });
    // The second write was not sent until the first was over, and they landed in that order.
    expect(sentAheadOfFirst).toEqual([]);
    expect(disk.writes.map((write) => write.content)).toEqual(["first", "second"]);
    expect(store.getState().banner).toBeNull();

    // What the editor calls saved is what a fresh read of the file returns.
    expect(store.newDoc()).toBe(true);
    expect(await store.openDo("analysis.do")).toBe(true);
    expect(store.getState().doc).toMatchObject({ text: "second", savedText: "second" });
  });

  it("Save twice on an open do-file: the same, without naming it again", async () => {
    disk.write("analysis.do", "as opened");
    const { script, release } = slowFirstWrite();
    const { store } = await connectedWorkbench(script);
    expect(await store.openDo("analysis.do")).toBe(true);

    store.setDocText("first");
    const first = store.saveDoc();
    store.setDocText("second");
    const second = store.saveDoc();
    await flush();
    expect(sent(script)).toEqual(["first"]);
    // The first save is not acknowledged yet, so nothing is called saved.
    expect(store.getState().doc.savedText).toBe("as opened");

    release();
    await Promise.all([first, second]);
    expect(sent(script)).toEqual(["first", "second"]);
    expect(disk.text("analysis.do")).toBe("second");
    expect(store.getState().doc).toMatchObject({ text: "second", savedText: "second" });
  });

  it("two spellings of one file are written in order as well", async () => {
    const { script, release } = slowFirstWrite();
    const { store } = await connectedWorkbench(script);

    store.setDocText("first");
    const first = store.saveDoc("analysis");
    store.setDocText("second");
    const second = store.saveDoc("analysis.do");
    await flush();
    release();
    await Promise.all([first, second]);

    expect(disk.text("analysis.do")).toBe("second");
    expect(disk.writes).toEqual([
      { path: "analysis.do", content: "first" },
      { path: "analysis.do", content: "second" },
    ]);
    expect(store.getState().doc).toMatchObject({ path: "analysis.do", savedText: "second" });
  });

  it("a save that fails does not hold up, or undo, the one behind it", async () => {
    disk.write("analysis.do", "as opened");
    const { script, release } = slowFirstWrite("refused");
    const { store } = await connectedWorkbench(script);
    expect(await store.openDo("analysis.do")).toBe(true);

    store.setDocText("first");
    const first = store.saveDoc();
    store.setDocText("second");
    const second = store.saveDoc();
    await flush();
    release();

    expect(await first).toBe(false);
    expect(await second).toBe(true);
    expect(disk.text("analysis.do")).toBe("second");
    expect(store.getState().doc).toMatchObject({ text: "second", savedText: "second" });
    expect(store.getState().banner).toMatchObject({ tone: "error", rc: 608 });
  });
});

describe("a request id belongs to one session (Review #2 P1 #9)", () => {
  /** The stream as `[session, request, status, output]` rows. */
  const view = (workbench: Pick<Workbench, "store">) =>
    workbench.store
      .getState()
      .entries.map((entry) => [entry.sessionId, entry.requestId, entry.status, entry.output]);

  /** `rustata serve` restarts as `sessionId`, and the workbench has reconnected to it. */
  const restarted = async (workbench: Workbench, sessionId: string) => {
    workbench.server.restart(sessionId);
    await vi.waitFor(() => expect(workbench.store.getState().sessionId).toBe(sessionId));
    await vi.waitFor(() => expect(workbench.server.openSockets).toHaveLength(1));
    await settled(workbench);
    await flush();
  };

  it("output of request 1 after a restart is a new entry, not more of the old request 1", async () => {
    const workbench = await connectedWorkbench(undefined, { externalProbeMs: 60_000 });
    const { store, server } = workbench;

    server.push(output(1, 1, "from session 1\n"));
    await flush();
    expect(view(workbench)).toEqual([["session-1", 1, "running", "from session 1\n"]]);

    await restarted(workbench, "session-2");
    const [old] = store.getState().entries;
    expect(view(workbench)).toEqual([["session-1", 1, "ok", "from session 1\n"]]);

    // The new session's clients count their requests from 1 again.
    server.push(output(1, 1, "from session 2\n"));
    await flush();
    expect(view(workbench)).toEqual([
      ["session-1", 1, "ok", "from session 1\n"],
      ["session-2", 1, "running", "from session 2\n"],
    ]);

    // Whatever else the new session says about its request 1 is not about the old one either.
    server.push({
      seq: 2,
      request_id: 1,
      kind: "error",
      data: { rc: 111, message: "variable x not found" },
    });
    await flush();
    expect(store.getState().entries[1]).toMatchObject({ status: "error", rc: 111 });
    expect(store.getState().entries[0]).toBe(old);
    expect(old).toMatchObject({
      status: "ok",
      rc: null,
      message: null,
      output: "from session 1\n",
    });
  });

  it("the same when the new session's output is read after the reconnect instead of pushed", async () => {
    const workbench = await connectedWorkbench(undefined, { externalProbeMs: 60_000 });
    const { store, server } = workbench;
    server.push(output(1, 1, "from session 1\n"));
    await flush();

    // Printed while the socket was down: the workbench reads it once it is back.
    server.restart("session-2");
    server.executing = 1;
    server.record(output(1, 1, "from session 2\n"));
    await vi.waitFor(() => expect(store.getState().sessionId).toBe("session-2"));
    await vi.waitFor(() => expect(store.getState().entries).toHaveLength(2));
    await settled(workbench);
    await flush();

    expect(view(workbench)).toEqual([
      ["session-1", 1, "ok", "from session 1\n"],
      ["session-2", 1, "running", "from session 2\n"],
    ]);
  });

  it("an id this client used in the old session is somebody else's in the new one", async () => {
    const workbench = await connectedWorkbench(undefined, { externalProbeMs: 60_000 });
    const { store, server } = workbench;
    await store.run("display 1+1", "console");
    const [own] = store.getState().entries;
    expect(own).toMatchObject({ source: "console", status: "ok", sessionId: "session-1" });

    await restarted(workbench, "session-2");
    server.push(output(1, own.requestId, "not ours\n"));
    await flush();

    expect(store.getState().entries).toHaveLength(2);
    expect(store.getState().entries[0]).toBe(own);
    expect(store.getState().entries[1]).toMatchObject({
      source: "system",
      sessionId: "session-2",
      requestId: own.requestId,
      status: "running",
      output: "not ours\n",
    });
  });

  it("a reconnect into the same session keeps adding to the same entry", async () => {
    const workbench = await connectedWorkbench(undefined, { externalProbeMs: 60_000 });
    const { store, server } = workbench;
    server.executing = 1;
    server.push(output(1, 1, "before\n"));
    await flush();

    server.dropSockets();
    await vi.waitFor(() => expect(store.getState().connection.state).toBe("reconnecting"));
    await vi.waitFor(() => expect(server.openSockets).toHaveLength(1));
    await settled(workbench);
    server.push(output(2, 1, "after\n"));
    await flush();

    expect(view(workbench)).toEqual([["session-1", 1, "running", "before\nafter\n"]]);
  });

  it("an event that beats the session's name belongs to that session", async () => {
    const desk = createDesktopWorkbench();
    const probe = deferred<void>();
    // The shell emits while its answer to the first `session.info` is still on the way.
    desk.tauri.script(async (request, channel) => {
      if (request.method !== "session.info") return desk.script.respond(request, channel);
      await probe.promise;
      return ok(request.id, { ...SESSION_INFO, busy: true, request_id: 1 });
    });
    const started = desk.store.start();
    await vi.waitFor(() => expect(desk.tauri.listeners.get(TAURI_EVENT_NAME)?.size).toBe(1));
    desk.tauri.emit(TAURI_EVENT_NAME, notification(output(1, 1, "early\n")));
    await flush();
    expect(desk.store.getState().sessionId).toBeNull();
    expect(view(desk)).toEqual([[null, 1, "running", "early\n"]]);

    probe.resolve();
    await started;
    await settled(desk);
    desk.tauri.emit(TAURI_EVENT_NAME, notification(output(2, 1, "late\n")));
    await flush();

    expect(view(desk)).toEqual([["session-1", 1, "running", "early\nlate\n"]]);
  });
});

describe("a file of the desktop shell waits for the one being read (Review #2 P1 #10)", () => {
  const doFile = (path: string): DoFile => {
    const content = `* ${path}\n`;
    return { path, content, bytes: content.length, lossy: false };
  };

  /** A desktop workbench whose `files.read_do` replies are released by hand, per path. */
  const heldReads = async () => {
    const script = fixtureSession();
    const gates = new Map<string, Deferred<DoFile | RpcFailure>>();
    script.on("files.read_do", async (params) => {
      const gate = deferred<DoFile | RpcFailure>();
      gates.set(String(params.path), gate);
      const reply = await gate.promise;
      if (reply instanceof RpcFailure) throw reply;
      return reply;
    });
    script.on("files.open_dta", (params) => ({ path: String(params.path), n_obs: 74, n_vars: 12 }));
    const desk = await connectedDesktopWorkbench(script);
    // The do-files shown in the editor, in order.
    const shown: Array<string | null> = [];
    desk.store.subscribe(() => {
      const { path } = desk.store.getState().doc;
      if (shown.at(-1) !== path) shown.push(path);
    });
    return {
      desk,
      shown,
      reads: () =>
        script.calls("files.read_do").map((request) => (request.params as { path: string }).path),
      arrive: (path: string) => gates.get(path)!.resolve(doFile(path)),
      fail: (path: string) =>
        gates.get(path)!.resolve(new RpcFailure(-32002, `file ${path} not found`, { rc: 601 })),
    };
  };

  const deliver = (desk: DesktopWorkbench, path: string) =>
    desk.tauri.emit(TAURI_OPEN_FILE_EVENT, { path });

  const DIRTY = "display 1 // not saved\n";

  it("c.do, delivered while the confirmed b.do is being read, is opened after it, once", async () => {
    const { desk, shown, reads, arrive } = await heldReads();
    const { store } = desk;
    store.setDocText(DIRTY);

    deliver(desk, "b.do");
    await flush();
    expect(store.getState().discardPrompt).toEqual({
      next: { kind: "open", path: "b.do" },
      saving: false,
    });
    expect(reads()).toEqual([]);

    // Discard & Continue.
    const confirmed = store.confirmDiscard();
    await vi.waitFor(() => expect(reads()).toEqual(["b.do"]));

    // c.do arrives while b.do is still on its way into the editor.
    deliver(desk, "c.do");
    await flush();
    const whileReading = {
      prompt: store.getState().discardPrompt,
      reads: reads(),
      text: store.getState().doc.text,
    };

    arrive("b.do");
    expect(await confirmed).toBe(true);
    // b.do is in the editor, and only now is c.do read.
    expect(store.getState().doc).toMatchObject({
      path: "b.do",
      text: "* b.do\n",
      savedText: "* b.do\n",
    });
    await vi.waitFor(() => expect(reads()).toEqual(["b.do", "c.do"]));
    expect(store.getState().doc.path).toBe("b.do");

    arrive("c.do");
    await vi.waitFor(() => expect(store.getState().doc.path).toBe("c.do"));
    await flush();

    expect(store.getState().doc).toMatchObject({
      path: "c.do",
      text: "* c.do\n",
      savedText: "* c.do\n",
    });
    expect(reads()).toEqual(["b.do", "c.do"]);
    expect(shown).toEqual([null, "b.do", "c.do"]);
    expect(store.getState().discardPrompt).toBeNull();
    expect(store.getState().banner).toBeNull();
    // While b.do was being read, c.do waited: no question about text already given up.
    expect(whileReading).toEqual({ prompt: null, reads: ["b.do"], text: DIRTY });
  });

  it("everything delivered while a do-file is being read is opened in the order it arrived", async () => {
    const { desk, shown, reads, arrive } = await heldReads();
    const { store } = desk;
    store.setDocText(DIRTY);
    deliver(desk, "b.do");
    await flush();

    const confirmed = store.confirmDiscard();
    await vi.waitFor(() => expect(reads()).toEqual(["b.do"]));
    deliver(desk, "c.do");
    deliver(desk, "data.dta");
    deliver(desk, "d.do");
    await flush();
    expect(reads()).toEqual(["b.do"]);
    expect(desk.script.calls("files.open_dta")).toHaveLength(0);

    arrive("b.do");
    await confirmed;
    await vi.waitFor(() => expect(reads()).toEqual(["b.do", "c.do"]));
    arrive("c.do");
    await vi.waitFor(() => expect(reads()).toEqual(["b.do", "c.do", "d.do"]));
    arrive("d.do");
    await vi.waitFor(() => expect(store.getState().doc.path).toBe("d.do"));
    await flush();

    expect(shown).toEqual([null, "b.do", "c.do", "d.do"]);
    expect(reads()).toEqual(["b.do", "c.do", "d.do"]);
    expect(store.getState().entries.map((entry) => [entry.code, entry.status])).toEqual([
      ['use "data.dta", clear', "ok"],
    ]);
    expect(store.getState().discardPrompt).toBeNull();
  });

  it("when the confirmed read fails, the file behind it is still taken up, once", async () => {
    const { desk, reads, arrive, fail } = await heldReads();
    const { store } = desk;
    store.setDocText(DIRTY);
    deliver(desk, "b.do");
    await flush();

    const confirmed = store.confirmDiscard();
    await vi.waitFor(() => expect(reads()).toEqual(["b.do"]));
    deliver(desk, "c.do");
    await flush();
    fail("b.do");
    expect(await confirmed).toBe(false);
    await flush();

    // Nothing was replaced, so the unsaved text is still there, and c.do asks about it.
    expect(store.getState().doc).toMatchObject({ path: null, text: DIRTY });
    expect(store.getState().discardPrompt).toEqual({
      next: { kind: "open", path: "c.do" },
      saving: false,
    });
    expect(reads()).toEqual(["b.do"]);

    const again = store.confirmDiscard();
    await vi.waitFor(() => expect(reads()).toEqual(["b.do", "c.do"]));
    arrive("c.do");
    expect(await again).toBe(true);
    await flush();
    expect(store.getState().doc.path).toBe("c.do");
    expect(reads()).toEqual(["b.do", "c.do"]);
  });

  it("a question asked while a do-file is being read is not answered by its arrival", async () => {
    const { desk, reads, arrive } = await heldReads();
    const { store } = desk;
    store.setDocText(DIRTY);
    expect(await store.openDo("b.do")).toBe(false);
    const confirmed = store.confirmDiscard();
    await vi.waitFor(() => expect(reads()).toEqual(["b.do"]));

    // New, while b.do is on its way: the newest request is the one that is carried out.
    expect(store.newDoc()).toBe(false);
    expect(store.getState().discardPrompt).toEqual({ next: { kind: "new" }, saving: false });
    arrive("b.do");
    expect(await confirmed).toBe(false);
    await flush();

    expect(store.getState().discardPrompt).toEqual({ next: { kind: "new" }, saving: false });
    expect(store.getState().doc).toMatchObject({ path: null, text: DIRTY });

    expect(await store.confirmDiscard()).toBe(true);
    expect(store.getState().doc).toMatchObject({ path: null, text: "", savedText: "" });
    expect(store.getState().discardPrompt).toBeNull();
  });
});
