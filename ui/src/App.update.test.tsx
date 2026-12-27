/**
 * Updating the desktop app from the top bar: one button downloads the newer version and then
 * restarts into it, and a restart never loses anything unasked.
 */

import { EditorView } from "@codemirror/view";
import { act, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, describe, expect, it } from "vitest";

import { App } from "./App";
import type { AppUpdate } from "./protocol/transport";
import type { DatasetMeta, ExecResult, InspectResult } from "./protocol/types";
import {
  RpcFailure,
  deferred,
  execResult,
  fixtureResult,
  fixtureSession,
  type SessionScript,
} from "./test/session";
import {
  createDesktopWorkbench,
  disposeWorkbenches,
  type DesktopWorkbench,
} from "./test/workbench";
import { TESTIDS } from "./testids";

const AVAILABLE: AppUpdate = {
  phase: "available",
  version: "0.2.0-beta.7",
  current: "0.2.0-beta.6",
  percent: null,
  installs: true,
  error: null,
  automatic: true,
  off: null,
};
const READY: AppUpdate = { ...AVAILABLE, phase: "ready" };

const byId = (id: string) => screen.getByTestId(id);
const queryId = (id: string) => screen.queryByTestId(id);
const button = () => byId(TESTIDS.updateButton);
const dialog = () => within(byId(TESTIDS.discardDialog)).getByRole("alertdialog");

/** An empty session: nothing in memory, so nothing to lose. */
function emptySession(): SessionScript {
  const meta = fixtureResult<DatasetMeta>("dataset_meta.json", "meta");
  const inspect = fixtureResult<InspectResult>("session_inspect.json", "inspect");
  return fixtureSession()
    .on("dataset.meta", { ...meta, n_obs: 0, n_vars: 0, columns: [], has_esample: false })
    .on("session.inspect", { ...inspect, e: { ...inspect.e, macros: {} } });
}

async function mount(
  update: AppUpdate | null,
  script: SessionScript = fixtureSession(),
): Promise<DesktopWorkbench & { restarts: () => number; starts: () => number }> {
  const desk = createDesktopWorkbench(script);
  desk.tauri.update = update;
  render(<App store={desk.store} />);
  await act(async () => {
    await desk.store.start();
  });
  await waitFor(() => expect(desk.store.getState().meta).not.toBeNull());
  const count = (command: string) =>
    desk.tauri.invocations.filter((call) => call.command === command).length;
  return Object.assign(desk, {
    starts: () => count("rustata_update_start"),
    restarts: () => count("rustata_update_restart"),
  });
}

const tell = (desk: DesktopWorkbench, update: AppUpdate) =>
  act(() => desk.tauri.emit("rustata://update", update));

async function click(target: HTMLElement | string) {
  const element = typeof target === "string" ? byId(target) : target;
  await act(async () => {
    element.focus();
    fireEvent.click(element);
  });
}

function type(text: string) {
  act(() => {
    const view = EditorView.findFromDOM(byId(TESTIDS.doEditorContent))!;
    view.dispatch({ changes: { from: view.state.doc.length, insert: text } });
  });
}

afterEach(() => {
  disposeWorkbenches();
  window.localStorage.clear();
  document.documentElement.removeAttribute("data-theme");
});

