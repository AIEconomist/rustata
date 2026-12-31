import { act, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";

import type { DatasetMeta } from "../protocol/types";
import { SYNTHETIC_ROWS, makePageLoader, syntheticMeta } from "../test/dataset";
import { TESTIDS } from "../testids";
import { DataGrid, type DataGridProps } from "./DataGrid";
import { HEADER_HEIGHT, ROW_HEIGHT, scrollTopToOffset, verticalMetrics } from "./virtual";

const VARS = ["grp", "x1", "x2", "x3"];
/** Ten body rows tall. */
const VIEWPORT = { width: 900, height: HEADER_HEIGHT + 10 * ROW_HEIGHT };

function setup(
  options: {
    variables?: string[];
    meta?: DatasetMeta;
    nObs?: number;
    missing?: boolean;
    hasEsample?: boolean;
    storageTypes?: string[];
    props?: Partial<DataGridProps>;
  } = {},
) {
  const variables = options.variables ?? VARS;
  const loader = makePageLoader(variables, { nObs: options.nObs, missing: options.missing });
  const meta =
    options.meta ??
    syntheticMeta(variables, {
      nObs: options.nObs,
      missing: options.missing,
      hasEsample: options.hasEsample,
      storageTypes: options.storageTypes,
    });
  const props: DataGridProps = {
    meta,
    loadPage: loader.load,
    valueLabels: true,
    highlightEsample: false,
    viewport: VIEWPORT,
    ...options.props,
  };
  const view = render(<DataGrid {...props} />);
  const rerender = (next: Partial<DataGridProps>) =>
    view.rerender(<DataGrid {...props} {...next} />);
  return { loader, meta, rerender, props };
}

const scroller = () => screen.getByTestId(TESTIDS.dataGridScroller);
const grid = () => screen.getByTestId(TESTIDS.dataGrid);
const rows = () => screen.getAllByTestId(TESTIDS.dataRow);
const row = (obs: number) => {
  const found = rows().find((item) => item.getAttribute("data-row") === String(obs));
  if (!found) throw new Error(`observation ${obs} is not rendered`);
  return found;
};
const cell = (obs: number, variable: string) => {
  const found = within(row(obs))
    .getAllByTestId(TESTIDS.dataCell)
    .find((item) => item.getAttribute("data-var") === variable);
  if (!found) throw new Error(`${variable} is not rendered in observation ${obs}`);
  return found;
};
/** Wait until `variable` of observation `obs` has arrived from the page loader. */
const loaded = (obs: number, variable: string) =>
  waitFor(() => expect(cell(obs, variable).getAttribute("data-kind")).not.toBe("empty"));

describe("a ten-million-row dataset", () => {
  it("renders a window of rows, not the dataset", async () => {
    const { loader } = setup();
    await loaded(1, "x1");

    expect(scroller()).toHaveAttribute("aria-rowcount", String(SYNTHETIC_ROWS + 1));
    expect(scroller()).toHaveAttribute("aria-colcount", String(VARS.length + 1));
    expect(scroller()).toHaveAttribute("data-scaled", "true");
    expect(grid()).toHaveAttribute("data-first-row", "1");
    expect(grid()).toHaveAttribute("data-last-row", "10");
    // Ten visible rows plus overscan.
    expect(rows().length).toBeLessThanOrEqual(10 + 2 * 6);
    expect(cell(1, "x1")).toHaveTextContent("1");
    expect(cell(2, "x1")).toHaveTextContent("1001");
    expect(cell(10, "x3")).toHaveTextContent("9003");

    // One page was enough, and it respects the protocol's page-size limit.
    expect(loader.calls).toHaveLength(1);
    expect(loader.calls[0]).toEqual({ offset: 0, limit: 200 });
  });

  it("jumps to the last observations and fetches only that slice", async () => {
    const { loader, rerender } = setup();
    await loaded(1, "x1");
    loader.calls.length = 0;

    rerender({ goto: { row: 9_999_995, tick: 1 } });
    await loaded(SYNTHETIC_ROWS, "x1");

    expect(grid()).toHaveAttribute("data-last-row", String(SYNTHETIC_ROWS));
    expect(grid()).toHaveAttribute("data-first-row", String(SYNTHETIC_ROWS - 9));
    expect(cell(SYNTHETIC_ROWS, "x1")).toHaveTextContent("9999999001");
    expect(cell(SYNTHETIC_ROWS - 9, "x2")).toHaveTextContent("9999990002");
    expect(rows().length).toBeLessThanOrEqual(10 + 2 * 6);
    // Only the last page of 200 was requested: nothing in between was read.
    expect(loader.calls.map((call) => call.offset)).toEqual([SYNTHETIC_ROWS - 200]);
    expect(loader.calls[0].limit).toBe(200);
  });

  it("clips overscan rows strictly below the sticky header and fires goto immediately", async () => {
    const { loader, rerender } = setup();
    await loaded(1, "x1");
    loader.calls.length = 0;

    // Immediately trigger a goto jump right after the initial render (well inside the 80 ms
    // scroll throttle window): the target slice must be requested without waiting 80 ms.
    rerender({ goto: { row: 500_050, tick: 1 } });
    expect(loader.calls).toHaveLength(1);
    expect(loader.calls[0].offset).toBe(500_000);
    await loaded(500_050, "x1");

    const body = screen.getByTestId(TESTIDS.dataGridBody);
    expect(body.style.top).toBe(`${HEADER_HEIGHT}px`);
    expect(body.style.overflow).toBe("clip");
    expect(body.style.isolation).toBe("isolate");
    expect(body.className).toContain("z-0");

    // Column headers live outside the clipped body wrapper at z-20 so overscan rows cannot bleed.
    const header = screen.getAllByTestId(TESTIDS.columnHeader)[0].parentElement!;
    expect(body.contains(header)).toBe(false);
    expect(header.className).toContain("z-20");
    expect(body.contains(row(500_050))).toBe(true);
  });

  it("maps the capped scrollbar onto the whole dataset", async () => {
    const { loader } = setup();
    await loaded(1, "x1");
    const metrics = verticalMetrics(SYNTHETIC_ROWS, VIEWPORT.height - HEADER_HEIGHT);
    expect(metrics.scaled).toBe(true);
    // The spacer stays within what browsers can lay out.
    const spacer = scroller().firstElementChild as HTMLElement;
    // (jsdom serializes large lengths with six significant digits.)
    expect(parseFloat(spacer.style.height)).toBeCloseTo(HEADER_HEIGHT + metrics.scrollHeight, -2);
    expect(metrics.scrollHeight).toBeLessThan(8_100_000);
    expect(metrics.contentHeight).toBe(SYNTHETIC_ROWS * ROW_HEIGHT);

    const top = Math.round(metrics.maxScrollTop / 2);
    const first = Math.floor(scrollTopToOffset(metrics, top) / ROW_HEIGHT) + 1;
    scroller().scrollTop = top;
    fireEvent.scroll(scroller());
    await loaded(first, "x1");

    expect(first).toBeGreaterThan(4_900_000);
    expect(first).toBeLessThan(5_100_000);
    expect(grid()).toHaveAttribute("data-first-row", String(first));
    expect(cell(first, "x1")).toHaveTextContent(String((first - 1) * 1000 + 1));
    expect(loader.calls.every((call) => (call.limit ?? 0) <= 500)).toBe(true);
    expect(loader.calls.length).toBeLessThanOrEqual(3);
  });

  it("moves by exact rows on the wheel and the keyboard", async () => {
    setup();
    await loaded(1, "x1");

    act(() => {
      fireEvent.wheel(scroller(), { deltaY: 10 * ROW_HEIGHT });
    });
    expect(grid()).toHaveAttribute("data-first-row", "11");
    fireEvent.keyDown(scroller(), { key: "ArrowDown" });
    expect(grid()).toHaveAttribute("data-first-row", "12");
    fireEvent.keyDown(scroller(), { key: "PageDown" });
    expect(grid()).toHaveAttribute("data-first-row", "21");
    fireEvent.keyDown(scroller(), { key: "End" });
    expect(grid()).toHaveAttribute("data-last-row", String(SYNTHETIC_ROWS));
    fireEvent.keyDown(scroller(), { key: "Home" });
    expect(grid()).toHaveAttribute("data-first-row", "1");
    await loaded(1, "x1");
  });

  it("windows columns too: a wide dataset asks only for the variables in view", async () => {
    const variables = Array.from({ length: 2000 }, (_, index) => `v${index}`);
    const { loader } = setup({ variables });
    await loaded(1, "v1");

    const headers = screen.getAllByTestId(TESTIDS.columnHeader);
    expect(headers.length).toBeLessThan(30);
    expect(loader.calls[0].vars).toEqual(variables.slice(0, 40));

    loader.calls.length = 0;
    scroller().scrollLeft = 10_000_000;
    fireEvent.scroll(scroller());
    await loaded(1, "v1999");
    expect(cell(1, "v1999")).toHaveTextContent("1999");
    expect(screen.getAllByTestId(TESTIDS.columnHeader).length).toBeLessThan(30);
    for (const call of loader.calls) {
      expect(call.vars!.length).toBeLessThanOrEqual(40);
      expect(call.vars).toContain("v1999");
    }
  });

  it("goes to a variable and a row, and takes the keyboard when asked", async () => {
    const variables = Array.from({ length: 2000 }, (_, i) => `v${i}`);
    const { rerender } = setup({ variables, nObs: 5000 });
    await loaded(1, "v1");

    rerender({ goto: { row: 900, variable: "v1000", tick: 1 } });
    await loaded(900, "v1000");
    expect(grid()).toHaveAttribute("data-first-row", "900");
    const headers = screen.getAllByTestId(TESTIDS.columnHeader);
    expect(headers.map((item) => item.getAttribute("data-var"))).not.toContain("v1");
    expect(scroller()).not.toHaveFocus();

    // Only the variable: the rows stay where they are.
    rerender({ goto: { variable: "v1", focus: true, tick: 2 } });
    await loaded(900, "v1");
    expect(grid()).toHaveAttribute("data-first-row", "900");
    expect(scroller()).toHaveFocus();

    // A variable that is gone by now moves nothing.
    rerender({ goto: { variable: "gone", tick: 3 } });
    expect(cell(900, "v1")).toBeInTheDocument();
  });

  it("shows placeholders while a page is in flight", async () => {
    const variables = VARS;
    const loader = makePageLoader(variables);
    loader.setHold(true);
    render(
      <DataGrid
        meta={syntheticMeta(variables)}
        loadPage={loader.load}
        valueLabels
        highlightEsample={false}
        viewport={VIEWPORT}
      />,
    );
    await waitFor(() => expect(loader.calls).toHaveLength(1));
    expect(cell(1, "x1")).toHaveAttribute("data-kind", "empty");
    await act(async () => {
      loader.release();
    });
    await loaded(1, "x1");
    expect(cell(1, "x1")).toHaveTextContent("1");
  });
});

describe("cells", () => {
  it("draws system and extended missing values as distinct pills", async () => {
    setup({ missing: true });
    await loaded(1, "grp");

    // Row index 3 (observation 4) holds .a; row index 5 (observation 6) holds the system missing.
    const extended = within(cell(4, "grp")).getByTestId(TESTIDS.missingPill);
    expect(extended).toHaveTextContent(".a");
    expect(extended).toHaveAttribute("data-missing", ".a");
    expect(extended).toHaveAttribute("data-extended", "true");
    expect(cell(4, "grp")).toHaveAttribute("data-kind", "missing");

    const system = within(cell(6, "grp")).getByTestId(TESTIDS.missingPill);
    expect(system).toHaveTextContent(".");
    expect(system).toHaveAttribute("data-missing", ".");
    expect(system).toHaveAttribute("data-extended", "false");

    expect(within(cell(1, "grp")).queryByTestId(TESTIDS.missingPill)).toBeNull();
  });

  it("switches between value labels and the numbers behind them", async () => {
    const { loader, rerender } = setup({ missing: true });
    await loaded(1, "grp");
    expect(cell(1, "grp")).toHaveAttribute("data-kind", "label");
    expect(cell(1, "grp")).toHaveTextContent("L0");
    expect(cell(2, "grp")).toHaveTextContent("L1");
    // Labels are the protocol default, so the first request does not mention them.
    expect(loader.calls[0]).not.toHaveProperty("value_labels");

    loader.calls.length = 0;
    rerender({ valueLabels: false });
    // One click, no wait: the numbers are already in the labelled cells.
    expect(cell(1, "grp")).toHaveAttribute("data-kind", "number");
    expect(cell(1, "grp")).toHaveTextContent("0");
    expect(cell(2, "grp")).toHaveTextContent("1");
    // The page is then re-read without labels, as the server would format it.
    await waitFor(() =>
      expect(loader.calls).toEqual([{ offset: 0, limit: 200, value_labels: false }]),
    );
    await waitFor(() => expect(cell(1, "grp").style.opacity).toBe(""));
    expect(cell(1, "grp")).toHaveTextContent("0");
    // Missing values are still missing values.
    expect(within(cell(4, "grp")).getByTestId(TESTIDS.missingPill)).toHaveTextContent(".a");

    rerender({ valueLabels: true });
    await waitFor(() => expect(cell(1, "grp")).toHaveAttribute("data-kind", "label"));
  });

  it("marks the rows in e(sample) when asked to", async () => {
    const { loader, rerender } = setup({ hasEsample: true });
    await loaded(1, "x1");
    expect(loader.calls[0]).not.toHaveProperty("esample");
    expect(row(1)).not.toHaveAttribute("data-esample");

    loader.calls.length = 0;
    rerender({ highlightEsample: true });
    await waitFor(() => expect(row(1)).toHaveAttribute("data-esample", "true"));
    expect(loader.calls).toEqual([{ offset: 0, limit: 200, esample: true }]);
    // Even row indexes (odd observation numbers) are in the sample.
    expect(row(2)).toHaveAttribute("data-esample", "false");
    expect(row(3)).toHaveAttribute("data-esample", "true");
    expect(row(1).className).toContain("bg-esample");
    expect(row(2).className).not.toContain("bg-esample");
    // The accent rule is on the row header, where it stays visible while scrolling sideways.
    const header = within(row(1)).getByRole("rowheader");
    expect(header.style.boxShadow).toContain("var(--rs-accent)");
    expect(within(row(2)).getByRole("rowheader").style.boxShadow).toBe("");

    rerender({ highlightEsample: false });
    await waitFor(() => expect(row(1)).not.toHaveAttribute("data-esample"));
  });

  it("ignores the e(sample) request when there are no estimates", async () => {
    const { loader } = setup({ hasEsample: false, props: { highlightEsample: true } });
    await loaded(1, "x1");
    expect(loader.calls[0]).not.toHaveProperty("esample");
    expect(row(1)).not.toHaveAttribute("data-esample");
  });

  it("highlights Dropped (outside e(sample)) rows without reordering observations", async () => {
    const { loader, rerender } = setup({ hasEsample: true });
    await loaded(1, "x1");
    loader.calls.length = 0;

    rerender({ sampleHighlight: "dropped" });
    await waitFor(() => expect(row(2)).toHaveAttribute("data-dropped", "true"));
    expect(loader.calls).toEqual([{ offset: 0, limit: 200, esample: true }]);
    // Observation order is untouched; odd obs are in-sample (not dropped), even obs are dropped.
    expect(row(1)).not.toHaveAttribute("data-dropped");
    expect(row(1).className).not.toContain("bg-dropped");
    expect(row(2).className).toContain("bg-dropped");
    expect(within(row(2)).getByRole("rowheader").style.boxShadow).toContain("var(--rs-brand-strong)");
    expect(within(row(2)).getByRole("rowheader")).toHaveTextContent("(outside e(sample))");
  });
});

describe("column headers", () => {
  it("show the storage type and a sparkline of the cached summary", async () => {
    const variables = ["grp", "b", "i", "l", "f", "d", "s", "big"];
    const storageTypes = ["byte", "byte", "int", "long", "float", "double", "str12", "strL"];
    setup({ variables, storageTypes, missing: true, props: { viewport: { width: 2400, height: 300 } } });
    await loaded(1, "b");

    const headers = screen.getAllByTestId(TESTIDS.columnHeader);
    expect(headers.map((header) => header.getAttribute("data-var"))).toEqual(variables);
    expect(
      headers.map((header) => within(header).getByTestId(TESTIDS.storageBadge).textContent),
    ).toEqual(storageTypes);
    expect(
      headers.map((header) =>
        within(header).getByTestId(TESTIDS.storageBadge).getAttribute("data-storage"),
      ),
    ).toEqual(["byte", "byte", "int", "long", "float", "double", "str", "strL"]);

    // Numeric columns: one bar per histogram bin, scaled to the tallest.
    const numeric = within(headers[1]).getByTestId(TESTIDS.sparkline);
    expect(numeric).toHaveAttribute("data-kind", "histogram");
    expect(numeric).toHaveAttribute("data-bins", "20");
    const bars = [...numeric.querySelectorAll("rect")];
    expect(bars).toHaveLength(20);
    const heights = bars.map((bar) => Number(bar.getAttribute("height")));
    expect(Math.max(...heights)).toBe(14);
    expect(new Set(heights).size).toBeGreaterThan(3);

    // String columns: the most frequent values instead.
    const text = within(headers[6]).getByTestId(TESTIDS.sparkline);
    expect(text).toHaveAttribute("data-kind", "top-values");

    // The labelled column says how many values are missing.
    const missing = headers[0].querySelector("[data-missing-count]");
    expect(missing).toHaveAttribute("data-missing-count", String(Math.floor(SYNTHETIC_ROWS / 7)));
    expect(missing).toHaveTextContent("1.4M");
    expect(headers[1].querySelector("[data-missing-count]")).toBeNull();
  });

  it("show a placeholder until summaries are available", async () => {
    const meta = syntheticMeta(VARS);
    const bare: DatasetMeta = {
      ...meta,
      variables: meta.variables.map((variable) => ({ ...variable, summary: null })),
    };
    setup({ meta: bare });
    await loaded(1, "x1");
    expect(screen.queryByTestId(TESTIDS.sparkline)).toBeNull();
    expect(screen.getAllByTestId(TESTIDS.storageBadge)).toHaveLength(VARS.length);
  });

  it("shows missing tag breakdown on hover/focus and triggers Merge results menu on merge headers", async () => {
    const base = syntheticMeta(["_merge", "wage", "note"], {
      nObs: 100,
      storageTypes: ["byte", "double", "str12"],
    });
    const meta: DatasetMeta = {
      ...base,
      variables: [
        {
          ...base.variables[0],
          label: "Matching result from merge",
          value_label: "_merge",
        },
        {
          ...base.variables[1],
          summary: {
            ...base.variables[1].summary!,
            missing_count: 83,
            extended_missing_count: 16,
            missing_tags: [
              { tag: ".", count: 83 },
              { tag: ".a", count: 12 },
              { tag: ".b", count: 4 },
            ],
          },
        },
        {
          ...base.variables[2],
          summary: {
            ...base.variables[2].summary!,
            missing_count: 5,
            extended_missing_count: 0,
            missing_tags: [],
          },
        },
      ],
    };
    const onInspectMerge = vi.fn();
    setup({ meta, variables: ["_merge", "wage", "note"], props: { onInspectMerge } });
    await loaded(1, "wage");

    const headers = screen.getAllByTestId(TESTIDS.columnHeader);
    // Missing tag breakdown on numeric column `wage`.
    const wageMissing = headers[1].querySelector("[data-missing-count]") as HTMLElement;
    fireEvent.focus(wageMissing);
    expect(screen.getByTestId(TESTIDS.missingTagsPopover)).toHaveTextContent(". 83 · .a 12 · .b 4");
    fireEvent.keyDown(wageMissing, { key: "Escape" });
    expect(screen.queryByTestId(TESTIDS.missingTagsPopover)).toBeNull();

    // String column retains empty count without tag popover.
    const strMissing = headers[2].querySelector("[data-missing-count]") as HTMLElement;
    fireEvent.mouseEnter(strMissing);
    expect(screen.queryByTestId(TESTIDS.missingTagsPopover)).toBeNull();

    // Merge indicator header exposes Merge results context action via keyboard Shift+F10.
    expect(headers[0]).toHaveAttribute("data-merge-indicator", "true");
    expect(headers[1]).not.toHaveAttribute("data-merge-indicator");
    fireEvent.keyDown(headers[0], { key: "F10", shiftKey: true });
    const item = screen.getByRole("menuitem", { name: "Merge results" });
    fireEvent.click(item);
    expect(onInspectMerge).toHaveBeenCalledTimes(1);
    expect(onInspectMerge.mock.calls[0][0]).toBe("_merge");
  });
});

describe("a small dataset", () => {
  it("renders every row without scaling, and refetches when the data change", async () => {
    const { loader, rerender, meta } = setup({ nObs: 4, missing: true });
    await loaded(4, "x1");
    expect(scroller()).toHaveAttribute("data-scaled", "false");
    expect(rows()).toHaveLength(4);
    expect(loader.calls).toEqual([{ offset: 0, limit: 200 }]);

    rerender({ meta: { ...meta, dataset_revision: meta.dataset_revision + 1 } });
    await waitFor(() => expect(loader.calls).toHaveLength(2));
    await loaded(4, "x1");
  });

  it("refetches when the session changes under the same schema and revisions", async () => {
    // One cell, `1` in the first session and `2` in the one that replaced it.
    let value = 1;
    const variables = ["grp", "x1"];
    const loader = makePageLoader(variables, { nObs: 1 });
    const loadPage: DataGridProps["loadPage"] = async (params) => {
      const page = await loader.load(params);
      return {
        ...page,
        rows: page.rows.map((cells) =>
          cells.map((item, index) => (page.columns[index].name === "x1" ? value : item)),
        ),
      };
    };
    const { rerender, meta } = setup({
      variables,
      nObs: 1,
      props: { loadPage, sessionId: "session-1" },
    });
    await loaded(1, "x1");
    expect(cell(1, "x1")).toHaveTextContent(/^1$/);

    value = 2;
    // Same description, same revisions; only the session is another one.
    rerender({ meta, loadPage, sessionId: "session-2" });
    await waitFor(() => expect(cell(1, "x1")).toHaveTextContent(/^2$/));
    expect(loader.calls).toHaveLength(2);
  });

  it("renders nothing for an empty dataset", () => {
    const { loader } = setup({ nObs: 0 });
    expect(screen.queryAllByTestId(TESTIDS.dataRow)).toHaveLength(0);
    expect(grid()).toHaveAttribute("data-first-row", "0");
    expect(loader.calls).toHaveLength(0);
  });
});
