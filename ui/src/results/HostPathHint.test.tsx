/**
 * A do-file with the folders of its author's computer (`cd "C:\paper"`) in the browser version:
 * the engine's error as it is, and under it what to do. Where folders exist there is no such hint.
 */

import { act, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";

import { App } from "../App";
import type { ExecResult } from "../protocol/types";
import { WorkbenchStore } from "../state/store";
import { execResult, fixtureSession } from "../test/session";
import {
  createDesktopWorkbench,
  createWorkbench,
  disposeWorkbenches,
  settled,
} from "../test/workbench";
import { TESTIDS } from "../testids";

const byId = (id: string) => screen.getByTestId(id);
const queryId = (id: string) => screen.queryByTestId(id);

const failure = (rc: number, message: string): ExecResult =>
  execResult({ ok: false, rc, output: "", error: { rc, message } });

const session = () =>
  fixtureSession().on("session.eval", (params) =>
    params.code === "use mydata"
      ? failure(601, "file mydata.dta not found")
      : failure(170, "unable to change to /workspace/C:/paper"),
  );

async function mount(kind: "wasm" | "serve" | "desktop"): Promise<WorkbenchStore> {
  let store: WorkbenchStore;
  let start: () => Promise<unknown>;
  if (kind === "desktop") {
    store = createDesktopWorkbench(session()).store;
    start = () => store.start();
  } else {
    const { transport, server } = createWorkbench(session());
    if (kind === "wasm") Object.defineProperty(transport, "kind", { value: "wasm" });
    store = new WorkbenchStore(transport, { schedule: (apply) => queueMicrotask(apply) });
    start = () => store.start(server.token);
  }
  render(<App store={store} />);
  await act(async () => {
    await start();
    await settled({ store });
  });
  return store;
}

async function run(code: string) {
  fireEvent.change(byId(TESTIDS.commandInput), { target: { value: code } });
  await act(async () => {
    fireEvent.submit(byId(TESTIDS.commandInput).closest("form")!);
  });
  await waitFor(() => expect(byId(TESTIDS.streamError)).toBeInTheDocument());
}

afterEach(() => {
  disposeWorkbenches();
  window.localStorage.clear();
  vi.restoreAllMocks();
});

describe("the hint under a path on a computer", () => {
  it("names the path in the browser and offers to import the files", async () => {
    const store = await mount("wasm");
    await run('cd "C:\\paper"');
    expect(byId(TESTIDS.streamError)).toHaveTextContent("r(170)");

    const hint = byId(TESTIDS.hostPathHint);
    expect(hint).toHaveAccessibleName("The browser can’t open folders on your computer");
    expect(hint).toHaveTextContent("C:/paper is a path on a computer");
    expect(within(hint).getByRole("link", { name: "Get the desktop app" })).toHaveAttribute(
      "href",
      "https://rustata.org/downloads",
    );

    const picked = vi.spyOn(HTMLInputElement.prototype, "click").mockImplementation(() => {});
    fireEvent.click(byId(TESTIDS.hostPathHintImport));
    expect(picked).toHaveBeenCalledOnce();

    act(() => store.transport.close());
    expect(byId(TESTIDS.hostPathHintImport)).toBeDisabled();
  });

  it("stays away from a file that is only missing", async () => {
    await mount("wasm");
    await run("use mydata");
    expect(queryId(TESTIDS.hostPathHint)).toBeNull();
  });

  it.each(["serve", "desktop"] as const)("does not appear in %s", async (kind) => {
    await mount(kind);
    await run('cd "C:\\paper"');
    expect(queryId(TESTIDS.hostPathHint)).toBeNull();
  });
});
