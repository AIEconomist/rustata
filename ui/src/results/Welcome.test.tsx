/**
 * The results pane before anything has run: the welcome (nothing in memory, nothing in the
 * stream) and the plain empty stream (a dataset in memory, results cleared).
 */

import { act, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";

import { App } from "../App";
import { shortcutLabel } from "../lib/browser";
import type { DatasetMeta } from "../protocol/types";
import { fixtureResult, fixtureSession, type SessionScript } from "../test/session";
import { createWorkbench, disposeWorkbenches, type Workbench } from "../test/workbench";
import { TESTIDS } from "../testids";

const byId = (id: string) => screen.getByTestId(id);
const queryId = (id: string) => screen.queryByTestId(id);
const entries = () => screen.queryAllByTestId(TESTIDS.streamEntry);

/** A session that starts with no data; `files.open_dta` puts the fixture dataset in memory. */
function emptySession(): SessionScript {
  const script = fixtureSession();
  const loaded = fixtureResult<DatasetMeta>("dataset_meta.json", "meta");
  const opened = fixtureResult<Record<string, unknown>>("files.json", "open_dta");
  let inMemory = false;
  script.on("dataset.meta", () =>
    inMemory ? loaded : { ...loaded, n_obs: 0, n_vars: 0, variables: [], value_label_names: [] },
  );
  script.on("files.open_dta", () => {
    inMemory = true;
    return opened;
  });
  return script;
}

async function mount(script: SessionScript): Promise<Workbench> {
  const workbench = createWorkbench(script);
  render(<App store={workbench.store} />);
  await act(async () => {
    await workbench.store.start(workbench.server.token);
  });
  await waitFor(() =>
    expect(byId(TESTIDS.connectionStatus)).toHaveAttribute("data-state", "connected"),
  );
  await waitFor(() => expect(workbench.store.getState().meta).not.toBeNull());
  return workbench;
}

async function typeCommand(code: string) {
  fireEvent.change(byId(TESTIDS.commandInput), { target: { value: code } });
  await act(async () => {
    fireEvent.submit(byId(TESTIDS.commandInput).closest("form")!);
  });
}

const settledEntries = (count: number) =>
  waitFor(() => {
    expect(entries()).toHaveLength(count);
    expect(entries().at(-1)).not.toHaveAttribute("data-status", "running");
  });

afterEach(() => {
  disposeWorkbenches();
  window.localStorage.clear();
});

describe("the results pane's welcome", () => {
  it("greets a session with nothing in memory", async () => {
    await mount(emptySession());
    const welcome = byId(TESTIDS.resultsWelcome);
    expect(byId(TESTIDS.resultsPane)).toContainElement(welcome);

    expect(within(welcome).getByRole("heading", { name: "Open a dataset or a do-file" })).toBeVisible();
    expect(welcome).toHaveTextContent(
      "Rustata runs your Stata code as it is. Results arrive here as tables you can copy and figures you can save.",
    );

    // Two ways in, each a neutral outlined button with its shortcut as a badge.
    const dataset = within(welcome).getByTestId(TESTIDS.welcomeOpenDataset);
    const doFile = within(welcome).getByTestId(TESTIDS.welcomeOpenDoFile);
    expect(within(welcome).getAllByRole("button")).toEqual([dataset, doFile]);
    expect(dataset).toHaveTextContent("Open Dataset…");
    expect(dataset.querySelector("kbd")).toHaveTextContent("Ctrl+O");
    expect(doFile).toHaveTextContent("Open Do-File…");
    expect(doFile.querySelector("kbd")).toHaveTextContent("Ctrl+Shift+O");
    for (const button of [dataset, doFile]) {
      expect(button).toBeEnabled();
      expect(button).toHaveClass("rs-btn");
      // Run is the only oxide-filled control in the product.
      expect(button).not.toHaveClass("rs-btn-run");
    }

    // The two shortcuts worth knowing.
    expect(welcome).toHaveTextContent("Ctrl+Enter run line or selection");
    expect(welcome).toHaveTextContent("Ctrl+. cancel");
    expect([...welcome.querySelectorAll("kbd")].map((key) => key.textContent)).toEqual([
      "Ctrl+O",
      "Ctrl+Shift+O",
      "Ctrl+Enter",
      "Ctrl+.",
    ]);

    // No illustration, no mark, nothing drawn in the brand colour.
    expect(welcome.querySelector("svg, img, canvas, picture")).toBeNull();
    expect(welcome.innerHTML).not.toMatch(/brand|oxide|rs-btn-run/);
    expect(welcome).not.toHaveTextContent(/version|tip/i);

    // The plain empty stream is the other state, never both.
    expect(queryId(TESTIDS.resultsEmpty)).toBeNull();
    expect(queryId(TESTIDS.resultsStream)).toBeNull();
    expect(byId(TESTIDS.clearResults)).toBeDisabled();
  });

  it("opens the workspace files from either action", async () => {
    await mount(emptySession());
    for (const id of [TESTIDS.welcomeOpenDataset, TESTIDS.welcomeOpenDoFile]) {
      fireEvent.click(byId(id));
      expect(await screen.findByTestId(TESTIDS.fileBrowser)).toBeInTheDocument();
      act(() => {
        fireEvent.keyDown(window, { key: "Escape" });
      });
      expect(queryId(TESTIDS.fileBrowser)).toBeNull();
    }
  });

  it("cannot open anything before the session is connected", async () => {
    const workbench = createWorkbench(emptySession());
    render(<App store={workbench.store} />);
    await act(async () => {
      await workbench.store.start();
    });
    expect(await screen.findByTestId(TESTIDS.loginModal)).toBeInTheDocument();
    expect(byId(TESTIDS.welcomeOpenDataset)).toBeDisabled();
    expect(byId(TESTIDS.welcomeOpenDoFile)).toBeDisabled();
  });

  it("gives way to the stream at the first result and returns on Clear while nothing is in memory", async () => {
    await mount(emptySession());
    expect(byId(TESTIDS.resultsWelcome)).toBeInTheDocument();

    await typeCommand("display 1+1");
    // Replaced as soon as the command is in the stream, not when it finishes.
    expect(queryId(TESTIDS.resultsWelcome)).toBeNull();
    await settledEntries(1);
    expect(byId(TESTIDS.resultsStream)).toBeInTheDocument();
    expect(queryId(TESTIDS.resultsWelcome)).toBeNull();
    expect(queryId(TESTIDS.resultsEmpty)).toBeNull();

    fireEvent.click(byId(TESTIDS.clearResults));
    expect(entries()).toHaveLength(0);
    expect(byId(TESTIDS.resultsWelcome)).toBeInTheDocument();
    expect(queryId(TESTIDS.resultsEmpty)).toBeNull();

    // And again: the welcome is a state of the pane, not a one-off.
    await typeCommand("display 2");
    await settledEntries(1);
    expect(queryId(TESTIDS.resultsWelcome)).toBeNull();
  });

  it("does not return on Clear once a dataset is in memory", async () => {
    const workbench = await mount(emptySession());
    expect(byId(TESTIDS.resultsWelcome)).toBeInTheDocument();

    await act(async () => {
      await workbench.store.openDta("data/census.dta");
    });
    await settledEntries(1);
    await waitFor(() => expect(byId(TESTIDS.datasetShape)).toHaveAttribute("data-vars", "3"));
    expect(queryId(TESTIDS.resultsWelcome)).toBeNull();

    fireEvent.click(byId(TESTIDS.clearResults));
    expect(entries()).toHaveLength(0);
    expect(queryId(TESTIDS.resultsWelcome)).toBeNull();
    const empty = byId(TESTIDS.resultsEmpty);
    expect(empty).toHaveTextContent("Results appear here");
    expect(empty).toHaveTextContent("Ctrl+Enter");
    expect(within(empty).queryByRole("button")).toBeNull();
  });

  it("is not shown to a session that already has a dataset in memory", async () => {
    await mount(fixtureSession());
    await waitFor(() => expect(byId(TESTIDS.datasetShape)).toHaveAttribute("data-vars", "3"));
    expect(queryId(TESTIDS.resultsWelcome)).toBeNull();
    expect(byId(TESTIDS.resultsEmpty)).toHaveTextContent("Results appear here");
  });

  it("writes its shortcuts the way the platform does", async () => {
    expect(shortcutLabel("O")).toBe("Ctrl+O");
    expect(shortcutLabel("O", { shift: true })).toBe("Ctrl+Shift+O");
    expect(shortcutLabel("Enter")).toBe("Ctrl+Enter");

    vi.spyOn(window.navigator, "platform", "get").mockReturnValue("MacIntel");
    expect(shortcutLabel("O")).toBe("⌘O");
    expect(shortcutLabel("O", { shift: true })).toBe("⇧⌘O");
    expect(shortcutLabel(".")).toBe("⌘.");

    await mount(emptySession());
    expect(
      [...byId(TESTIDS.resultsWelcome).querySelectorAll("kbd")].map((key) => key.textContent),
    ).toEqual(["⌘O", "⇧⌘O", "⌘Enter", "⌘."]);
  });
});
