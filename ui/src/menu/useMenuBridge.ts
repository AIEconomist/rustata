import { useEffect } from "react";

import { isApplePlatform, type ThemeChoice } from "../lib/browser";
import type { WorkbenchStore } from "../state/store";
import { MENU_ACTIONS } from "./actions";

interface ThemeControl {
  choice: ThemeChoice;
  setChoice: (choice: ThemeChoice) => void;
}

/**
 * True for Cmd (Apple) or Ctrl (elsewhere) with the key that types `key`. Shift is not looked
 * at: some layouts need it to type a full stop.
 */
function isModKey(event: KeyboardEvent, key: string): boolean {
  const mod = isApplePlatform() ? event.metaKey && !event.ctrlKey : event.ctrlKey && !event.metaKey;
  return mod && !event.altKey && event.key.toLowerCase() === key;
}

/**
 * The app's half of the menu wiring (the store and the editor pane hold the rest):
 *
 * - View > Theme sets the theme choice, and the choice is reported back so the shell checks the
 *   right item and tints the title bar;
 * - Cmd/Ctrl+. cancels the running command from anywhere in the window, through the same
 *   dispatcher as Run > Cancel Execution;
 * - Settings… and its Cmd/Ctrl+, open the settings of the desktop app;
 * - in the browser, where there is no File menu, Cmd/Ctrl+O and Cmd/Ctrl+Shift+O open the
 *   workspace's files. On the desktop those keys belong to the shell's native dialogs.
 *
 * Escape is deliberately not bound here: it closes the file panel, the save-name field and
 * autocomplete.
 */
export function useMenuBridge(store: WorkbenchStore, theme: ThemeControl): void {
  const { choice, setChoice } = theme;

  useEffect(() => {
    store.setMenuTheme(choice);
  }, [store, choice]);

  useEffect(() => {
    const menu = store.menuActions;
    const off = [
      menu.on(MENU_ACTIONS.viewThemeSystem, () => setChoice("system")),
      menu.on(MENU_ACTIONS.viewThemeLight, () => setChoice("light")),
      menu.on(MENU_ACTIONS.viewThemeDark, () => setChoice("dark")),
      menu.on(MENU_ACTIONS.appSettings, () => store.openSettings()),
    ];
    return () => {
      for (const stop of off) stop();
    };
  }, [store, setChoice]);

  useEffect(() => {
    const onKeyDown = (event: KeyboardEvent) => {
      if (event.defaultPrevented) return;
      if (isModKey(event, ".")) {
        event.preventDefault();
        store.menuActions.dispatch(MENU_ACTIONS.runCancel, "keymap");
        return;
      }
      if (store.transport.kind === "tauri" && isModKey(event, ",")) {
        event.preventDefault();
        store.menuActions.dispatch(MENU_ACTIONS.appSettings, "keymap");
        return;
      }
      if (store.transport.kind !== "websocket") return;
      if (store.getState().connection.state !== "connected") return;
      // With or without Shift (Open Dataset…, Open Do-File…): the browser has one file panel.
      if (isModKey(event, "o")) {
        event.preventDefault();
        store.setFilesOpen(true);
      }
    };
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, [store]);
}
