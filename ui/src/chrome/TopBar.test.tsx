import { act, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";

import { useTheme } from "../lib/browser";
import {
  EMBED_MSG_NAVIGATE,
  EMBED_MSG_READY,
  EMBED_MSG_SESSION,
  EMBED_MSG_SIGN_OUT,
} from "../lib/embedBridge";
import type { ConnectionStatus, ProtocolTransport } from "../protocol/transport";
import { StoreContext } from "../state/hooks";
import { WorkbenchStore } from "../state/store";
import { TESTIDS } from "../testids";
import { ErrorBanner } from "./ErrorBanner";
import { TopBar } from "./TopBar";

function makeWasmStore(): {
  store: WorkbenchStore;
  emitStatus: (status: ConnectionStatus) => void;
} {
  let currentStatus: ConnectionStatus = { state: "idle" };
  const statusListeners = new Set<(status: ConnectionStatus) => void>();
  let seq = 1;
  const transport: ProtocolTransport = {
    kind: "wasm",
    get status() {
      return currentStatus;
    },
    connect: vi.fn().mockResolvedValue(undefined),
    close: vi.fn(),
    nextId: () => seq++,
    request: vi.fn().mockRejectedValue(new Error("unused")),
    cancel: vi.fn().mockResolvedValue({ cancelled: false }),
    onEvent: () => () => {},
    onStatus(listener) {
      statusListeners.add(listener);
      return () => {
        statusListeners.delete(listener);
      };
    },
  };
  return {
    store: new WorkbenchStore(transport),
    emitStatus(next) {
      currentStatus = next;
      for (const listener of statusListeners) listener(next);
    },
  };
}

function Harness({ store }: { store: WorkbenchStore }) {
  const theme = useTheme();
  return (
    <StoreContext.Provider value={store}>
      <TopBar theme={theme} onPickFiles={() => {}} />
    </StoreContext.Provider>
  );
}

describe("TopBar WASM & embedded beta cleanup", () => {
  const originalUrl = window.location.href;
  const originalParent = Object.getOwnPropertyDescriptor(window, "parent");

  afterEach(() => {
    window.history.replaceState(null, "", originalUrl);
    if (originalParent) {
      Object.defineProperty(window, "parent", originalParent);
    }
    window.localStorage.clear();
    document.documentElement.removeAttribute("data-theme");
    vi.restoreAllMocks();
  });

  it("hides ConnectionStatus once WASM is connected", () => {
    const { store, emitStatus } = makeWasmStore();
    void store.start();
    render(<Harness store={store} />);

    // While booting, WASM shows a minimal Starting… status
    act(() => {
      emitStatus({ state: "connecting" });
    });
    expect(screen.getByTestId(TESTIDS.connectionStatus)).toHaveTextContent("Starting…");

    // Once connected, ConnectionStatus disappears so the bar stays uncluttered
    act(() => {
      emitStatus({ state: "connected", channel: "worker" });
    });
    expect(screen.queryByTestId(TESTIDS.connectionStatus)).toBeNull();
    store.stop();
  });

  it("renders unified beta nav controls and bridges session/actions over same-origin postMessage", () => {
    const host = document.createElement("iframe");
    document.body.append(host);
    const parentPostMessage = vi.spyOn(host.contentWindow!, "postMessage").mockImplementation(() => {});
    Object.defineProperty(window, "parent", {
      configurable: true,
      value: host.contentWindow,
    });
    window.history.replaceState(null, "", "/?mode=wasm&embed=beta");

    const { store, emitStatus } = makeWasmStore();
    void store.start();
    render(<Harness store={store} />);
    act(() => {
      emitStatus({ state: "connected", channel: "worker" });
    });

    // Announces readiness to parent host
    expect(parentPostMessage).toHaveBeenCalledWith(
      { type: EMBED_MSG_READY },
      window.location.origin,
    );

    // Receives session email from parent host
    act(() => {
      window.dispatchEvent(
        new MessageEvent("message", {
          origin: window.location.origin,
          source: window.parent,
          data: { type: EMBED_MSG_SESSION, email: "tester@rustata.org" },
        }),
      );
    });
    expect(screen.getByTestId(TESTIDS.betaAccountEmail)).toHaveTextContent("tester@rustata.org");

    // Clicking Home / Downloads / Sign out posts to parent
    fireEvent.click(screen.getByTestId(TESTIDS.betaHomeLink));
    expect(parentPostMessage).toHaveBeenCalledWith(
      { type: EMBED_MSG_NAVIGATE, path: "/" },
      window.location.origin,
    );

    fireEvent.click(screen.getByTestId(TESTIDS.betaDownloadsLink));
    expect(parentPostMessage).toHaveBeenCalledWith(
      { type: EMBED_MSG_NAVIGATE, path: "/downloads" },
      window.location.origin,
    );

    fireEvent.click(screen.getByTestId(TESTIDS.betaSignOutButton));
    expect(parentPostMessage).toHaveBeenCalledWith(
      { type: EMBED_MSG_SIGN_OUT },
      window.location.origin,
    );
    host.remove();
    store.stop();
  });
});

describe("ErrorBanner without a browser engine", () => {
  it("stays, says why, and offers another attempt until there is an engine", async () => {
    const { store, emitStatus } = makeWasmStore();
    const connect = vi.spyOn(store.transport, "connect");
    render(
      <StoreContext.Provider value={store}>
        <ErrorBanner />
      </StoreContext.Provider>,
    );
    await act(() => store.start());
    expect(screen.queryByTestId(TESTIDS.errorBanner)).toBeNull();

    act(() => emitStatus({ state: "error", detail: "The browser engine could not be loaded." }));
    expect(screen.getByRole("alert")).toHaveTextContent("The browser engine could not be loaded.");
    expect(screen.queryByTestId(TESTIDS.errorBannerDismiss)).toBeNull();
    connect.mockClear();
    await act(async () => fireEvent.click(screen.getByRole("button", { name: "Try again" })));
    expect(connect).toHaveBeenCalledTimes(1);

    act(() => emitStatus({ state: "connecting" }));
    expect(screen.queryByTestId(TESTIDS.errorBanner)).toBeNull();
    store.stop();
  });
});