describe("the update button", () => {
  it("is absent until the shell knows of a newer version, and when it was withdrawn", async () => {
    const desk = await mount({ ...AVAILABLE, phase: "none", version: null });
    expect(queryId(TESTIDS.updateButton)).toBeNull();
    tell(desk, AVAILABLE);
    expect(button()).toHaveAccessibleName("Download Update");
    expect(button()).toHaveAttribute(
      "title",
      "Rustata 0.2.0-beta.7 is available. You have 0.2.0-beta.6.",
    );
    expect(screen.getByText("Rustata 0.2.0-beta.7 is available.")).toHaveAttribute(
      "role",
      "status",
    );
    tell(desk, { ...AVAILABLE, phase: "none", version: null });
    expect(queryId(TESTIDS.updateButton)).toBeNull();
  });

  it("downloads on a click, shows how far it is, and keeps the focus", async () => {
    const desk = await mount(AVAILABLE);
    await waitFor(() => expect(button()).toHaveTextContent("Download Update"));
    await click(button());
    expect(desk.starts()).toBe(1);

    tell(desk, { ...AVAILABLE, phase: "downloading" });
    expect(button()).toHaveTextContent("Downloading…");
    tell(desk, { ...AVAILABLE, phase: "downloading", percent: 42 });
    expect(button()).toHaveTextContent("Downloading 42%");
    // A screen reader is not told every percent.
    expect(button()).toHaveAccessibleName("Downloading");
    expect(button()).toHaveAttribute("aria-disabled", "true");
    expect(button()).toHaveFocus();
    await click(button());
    expect(desk.starts()).toBe(1);

    tell(desk, READY);
    expect(button()).toHaveTextContent("Restart to Update");
    expect(button()).not.toHaveAttribute("aria-disabled");
    expect(button()).toHaveFocus();
  });

  it("says why a download failed, and a second try clears that", async () => {
    const desk = await mount(AVAILABLE);
    const error = "The update couldn’t be downloaded.";
    tell(desk, { ...AVAILABLE, phase: "downloading" });
    tell(desk, { ...AVAILABLE, error });
    expect(byId(TESTIDS.errorBanner)).toHaveTextContent(error);
    expect(button()).toHaveTextContent("Download Update");
    expect(screen.queryByText("Rustata 0.2.0-beta.7 is available.")).toBeNull();
    await click(button());
    expect(desk.starts()).toBe(1);
    // Also when the second try came from the menu.
    tell(desk, { ...AVAILABLE, phase: "downloading" });
    expect(queryId(TESTIDS.errorBanner)).toBeNull();
    // The same reason again is news again.
    tell(desk, { ...AVAILABLE, error });
    expect(byId(TESTIDS.errorBanner)).toHaveTextContent(error);
  });

  it("says so when the version was withdrawn before the click", async () => {
    const desk = await mount(AVAILABLE);
    await waitFor(() => expect(button()).toBeInTheDocument());
    const gone: AppUpdate = { ...AVAILABLE, phase: "none", version: null };
    desk.tauri.onUpdateStart = () => {
      desk.tauri.emit("rustata://update", gone);
      return gone;
    };
    await click(button());
    expect(queryId(TESTIDS.updateButton)).toBeNull();
    expect(byId(TESTIDS.errorBanner)).toHaveTextContent(
      "Rustata 0.2.0-beta.7 is no longer offered. You can keep using 0.2.0-beta.6.",
    );
  });

  it("points a copy that cannot replace itself to the downloads page", async () => {
    const desk = await mount({ ...AVAILABLE, installs: false });
    await waitFor(() => expect(button()).toHaveTextContent("Open Downloads Page"));
    desk.tauri.onUpdateStart = () =>
      Promise.reject("Open https://rustata.org/downloads in your browser.");
    await click(button());
    expect(byId(TESTIDS.errorBanner)).toHaveTextContent("Open https://rustata.org/downloads");
  });
});

