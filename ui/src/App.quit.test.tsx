/**
 * Quitting the desktop app, or closing its window, never loses unsaved changes to the do-file or
 * the dataset, or a running command, unasked. The shell passes "file.quit" on only while the
 * workbench reports one of them.
 */

import { EditorView } from "@codemirror/view";
import { act, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, describe, expect, it } from "vitest";

import { App } from "./App";
import type { DatasetMeta, ExecResult } from "./protocol/types";
import { deferred, execResult, fixtureResult, fixtureSession } from "./test/session";
import {
  createDesktopWorkbench,
  disposeWorkbenches,
  type DesktopWorkbench,
} from "./test/workbench";
import { TESTIDS } from "./testids";

const byId = (id: string) => screen.getByTestId(id);
const queryId = (id: string) => screen.queryByTestId(id);
const dialog = () => within(byId(TESTIDS.discardDialog)).getByRole("alertdialog");
const click = (id: string) => act(async () => void fireEvent.click(byId(id)));

const dataset = (changed: boolean): DatasetMeta => ({
  ...fixtureResult<DatasetMeta>("dataset_meta.json", "meta"),
  changed,
});

function type(text: string): void {
  const view = EditorView.findFromDOM(byId(TESTIDS.doEditorContent))!;
  act(() => view.dispatch({ changes: { from: 0, to: view.state.doc.length, insert: text } }));
}

/** The app with a dataset in memory that is saved, or `changed` since. */
async function mount({ changed = false } = {}): Promise<
  DesktopWorkbench & { quits: () => number; quit: () => Promise<void> }
> {
  const desk = createDesktopWorkbench(fixtureSession().on("dataset.meta", dataset(changed)));
  render(<App store={desk.store} />);
  await act(async () => {
    await desk.store.start();
  });
  await waitFor(() => expect(desk.store.getState().meta).not.toBeNull());
  return Object.assign(desk, {
    quits: () => desk.tauri.invocations.filter((call) => call.command === "rustata_quit").length,
    quit: () => act(async () => desk.tauri.emit("rustata://menu-action", { action: "file.quit" })),
  });
}

afterEach(disposeWorkbenches);

describe("quitting with unsaved changes", () => {
  it("asks first, and Cancel keeps the text", async () => {
    const desk = await mount();
    type("display 1\n");
    await waitFor(() => expect(desk.menuStates().at(-1)).toMatchObject({ unsaved: true }));
    await desk.quit();
    expect(dialog()).toHaveTextContent(
      "This do-file has changes that are not saved. To keep them, cancel and save it first. Quitting discards them.",
    );
    expect(byId(TESTIDS.discardCancel)).toHaveFocus();
    // It has no name yet, so there is nowhere to save it from here.
    expect(queryId(TESTIDS.discardSave)).toBeNull();
    await click(TESTIDS.discardCancel);
    expect(queryId(TESTIDS.discardDialog)).toBeNull();
    expect(desk.quits()).toBe(0);
    expect(desk.store.getState().doc.text).toBe("display 1\n");
  });

  it("quits when told to discard them", async () => {
    const desk = await mount();
    type("display 1\n");
    await desk.quit();
    expect(byId(TESTIDS.discardConfirm)).toHaveTextContent("Discard & Quit");
    await click(TESTIDS.discardConfirm);
    expect(desk.quits()).toBe(1);
  });

  it("saves a named do-file first, and stays open when that fails", async () => {
    const desk = await mount();
    await act(async () => {
      await desk.store.openDo("analysis.do");
    });
    type("display 2\n");
    desk.script.on("files.write_do", () => {
      throw new Error("disk full");
    });
    await desk.quit();
    expect(byId(TESTIDS.discardSave)).toHaveTextContent("Save Do-file & Quit");
    await click(TESTIDS.discardSave);
    expect(desk.quits()).toBe(0);
    expect(desk.store.getState().doc.text).toBe("display 2\n");
  });

  it("saves and quits", async () => {
    const desk = await mount();
    await act(async () => {
      await desk.store.openDo("analysis.do");
    });
    type("display 2\n");
    await desk.quit();
    await click(TESTIDS.discardSave);
    await waitFor(() => expect(desk.quits()).toBe(1));
    expect(desk.script.calls("files.write_do")).toHaveLength(1);
  });

  it("quits at once when the text was saved meanwhile", async () => {
    const desk = await mount();
    await desk.quit();
    expect(queryId(TESTIDS.discardDialog)).toBeNull();
    expect(desk.quits()).toBe(1);
  });

  it("names the dataset's changes too", async () => {
    const desk = await mount({ changed: true });
    type("display 1\n");
    await desk.quit();
    expect(dialog()).toHaveTextContent(
      "Quitting discards them. The dataset has unsaved changes too.",
    );
    await click(TESTIDS.discardConfirm);
    expect(desk.quits()).toBe(1);
  });

  it("replaces another question, and a second click asks the same one", async () => {
    const desk = await mount();
    type("display 3\n");
    await act(async () => void desk.store.newDoc());
    expect(byId(TESTIDS.discardConfirm)).toHaveTextContent("Discard & Continue");
    await desk.quit();
    await desk.quit();
    expect(byId(TESTIDS.discardConfirm)).toHaveTextContent("Discard & Quit");
    await click(TESTIDS.discardConfirm);
    expect(desk.quits()).toBe(1);
  });
});

