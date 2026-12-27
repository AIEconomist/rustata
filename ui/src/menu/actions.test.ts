import { readFileSync } from "node:fs";
import { dirname, resolve } from "node:path";
import { fileURLToPath } from "node:url";

import { describe, expect, it, vi } from "vitest";

import {
  ACCELERATOR_DEDUPE_MS,
  MENU_ACTIONS,
  MenuActionDispatcher,
  type MenuActionDetail,
} from "./actions";

/** A dispatcher on a clock the test moves by hand. */
function dispatcherAt(start = 1_000) {
  const clock = { now: start };
  const dispatcher = new MenuActionDispatcher({ now: () => clock.now });
  return { clock, dispatcher };
}

describe("menu action ids", () => {
  const menuSource = readFileSync(
    resolve(dirname(fileURLToPath(import.meta.url)), "../../../crates/rustata-app/src/menu.rs"),
    "utf8",
  );
  /** `ids::NAME` -> the id string, from `pub mod ids`. */
  const ids = new Map(
    [...menuSource.matchAll(/pub const (\w+): &str = "([^"]+)";/g)].map((match) => [
      match[1],
      match[2],
    ]),
  );

  it("are exactly the items the shell routes to the webview (menu.rs, Route::Webview)", () => {
    const table = /pub const ACTIONS: &\[MenuAction\] = &\[([\s\S]*?)\n\];/.exec(menuSource);
    expect(table, "menu.rs declares ACTIONS").not.toBeNull();
    const webview: string[] = [];
    const shell: string[] = [];
    // `action(ids::X, label, accelerator, Route::…, platforms)`, one argument per line, and
    // `check(ids::X, label)`; every check item is routed to the webview.
    const items = /action\(\s*ids::(\w+),([\s\S]*?)\n {4}\),|check\(ids::(\w+),/g;
    for (const item of table![1].matchAll(items)) {
      const name = item[1] ?? item[3];
      const id = ids.get(name);
      expect(id, name).toBeDefined();
      const route = item[1] === undefined ? "Webview" : /Route::(\w+)/.exec(item[2])?.[1];
      expect(["Shell", "Webview"], name).toContain(route);
      (route === "Shell" ? shell : webview).push(id!);
    }
    expect(shell.length + webview.length).toBe((table![1].match(/ids::/g) ?? []).length);
    expect(shell).toEqual([
      "file.open_dta",
      "file.open_do",
      "file.export.latex",
      "file.export.markdown",
      "file.export.csv",
      "file.quit",
      "help.check_updates",
      "help.command_line",
      "help.report_problem",
    ]);
    expect(Object.values(MENU_ACTIONS)).toEqual(webview);
    expect(webview).toEqual([
      "file.save",
      "edit.undo",
      "edit.redo",
      "run.selection",
      "run.file",
      "run.cancel",
      "view.value_labels",
      "view.esample",
      "view.theme.system",
      "view.theme.light",
      "view.theme.dark",
      "app.settings",
    ]);
  });

  it("share each accelerator with a key binding of the workbench, and leave Escape alone", () => {
    const accelerator = (id: string) => {
      const name = [...ids].find(([, value]) => value === id)![0];
      return new RegExp(`ids::${name},\\s*"[^"]*",\\s*(?:Some\\("([^"]+)"\\)|None)`).exec(
        menuSource,
      )?.[1];
    };
    expect(accelerator(MENU_ACTIONS.fileSave)).toBe("CmdOrCtrl+S");
    expect(accelerator(MENU_ACTIONS.editUndo)).toBe("CmdOrCtrl+Z");
    expect(accelerator(MENU_ACTIONS.editRedo)).toBe("CmdOrCtrl+Shift+Z");
    expect(accelerator(MENU_ACTIONS.runSelection)).toBe("CmdOrCtrl+Enter");
    expect(accelerator(MENU_ACTIONS.runFile)).toBe("CmdOrCtrl+Shift+Enter");
    expect(accelerator(MENU_ACTIONS.runCancel)).toBe("CmdOrCtrl+.");
    expect(accelerator(MENU_ACTIONS.appSettings)).toBe("CmdOrCtrl+,");
    // Escape closes the file panel, the save-name field and autocomplete: it stays in the webview.
    expect(menuSource).not.toMatch(/Some\("[^"]*Esc/i);
  });
});

