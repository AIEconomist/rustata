/**
 * The settings of the desktop app: opened from the top bar, the native menu or the keyboard, and
 * every switch takes effect at once.
 */

import { act, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, describe, expect, it } from "vitest";

import { App } from "./App";
import type { DesktopTelemetryState } from "./lib/telemetry";
import { MENU_ACTIONS } from "./menu/actions";
import type { AppUpdate } from "./protocol/transport";
import {
  createDesktopWorkbench,
  disposeWorkbenches,
  type DesktopWorkbench,
} from "./test/workbench";
import { TESTIDS } from "./testids";

const UPDATES: AppUpdate = {
  phase: "none",
  version: null,
  current: "0.2.0-beta.6",
  percent: null,
  installs: true,
  error: null,
  automatic: true,
  off: null,
};
const REPORTS: DesktopTelemetryState = {
  enabled: true,
  env_disabled: false,
  notice_dismissed: true,
  configured: true,
};

const byId = (id: string) => screen.getByTestId(id);
const queryId = (id: string) => screen.queryByTestId(id);
const dialog = () => within(byId(TESTIDS.settingsDialog)).getByRole("dialog");
/** Click as a mouse does: the press counts too, and moves the focus. */
async function click(target: HTMLElement) {
  await act(async () => {
    fireEvent.mouseDown(target);
    target.focus();
    if (target.isConnected) fireEvent.click(target);
  });
}

function press(key: string, modifiers: { shiftKey?: boolean } = {}) {
  fireEvent.keyDown(document.activeElement ?? document.body, { key, ...modifiers });
}
const notice = () => screen.queryByText(/Rustata sends anonymous crash reports/);

/** The Tauri runtime that `lib/telemetry.ts` talks to, holding the report settings. */
function shellReports(state: DesktopTelemetryState | null) {
  const shell = { state };
  Object.assign(window, {
    __TAURI_INTERNALS__: {
      invoke: (command: string, args: { enabled?: boolean; noticeDismissed?: boolean } = {}) => {
        if (shell.state === null) return Promise.reject(`command ${command} not found`);
        if (command === "rustata_telemetry_set") {
          shell.state = {
            ...shell.state,
            enabled: args.enabled ?? shell.state.enabled,
            notice_dismissed: args.noticeDismissed ?? shell.state.notice_dismissed,
          };
        }
        return Promise.resolve(shell.state);
      },
    },
  });
  return shell;
}

async function mount(
  update: AppUpdate | null = UPDATES,
  reports: DesktopTelemetryState | null = REPORTS,
): Promise<DesktopWorkbench & { shell: ReturnType<typeof shellReports> }> {
  const shell = shellReports(reports);
  const desk = createDesktopWorkbench();
  desk.tauri.update = update;
  render(<App store={desk.store} />);
  await act(async () => {
    await desk.store.start();
  });
  await waitFor(() => expect(desk.store.getState().meta).not.toBeNull());
  return Object.assign(desk, { shell });
}

afterEach(() => {
  disposeWorkbenches();
  Reflect.deleteProperty(window, "__TAURI_INTERNALS__");
  window.localStorage.clear();
  document.documentElement.removeAttribute("data-theme");
});

