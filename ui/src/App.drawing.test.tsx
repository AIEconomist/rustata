/** What stays usable, and what is reported, when a part of the workbench can't be drawn. */

import { EditorView } from "@codemirror/view";
import { act, cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import { App } from "./App";
import { boot } from "./boot";
import {
  PaneBoundary,
  RenderBoundary,
  RenderProblem,
  WindowBoundary,
} from "./chrome/RenderBoundary";
import { emitWorkbenchTelemetry, sanitizeTelemetryProps } from "./lib/telemetry";
import { WebSocketTransport } from "./protocol/websocket";
import { StoreContext } from "./state/hooks";
import { FakeServe } from "./test/fakeServe";
import {
  execResult,
  fixtureCard,
  fixturePlot,
  fixtureResult,
  fixtureSession,
  type SessionScript,
} from "./test/session";
import { createWorkbench, disposeWorkbenches, type Workbench } from "./test/workbench";
import { TESTIDS } from "./testids";

vi.mock("./lib/telemetry", async (importOriginal) => {
  const actual = await importOriginal<typeof import("./lib/telemetry")>();
  return { ...actual, emitWorkbenchTelemetry: vi.fn() };
});

const byId = (id: string) => screen.getByTestId(id);
const allById = (id: string) => screen.queryAllByTestId(id);
const problems = () => allById(TESTIDS.renderProblem);

/** The reports of errors so far, as they are sent. */
const reports = () =>
  vi
    .mocked(emitWorkbenchTelemetry)
    .mock.calls.filter(([event]) => event === "workbench_exception")
    .map(([, , props]) => {
      // The filter on the way out changes nothing: no property is new, and no text is left to hide.
      expect(sanitizeTelemetryProps(props)).toEqual(props);
      return props;
    });

async function mount(script: SessionScript): Promise<Workbench> {
  const workbench = createWorkbench(script);
  render(<App store={workbench.store} />);
  await act(async () => {
    await workbench.store.start(workbench.server.token);
  });
  await waitFor(() => expect(workbench.store.getState().meta).not.toBeNull());
  return workbench;
}

/** Run one command from the command line. Returns its place in the results. */
async function run(code: string): Promise<HTMLElement> {
  const count = allById(TESTIDS.streamEntry).length;
  fireEvent.change(byId(TESTIDS.commandInput), { target: { value: code } });
  await act(async () => {
    fireEvent.submit(byId(TESTIDS.commandInput).closest("form")!);
  });
  await waitFor(() => {
    const entries = allById(TESTIDS.streamEntry);
    expect(entries).toHaveLength(count + 1);
    expect(entries.at(-1)).not.toHaveAttribute("data-status", "running");
  });
  return allById(TESTIDS.streamEntry).at(-1)!;
}

/** Type in the editor, over what is there. */
function type(text: string) {
  const editor = byId(TESTIDS.editorPane).querySelector(".cm-editor") as HTMLElement;
  const view = EditorView.findFromDOM(editor)!;
  act(() => view.dispatch({ changes: { from: 0, to: view.state.doc.length, insert: text } }));
}

/** Answers a command with what `special` returns for it, and every other one with `fine`. */
function sessionWith(special: (code: string) => object | null): SessionScript {
  return fixtureSession().on(
    "session.eval",
    ({ code }) => special(String(code)) ?? execResult({ output: "fine\n" }),
  );
}

beforeEach(() => {
  vi.mocked(emitWorkbenchTelemetry).mockClear();
  // React prints every error that a boundary caught.
  vi.spyOn(console, "error").mockImplementation(() => {});
});

afterEach(() => {
  disposeWorkbenches();
  vi.restoreAllMocks();
  window.localStorage.clear();
});

describe("a result that can't be drawn", () => {
  it("leaves the graphs around it, the command line and the do-file in use", async () => {
    const script = sessionWith((code) =>
      code.startsWith("scatter")
        ? execResult({ output: "", plots_added: [code.includes("broken") ? "bad" : code] })
        : null,
    ).on("plots.get", ({ id }) => ({
      plot: { ...fixturePlot(), id, ...(id === "bad" && { layers: [null] }) },
    }));
    const { store } = await mount(script);

    await run("scatter y x");
    const failed = await run("scatter broken_wage age");
    await waitFor(() => expect(problems()).toHaveLength(1));
    const card = within(failed).getByRole("article");
    expect(card).toHaveAccessibleName("This graph couldn’t be drawn");
    // The command it belongs to is still there, and so is the graph before it.
    expect(within(failed).getByTestId(TESTIDS.streamCommand)).toHaveTextContent("broken_wage");
    expect(allById(TESTIDS.plotCard)).toHaveLength(1);

    expect(await run("display 1")).toHaveTextContent("fine");
    await run("scatter y z");
    await waitFor(() => expect(allById(TESTIDS.plotCard)).toHaveLength(2));
    type("regress y x");
    expect(store.getState().doc.text).toBe("regress y x");
    expect(byId(TESTIDS.runButton)).toBeEnabled();

    expect(reports()).toEqual([
      {
        error_type: "react_render_error",
        source: "result_card_plot",
        error_message: expect.stringMatching(/^Cannot read properties of null \(reading /),
      },
    ]);
  });

  it("keeps the text of a table that failed", async () => {
    const broken = { ...fixtureCard(), coefficients: null } as never;
    await mount(
      sessionWith((code) =>
        code === "regress y x"
          ? execResult({ output: "the table as text\n", estimation_card: broken })
          : null,
      ),
    );
    const failed = await run("regress y x");
    await waitFor(() => expect(problems()).toHaveLength(1));
    const card = within(failed).getByRole("article");
    expect(card).toHaveAccessibleName("This table couldn’t be drawn");
    expect(within(failed).getByTestId(TESTIDS.streamOutput)).toHaveTextContent("the table as text");
    expect(reports().map((props) => props?.source)).toEqual(["result_card_table"]);
  });

  it("says which command it was when nothing of the result can be drawn", async () => {
    const { store } = await mount(sessionWith(() => null));
    await run("display 1");
    await run("foreach v in a b {\n  display 2\n}");
    const real = store.getState;
    let state = real.call(store);
    vi.spyOn(store, "getState").mockImplementation(() => state);
    const show = (output: string) => {
      const entries = real
        .call(store)
        .entries.map((entry, i) => (i === 1 ? { ...entry, output, plots: null as never } : entry));
      state = { ...real.call(store), entries };
      // Anything that tells the window to look again.
      act(() => store.setDocText(output));
    };
    show("a line");
    expect(problems()).toHaveLength(1);
    // A running command adds lines many times a second: the note must not come and go with them.
    const [note] = problems();
    show("a line\nand another");
    expect(problems()[0]).toBe(note);
    expect(problems()[0]).toHaveAccessibleName("This result couldn’t be drawn");
    expect(problems()[0]).toHaveTextContent("It belongs to foreach v in a b {.");
    const entries = allById(TESTIDS.streamEntry);
    expect(entries.map((entry) => entry.tagName)).toEqual(["LI", "LI"]);
    expect(entries[0]).toHaveTextContent("fine");
    expect(reports().map((props) => props?.source)).toEqual(["result_card"]);
  });
});

describe("a pane that can't be drawn", () => {
  it("fails alone and comes back with Try again", async () => {
    let broken = true;
    vi.spyOn(Element.prototype, "clientHeight", "get").mockReturnValue(300);
    vi.spyOn(Element.prototype, "clientWidth", "get").mockReturnValue(900);
    const page = fixtureResult("dataset_page.json", "full_window_with_labels_and_esample") as {
      rows: unknown[][];
    };
    const script = sessionWith(() => null).on("dataset.page", () => ({
      ...page,
      rows: broken ? page.rows.map((row) => row.map(() => true)) : page.rows,
    }));
    await mount(script);
    await waitFor(() => expect(problems()).toHaveLength(1));
    expect(problems()[0]).toHaveAccessibleName("The data browser couldn’t be drawn");
    expect(await run("display 1")).toHaveTextContent("fine");
    expect(reports().map((props) => props?.source)).toEqual(["data_browser"]);

    const button = () => screen.getByRole("button", { name: "Try again" });
    const tryAgain = () =>
      act(async () => {
        fireEvent.click(button());
      });
    // Still broken: the pane comes back, gets its data and fails again, and the button has the focus.
    const [first] = problems();
    button().focus();
    await tryAgain();
    await waitFor(() => expect(problems()).toHaveLength(1));
    expect(problems()[0]).not.toBe(first);
    expect(button()).toHaveFocus();

    broken = false;
    await tryAgain();
    await waitFor(() => expect(byId(TESTIDS.dataBrowser)).toBeInTheDocument());
    expect(problems()).toHaveLength(0);
    // The button is gone. The focus is still at the pane and not back at the top of the page.
    const pane = screen.getByRole("group", { name: "data browser" });
    expect(pane).toHaveFocus();
    expect(pane).toContainElement(byId(TESTIDS.dataBrowser));
    // One report, however often it was tried.
    expect(reports()).toHaveLength(1);
  });

  it("fits in one line while the pane is collapsed", () => {
    function Broken(): never {
      throw new Error("no");
    }
    render(
      <PaneBoundary source="data_browser" name="data browser" collapsed>
        <Broken />
      </PaneBoundary>,
    );
    expect(problems()[0]).toHaveAccessibleName("The data browser couldn’t be drawn");
    // Nothing but the title and the button.
    expect(problems()[0]).toHaveTextContent(/^The data browser couldn’t be drawnTry again$/);
    expect(screen.getByRole("alert")).toContainElement(problems()[0]);
  });
});

describe("a window that can't be drawn", () => {
  it("offers to try again, which keeps the session, and to reload", async () => {
    const server = new FakeServe();
    server.respond = fixtureSession().respond;
    const transport = new WebSocketTransport({
      fetch: server.fetch,
      WebSocket: server.WebSocket,
      reconnect: false,
    });
    window.history.pushState(null, "", `/#token=${server.token}`);
    const container = document.createElement("div");
    document.body.append(container);
    let workbench!: ReturnType<typeof boot>;
    await act(async () => {
      workbench = boot(container, transport);
    });
    try {
      const { store } = workbench;
      await waitFor(() => expect(byId(TESTIDS.datasetShape)).toBeInTheDocument());
      await run("display 1");
      type("* not saved yet");

      const real = store.getState;
      const banner = { tone: "error", message: { smith: 1 } as never, rc: null } as const;
      const broken = vi
        .spyOn(store, "getState")
        .mockImplementation(() => ({ ...real.call(store), banner }));
      act(() => store.setDocText("* not saved"));

      const problem = byId(TESTIDS.windowProblem);
      expect(problem).toHaveRole("alertdialog");
      expect(problem).toHaveAccessibleName("Rustata couldn’t draw this window");
      expect(problem).toHaveFocus();
      expect(problem).toHaveTextContent("Reloading clears the results on screen and the unsaved");
      const buttons = within(problem).getAllByRole("button");
      expect(buttons.map((button) => button.textContent)).toEqual([
        "Copy do-file",
        "Reload",
        "Try again",
      ]);
      expect(reports()).toHaveLength(1);
      expect(reports()[0]).toMatchObject({ error_type: "react_render_error", source: "app_root" });
      expect(JSON.stringify(reports())).not.toContain("smith");

      broken.mockRestore();
      fireEvent.click(buttons[2]);
      expect(screen.queryByTestId(TESTIDS.windowProblem)).toBeNull();
      expect(byId(TESTIDS.editorPane)).toHaveTextContent("* not saved");
      expect(allById(TESTIDS.streamEntry)).toHaveLength(1);
      await run("display 2");
    } finally {
      act(() => workbench.unmount());
      container.remove();
      window.history.replaceState(null, "", "/");
    }
  });
});

describe("the last screen", () => {
  /** The screen over a session with this kind of transport and this state. */
  function lastScreen(kind: string, getState: () => unknown) {
    function Broken(): never {
      throw new Error("no");
    }
    render(
      <StoreContext.Provider value={{ transport: { kind }, getState } as never}>
        <WindowBoundary>
          <Broken />
        </WindowBoundary>
      </StoreContext.Provider>,
    );
    const buttons = within(byId(TESTIDS.windowProblem)).getAllByRole("button");
    return buttons.map((button) => button.textContent);
  }
  const saved = () => ({ doc: { path: "a.do", text: "regress y x", savedText: "regress y x" } });

  it("offers the text of a saved do-file in the browser version, which keeps it in the tab", () => {
    expect(lastScreen("wasm", saved)).toEqual(["Copy do-file", "Reload", "Try again"]);
    expect(byId(TESTIDS.windowProblem)).toHaveTextContent(
      "Reloading clears the data, files and results in this tab, so copy your do-file first.",
    );
  });

  it("offers no copy of a do-file that is saved on the computer", () => {
    expect(lastScreen("tauri", saved)).toEqual(["Reload", "Try again"]);
    expect(byId(TESTIDS.windowProblem)).toHaveTextContent("Reloading clears the results on screen.");
  });

  it("appears also when the state is what is broken", () => {
    expect(lastScreen("websocket", () => ({ doc: null }))).toEqual(["Reload", "Try again"]);
    cleanup();
    const broken = () => {
      throw new Error("no state");
    };
    expect(lastScreen("websocket", broken)).toEqual(["Reload", "Try again"]);
  });
});

describe("the boundary", () => {
  function Drawn({ value }: { value: string }) {
    if (value !== "good") throw new RangeError(`wage_2019 is out of range in /home/me/${value}`);
    return <p>{value}</p>;
  }
  const boundary = (value: string) => (
    <RenderBoundary
      source="result_card"
      subject={value}
      fallback={() => <RenderProblem title="Not drawn">-</RenderProblem>}
    >
      <Drawn value={value} />
    </RenderBoundary>
  );

  it("draws again when there is something else to draw, and reports once", () => {
    const { rerender } = render(boundary("bad 1"));
    expect(problems()).toHaveLength(1);
    rerender(boundary("bad 2"));
    expect(problems()).toHaveLength(1);
    rerender(boundary("good"));
    expect(problems()).toHaveLength(0);
    expect(screen.getByText("good")).toBeInTheDocument();
    expect(reports()).toEqual([
      {
        error_type: "react_render_error",
        source: "result_card",
        error_message: "<redacted> is out of <redacted> in <redacted>",
      },
    ]);
  });
});