describe("MenuActionDispatcher", () => {
  it("runs the handler of an action with the click's detail", () => {
    const { dispatcher } = dispatcherAt();
    const seen: MenuActionDetail[] = [];
    dispatcher.on(MENU_ACTIONS.viewValueLabels, (detail) => seen.push(detail));

    expect(dispatcher.dispatch(MENU_ACTIONS.viewValueLabels, "menu", { checked: false })).toBe(
      "handled",
    );
    expect(dispatcher.dispatch(MENU_ACTIONS.viewValueLabels, "menu")).toBe("handled");
    expect(seen).toEqual([{ checked: false }, {}]);
  });

  it("reports an action nothing handles, and stops calling a removed handler", () => {
    const { dispatcher } = dispatcherAt();
    expect(dispatcher.dispatch("help.shortcuts", "menu")).toBe("unhandled");
    expect(dispatcher.dispatch(MENU_ACTIONS.runFile, "keymap")).toBe("unhandled");

    const run = vi.fn();
    const off = dispatcher.on(MENU_ACTIONS.runFile, run);
    expect(dispatcher.dispatch(MENU_ACTIONS.runFile, "keymap")).toBe("handled");
    off();
    expect(dispatcher.dispatch(MENU_ACTIONS.runFile, "keymap")).toBe("unhandled");
    expect(run).toHaveBeenCalledTimes(1);
  });

  it("fires once when a key binding and the menu accelerator deliver the same keystroke", () => {
    const { clock, dispatcher } = dispatcherAt();
    const run = vi.fn();
    dispatcher.on(MENU_ACTIONS.runSelection, run);

    // The webview's key binding first, the native accelerator a moment later.
    expect(dispatcher.dispatch(MENU_ACTIONS.runSelection, "keymap")).toBe("handled");
    clock.now += 12;
    expect(dispatcher.dispatch(MENU_ACTIONS.runSelection, "menu")).toBe("duplicate");
    expect(run).toHaveBeenCalledTimes(1);

    // Still inside the window, at its very end.
    clock.now += ACCELERATOR_DEDUPE_MS - 13;
    expect(dispatcher.dispatch(MENU_ACTIONS.runSelection, "menu")).toBe("duplicate");
    expect(run).toHaveBeenCalledTimes(1);

    // After 250 ms it is a new keystroke and fires again.
    clock.now += 1;
    expect(dispatcher.dispatch(MENU_ACTIONS.runSelection, "menu")).toBe("handled");
    expect(run).toHaveBeenCalledTimes(2);
  });

  it("fires once whichever path delivers the keystroke first", () => {
    const { clock, dispatcher } = dispatcherAt();
    const save = vi.fn();
    dispatcher.on(MENU_ACTIONS.fileSave, save);

    expect(dispatcher.dispatch(MENU_ACTIONS.fileSave, "menu")).toBe("handled");
    clock.now += 3;
    expect(dispatcher.dispatch(MENU_ACTIONS.fileSave, "keymap")).toBe("duplicate");
    expect(save).toHaveBeenCalledTimes(1);

    clock.now += ACCELERATOR_DEDUPE_MS;
    expect(dispatcher.dispatch(MENU_ACTIONS.fileSave, "keymap")).toBe("handled");
    clock.now += 3;
    expect(dispatcher.dispatch(MENU_ACTIONS.fileSave, "menu")).toBe("duplicate");
    expect(save).toHaveBeenCalledTimes(2);
  });

  it("fires once per keystroke while a key repeats on both paths", () => {
    const { clock, dispatcher } = dispatcherAt();
    const undo = vi.fn();
    dispatcher.on(MENU_ACTIONS.editUndo, undo);

    // Ctrl+Z held: every repeat arrives twice, 30 ms apart, the two copies 2 ms apart.
    for (let repeat = 0; repeat < 10; repeat += 1) {
      dispatcher.dispatch(MENU_ACTIONS.editUndo, "keymap");
      clock.now += 2;
      dispatcher.dispatch(MENU_ACTIONS.editUndo, "menu");
      clock.now += 28;
    }
    expect(undo).toHaveBeenCalledTimes(10);

    // The same with the menu's copy arriving first.
    undo.mockClear();
    clock.now += 1_000;
    for (let repeat = 0; repeat < 10; repeat += 1) {
      dispatcher.dispatch(MENU_ACTIONS.editUndo, "menu");
      clock.now += 2;
      dispatcher.dispatch(MENU_ACTIONS.editUndo, "keymap");
      clock.now += 28;
    }
    expect(undo).toHaveBeenCalledTimes(10);
  });

  it("does not swallow a second keystroke on the same path", () => {
    const { clock, dispatcher } = dispatcherAt();
    const undo = vi.fn();
    dispatcher.on(MENU_ACTIONS.editUndo, undo);

    // Where only one path delivers (a browser has no native menu), a held or quickly repeated
    // key is that many keystrokes.
    for (let repeat = 0; repeat < 5; repeat += 1) {
      expect(dispatcher.dispatch(MENU_ACTIONS.editUndo, "keymap")).toBe("handled");
      clock.now += 30;
    }
    expect(undo).toHaveBeenCalledTimes(5);
  });

  it("guards each action separately", () => {
    const { clock, dispatcher } = dispatcherAt();
    const undo = vi.fn();
    const redo = vi.fn();
    dispatcher.on(MENU_ACTIONS.editUndo, undo);
    dispatcher.on(MENU_ACTIONS.editRedo, redo);

    dispatcher.dispatch(MENU_ACTIONS.editUndo, "keymap");
    clock.now += 5;
    // A different action is never a duplicate...
    expect(dispatcher.dispatch(MENU_ACTIONS.editRedo, "menu")).toBe("handled");
    clock.now += 5;
    // ...and does not make the guard forget the first one.
    expect(dispatcher.dispatch(MENU_ACTIONS.editUndo, "menu")).toBe("duplicate");
    expect(undo).toHaveBeenCalledTimes(1);
    expect(redo).toHaveBeenCalledTimes(1);
  });

  it("does not open a window for an action nothing handled", () => {
    const { clock, dispatcher } = dispatcherAt();
    expect(dispatcher.dispatch(MENU_ACTIONS.runCancel, "keymap")).toBe("unhandled");
    const cancel = vi.fn();
    dispatcher.on(MENU_ACTIONS.runCancel, cancel);
    clock.now += 5;
    expect(dispatcher.dispatch(MENU_ACTIONS.runCancel, "menu")).toBe("handled");
    expect(cancel).toHaveBeenCalledTimes(1);
  });

  it("defaults to a monotonic clock and the 250 ms window", () => {
    vi.useFakeTimers({ toFake: ["performance"] });
    try {
      const dispatcher = new MenuActionDispatcher();
      const run = vi.fn();
      dispatcher.on(MENU_ACTIONS.runFile, run);
      dispatcher.dispatch(MENU_ACTIONS.runFile, "keymap");
      vi.advanceTimersByTime(249);
      expect(dispatcher.dispatch(MENU_ACTIONS.runFile, "menu")).toBe("duplicate");
      vi.advanceTimersByTime(1);
      expect(dispatcher.dispatch(MENU_ACTIONS.runFile, "menu")).toBe("handled");
      expect(run).toHaveBeenCalledTimes(2);
    } finally {
      vi.useRealTimers();
    }
  });
});
