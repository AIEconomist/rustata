/**
 * Menu actions: one vocabulary and one dispatcher for everything a native menu item and a
 * keyboard shortcut can both ask the workbench to do.
 *
 * The ids are the desktop shell's menu item ids (`crates/rustata-app/src/menu.rs`), which are
 * also the `action` of `rustata://menu-action`. With a native menu, one keystroke can reach the
 * workbench as a menu event (the accelerator), as a key event in the webview (the editor's
 * keymap), or as both, depending on the OS and on what has focus. Both paths therefore end in
 * {@link MenuActionDispatcher.dispatch}, which runs the action once.
 */

/** The menu items the shell routes to the workbench (`Route::Webview` in `menu.rs`). */
export const MENU_ACTIONS = {
  fileSave: "file.save",
  editUndo: "edit.undo",
  editRedo: "edit.redo",
  runSelection: "run.selection",
  runFile: "run.file",
  runCancel: "run.cancel",
  viewValueLabels: "view.value_labels",
  viewEsample: "view.esample",
  viewThemeSystem: "view.theme.system",
  viewThemeLight: "view.theme.light",
  viewThemeDark: "view.theme.dark",
  appSettings: "app.settings",
} as const;

/**
 * Quit, or a click on the window's close button. The shell handles it by itself, and passes it on
 * only when the do-file or the dataset has unsaved changes or a command is running.
 */
export const QUIT_ACTION = "file.quit";

export type MenuActionId = (typeof MENU_ACTIONS)[keyof typeof MENU_ACTIONS] | typeof QUIT_ACTION;

/**
 * How an action reached the workbench: a key binding handled in the webview, or the native menu
 * (a click, its accelerator, or the platform's own Undo / Redo command).
 */
export type MenuActionSource = "keymap" | "menu";

export interface MenuActionDetail {
  /** A check item's state after the click. Absent for plain items and for key bindings. */
  checked?: boolean;
}

export type MenuActionHandler = (detail: MenuActionDetail) => void;

export type DispatchOutcome =
  /** A handler ran. */
  | "handled"
  /** The other path already delivered this keystroke: nothing ran. */
  | "duplicate"
  /** Nothing handles this action (yet): nothing ran. */
  | "unhandled";

/** How long the second delivery of one keystroke may trail the first. */
export const ACCELERATOR_DEDUPE_MS = 250;

export interface MenuActionDispatcherOptions {
  /** A monotonic clock in milliseconds. */
  now?: () => number;
  windowMs?: number;
}

function monotonicNow(): number {
  return typeof performance !== "undefined" ? performance.now() : Date.now();
}

/**
 * Runs menu actions, once per keystroke.
 *
 * An action is dropped when the same action already ran within {@link ACCELERATOR_DEDUPE_MS}
 * and came by the other path: that is one keystroke delivered twice. A repeat on the same path
 * is a second keystroke (a held Ctrl+Z, a quick second Ctrl+Enter) and runs.
 */
export class MenuActionDispatcher {
  private readonly handlers = new Map<string, Set<MenuActionHandler>>();
  private readonly lastRun = new Map<string, { source: MenuActionSource; at: number }>();
  private readonly now: () => number;
  private readonly windowMs: number;

  constructor(options: MenuActionDispatcherOptions = {}) {
    this.now = options.now ?? monotonicNow;
    this.windowMs = options.windowMs ?? ACCELERATOR_DEDUPE_MS;
  }

  /** Handle `action`. Returns the function that removes the handler. */
  on(action: MenuActionId, handler: MenuActionHandler): () => void {
    const set = this.handlers.get(action) ?? new Set();
    set.add(handler);
    this.handlers.set(action, set);
    return () => {
      set.delete(handler);
    };
  }

  /** Run `action` unless it is the second delivery of a keystroke that already ran it. */
  dispatch(
    action: string,
    source: MenuActionSource,
    detail: MenuActionDetail = {},
  ): DispatchOutcome {
    const handlers = this.handlers.get(action);
    if (!handlers || handlers.size === 0) return "unhandled";
    const at = this.now();
    const last = this.lastRun.get(action);
    if (last && last.source !== source && Math.abs(at - last.at) < this.windowMs) {
      return "duplicate";
    }
    this.lastRun.set(action, { source, at });
    for (const handler of [...handlers]) handler(detail);
    return "handled";
  }
}