describe("settings of the desktop app", () => {
  it("opens from the top bar, keeps the keyboard inside, and gives the focus back", async () => {
    await mount();
    // The bar itself says nothing about reports or a working connection.
    expect(within(screen.getByRole("banner")).queryByText(/telemetry|desktop/i)).toBeNull();

    await click(byId(TESTIDS.settingsButton));
    expect(dialog()).toHaveAccessibleName("Settings");
    expect(dialog()).toHaveFocus();
    const order = [
      TESTIDS.settingsClose,
      TESTIDS.settingsTheme,
      TESTIDS.settingsUpdates,
      TESTIDS.settingsReports,
    ];
    for (const id of [...order, order[0]]) {
      press("Tab");
      expect(byId(id), id).toHaveFocus();
    }
    press("Tab", { shiftKey: true });
    expect(byId(TESTIDS.settingsReports)).toHaveFocus();

    press("Escape");
    expect(queryId(TESTIDS.settingsDialog)).toBeNull();
    expect(byId(TESTIDS.settingsButton)).toHaveFocus();

    await click(byId(TESTIDS.settingsButton));
    await click(byId(TESTIDS.settingsClose));
    expect(queryId(TESTIDS.settingsDialog)).toBeNull();
    // A click beside it closes it too, one inside does not.
    await click(byId(TESTIDS.settingsButton));
    await click(dialog());
    await click(byId(TESTIDS.settingsDialog));
    expect(queryId(TESTIDS.settingsDialog)).toBeNull();
  });

  it("opens from the native menu and with Ctrl+comma", async () => {
    const desk = await mount();
    act(() => desk.menu(MENU_ACTIONS.appSettings));
    expect(dialog()).toBeInTheDocument();
    fireEvent.click(byId(TESTIDS.settingsClose));
    desk.clock.now += 1_000;
    fireEvent.keyDown(window, { key: ",", ctrlKey: true });
    expect(dialog()).toBeInTheDocument();
  });

  it("turns usage reports off and on", async () => {
    const desk = await mount(UPDATES, { ...REPORTS, notice_dismissed: false });
    await waitFor(() => expect(notice()).toBeInTheDocument());
    await click(byId(TESTIDS.settingsButton));
    const reports = screen.getByRole("switch", { name: "Send anonymous usage reports" });
    expect(reports).toBeChecked();
    expect(reports).toHaveAccessibleDescription(
      "Crash reports and the names of the commands you run. Never your code, file paths or data.",
    );
    await click(reports);
    expect(reports).not.toBeChecked();
    expect(desk.shell.state?.enabled).toBe(false);
    // Decided here, so the first-launch notice has nothing left to ask.
    expect(notice()).toBeNull();
    await click(reports);
    expect(reports).toBeChecked();
    expect(desk.shell.state?.enabled).toBe(true);
  });

  it("turns the update checks off and on, and names the running version", async () => {
    const desk = await mount();
    await click(byId(TESTIDS.settingsButton));
    const updates = screen.getByRole("switch", { name: "Check for updates automatically" });
    expect(updates).toBeChecked();
    expect(updates).toHaveAccessibleDescription(
      "Rustata asks rustata.org every few hours. You have version 0.2.0-beta.6.",
    );
    await click(screen.getByText("Check for updates automatically"));
    expect(updates).not.toBeChecked();
    expect(desk.tauri.invocations.at(-1)).toMatchObject({
      command: "rustata_update_automatic",
      args: { automatic: false },
    });
    await click(updates);
    expect(updates).toBeChecked();
  });

  it("says why a switch cannot be used", async () => {
    const off = "This copy of Rustata was built from source, so it doesn’t update itself.";
    const desk = await mount(
      { ...UPDATES, automatic: false, off },
      { ...REPORTS, enabled: false, env_disabled: true },
    );
    fireEvent.click(byId(TESTIDS.settingsButton));
    expect(byId(TESTIDS.settingsUpdates)).toBeDisabled();
    expect(byId(TESTIDS.settingsUpdates)).toHaveAccessibleDescription(off);
    expect(byId(TESTIDS.settingsReports)).toBeDisabled();
    expect(byId(TESTIDS.settingsReports)).not.toBeChecked();
    expect(byId(TESTIDS.settingsReports)).toHaveAccessibleDescription(
      "Turned off on this computer: RUSTATA_TELEMETRY is set.",
    );
    desk.dispose();
  });

  it("says so when this copy sends no reports, and drops what an older shell lacks", async () => {
    await mount(null, { ...REPORTS, configured: false });
    fireEvent.click(byId(TESTIDS.settingsButton));
    expect(queryId(TESTIDS.settingsUpdates)).toBeNull();
    expect(byId(TESTIDS.settingsReports)).toBeDisabled();
    expect(byId(TESTIDS.settingsReports)).not.toBeChecked();
    expect(byId(TESTIDS.settingsReports)).toHaveAccessibleDescription(
      "This copy of Rustata was built from source, so it sends no reports.",
    );
  });

  it("sets the theme, also back to the system's", async () => {
    const desk = await mount();
    fireEvent.click(byId(TESTIDS.settingsButton));
    const theme = screen.getByRole("combobox", { name: "Theme" });
    expect(theme).toHaveValue("system");
    fireEvent.change(theme, { target: { value: "dark" } });
    expect(document.documentElement).toHaveAttribute("data-theme", "dark");
    await waitFor(() => expect(desk.menuStates().at(-1)).toMatchObject({ theme: "dark" }));
    fireEvent.change(theme, { target: { value: "system" } });
    expect(document.documentElement).not.toHaveAttribute("data-theme");
  });

  it("makes way for a question about unsaved changes", async () => {
    const desk = await mount();
    act(() => desk.store.setDocText("display 1\n"));
    fireEvent.click(byId(TESTIDS.settingsButton));
    act(() => void desk.store.newDoc());
    expect(byId(TESTIDS.discardDialog)).toBeInTheDocument();
    expect(queryId(TESTIDS.settingsDialog)).toBeNull();
    act(() => desk.store.openSettings());
    expect(queryId(TESTIDS.settingsDialog)).toBeNull();
  });

  it("makes way for a file opened from the shell", async () => {
    const desk = await mount();
    await click(byId(TESTIDS.settingsButton));
    await act(async () => desk.tauri.emit("rustata://open-file", { path: "analysis.do" }));
    expect(queryId(TESTIDS.settingsDialog)).toBeNull();
    await waitFor(() => expect(desk.store.getState().doc.path).toBe("analysis.do"));
  });
});