describe("restarting to update", () => {
  it("restarts at once when there is nothing to lose", async () => {
    const desk = await mount(READY, emptySession());
    await waitFor(() => expect(button()).toHaveTextContent("Restart to Update"));
    await click(button());
    expect(queryId(TESTIDS.discardDialog)).toBeNull();
    expect(desk.restarts()).toBe(1);
  });

  it("asks before it clears the data in memory", async () => {
    const meta = fixtureResult<DatasetMeta>("dataset_meta.json", "meta");
    const saved = fixtureSession().on("dataset.meta", { ...meta, changed: false });
    const desk = await mount(READY, saved);
    await waitFor(() => expect(button()).toHaveTextContent("Restart to Update"));
    await click(button());
    expect(desk.restarts()).toBe(0);
    expect(dialog()).toHaveAccessibleName("Restart to update?");
    expect(dialog()).toHaveAccessibleDescription(
      "Installing Rustata 0.2.0-beta.7 restarts the app and clears the data and results in memory.",
    );
    expect(queryId(TESTIDS.discardSave)).toBeNull();
    expect(byId(TESTIDS.discardCancel)).toHaveFocus();

    await click(TESTIDS.discardCancel);
    expect(queryId(TESTIDS.discardDialog)).toBeNull();
    expect(desk.restarts()).toBe(0);
    expect(button()).toHaveFocus();

    await click(button());
    expect(byId(TESTIDS.discardConfirm)).toHaveTextContent("Restart");
    await click(TESTIDS.discardConfirm);
    expect(desk.restarts()).toBe(1);
  });

  it("saves a named do-file first when asked to, and asks only once", async () => {
    const desk = await mount(READY);
    await act(async () => {
      await desk.store.openDo("analysis.do");
    });
    type("display 3+3\n");
    await click(button());
    expect(dialog()).toHaveAccessibleName("Unsaved changes");
    expect(dialog()).toHaveAccessibleDescription(
      "analysis.do has changes that are not saved. Restarting to update also clears the data and results in memory. The dataset has unsaved changes too.",
    );
    expect(byId(TESTIDS.discardConfirm)).toHaveTextContent("Discard & Restart");
    expect(byId(TESTIDS.discardSave)).toHaveTextContent("Save Do-file & Restart");
    await click(TESTIDS.discardSave);
    await waitFor(() => expect(desk.restarts()).toBe(1));
    expect(desk.script.calls("files.write_do")).toHaveLength(1);
    expect(queryId(TESTIDS.discardDialog)).toBeNull();
  });

  it("says when the dataset or an unnamed do-file would lose changes", async () => {
    const desk = await mount(READY);
    expect(desk.store.getState().meta?.changed).toBe(true);
    await waitFor(() => expect(button()).toHaveTextContent("Restart to Update"));
    await click(button());
    expect(dialog()).toHaveAccessibleDescription(
      "The dataset in memory has changes that are not saved. Installing Rustata 0.2.0-beta.7 restarts the app and clears the data and results in memory.",
    );
    await click(TESTIDS.discardCancel);
    type("display 3+3\n");
    await click(button());
    expect(dialog()).toHaveAccessibleDescription(
      "This do-file has changes that are not saved. To keep them, cancel and save it first. Restarting to update also clears the data and results in memory. The dataset has unsaved changes too.",
    );
    expect(queryId(TESTIDS.discardSave)).toBeNull();
    expect(desk.restarts()).toBe(0);
  });

  it("asks when an earlier command may have left something behind", async () => {
    const desk = await mount(READY, emptySession());
    await act(async () => {
      await desk.store.run("matrix A = (1, 2)", "console");
    });
    act(() => desk.store.clearResults());
    await click(button());
    expect(dialog()).toHaveAccessibleName("Restart to update?");
  });

  it("covers the workbench while the new version is installed", async () => {
    const desk = await mount(READY, emptySession());
    await waitFor(() => expect(button()).toHaveTextContent("Restart to Update"));
    await click(button());
    tell(desk, { ...READY, phase: "installing" });
    const notice = within(byId(TESTIDS.installingNotice)).getByRole("alertdialog");
    expect(notice).toHaveAccessibleName("Installing Rustata 0.2.0-beta.7");
    expect(notice).toHaveFocus();
    expect(button().closest("[inert]")).not.toBeNull();
    // A click in the native menu runs nothing either, and a double-clicked file waits.
    await act(async () => {
      await desk.store.run("display 1", "console");
      desk.tauri.emit("rustata://open-file", { path: "analysis.do" });
    });
    expect(desk.script.calls("session.eval")).toHaveLength(0);
    expect(desk.script.calls("files.read_do")).toHaveLength(0);

    tell(desk, { ...AVAILABLE, installs: false, error: "Rustata couldn’t replace itself." });
    expect(queryId(TESTIDS.installingNotice)).toBeNull();
    expect(button().closest("[inert]")).toBeNull();
    expect(button()).toHaveFocus();
    await waitFor(() => expect(desk.script.calls("files.read_do")).toHaveLength(1));
  });

  it("stands still from the click on, before the shell reports back", async () => {
    const desk = await mount(READY, emptySession());
    await waitFor(() => expect(button()).toHaveTextContent("Restart to Update"));
    const answer = deferred<void>();
    const refusal = "A command is still running.";
    desk.tauri.onUpdateRestart = () => answer.promise.then(() => Promise.reject(refusal));
    await click(button());
    await click(button());
    expect(desk.restarts()).toBe(1);
    await act(async () => {
      await desk.store.run("display 1", "console");
      desk.tauri.emit("rustata://open-file", { path: "analysis.do" });
    });
    expect(desk.script.calls("session.eval")).toHaveLength(0);
    expect(desk.script.calls("files.read_do")).toHaveLength(0);
    // Refused: everything works again, and the file that waited opens.
    await act(async () => answer.resolve());
    await waitFor(() => expect(desk.script.calls("files.read_do")).toHaveLength(1));
    await act(async () => {
      await desk.store.run("display 1", "console");
    });
    expect(desk.script.calls("session.eval")).toHaveLength(1);
  });

  it("keeps the native menu away from what a dialog covers", async () => {
    const desk = await mount(READY);
    await act(async () => {
      await desk.store.openDo("analysis.do");
    });
    type("display 3+3\n");
    const typed = desk.store.getState().doc.text;
    const choose = (action: string) =>
      act(async () => desk.tauri.emit("rustata://menu-action", { action }));
    const everything = async () => {
      for (const action of ["file.save", "edit.undo", "run.selection", "run.file"]) {
        await choose(action);
      }
    };
    await click(button());
    expect(dialog()).toBeInTheDocument();
    await everything();
    expect(dialog()).toContainElement(document.activeElement as HTMLElement);
    await click(TESTIDS.discardCancel);
    await choose("app.settings");
    expect(byId(TESTIDS.settingsDialog)).toBeInTheDocument();
    await everything();
    expect(desk.script.calls("files.write_do")).toHaveLength(0);
    expect(desk.script.calls("session.eval")).toHaveLength(0);
    expect(desk.store.getState().doc.text).toBe(typed);

    await click(TESTIDS.settingsClose);
    await choose("file.save");
    expect(desk.script.calls("files.write_do")).toHaveLength(1);
  });

  it("does not restart when the save fails", async () => {
    const desk = await mount(READY);
    await act(async () => {
      await desk.store.openDo("analysis.do");
    });
    type("display 3+3\n");
    desk.script.on("files.write_do", () => {
      throw new RpcFailure(-32002, "No space left on the disk", { rc: 693 });
    });
    await click(button());
    await click(TESTIDS.discardSave);
    await waitFor(() => expect(queryId(TESTIDS.discardDialog)).toBeNull());
    expect(byId(TESTIDS.errorBanner)).toBeInTheDocument();
    expect(desk.restarts()).toBe(0);
  });

  it("waits for a command that is running", async () => {
    const desk = await mount(READY);
    const running = deferred<ExecResult>();
    desk.script.on("session.eval", () => running.promise);
    act(() => void desk.store.run("sleep 60000", "console"));
    await waitFor(() => expect(desk.store.getState().running).not.toBeNull());
    await click(button());
    expect(queryId(TESTIDS.discardDialog)).toBeNull();
    expect(byId(TESTIDS.errorBanner)).toHaveTextContent("A command is still running.");
    expect(desk.restarts()).toBe(0);
    await act(async () => running.resolve(execResult()));
    await waitFor(() => expect(queryId(TESTIDS.errorBanner)).toBeNull());
  });

  it("shows the shell's reason when the new version could not be installed", async () => {
    const desk = await mount(READY, emptySession());
    const reason = "Rustata couldn’t replace itself.";
    desk.tauri.onUpdateRestart = () => Promise.reject(reason);
    await waitFor(() => expect(button()).toHaveTextContent("Restart to Update"));
    await click(button());
    expect(byId(TESTIDS.errorBanner)).toHaveTextContent(reason);
    tell(desk, { ...AVAILABLE, installs: false, error: reason });
    expect(button()).toHaveTextContent("Open Downloads Page");
  });
});
