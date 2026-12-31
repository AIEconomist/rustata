/**
 * End-to-end component tests for the 12 Stata-native zero-retraining workbench upgrades across
 * Editor, Results + Command, Inspector, and Data Browser.
 */

import { act, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";

import { App } from "./App";
import type {
  DatasetMeta,
  DatasetPage,
  EstimationCard,
  ExecResult,
  FirstPanelGapResult,
  InspectResult,
  MergeCountsResult,
} from "./protocol/types";
import { WebSocketTransport } from "./protocol/websocket";
import { WorkbenchStore } from "./state/store";
import { FakeServe, flush } from "./test/fakeServe";
import { SessionScript, fixtureCard, fixtureResult } from "./test/session";
import { TESTIDS } from "./testids";

function makeDiagnosticMeta(overrides: Partial<DatasetMeta> = {}): DatasetMeta {
  const base = fixtureResult<DatasetMeta>("dataset_meta.json", "meta");
  return {
    ...base,
    n_obs: 6,
    n_vars: 4,
    dataset_revision: 5,
    structural_revision: 5,
    sort_keys: ["firm", "year"],
    panel: { panel_var: "firm", time_var: "year", delta: 1 },
    has_esample: true,
    estimation_generation: 2,
    variables: [
      {
        index: 0,
        name: "link",
        storage_type: "byte",
        is_numeric: true,
        format: "%23.0g",
        label: "Matching result from merge",
        value_label: "_merge",
        summary: {
          non_missing_count: 6,
          missing_count: 0,
          extended_missing_count: 0,
          missing_tags: [],
          min: 1,
          max: 3,
          mean: 2.5,
          sd: 0.8,
          histogram: { min: 1, max: 3, bin_width: 0.1, counts: [1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 0, 4] },
          top_values: [],
        },
      },
      {
        index: 1,
        name: "firm",
        storage_type: "int",
        is_numeric: true,
        format: "%8.0g",
        label: "Firm ID",
        value_label: null,
        summary: {
          non_missing_count: 6,
          missing_count: 0,
          extended_missing_count: 0,
          missing_tags: [],
          min: 10,
          max: 27,
          mean: 21.3,
          sd: 8,
          histogram: { min: 10, max: 27, bin_width: 0.85, counts: [2, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 4] },
          top_values: [],
        },
      },
      {
        index: 2,
        name: "year",
        storage_type: "int",
        is_numeric: true,
        format: "%8.0g",
        label: "Calendar year",
        value_label: null,
        summary: {
          non_missing_count: 6,
          missing_count: 0,
          extended_missing_count: 0,
          missing_tags: [],
          min: 2017,
          max: 2021,
          mean: 2018.8,
          sd: 1.4,
          histogram: { min: 2017, max: 2021, bin_width: 0.2, counts: [1, 0, 0, 0, 0, 2, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1, 0, 0, 0, 1] },
          top_values: [],
        },
      },
      {
        index: 3,
        name: "ln_wage",
        storage_type: "double",
        is_numeric: true,
        format: "%10.0g",
        label: "Log hourly wage",
        value_label: null,
        summary: {
          non_missing_count: 4,
          missing_count: 1,
          extended_missing_count: 1,
          missing_tags: [
            { tag: ".", count: 1 },
            { tag: ".a", count: 1 },
          ],
          min: 2.1,
          max: 3.4,
          mean: 2.8,
          sd: 0.5,
          histogram: { min: 2.1, max: 3.4, bin_width: 0.065, counts: [1, 0, 0, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0, 1, 0, 0, 0, 0, 0, 1] },
          top_values: [],
        },
      },
    ],
    ...overrides,
  };
}

function makeInspect(overrides: Partial<InspectResult> = {}): InspectResult {
  const base = fixtureResult<InspectResult>("session_inspect.json", "inspect");
  return {
    ...base,
    has_esample: true,
    estimation_generation: 2,
    stored_estimates: ["baseline"],
    globals: { controls: "year" },
    local_names: ["rhs"],
    ...overrides,
  };
}

function mountWorkbench(options: {
  meta?: DatasetMeta;
  inspect?: InspectResult;
  onEval?: (code: string) => ExecResult;
  mergeCounts?: MergeCountsResult;
  panelGap?: FirstPanelGapResult;
} = {}) {
  const server = new FakeServe();
  server.hasCookie = true;
  let currentMeta = options.meta ?? makeDiagnosticMeta();
  let currentInspect = options.inspect ?? makeInspect();

  const page: DatasetPage = {
    offset: 0,
    limit: 200,
    n_obs: currentMeta.n_obs,
    dataset_revision: currentMeta.dataset_revision,
    structural_revision: currentMeta.structural_revision,
    columns: currentMeta.variables.map((v) => ({
      index: v.index,
      name: v.name,
      storage_type: v.storage_type,
      is_numeric: v.is_numeric,
      format: v.format,
      value_label: v.value_label,
    })),
    rows: [
      [{ value: 3, label: "Matched (3)" }, 10, 2018, 2.1],
      [{ value: 1, label: "Master only (1)" }, 10, 2019, { missing: "." }],
      [{ value: 3, label: "Matched (3)" }, 27, 2017, 2.7],
      [{ value: 2, label: "Using only (2)" }, 27, 2018, 3.0],
      [{ value: 3, label: "Matched (3)" }, 27, 2020, { missing: ".a" }],
      [{ value: 3, label: "Matched (3)" }, 27, 2021, 3.4],
    ],
    esample: [true, false, true, true, false, true],
  };

  const mergeReply: MergeCountsResult = options.mergeCounts ?? {
    dataset_revision: currentMeta.dataset_revision,
    var: "link",
    label: "Matching result from merge",
    value_label: "_merge",
    total_obs: 6,
    counts: [
      { kind: "code", code: 1, label: "Master only (1)", count: 1, first_obs: 2 },
      { kind: "code", code: 2, label: "Using only (2)", count: 1, first_obs: 4 },
      { kind: "code", code: 3, label: "Matched (3)", count: 4, first_obs: 1 },
    ],
  };

  const gapReply: FirstPanelGapResult = options.panelGap ?? {
    dataset_revision: currentMeta.dataset_revision,
    panel_var: "firm",
    time_var: "year",
    delta: 1,
    found: true,
    row_1based: 5,
    panel_value: 27,
    panel_label: null,
    prev_time: 2018,
    next_time: 2020,
  };

  const evalCalls: string[] = [];
  const mergeCalls: string[] = [];
  const gapCalls: number[] = [];

  const responder = new SessionScript()
    .on("dataset.meta", () => currentMeta)
    .on("session.inspect", () => currentInspect)
    .on("dataset.page", (params) => ({
      ...page,
      esample: (params as { esample?: boolean }).esample ? page.esample : null,
    }))
    .on("dataset.merge_counts", (params) => {
      mergeCalls.push((params as { var: string }).var);
      return mergeReply;
    })
    .on("dataset.first_panel_gap", () => {
      gapCalls.push(1);
      return gapReply;
    })
    .on("session.eval", (params) => {
      const code = (params as { code: string }).code;
      evalCalls.push(code);
      if (options.onEval) return options.onEval(code);
      return {
        rc: 0,
        ok: true,
        cancelled: false,
        output: "",
        output_truncated: false,
        error: null,
        dataset_revision: currentMeta.dataset_revision,
        structural_revision: currentMeta.structural_revision,
        n_obs: currentMeta.n_obs,
        n_vars: currentMeta.n_vars,
        estimation_changed: false,
        estimation_card: null,
        plots_added: [],
        windows: [],
        duration_ms: 4,
      } satisfies ExecResult;
    })
    .on("files.list", () => ({ dir: ".", entries: [], truncated: false }));

  server.respond = responder.respond;

  const transport = new WebSocketTransport({
    baseUrl: server.origin,
    fetch: server.fetch,
    WebSocket: server.WebSocket,
  });
  const store = new WorkbenchStore(transport, { schedule: (fn) => fn() });
  const view = render(<App store={store} />);
  void store.start();
  return {
    server,
    store,
    view,
    evalCalls,
    mergeCalls,
    gapCalls,
    setMeta: (next: DatasetMeta) => {
      currentMeta = next;
    },
    setInspect: (next: InspectResult) => {
      currentInspect = next;
    },
  };
}

afterEach(() => {
  Reflect.deleteProperty(navigator, "clipboard");
  vi.restoreAllMocks();
});

describe("Stata-native workbench upgrades", () => {
  it("supports Dropped beside e(sample), Merge results jump, and First time gap without running hidden Stata commands", async () => {
    const wb = mountWorkbench();
    await waitFor(() => expect(screen.getByTestId(TESTIDS.droppedToggle)).toBeInTheDocument());

    // #9: Dropped toggle beside e(sample) highlights excluded rows and clears on dataset revision change.
    const droppedBtn = screen.getByTestId(TESTIDS.droppedToggle);
    expect(droppedBtn).toHaveAttribute("aria-pressed", "false");
    expect(droppedBtn).toHaveAttribute("aria-description", "Outside current e(sample)");
    fireEvent.click(droppedBtn);
    expect(droppedBtn).toHaveAttribute("aria-pressed", "true");
    expect(screen.getByTestId(TESTIDS.droppedBadge)).toHaveTextContent("outside e(sample)");

    // Clicking e(sample) switches cleanly back to in-sample highlight.
    fireEvent.click(screen.getByTestId(TESTIDS.esampleToggle));
    expect(droppedBtn).toHaveAttribute("aria-pressed", "false");
    expect(screen.getByTestId(TESTIDS.esampleBadge)).toHaveTextContent("in e(sample)");

    // Re-enable Dropped, then bump dataset revision -> Dropped clears automatically.
    fireEvent.click(droppedBtn);
    expect(droppedBtn).toHaveAttribute("aria-pressed", "true");
    wb.setMeta(makeDiagnosticMeta({ dataset_revision: 6 }));
    await act(async () => {
      await wb.store.refresh();
    });
    expect(screen.getByTestId(TESTIDS.droppedToggle)).toHaveAttribute("aria-pressed", "false");

    // #12: Activate sorted-by badge -> First time gap jumps to obs 5 and displays readout.
    wb.setMeta(makeDiagnosticMeta({ dataset_revision: 5 }));
    await act(async () => {
      await wb.store.refresh();
    });
    fireEvent.click(screen.getByTestId(TESTIDS.sortGapButton));
    fireEvent.click(screen.getByRole("menuitem", { name: "First time gap" }));
    await waitFor(() =>
      expect(screen.getByTestId(TESTIDS.panelGapReadout)).toHaveTextContent(
        "firm 27 · 2018 → 2020 · delta 1",
      ),
    );
    expect(screen.getByTestId(TESTIDS.gotoRowInput)).toHaveValue("5");
    expect(wb.gapCalls).toHaveLength(1);

    // #10: Merge results on generated merge column (`link`) shows Current data & jumps to first obs.
    const linkHeader = screen
      .getAllByTestId(TESTIDS.columnHeader)
      .find((el) => el.getAttribute("data-var") === "link")!;
    fireEvent.contextMenu(linkHeader);
    fireEvent.click(screen.getByRole("menuitem", { name: "Merge results" }));
    const popover = await screen.findByTestId(TESTIDS.mergeResultsPopover);
    expect(popover).toHaveTextContent("Current data");
    expect(popover).toHaveTextContent("Master only (1)");
    fireEvent.click(within(popover).getByText("Master only (1)"));
    expect(screen.getByTestId(TESTIDS.gotoRowInput)).toHaveValue("2");
    expect(wb.mergeCalls).toEqual(["link"]);

    // Crucial invariant: zero hidden Stata commands were run!
    expect(wb.evalCalls).toEqual([]);
  });

  it("inserts exact references from Inspector into Command (Variables, r(), Globals, Locals, Models, History) and completes live references", async () => {
    const wb = mountWorkbench();
    await waitFor(() => expect(screen.getByTestId(TESTIDS.commandInput)).toBeInTheDocument());

    const cmd = screen.getByTestId(TESTIDS.commandInput) as HTMLTextAreaElement;
    fireEvent.change(cmd, { target: { value: "bysort : sum ", selectionStart: 7, selectionEnd: 7 } });
    cmd.setSelectionRange(7, 7);
    fireEvent.select(cmd);

    // #7: Double-click variable `firm` splices at caret without executing.
    const firmRow = screen
      .getAllByTestId(TESTIDS.variableRow)
      .find((el) => el.getAttribute("data-var") === "firm")!;
    fireEvent.doubleClick(firmRow);
    await waitFor(() => expect(cmd.value).toBe("bysort firm: sum "));
    expect(wb.evalCalls).toEqual([]);

    // #8 + #7: Macros tab shows live interactive locals (`rhs`) and inserts `` `rhs' ``.
    fireEvent.click(screen.getByTestId(TESTIDS.inspectorTabMacros));
    const localRow = screen.getByTestId(TESTIDS.localMacro);
    expect(localRow).toHaveTextContent("`rhs'");
    fireEvent.doubleClick(localRow);
    await waitFor(() => expect(cmd.value).toBe("bysort firm`rhs': sum "));

    // #3: Typing `display r(me` in Command opens live suggestions; Tab accepts, Enter executes.
    fireEvent.change(cmd, { target: { value: "display r(me", selectionStart: 12, selectionEnd: 12 } });
    const list = await screen.findByTestId(TESTIDS.commandCompletions);
    expect(list).toHaveTextContent("mean");
    fireEvent.keyDown(cmd, { key: "Tab" });
    await waitFor(() => expect(cmd.value).toBe("display r(mean)"));
    fireEvent.keyDown(cmd, { key: "Enter" });
    await waitFor(() => expect(wb.evalCalls).toEqual(["display r(mean)"]));

    // #7: Multi-line history item supports "Insert full command" via context menu while single-click recalls line 1.
    await act(async () => {
      await wb.store.run("display 1\ndisplay 2", "editor");
    });
    fireEvent.click(screen.getByTestId(TESTIDS.inspectorTabHistory));
    const histBtn = screen.getAllByTestId(TESTIDS.historyItem)[0];
    fireEvent.click(histBtn);
    await waitFor(() => expect(cmd.value).toBe("display 1"));
    fireEvent.change(cmd, { target: { value: "", selectionStart: 0, selectionEnd: 0 } });
    fireEvent.keyDown(histBtn, { key: "F10", shiftKey: true });
    fireEvent.click(screen.getByRole("menuitem", { name: "Insert full command" }));
    await waitFor(() => expect(cmd.value).toBe("display 1\ndisplay 2"));
  });

  it("jumps from clickable r(111) to the misspelled variable and offers a single undoable replacement without rerunning", async () => {
    const wb = mountWorkbench({
      onEval: () => ({
        rc: 111,
        ok: false,
        cancelled: false,
        output: ". regress ln_wgae year\n",
        output_truncated: false,
        error: { rc: 111, message: "variable ln_wgae not found" },
        dataset_revision: 5,
        structural_revision: 5,
        n_obs: 6,
        n_vars: 4,
        estimation_changed: false,
        estimation_card: null,
        plots_added: [],
        windows: [],
        duration_ms: 2,
      }),
    });
    await waitFor(() => expect(screen.getByTestId(TESTIDS.runButton)).toBeEnabled());

    // Load a do-file containing misspelled `ln_wgae` (unique literal occurrence).
    act(() => {
      wb.store.newDoc({ discard: true });
      wb.store.setDocText("regress ln_wgae year");
    });
    await act(async () => {
      await wb.store.run("regress ln_wgae year", "editor", { firstLine: 0, selectionOffset: 0 });
    });

    // Clickable r(111) in Results + Replace with ln_wage button in editor bar.
    const jumpBtn = screen.getByTestId(TESTIDS.errorJumpButton);
    expect(jumpBtn).toHaveTextContent("r(111)");
    fireEvent.click(jumpBtn);

    const replaceBtn = screen.getByTestId(TESTIDS.replaceSuggestionButton);
    expect(replaceBtn).toHaveTextContent("Replace with ln_wage");
    fireEvent.click(replaceBtn);

    await waitFor(() => expect(wb.store.getState().doc.text).toBe("regress ln_wage year"));
    // Never auto-reruns after replacement!
    expect(wb.evalCalls).toHaveLength(1);
    // Because the doc changed, the stale r(111) is no longer jumpable.
    expect(screen.queryByTestId(TESTIDS.errorJumpButton)).toBeNull();
  });

  it("copies combined LaTeX in chronological order from two ticked regression cards", async () => {
    const writeText = vi.fn(async (_text: string) => {});
    Object.defineProperty(navigator, "clipboard", { value: { writeText }, configurable: true });

    let gen = 1;
    const baseCard = fixtureCard();
    const wb = mountWorkbench({
      onEval: (code) => {
        gen += 1;
        const card: EstimationCard = {
          ...baseCard,
          cmdline: code,
          depvar: code.includes("model2") ? "y_alt" : "y_base",
          estimation_generation: gen,
        };
        return {
          rc: 0,
          ok: true,
          cancelled: false,
          output: "",
          output_truncated: false,
          error: null,
          dataset_revision: 5,
          structural_revision: 5,
          n_obs: 6,
          n_vars: 4,
          estimation_changed: true,
          estimation_card: card,
          plots_added: [],
          windows: [],
          duration_ms: 5,
        };
      },
    });
    await waitFor(() => expect(screen.getByTestId(TESTIDS.commandInput)).toBeInTheDocument());

    await act(async () => {
      await wb.store.run("regress y_base x", "console");
      await wb.store.run("regress model2 x", "console");
    });

    const checkboxes = screen.getAllByTestId(TESTIDS.includeInTableCheckbox);
    expect(checkboxes).toHaveLength(2);
    expect(screen.queryByTestId(TESTIDS.copyCombinedLatexButton)).toBeNull();

    // Tick the second card first, then the baseline card last: columns must remain chronological!
    fireEvent.click(checkboxes[1]);
    expect(screen.queryByTestId(TESTIDS.copyCombinedLatexButton)).toBeNull();
    fireEvent.click(checkboxes[0]);

    const combinedBtn = screen.getByTestId(TESTIDS.copyCombinedLatexButton);
    expect(combinedBtn).toHaveTextContent("Copy combined LaTeX (2)");
    fireEvent.click(combinedBtn);
    await waitFor(() => expect(writeText).toHaveBeenCalledTimes(1));
    expect(writeText.mock.calls[0][0]).toContain(" & y\\_base & y\\_alt \\\\");

    // Unchecking removes the header button cleanly.
    fireEvent.click(checkboxes[0]);
    expect(screen.queryByTestId(TESTIDS.copyCombinedLatexButton)).toBeNull();
    await flush();
  });
});
