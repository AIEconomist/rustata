/**
 * The request card under a command or package Rustata does not run, inside the `/play` host page:
 * what it says about each answer the site sends, and where its link goes.
 */

import { act, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import { App } from "../App";
import { EMBED_MSG_SESSION } from "../lib/embedBridge";
import type { BinaryPackageDiagnostic } from "../protocol/types";
import { execResult, fixtureSession } from "../test/session";
import { createWorkbench, disposeWorkbenches } from "../test/workbench";
import { TESTIDS } from "../testids";

const PRIVACY = "We keep your request with your account. Other visitors don’t see it.";

const native: BinaryPackageDiagnostic = {
  kind: "binary_only_package",
  context: "install",
  package: "ranktest",
  binary_members: ["ranktest.plugin"],
  binary_kind: "plugin",
  reason: "Rustata never loads compiled plugins.",
  source_install_hint: 'net install ranktest, from("<source_url>")',
  native_equivalent: { commands: ["ivreg2"], note: "ivreg2 runs natively in Rustata." },
  request_snippet: "Rustata package request: ranktest",
};

let frame: HTMLIFrameElement;
let host: Window;
/** What the card asked the site for, newest last. */
let asked: { type: string; id: string; kind: string; value: string }[];

function fromHost(data: unknown) {
  act(() => {
    window.dispatchEvent(
      new MessageEvent("message", { data, origin: window.location.origin, source: host }),
    );
  });
}

const answer = (result: unknown) =>
  fromHost({
    type: "rustata-embed:catalog-result",
    version: 1,
    id: asked.at(-1)!.id,
    result,
  });

/** Runs one command that stops at r(199) and returns its entry, with the request card in it. */
async function failWith(message: string, diagnostic?: BinaryPackageDiagnostic) {
  const { store, server } = createWorkbench(
    fixtureSession().on("session.eval", () =>
      execResult({ ok: false, rc: 199, output: "", error: { rc: 199, message, diagnostic } }),
    ),
  );
  render(<App store={store} />);
  await act(async () => {
    await store.start(server.token);
  });
  fireEvent.change(screen.getByTestId(TESTIDS.commandInput), { target: { value: "newcmd y x" } });
  await act(async () => {
    fireEvent.submit(screen.getByTestId(TESTIDS.commandInput).closest("form")!);
  });
  await waitFor(() =>
    expect(screen.getByTestId(TESTIDS.streamEntry)).toHaveAttribute("data-status", "error"),
  );
  fromHost({ type: EMBED_MSG_SESSION, capabilities: { catalogRequestsV1: true } });
  return within(screen.getByTestId(TESTIDS.streamEntry));
}

beforeEach(() => {
  asked = [];
  frame = document.createElement("iframe");
  document.body.append(frame);
  host = frame.contentWindow!;
  vi.spyOn(host, "postMessage").mockImplementation((message: (typeof asked)[number]) => {
    if (message.type === "rustata-embed:catalog-request") asked.push(message);
  });
  vi.stubGlobal("parent", host);
  window.history.replaceState(null, "", "/?embed=beta");
});

afterEach(() => {
  disposeWorkbenches();
  frame.remove();
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
  window.localStorage.clear();
  window.history.replaceState(null, "", "/");
});

describe("the request card", () => {
  it("says who sees the request and links to the docket", async () => {
    const card = await failWith("not implemented: newcmd");
    expect(card.getByText(PRIVACY)).toBeVisible();
    expect(card.getByRole("status")).toBeEmptyDOMElement();
    const link = card.getByRole("link", { name: "See the docket" });
    expect(link).toHaveAttribute("href", "/packages#requests");

    fireEvent.click(card.getByRole("button", { name: "Request native support for newcmd" }));
    expect(asked).toEqual([
      expect.objectContaining({ version: 1, kind: "command", value: "newcmd" }),
    ]);
    expect(card.getByRole("status")).toHaveTextContent("Submitting…");
  });

  it.each([
    ["created", "Request received.", false],
    ["already_voted", "You’ve already asked for this.", false],
    ["covered", "Already supported.", false],
    ["denied", "We can’t take this request right now.", true],
    ["limited", "Request limit reached. Try again later.", true],
    ["retry", "Your request didn’t go through. Try again.", true],
  ])("answers %s with “%s”", async (result, text, canAskAgain) => {
    const card = await failWith("not implemented: newcmd");
    fireEvent.click(card.getByRole("button", { name: /^Request native support/ }));
    answer(result);

    expect(card.getByRole("status").textContent).toBe(text);
    expect(card.queryAllByRole("button", { name: /^Request native support/ })).toHaveLength(
      canAskAgain ? 1 : 0,
    );
    expect(card.queryAllByText(PRIVACY)).toHaveLength(canAskAgain ? 1 : 0);
    const [label, href] =
      result === "covered"
        ? ["View supported commands", "/packages"]
        : ["See the docket", "/packages#requests"];
    expect(card.getByRole("link", { name: label })).toHaveAttribute("href", href);
    expect(screen.getByTestId(TESTIDS.streamEntry)).not.toHaveTextContent(/\bvot(e|es|ed|ing)\b/i);
  });

  it.each(["upvoted", "something_new", "", null, 7, { result: "created" }])(
    "ignores the unknown answer %j and still takes the one that follows",
    async (unknown) => {
      const card = await failWith("not implemented: newcmd");
      fireEvent.click(card.getByRole("button", { name: /^Request native support/ }));
      answer(unknown);
      expect(card.getByRole("status")).toHaveTextContent("Submitting…");
      answer("created");
      expect(card.getByRole("status")).toHaveTextContent("Request received.");
    },
  );

  it("points to the supported commands where Rustata has its own version", async () => {
    const card = await failWith("ranktest cannot be installed", native);
    expect(card.getByRole("link", { name: "View supported commands" })).toHaveAttribute(
      "href",
      "/packages",
    );
    expect(card.queryByRole("button", { name: /^Request native support/ })).toBeNull();
    expect(card.queryByText(PRIVACY)).toBeNull();
  });
});
