/**
 * Earlier defects as a person at the workbench meets them: the data browser
 * after the server restarted, Cancel after a cancel that missed, and New / Open with unsaved
 * changes in the editor.
 */

import { EditorView } from "@codemirror/view";
import { act, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";

import { App } from "./App";
import type { ExecResult } from "./protocol/types";
import { makePageLoader, syntheticMeta } from "./test/dataset";
import {
  deferred,
  fixtureResult,
  fixtureSession,
  interrupted,
  type SessionScript,
} from "./test/session";
import { createWorkbench, disposeWorkbenches, type Workbench } from "./test/workbench";
import { TESTIDS } from "./testids";

const byId = (id: string) => screen.getByTestId(id);
const queryId = (id: string) => screen.queryByTestId(id);
const status = () => byId(TESTIDS.connectionStatus);
const connected = () => waitFor(() => expect(status()).toHaveAttribute("data-state", "connected"));

/** jsdom lays nothing out: give the data grid's scroller a viewport ten rows tall. */
function giveGridAViewport() {
  const size = (element: Element, value: number) =>
    element.getAttribute("data-testid") === TESTIDS.dataGridScroller ? value : 0;
  vi.spyOn(Element.prototype, "clientWidth", "get").mockImplementation(function (this: Element) {
    return size(this, 900);
  });
  vi.spyOn(Element.prototype, "clientHeight", "get").mockImplementation(function (this: Element) {
    return size(this, 46 + 10 * 26);
  });
}

async function mount(script: SessionScript = fixtureSession()): Promise<Workbench> {
  const workbench = createWorkbench(script);
  render(<App store={workbench.store} />);
  await act(async () => {
    await workbench.store.start(workbench.server.token);
  });
  await connected();
  await waitFor(() => expect(byId(TESTIDS.datasetShape)).toBeInTheDocument());
  return workbench;
}

const editorView = () => EditorView.findFromDOM(byId(TESTIDS.doEditorContent))!;
const editorText = () => editorView().state.doc.toString();

/** Type `text` at the end of the do-file. */
function typeInEditor(text: string) {
  act(() => {
    const view = editorView();
    view.dispatch({ changes: { from: view.state.doc.length, insert: text }, userEvent: "input.type" });
  });
}

const fileName = () => byId(TESTIDS.editorFileName);
const dialog = () => within(byId(TESTIDS.discardDialog)).getByRole("alertdialog");

/** A click as a pointer makes it: the button takes the focus, then is activated. */
async function click(id: string) {
  await act(async () => {
    byId(id).focus();
    fireEvent.click(byId(id));
  });
}

async function openFromFileList(path: string) {
  fireEvent.click(byId(TESTIDS.fileBrowserToggle));
  const browser = await screen.findByTestId(TESTIDS.fileBrowser);
  const entry = () =>
    within(browser)
      .getAllByTestId(TESTIDS.fileEntry)
      .find((item) => item.getAttribute("data-path") === path)!;
  await waitFor(() => expect(entry()).toBeInTheDocument());
  await act(async () => {
    fireEvent.click(entry());
  });
}

afterEach(() => {
  disposeWorkbenches();
  vi.restoreAllMocks();
  window.localStorage.clear();
});

describe("after the server restarted (P1 #9)", () => {
  it("shows the new session's rows and its first event, under the same schema and revisions", async () => {
    giveGridAViewport();
    // One dataset description for both sessions; the cell is `1` in the first, `2` in the second.
    let value = 1;
    const variables = ["grp", "x1"];
    const loader = makePageLoader(variables, { nObs: 1 });
    const script = fixtureSession();
    script.on("dataset.meta", () => syntheticMeta(variables, { nObs: 1 }));
    script.on("dataset.page", async (params) => {
      const page = await loader.load(params);
      return {
        ...page,
        rows: page.rows.map((cells) =>
          cells.map((item, index) => (page.columns[index].name === "x1" ? value : item)),
        ),
      };
    });
    const { server, store } = await mount(script);
    const cell = () =>
      screen
        .getAllByTestId(TESTIDS.dataCell)
        .find((item) => item.getAttribute("data-var") === "x1")!;
    await waitFor(() => expect(cell()).toHaveTextContent(/^1$/));

    // The old session got as far as event 38.
    await act(async () => {
      for (let seq = 1; seq <= 38; seq += 1) {
        server.push({ seq, request_id: "old", kind: "output", data: { text: "." } });
      }
    });

    value = 2;
    await act(async () => {
      server.restart("session-2");
      server.record({
        seq: 1,
        request_id: "new",
        kind: "output",
        data: { text: "hello from session 2\n" },
      });
    });
    await waitFor(() => expect(store.getState().sessionId).toBe("session-2"));
    await connected();

    // The rows are read again from the session that is there now.
    await waitFor(() => expect(cell()).toHaveTextContent(/^2$/));
    expect(byId(TESTIDS.datasetShape)).toHaveTextContent("1 obs × 2 vars");
    // And its event 1 is in the results, not discarded behind the old cursor.
    await waitFor(() =>
      expect(byId(TESTIDS.resultsStream)).toHaveTextContent("hello from session 2"),
    );
  });
});

describe("Cancel after a cancel that missed (P1 #18)", () => {
  it("can be pressed again", async () => {
    const script = fixtureSession();
    const gate = deferred<ExecResult>();
    script.on("session.eval", () => gate.promise);
    // The first cancel reaches the session before it started on the command.
    const replies: object[] = [{ requested: false, request_id: null }];
    script.on(
      "session.cancel",
      (params, request) => replies.shift() ?? interrupted(script)(params, request),
    );
    await mount(script);

    fireEvent.change(byId(TESTIDS.commandInput), { target: { value: "sleep 60000" } });
    await act(async () => {
      fireEvent.submit(byId(TESTIDS.commandInput).closest("form")!);
    });
    await screen.findByTestId(TESTIDS.runningIndicator);

    await click(TESTIDS.cancelButton);
    await waitFor(() => expect(script.calls("session.cancel")).toHaveLength(1));
    // Nothing was interrupted and the command still runs: the button works again.
    await waitFor(() => expect(byId(TESTIDS.cancelButton)).toBeEnabled());
    expect(byId(TESTIDS.cancelButton)).toHaveTextContent(/^Cancel$/);
    expect(byId(TESTIDS.runningIndicator)).toBeInTheDocument();
    expect(queryId(TESTIDS.errorBanner)).toBeNull();

    await click(TESTIDS.cancelButton);
    await waitFor(() => expect(script.calls("session.cancel")).toHaveLength(2));
    expect(byId(TESTIDS.cancelButton)).toHaveTextContent("Cancelling");
    expect(byId(TESTIDS.cancelButton)).toBeDisabled();

    await act(async () => {
      gate.resolve(fixtureResult<ExecResult>("session_cancel.json", "cancel_mata_infinite_loop"));
    });
    await waitFor(() => expect(queryId(TESTIDS.runningIndicator)).toBeNull());
    expect(byId(TESTIDS.cancelButton)).toHaveTextContent(/^Cancel$/);
  });
});

describe("unsaved changes in the editor (P1 #21)", () => {
  it("New asks first: Cancel and Escape keep the text, Discard & Continue starts over", async () => {
    const confirm = vi.spyOn(window, "confirm");
    await mount();
    typeInEditor("display 42 // not saved\n");
    const text = editorText();
    expect(fileName()).toHaveAttribute("data-dirty", "true");

    await click(TESTIDS.newFileButton);
    expect(dialog()).toHaveAttribute("aria-modal", "true");
    expect(dialog()).toHaveAccessibleName("Unsaved changes");
    expect(dialog()).toHaveAccessibleDescription(/changes that are not saved/);
    // The answer that loses nothing has the focus; an unnamed do-file cannot be saved from here.
    expect(byId(TESTIDS.discardCancel)).toHaveFocus();
    expect(queryId(TESTIDS.discardSave)).toBeNull();
    expect(editorText()).toBe(text);

    await click(TESTIDS.discardCancel);
    expect(queryId(TESTIDS.discardDialog)).toBeNull();
    expect(editorText()).toBe(text);
    expect(fileName()).toHaveAttribute("data-dirty", "true");
    // The focus is back on the button that asked.
    expect(byId(TESTIDS.newFileButton)).toHaveFocus();

    await click(TESTIDS.newFileButton);
    await act(async () => {
      fireEvent.keyDown(document.activeElement!, { key: "Escape" });
    });
    expect(queryId(TESTIDS.discardDialog)).toBeNull();
    expect(editorText()).toBe(text);

    await click(TESTIDS.newFileButton);
    await click(TESTIDS.discardConfirm);
    expect(queryId(TESTIDS.discardDialog)).toBeNull();
    expect(editorText()).toBe("");
    expect(fileName()).toHaveAttribute("data-dirty", "false");
    expect(fileName()).toHaveTextContent("untitled.do");
    // Ready to type in.
    expect(editorView().hasFocus).toBe(true);
    // The question is the workbench's own, never the browser's.
    expect(confirm).not.toHaveBeenCalled();
  });

  it("Open asks first: nothing is read until the answer", async () => {
    const { script } = await mount();
    typeInEditor("display 42 // not saved\n");
    const text = editorText();

    await openFromFileList("analysis.do");
    expect(dialog()).toHaveAccessibleDescription(/Opening analysis\.do discards them/);
    expect(script.calls("files.read_do")).toHaveLength(0);
    expect(editorText()).toBe(text);

    // Escape answers the question only: the file list behind it stays open.
    await act(async () => {
      fireEvent.keyDown(document.activeElement!, { key: "Escape" });
    });
    expect(queryId(TESTIDS.discardDialog)).toBeNull();
    expect(byId(TESTIDS.fileBrowser)).toBeInTheDocument();
    expect(script.calls("files.read_do")).toHaveLength(0);
    expect(editorText()).toBe(text);
    expect(fileName()).toHaveAttribute("data-path", "");

    const entry = within(byId(TESTIDS.fileBrowser))
      .getAllByTestId(TESTIDS.fileEntry)
      .find((item) => item.getAttribute("data-path") === "analysis.do")!;
    await act(async () => {
      fireEvent.click(entry);
    });
    await click(TESTIDS.discardConfirm);
    await waitFor(() => expect(fileName()).toHaveAttribute("data-path", "analysis.do"));
    expect(editorText()).toBe("display 2+2\n");
    expect(queryId(TESTIDS.discardDialog)).toBeNull();
    expect(queryId(TESTIDS.fileBrowser)).toBeNull();
    expect(script.calls("files.read_do")).toHaveLength(1);
  });

  it("a named do-file can be saved from the question", async () => {
    const { script } = await mount();
    await openFromFileList("analysis.do");
    await waitFor(() => expect(fileName()).toHaveAttribute("data-path", "analysis.do"));
    typeInEditor("display 3+3\n");

    await click(TESTIDS.newFileButton);
    expect(dialog()).toHaveAccessibleDescription(/analysis\.do has changes that are not saved/);
    await click(TESTIDS.discardSave);

    await waitFor(() => expect(queryId(TESTIDS.discardDialog)).toBeNull());
    expect(script.calls("files.write_do").at(-1)?.params).toEqual({
      path: "analysis.do",
      content: "display 2+2\ndisplay 3+3\n",
    });
    expect(editorText()).toBe("");
    expect(fileName()).toHaveAttribute("data-path", "");
  });

  it("keeps Tab among the question's buttons", async () => {
    await mount();
    typeInEditor("display 42\n");
    await click(TESTIDS.newFileButton);
    const tab = (shiftKey = false) =>
      act(() => {
        fireEvent.keyDown(document.activeElement!, { key: "Tab", shiftKey });
      });

    expect(byId(TESTIDS.discardCancel)).toHaveFocus();
    tab();
    expect(byId(TESTIDS.discardConfirm)).toHaveFocus();
    tab();
    expect(byId(TESTIDS.discardCancel)).toHaveFocus();
    tab(true);
    expect(byId(TESTIDS.discardConfirm)).toHaveFocus();
  });

  it("does not ask when there is nothing to lose", async () => {
    await mount();
    await click(TESTIDS.newFileButton);
    expect(queryId(TESTIDS.discardDialog)).toBeNull();
    expect(editorText()).toBe("");
  });
});
