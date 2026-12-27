/**
 * `sysuse auto` in the results stream: the engine's error as it is, and under it why Rustata does
 * not have the dataset and what to open instead (the browser and the desktop differ).
 */

import { act, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";

import { App } from "../App";
import type { DatasetMeta, ExecResult } from "../protocol/types";
import { WorkbenchStore } from "../state/store";
import { execResult, fixtureResult, fixtureSession, type SessionScript } from "../test/session";
import {
  createDesktopWorkbench,
  createWorkbench,
  disposeWorkbenches,
  settled,
} from "../test/workbench";
import { TESTIDS } from "../testids";

const byId = (id: string) => screen.getByTestId(id);
const queryId = (id: string) => screen.queryByTestId(id);

const notFound = (message: string): ExecResult =>
  execResult({ ok: false, rc: 601, output: "", error: { rc: 601, message } });

/** A session without Stata's datasets, where the user's own `mine.dta` is on the ado path. */
function session(): SessionScript {
  return fixtureSession().on("session.eval", (params) => {
    const code = String(params.code);
    const file = /\bsysuse (\w+)/.exec(code)?.[1];
    if (code === "use auto") return notFound("file auto.dta not found");
    if (file && file !== "mine") return notFound(`file "${file}.dta" not found`);
    return execResult({ output: "" });
  });
}

/** The browser playground: the same session behind a transport that calls itself `wasm`. */
async function mountWasm(script = session()): Promise<WorkbenchStore> {
  const { transport, server } = createWorkbench(script);
  Object.defineProperty(transport, "kind", { value: "wasm" });
  const store = new WorkbenchStore(transport, { schedule: (apply) => queueMicrotask(apply) });
  render(<App store={store} />);
  await act(async () => {
    await store.start(server.token);
    await settled({ store });
  });
  return store;
}

async function mountDesktop(): Promise<WorkbenchStore> {
  const { store } = createDesktopWorkbench(session());
  render(<App store={store} />);
  await act(async () => {
    await store.start();
    await settled({ store });
  });
  return store;
}

async function run(code: string) {
  const before = screen.queryAllByTestId(TESTIDS.streamEntry).length;
  fireEvent.change(byId(TESTIDS.commandInput), { target: { value: code } });
  await act(async () => {
    fireEvent.submit(byId(TESTIDS.commandInput).closest("form")!);
  });
  await waitFor(() => {
    const entries = screen.getAllByTestId(TESTIDS.streamEntry);
    expect(entries).toHaveLength(before + 1);
    expect(entries.at(-1)).not.toHaveAttribute("data-status", "running");
  });
}

afterEach(() => {
  disposeWorkbenches();
  window.localStorage.clear();
  vi.restoreAllMocks();
});

describe("the hint under a sysuse that found nothing", () => {
  it("explains auto.dta in the browser and leaves the engine's error as it is", async () => {
    const store = await mountWasm();
    await run("sysuse auto, clear");

    const error = byId(TESTIDS.streamError);
    expect(error).toHaveAttribute("data-rc", "601");
    expect(error).toHaveTextContent('file "auto.dta" not found');
    expect(error).toHaveTextContent("r(601)");

    const hint = byId(TESTIDS.sysuseHint);
    expect(hint).toHaveAttribute("data-file", "auto.dta");
    expect(error.compareDocumentPosition(hint)).toBe(Node.DOCUMENT_POSITION_FOLLOWING);
    expect(hint).toHaveAccessibleName("auto.dta isn’t included in Rustata");
    expect(hint).toHaveTextContent(
      "It comes with Stata. Start from a tutorial or your own data instead.",
    );

    const tutorials = within(within(hint).getByRole("list", { name: "Tutorials:" })).getAllByRole(
      "button",
    );
    expect(tutorials.map((button) => button.textContent)).toEqual([
      "OLS, Margins & Scatter",
      "Panel TWFE / DiD",
      "High-Dim FE IV (2SLS)",
    ]);
    const openDo = vi.spyOn(store, "openDo").mockResolvedValue(true);
    fireEvent.click(tutorials[1]);
    expect(openDo).toHaveBeenCalledExactlyOnceWith("02_panel_twfe_reghdfe.do");

    fireEvent.click(within(hint).getByRole("button", { name: "Open Dataset…" }));
    expect(await screen.findByTestId(TESTIDS.fileBrowser)).toBeInTheDocument();
  });

  it("offers the desktop its own files and no browser tutorials", async () => {
    await mountDesktop();
    await run("quietly sysuse nlsw88, clear");

    const hint = byId(TESTIDS.sysuseHint);
    expect(hint).toHaveAccessibleName("nlsw88.dta isn’t included in Rustata");
    expect(hint).toHaveTextContent("It comes with Stata. Open a dataset of your own instead.");
    expect(hint).not.toHaveTextContent(/tutorial|browser/i);
    expect(within(hint).getAllByRole("button")).toEqual([byId(TESTIDS.sysuseHintOpenDataset)]);

    fireEvent.click(byId(TESTIDS.sysuseHintOpenDataset));
    expect(await screen.findByTestId(TESTIDS.fileBrowser)).toBeInTheDocument();
  });

  it("does not say that a name the user made up comes with Stata", async () => {
    await mountWasm();
    await run("sysuse mydata, clear");
    const hint = byId(TESTIDS.sysuseHint);
    expect(hint).toHaveAccessibleName("Stata’s sysuse datasets aren’t included in Rustata");
    expect(hint).not.toHaveTextContent(/mydata|comes with Stata/);
  });

  it("explains a do-file that stops at sysuse", async () => {
    const store = await mountWasm(
      session().on("session.run_file", () => notFound('file "census.dta" not found')),
    );
    await act(async () => {
      await store.openDo("analysis.do");
    });
    act(() => store.setDocText("* Table 1\nsysuse census, clear\nsummarize pop\n"));
    await act(async () => {
      await store.runDocument();
    });
    expect(byId(TESTIDS.streamCommand)).toHaveTextContent('do "analysis.do"');
    expect(byId(TESTIDS.sysuseHint)).toHaveAccessibleName("census.dta isn’t included in Rustata");
  });

  it("stays away from a sysuse that worked and from the r(601) of other commands", async () => {
    await mountWasm();
    await run("sysuse mine, clear");
    expect(screen.getAllByTestId(TESTIDS.streamEntry).at(-1)).toHaveAttribute("data-status", "ok");
    await run("use auto");
    expect(byId(TESTIDS.streamError)).toHaveAttribute("data-rc", "601");
    expect(queryId(TESTIDS.sysuseHint)).toBeNull();
  });

  it("cannot open anything while the session is away", async () => {
    const store = await mountWasm();
    await run("sysuse auto");
    act(() => store.transport.close());
    for (const button of within(byId(TESTIDS.sysuseHint)).getAllByRole("button")) {
      expect(button).toBeDisabled();
    }
  });
});

describe("the browser playground's welcome", () => {
  it("invites the user's do-files without naming Stata", async () => {
    const loaded = fixtureResult<DatasetMeta>("dataset_meta.json", "meta");
    const empty = { ...loaded, n_obs: 0, n_vars: 0, variables: [], value_label_names: [] };
    await mountWasm(session().on("dataset.meta", () => empty));
    const welcome = byId(TESTIDS.resultsWelcome);
    expect(
      within(welcome).getByRole("heading", { name: "Run your do-files in your browser" }),
    ).toBeVisible();
    expect(welcome).not.toHaveTextContent(/\bstata\b/i);
  });
});
