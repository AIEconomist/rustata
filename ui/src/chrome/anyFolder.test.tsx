/**
 * The desktop app opens every folder of the computer: the Files panel leads out of the home
 * folder, follows `cd`, and a new do-file is saved where the session works. The other sessions
 * keep to their one folder.
 */

import { act, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it } from "vitest";

import { App } from "../App";
import type { InspectResult } from "../protocol/types";
import type { WorkbenchStore } from "../state/store";
import { fixtureResult, fixtureSession, type SessionScript } from "../test/session";
import {
  createDesktopWorkbench,
  createWorkbench,
  disposeWorkbenches,
  settled,
} from "../test/workbench";
import { TESTIDS } from "../testids";

const byId = (id: string) => screen.getByTestId(id);
const PAPER = "/Volumes/Data/paper";

/** A session that works in `at.dir` and names every folder it is asked for as the engine does. */
function session(at: { dir: string }): SessionScript {
  const inspect = fixtureResult<InspectResult>("session_inspect.json", "inspect");
  return fixtureSession()
    .on("session.inspect", () => ({ ...inspect, working_directory: at.dir }))
    .on("files.list", (params) => {
      const dir = String(params.dir ?? ".");
      return {
        dir: dir === ".." ? "/Users" : dir,
        entries: [{ name: "data", path: `${dir}/data`, kind: "dir", size: null }],
        truncated: false,
      };
    });
}

async function mount(store: WorkbenchStore, start: () => Promise<unknown>) {
  render(<App store={store} />);
  await act(async () => {
    await start();
    await settled({ store });
  });
}

async function mountDesktop(at: { dir: string }) {
  const script = session(at);
  const { store } = createDesktopWorkbench(script);
  await mount(store, () => store.start());
  return { store, script };
}

const crumbs = () =>
  Array.from(byId(TESTIDS.fileBreadcrumb).querySelectorAll("button"), (button) =>
    (button.getAttribute("aria-label") ?? button.textContent)!.trim(),
  );

async function openFiles() {
  await act(async () => {
    fireEvent.click(byId(TESTIDS.fileBrowserToggle));
  });
}

async function goTo(dir: string, press: () => void) {
  await act(async () => press());
  await waitFor(() => expect(byId(TESTIDS.fileBreadcrumb)).toHaveAttribute("data-dir", dir));
}

afterEach(() => {
  disposeWorkbenches();
  window.localStorage.clear();
});

describe("the desktop app in any folder", () => {
  it("leads from the home folder up to the whole computer and back", async () => {
    const { store } = await mountDesktop({ dir: "." });
    await openFiles();
    expect(byId(TESTIDS.fileBrowser)).toHaveAccessibleName("Files");
    expect(crumbs()).toEqual([store.getState().session!.workspace]);

    const up = byId(TESTIDS.fileUp);
    await goTo("/Users", () => fireEvent.click(up));
    expect(crumbs()).toEqual(["Home folder", "/", "Users"]);
    await goTo("/", () => fireEvent.click(up));
    expect(up).toBeDisabled();
    await goTo(".", () => fireEvent.click(screen.getByRole("button", { name: "Home folder" })));
    expect(up).toBeEnabled();
  });

  it("opens the folder the session works in, once after each cd", async () => {
    const at = { dir: PAPER };
    const { store } = await mountDesktop(at);
    expect(byId(TESTIDS.workspaceName).parentElement).toHaveTextContent(PAPER);

    await openFiles();
    expect(byId(TESTIDS.fileBreadcrumb)).toHaveAttribute("data-dir", PAPER);
    await goTo("/Volumes/Data", () => fireEvent.click(byId(TESTIDS.fileUp)));
    // Closed and opened again without a `cd`: where the user left it.
    act(() => store.setFilesOpen(false));
    await openFiles();
    expect(byId(TESTIDS.fileBreadcrumb)).toHaveAttribute("data-dir", "/Volumes/Data");

    act(() => store.setFilesOpen(false));
    at.dir = "proj";
    await act(async () => {
      await store.run("cd ~/proj", "console");
    });
    await waitFor(() => expect(store.getState().inspect?.working_directory).toBe("proj"));
    await openFiles();
    expect(byId(TESTIDS.fileBreadcrumb)).toHaveAttribute("data-dir", "proj");
  });

  it("offers to save a new do-file where the session works", async () => {
    const { store, script } = await mountDesktop({ dir: PAPER });
    act(() => store.newDoc());
    fireEvent.click(byId(TESTIDS.saveButton));
    const field = byId(TESTIDS.savePathInput) as HTMLInputElement;
    expect(field).toHaveValue(`${PAPER}/`);
    expect(byId(TESTIDS.savePathSubmit)).toBeDisabled();

    fireEvent.change(field, { target: { value: `${field.value}table1` } });
    await act(async () => {
      fireEvent.click(byId(TESTIDS.savePathSubmit));
    });
    expect(script.calls("files.write_do").at(-1)?.params).toMatchObject({
      path: `${PAPER}/table1`,
    });
  });
});

describe("a session with one folder", () => {
  it("has nothing above it and asks for a bare name", async () => {
    const { store, server } = createWorkbench(session({ dir: "sub" }));
    await mount(store, () => store.start(server.token));
    await openFiles();
    expect(byId(TESTIDS.fileBrowser)).toHaveAccessibleName("Workspace files");
    expect(byId(TESTIDS.fileBreadcrumb)).toHaveAttribute("data-dir", ".");
    expect(crumbs()).toEqual(["workspace"]);
    expect(byId(TESTIDS.fileUp)).toBeDisabled();

    act(() => {
      store.setFilesOpen(false);
      store.newDoc();
    });
    fireEvent.click(byId(TESTIDS.saveButton));
    expect(byId(TESTIDS.savePathInput)).toHaveValue("");
  });
});
