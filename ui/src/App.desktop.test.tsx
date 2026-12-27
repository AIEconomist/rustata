/**
 * The workbench as the desktop shell hosts it: the app over the real `TauriIpcTransport`, with
 * native menu clicks arriving as `rustata://menu-action` and key bindings handled in the
 * webview. One keystroke may arrive both ways; it must act once.
 */

import { isolateHistory } from "@codemirror/commands";
import { EditorView } from "@codemirror/view";
import { act, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";

import { App } from "./App";
import { MENU_ACTIONS } from "./menu/actions";
import type { ExecResult } from "./protocol/types";
import { STARTER_DO } from "./state/store";
import {
  deferred,
  execResult,
  fixtureSession,
  interrupted,
  type SessionScript,
} from "./test/session";
import {
  createDesktopWorkbench,
  createWorkbench,
  disposeWorkbenches,
  type DesktopWorkbench,
} from "./test/workbench";
import { TESTIDS } from "./testids";

const byId = (id: string) => screen.getByTestId(id);
const queryId = (id: string) => screen.queryByTestId(id);
const status = () => byId(TESTIDS.connectionStatus);

async function mountDesktop(script: SessionScript = fixtureSession()): Promise<DesktopWorkbench> {
  const desk = createDesktopWorkbench(script);
  render(<App store={desk.store} />);
  await act(async () => {
    await desk.store.start();
  });
  await waitFor(() => expect(status()).toHaveAttribute("data-state", "connected"));
  await waitFor(() => expect(byId(TESTIDS.datasetShape)).toBeInTheDocument());
  return desk;
}

const editorView = () => EditorView.findFromDOM(byId(TESTIDS.doEditorContent))!;
const editorText = () => editorView().state.doc.toString();

/** Replace the do-file and put the cursor at its start. */
function setEditor(text: string) {
  act(() => {
    const view = editorView();
    view.dispatch({
      changes: { from: 0, to: view.state.doc.length, insert: text },
      selection: { anchor: 0 },
    });
  });
}

/** Type `text` at the end of the do-file as one undoable step. */
function typeAtEnd(text: string) {
  act(() => {
    const view = editorView();
    view.dispatch({
      changes: { from: view.state.doc.length, insert: text },
      annotations: isolateHistory.of("full"),
      userEvent: "input.type",
    });
  });
}

/** A key pressed in the do-file editor (jsdom is not an Apple platform: the modifier is Ctrl). */
function pressInEditor(key: string, options: { shift?: boolean } = {}) {
  const upper = key.length === 1 ? key.toUpperCase() : key;
  act(() => {
    fireEvent.keyDown(byId(TESTIDS.doEditorContent), {
      key: options.shift ? upper : key,
      keyCode: key === "Enter" ? 13 : upper.charCodeAt(0),
      ctrlKey: true,
      shiftKey: options.shift === true,
    });
  });
}

/** Click a native menu item, `ms` after the last thing that happened. */
function menu(desk: DesktopWorkbench, action: string, options: { after?: number; checked?: boolean } = {}) {
  desk.clock.now += options.after ?? 0;
  act(() => desk.menu(action, options.checked));
}

const evals = (desk: DesktopWorkbench) =>
  desk.script.calls("session.eval").map((request) => (request.params as { code: string }).code);
const idle = (desk: DesktopWorkbench) =>
  waitFor(() => expect(desk.store.getState().running).toBeNull());

afterEach(() => {
  disposeWorkbenches();
  window.localStorage.clear();
  document.documentElement.removeAttribute("data-theme");
});

describe("the desktop workbench", () => {
  it("connects over IPC without a sign-in and reports its menu state", async () => {
    const desk = await mountDesktop();
    expect(status()).toHaveAttribute("data-channel", "ipc");
    expect(status()).toHaveClass("sr-only");
    expect(queryId(TESTIDS.loginModal)).toBeNull();

    await waitFor(() =>
      expect(desk.menuStates().at(-1)).toEqual({
        connected: true,
        running: false,
        canSave: true,
        unsaved: false,
        dataChanged: true,
        docEmpty: false,
        hasEstimates: false,
        hasEsample: false,
        valueLabels: true,
        esampleHighlight: false,
        theme: "system",
      }),
    );
  });
});

describe("Run from the menu and from the keyboard", () => {
  it("run.selection runs the statement at the cursor and moves to the next one", async () => {
    const desk = await mountDesktop();
    setEditor("display 1\ndisplay 2\ndisplay 3\n");

    menu(desk, MENU_ACTIONS.runSelection);
    await waitFor(() => expect(evals(desk)).toEqual(["display 1"]));
    await idle(desk);
    expect(editorView().state.selection.main.head).toBe("display 1\n".length);

    menu(desk, MENU_ACTIONS.runSelection, { after: 1_000 });
    await waitFor(() => expect(evals(desk)).toEqual(["display 1", "display 2"]));
  });

  it("run.selection runs a selection as it is and leaves the cursor alone", async () => {
    const desk = await mountDesktop();
    setEditor("display 1\ndisplay 2\ndisplay 3\n");
    act(() => editorView().dispatch({ selection: { anchor: 0, head: "display 1\ndisplay 2".length } }));

    menu(desk, MENU_ACTIONS.runSelection);
    await waitFor(() => expect(evals(desk)).toEqual(["display 1\ndisplay 2"]));
    expect(editorView().state.selection.main.empty).toBe(false);
  });

  it("Ctrl+Enter and its menu accelerator run one statement, not two", async () => {
    const desk = await mountDesktop();
    setEditor("display 1\ndisplay 2\ndisplay 3\n");

    // One keystroke, delivered to the editor and, 10 ms later, by the native menu.
    pressInEditor("Enter");
    menu(desk, MENU_ACTIONS.runSelection, { after: 10 });
    await waitFor(() => expect(evals(desk)).toEqual(["display 1"]));
    await idle(desk);
    // A second delivery that got through is refused with a "still running" banner.
    expect(queryId(TESTIDS.errorBanner)).toBeNull();
    expect(screen.getAllByTestId(TESTIDS.streamEntry)).toHaveLength(1);

    // The next keystroke, menu first this time.
    menu(desk, MENU_ACTIONS.runSelection, { after: 400 });
    desk.clock.now += 10;
    pressInEditor("Enter");
    await waitFor(() => expect(evals(desk)).toEqual(["display 1", "display 2"]));
    await idle(desk);
    expect(queryId(TESTIDS.errorBanner)).toBeNull();

    // Two quick presses in the editor are two keystrokes.
    desk.clock.now += 400;
    pressInEditor("Enter");
    await waitFor(() => expect(evals(desk)).toHaveLength(3));
    await idle(desk);
    desk.clock.now += 120;
    setEditor("display 4\n");
    pressInEditor("Enter");
    await waitFor(() => expect(evals(desk)).toEqual(["display 1", "display 2", "display 3", "display 4"]));
  });

  it("a run the session cannot take stays on its line and says why", async () => {
    const script = fixtureSession();
    const gate = deferred<ExecResult>();
    script.on("session.eval", () => gate.promise);
    const desk = await mountDesktop(script);
    setEditor("display 1\ndisplay 2\n");

    pressInEditor("Enter");
    await waitFor(() => expect(evals(desk)).toHaveLength(1));
    const afterFirst = editorView().state.selection.main.head;
    expect(afterFirst).toBe("display 1\n".length);

    desk.clock.now += 1_000;
    pressInEditor("Enter");
    expect(await screen.findByTestId(TESTIDS.errorBanner)).toHaveTextContent("still running");
    expect(evals(desk)).toHaveLength(1);
    // `display 2` was not run, so the cursor is still on it.
    expect(editorView().state.selection.main.head).toBe(afterFirst);

    await act(async () => {
      gate.resolve(execResult());
    });
    await idle(desk);
  });

  it("run.file and Ctrl+Shift+Enter run the whole do-file, once per keystroke", async () => {
    const desk = await mountDesktop();
    setEditor("display 1\ndisplay 2\n");

    pressInEditor("Enter", { shift: true });
    menu(desk, MENU_ACTIONS.runFile, { after: 5 });
    await waitFor(() => expect(evals(desk)).toEqual(["display 1\ndisplay 2"]));
    await idle(desk);
    expect(queryId(TESTIDS.errorBanner)).toBeNull();

    menu(desk, MENU_ACTIONS.runFile, { after: 250 });
    await waitFor(() => expect(evals(desk)).toHaveLength(2));
  });

  it("run.cancel and Ctrl+. cancel the running command once", async () => {
    const script = fixtureSession();
    const gate = deferred<ExecResult>();
    script.on("session.eval", () => gate.promise);
    script.on("session.cancel", interrupted(script));
    const desk = await mountDesktop(script);

    // Nothing is running: neither path does anything.
    act(() => {
      fireEvent.keyDown(window, { key: ".", ctrlKey: true });
    });
    menu(desk, MENU_ACTIONS.runCancel, { after: 1_000 });
    expect(script.calls("session.cancel")).toHaveLength(0);

    setEditor("mata: while (1) { }\n");
    desk.clock.now += 1_000;
    pressInEditor("Enter");
    await waitFor(() => expect(byId(TESTIDS.cancelButton)).toBeEnabled());

    // Ctrl+. in the window, and the same keystroke from the Run menu.
    desk.clock.now += 1_000;
    act(() => {
      fireEvent.keyDown(window, { key: ".", ctrlKey: true });
    });
    menu(desk, MENU_ACTIONS.runCancel, { after: 8 });
    await waitFor(() => expect(script.calls("session.cancel")).toHaveLength(1));
    expect(byId(TESTIDS.cancelButton)).toHaveTextContent("Cancelling");
    await act(async () => {});
    expect(script.calls("session.cancel")).toHaveLength(1);

    await act(async () => {
      gate.resolve(execResult({ ok: false, cancelled: true, rc: 1 }));
    });
    await idle(desk);
  });
});

describe("Save from the menu and from the keyboard", () => {
  it("file.save asks for a name when the do-file has none", async () => {
    const desk = await mountDesktop();
    expect(queryId(TESTIDS.savePathInput)).toBeNull();

    menu(desk, MENU_ACTIONS.fileSave);
    const input = await screen.findByTestId(TESTIDS.savePathInput);
    expect(desk.script.calls("files.write_do")).toHaveLength(0);

    // Escape belongs to the webview: it closes the row and nothing else happens.
    fireEvent.keyDown(input, { key: "Escape" });
    expect(queryId(TESTIDS.savePathInput)).toBeNull();

    desk.clock.now += 1_000;
    pressInEditor("s");
    fireEvent.change(await screen.findByTestId(TESTIDS.savePathInput), {
      target: { value: "notes" },
    });
    await act(async () => {
      fireEvent.click(byId(TESTIDS.savePathSubmit));
    });
    await waitFor(() =>
      expect(byId(TESTIDS.editorFileName)).toHaveAttribute("data-path", "notes.do"),
    );
    expect(desk.script.calls("files.write_do")).toHaveLength(1);
  });

  it("file.save and Ctrl+S write a named do-file once per keystroke", async () => {
    const desk = await mountDesktop();
    await act(async () => {
      await desk.store.openDo("analysis.do");
    });
    typeAtEnd("display 5\n");
    await waitFor(() => expect(byId(TESTIDS.editorFileName)).toHaveAttribute("data-dirty", "true"));

    pressInEditor("s");
    menu(desk, MENU_ACTIONS.fileSave, { after: 20 });
    await waitFor(() =>
      expect(byId(TESTIDS.editorFileName)).toHaveAttribute("data-dirty", "false"),
    );
    const writes = desk.script.calls("files.write_do");
    expect(writes).toHaveLength(1);
    expect(writes[0].params).toEqual({ path: "analysis.do", content: "display 2+2\ndisplay 5\n" });
    expect(queryId(TESTIDS.savePathInput)).toBeNull();

    // The shell hears that there is nothing left to save.
    await waitFor(() => expect(desk.menuStates().at(-1)).toMatchObject({ canSave: false }));
  });
});

describe("Undo and Redo from the menu and from the keyboard", () => {
  it("edit.undo and edit.redo act on the do-file", async () => {
    const desk = await mountDesktop();
    typeAtEnd("display 1\n");
    typeAtEnd("display 2\n");

    menu(desk, MENU_ACTIONS.editUndo);
    expect(editorText()).toBe(`${STARTER_DO}display 1\n`);
    menu(desk, MENU_ACTIONS.editUndo, { after: 5 });
    expect(editorText()).toBe(STARTER_DO);
    menu(desk, MENU_ACTIONS.editRedo, { after: 5 });
    expect(editorText()).toBe(`${STARTER_DO}display 1\n`);
    // The store's copy of the do-file follows.
    expect(desk.store.getState().doc.text).toBe(`${STARTER_DO}display 1\n`);
  });

  it("Ctrl+Z undoes one step, however the keystroke is delivered", async () => {
    const desk = await mountDesktop();
    typeAtEnd("a\n");
    typeAtEnd("b\n");
    typeAtEnd("c\n");

    // In the editor only: one step (CodeMirror's own history binding must not run as well).
    pressInEditor("z");
    expect(editorText()).toBe(`${STARTER_DO}a\nb\n`);

    // The same keystroke from the native Edit menu, 15 ms later: still one step.
    menu(desk, MENU_ACTIONS.editUndo, { after: 15 });
    expect(editorText()).toBe(`${STARTER_DO}a\nb\n`);

    // A held key repeats on both paths: one step per repeat.
    desk.clock.now += 300;
    for (let repeat = 0; repeat < 2; repeat += 1) {
      pressInEditor("z");
      menu(desk, MENU_ACTIONS.editUndo, { after: 2 });
      desk.clock.now += 28;
    }
    expect(editorText()).toBe(STARTER_DO);
  });

  it("Ctrl+Shift+Z and Ctrl+Y redo one step each", async () => {
    const desk = await mountDesktop();
    typeAtEnd("a\n");
    typeAtEnd("b\n");
    pressInEditor("z");
    desk.clock.now += 300;
    pressInEditor("z");
    expect(editorText()).toBe(STARTER_DO);

    desk.clock.now += 300;
    pressInEditor("z", { shift: true });
    menu(desk, MENU_ACTIONS.editRedo, { after: 6 });
    expect(editorText()).toBe(`${STARTER_DO}a\n`);

    desk.clock.now += 300;
    pressInEditor("y");
    menu(desk, MENU_ACTIONS.editRedo, { after: 6 });
    expect(editorText()).toBe(`${STARTER_DO}a\nb\n`);
  });

  it("the platform's own Undo command counts as the menu's delivery", async () => {
    const desk = await mountDesktop();
    typeAtEnd("a\n");
    typeAtEnd("b\n");
    const nativeUndo = () =>
      act(() => {
        fireEvent(
          byId(TESTIDS.doEditorContent),
          new InputEvent("beforeinput", {
            inputType: "historyUndo",
            bubbles: true,
            cancelable: true,
          }),
        );
      });

    // macOS: Cmd+Z reaches the editor's key binding, and the Edit menu's Undo then issues the
    // native command for the same keystroke.
    pressInEditor("z");
    desk.clock.now += 4;
    nativeUndo();
    expect(editorText()).toBe(`${STARTER_DO}a\n`);

    // Chosen from the menu with the mouse, it undoes.
    desk.clock.now += 300;
    nativeUndo();
    expect(editorText()).toBe(STARTER_DO);
  });

  it("leaves another text field's history to that field", async () => {
    const desk = await mountDesktop();
    typeAtEnd("display 1\n");
    const execCommand = vi.fn(() => true);
    Object.defineProperty(document, "execCommand", { value: execCommand, configurable: true });
    try {
      const command = byId(TESTIDS.commandInput);
      command.focus();
      expect(document.activeElement).toBe(command);

      menu(desk, MENU_ACTIONS.editUndo);
      expect(execCommand).toHaveBeenCalledWith("undo");
      menu(desk, MENU_ACTIONS.editRedo);
      expect(execCommand).toHaveBeenLastCalledWith("redo");
      // The do-file was not touched.
      expect(editorText()).toBe(`${STARTER_DO}display 1\n`);
    } finally {
      Reflect.deleteProperty(document, "execCommand");
    }
  });
});

describe("View from the menu", () => {
  it("view.value_labels and view.esample set what the data browser shows", async () => {
    const desk = await mountDesktop();
    const labels = byId(TESTIDS.valueLabelToggle);
    expect(labels).toHaveAttribute("aria-pressed", "true");

    menu(desk, MENU_ACTIONS.viewValueLabels, { checked: false });
    expect(labels).toHaveAttribute("aria-pressed", "false");
    menu(desk, MENU_ACTIONS.viewValueLabels, { checked: false });
    expect(labels).toHaveAttribute("aria-pressed", "false");
    await waitFor(() => expect(desk.menuStates().at(-1)).toMatchObject({ valueLabels: false }));

    // The toggle in the pane is reported back, so the native check mark follows it.
    fireEvent.click(labels);
    await waitFor(() => expect(desk.menuStates().at(-1)).toMatchObject({ valueLabels: true }));

    // No estimation sample: the highlight cannot be turned on.
    menu(desk, MENU_ACTIONS.viewEsample, { checked: true });
    expect(byId(TESTIDS.esampleToggle)).toHaveAttribute("aria-pressed", "false");
    expect(queryId(TESTIDS.esampleBadge)).toBeNull();
  });

  it("view.theme.* set the theme choice, and the choice is reported to the shell", async () => {
    const desk = await mountDesktop();
    const toggle = byId(TESTIDS.themeToggle);
    expect(toggle).toHaveAttribute("data-theme-choice", "system");

    menu(desk, MENU_ACTIONS.viewThemeDark, { checked: true });
    expect(toggle).toHaveAttribute("data-theme-choice", "dark");
    expect(document.documentElement).toHaveAttribute("data-theme", "dark");
    expect(window.localStorage.getItem("rustata:theme")).toBe('"dark"');
    await waitFor(() => expect(desk.menuStates().at(-1)).toMatchObject({ theme: "dark" }));

    menu(desk, MENU_ACTIONS.viewThemeLight, { checked: true });
    expect(document.documentElement).toHaveAttribute("data-theme", "light");
    await waitFor(() => expect(desk.menuStates().at(-1)).toMatchObject({ theme: "light" }));

    menu(desk, MENU_ACTIONS.viewThemeSystem, { checked: true });
    expect(document.documentElement).not.toHaveAttribute("data-theme");
    await waitFor(() => expect(desk.menuStates().at(-1)).toMatchObject({ theme: "system" }));

    // The top bar's own toggle flips directly to the opposite theme and keeps the native menu in step.
    fireEvent.click(toggle);
    await waitFor(() => expect(desk.menuStates().at(-1)).toMatchObject({ theme: "dark" }));
    fireEvent.click(toggle);
    await waitFor(() => expect(desk.menuStates().at(-1)).toMatchObject({ theme: "light" }));
  });
});

describe("keys the webview keeps", () => {
  it("Escape closes the Files panel and is never a menu action", async () => {
    const script = fixtureSession();
    const gate = deferred<ExecResult>();
    script.on("session.eval", () => gate.promise);
    script.on("session.cancel", () => ({ requested: true, request_id: null }));
    const desk = await mountDesktop(script);
    const dispatch = vi.spyOn(desk.store.menuActions, "dispatch");

    setEditor("mata: while (1) { }\n");
    pressInEditor("Enter");
    await waitFor(() => expect(byId(TESTIDS.cancelButton)).toBeEnabled());
    dispatch.mockClear();

    fireEvent.click(byId(TESTIDS.fileBrowserToggle));
    expect(await screen.findByTestId(TESTIDS.fileBrowser)).toBeInTheDocument();
    act(() => {
      fireEvent.keyDown(window, { key: "Escape" });
    });
    expect(queryId(TESTIDS.fileBrowser)).toBeNull();
    act(() => {
      fireEvent.keyDown(byId(TESTIDS.doEditorContent), { key: "Escape", keyCode: 27 });
    });

    expect(dispatch).not.toHaveBeenCalled();
    expect(script.calls("session.cancel")).toHaveLength(0);
    expect(desk.store.getState().running).not.toBeNull();

    await act(async () => {
      gate.resolve(execResult());
    });
    await idle(desk);
  });

  it("Ctrl+O belongs to the shell's native dialog on the desktop", async () => {
    await mountDesktop();
    const event = new KeyboardEvent("keydown", {
      key: "o",
      ctrlKey: true,
      bubbles: true,
      cancelable: true,
    });
    act(() => {
      window.dispatchEvent(event);
    });
    expect(event.defaultPrevented).toBe(false);
    expect(queryId(TESTIDS.fileBrowser)).toBeNull();
  });

  it("Ctrl+O and Ctrl+Shift+O open the workspace files in the browser", async () => {
    const bench = createWorkbench();
    render(<App store={bench.store} />);
    const press = (shiftKey: boolean) => {
      const event = new KeyboardEvent("keydown", {
        key: shiftKey ? "O" : "o",
        ctrlKey: true,
        shiftKey,
        bubbles: true,
        cancelable: true,
      });
      act(() => {
        window.dispatchEvent(event);
      });
      return event;
    };

    // Before sign-in the key is the browser's.
    expect(press(false).defaultPrevented).toBe(false);
    expect(queryId(TESTIDS.fileBrowser)).toBeNull();

    await act(async () => {
      await bench.store.start(bench.server.token);
    });
    await waitFor(() => expect(status()).toHaveAttribute("data-state", "connected"));

    expect(press(false).defaultPrevented).toBe(true);
    expect(await screen.findByTestId(TESTIDS.fileBrowser)).toBeInTheDocument();
    act(() => {
      fireEvent.keyDown(window, { key: "Escape" });
    });
    expect(queryId(TESTIDS.fileBrowser)).toBeNull();

    expect(press(true).defaultPrevented).toBe(true);
    expect(await screen.findByTestId(TESTIDS.fileBrowser)).toBeInTheDocument();
    // Other modifiers are somebody else's shortcut.
    act(() => {
      fireEvent.keyDown(window, { key: "Escape" });
    });
    const withAlt = new KeyboardEvent("keydown", {
      key: "o",
      ctrlKey: true,
      altKey: true,
      bubbles: true,
      cancelable: true,
    });
    act(() => {
      window.dispatchEvent(withAlt);
    });
    expect(withAlt.defaultPrevented).toBe(false);
    expect(queryId(TESTIDS.fileBrowser)).toBeNull();
  });
});