describe("quitting with unsaved changes to the dataset", () => {
  it("asks first, and Cancel keeps the data", async () => {
    const desk = await mount({ changed: true });
    await waitFor(() =>
      expect(desk.menuStates().at(-1)).toMatchObject({ unsaved: false, dataChanged: true }),
    );
    await desk.quit();
    expect(dialog()).toHaveAccessibleName("Quit Rustata?");
    expect(dialog()).toHaveAccessibleDescription(
      "The dataset in memory has changes that are not saved. To keep them, cancel and save it first.",
    );
    expect(queryId(TESTIDS.discardSave)).toBeNull();
    expect(byId(TESTIDS.discardCancel)).toHaveFocus();
    await click(TESTIDS.discardCancel);
    expect(queryId(TESTIDS.discardDialog)).toBeNull();
    expect(desk.quits()).toBe(0);

    await desk.quit();
    expect(byId(TESTIDS.discardConfirm)).toHaveTextContent(/^Quit$/);
    await click(TESTIDS.discardConfirm);
    expect(desk.quits()).toBe(1);
  });

  it("does not ask once the dataset is saved", async () => {
    const desk = await mount({ changed: true });
    desk.script.on("dataset.meta", dataset(false));
    await act(async () => {
      await desk.store.run("save panel, replace", "console");
    });
    await waitFor(() => expect(desk.menuStates().at(-1)).toMatchObject({ dataChanged: false }));
    await desk.quit();
    expect(queryId(TESTIDS.discardDialog)).toBeNull();
    expect(desk.quits()).toBe(1);
  });
});

describe("quitting while a command runs", () => {
  /** A command that goes on until the returned function ends it. */
  async function start(desk: DesktopWorkbench): Promise<() => Promise<void>> {
    const run = deferred<ExecResult>();
    desk.script.on("session.eval", () => run.promise);
    act(() => void desk.store.run("sleep 60000", "console"));
    await waitFor(() => expect(desk.menuStates().at(-1)).toMatchObject({ running: true }));
    return () => act(async () => run.resolve(execResult()));
  }

  it("asks first, and Cancel lets the command go on", async () => {
    const desk = await mount();
    await start(desk);
    await desk.quit();
    expect(dialog()).toHaveAccessibleName("Quit Rustata?");
    expect(dialog()).toHaveTextContent("A command is still running, and quitting stops it.");
    expect(queryId(TESTIDS.discardSave)).toBeNull();
    expect(byId(TESTIDS.discardCancel)).toHaveFocus();
    await click(TESTIDS.discardCancel);
    expect(desk.quits()).toBe(0);
    expect(desk.store.getState().running).not.toBeNull();

    await desk.quit();
    expect(byId(TESTIDS.discardConfirm)).toHaveTextContent(/^Quit$/);
    await click(TESTIDS.discardConfirm);
    expect(desk.quits()).toBe(1);
  });

  it("names the dataset's changes too", async () => {
    const desk = await mount({ changed: true });
    await start(desk);
    await desk.quit();
    expect(dialog()).toHaveAccessibleDescription(
      "A command is still running, and quitting stops it. The dataset in memory has changes that are not saved. To keep them, cancel and save it first.",
    );
    await click(TESTIDS.discardCancel);
    expect(desk.quits()).toBe(0);
  });

  it("says when the command has finished meanwhile", async () => {
    const desk = await mount();
    const finish = await start(desk);
    await desk.quit();
    await finish();
    expect(dialog()).toHaveTextContent("No command is running any more, and everything is saved.");
    await click(TESTIDS.discardConfirm);
    expect(desk.quits()).toBe(1);
  });

  it("asks once about unsaved text and the command", async () => {
    const desk = await mount();
    await act(async () => {
      await desk.store.openDo("analysis.do");
    });
    type("display 2\n");
    await start(desk);
    await desk.quit();
    expect(dialog()).toHaveTextContent(
      "Quitting discards them. A command is still running, and quitting stops it.",
    );
    await click(TESTIDS.discardSave);
    await waitFor(() => expect(desk.quits()).toBe(1));
    expect(desk.script.calls("files.write_do")).toHaveLength(1);
  });
});
