/**
 * A workbench store wired to the in-memory `rustata serve` stand-in, for store and app tests:
 * the real `WebSocketTransport` (token exchange, cookie, socket, HTTP cancel) against
 * {@link FakeServe}, answering from a {@link SessionScript}. {@link createDesktopWorkbench} is
 * the same store over the real `TauriIpcTransport` against {@link FakeTauri}.
 */

import { TauriIpcTransport } from "../protocol/tauri";
import type { MenuActionEvent, MenuState } from "../protocol/transport";
import { WebSocketTransport } from "../protocol/websocket";
import { WorkbenchStore, type StoreOptions } from "../state/store";
import { FakeServe, FakeTauri, flush } from "./fakeServe";
import { fixtureSession, type SessionScript } from "./session";

export interface Workbench {
  server: FakeServe;
  script: SessionScript;
  transport: WebSocketTransport;
  store: WorkbenchStore;
  /** Stop the store and close the transport. */
  dispose(): void;
}

/** The workbench as the desktop shell hosts it. */
export interface DesktopWorkbench {
  tauri: FakeTauri;
  script: SessionScript;
  transport: TauriIpcTransport;
  store: WorkbenchStore;
  /** The clock of the store's menu-action guard, in milliseconds; a test moves it by hand. */
  clock: { now: number };
  /** Click a native menu item (emit `rustata://menu-action`). */
  menu(action: string, checked?: boolean): void;
  /** Every `rustata_menu_state` report so far. */
  menuStates(): MenuState[];
  dispose(): void;
}

const live: Array<{ dispose(): void }> = [];

export function createWorkbench(
  script: SessionScript = fixtureSession(),
  options: StoreOptions = {},
): Workbench {
  const server = new FakeServe();
  server.respond = script.respond;
  const transport = new WebSocketTransport({
    baseUrl: server.pageUrl,
    fetch: server.fetch,
    WebSocket: server.WebSocket,
    reconnect: { initialDelayMs: 5, maxDelayMs: 20, factor: 2 },
  });
  // Streamed output is applied on the next microtask instead of the next animation frame.
  const store = new WorkbenchStore(transport, {
    schedule: (apply) => queueMicrotask(apply),
    ...options,
  });
  const workbench: Workbench = {
    server,
    script,
    transport,
    store,
    dispose() {
      store.stop();
    },
  };
  live.push(workbench);
  return workbench;
}

/** A workbench that has signed in and finished loading the session's state. */
export async function connectedWorkbench(
  script?: SessionScript,
  options?: StoreOptions,
): Promise<Workbench> {
  const workbench = createWorkbench(script, options);
  await workbench.store.start(workbench.server.token);
  await settled(workbench);
  return workbench;
}

export function createDesktopWorkbench(script: SessionScript = fixtureSession()): DesktopWorkbench {
  const tauri = new FakeTauri();
  tauri.respond = script.respond;
  const transport = new TauriIpcTransport({ api: tauri.api });
  const clock = { now: 10_000 };
  const store = new WorkbenchStore(transport, {
    schedule: (apply) => queueMicrotask(apply),
    menuClock: () => clock.now,
  });
  const workbench: DesktopWorkbench = {
    tauri,
    script,
    transport,
    store,
    clock,
    menu(action, checked) {
      const payload: MenuActionEvent = checked === undefined ? { action } : { action, checked };
      tauri.emit("rustata://menu-action", payload);
    },
    menuStates: () => tauri.menuStates as MenuState[],
    dispose() {
      store.stop();
    },
  };
  live.push(workbench);
  return workbench;
}

/** A desktop workbench that has connected and finished loading the session's state. */
export async function connectedDesktopWorkbench(script?: SessionScript): Promise<DesktopWorkbench> {
  const workbench = createDesktopWorkbench(script);
  await workbench.store.start();
  await settled(workbench);
  return workbench;
}

/** Wait until the first load (session, inspect, meta, files) has been applied. */
export async function settled(workbench: { store: WorkbenchStore }): Promise<void> {
  for (let round = 0; round < 50; round += 1) {
    const state = workbench.store.getState();
    if (
      state.connection.state === "connected" &&
      state.session !== null &&
      state.inspect !== null &&
      state.meta !== null &&
      !state.files.loading
    ) {
      return;
    }
    await flush(1);
  }
  throw new Error("the workbench did not finish connecting");
}

/** Dispose every workbench a test created (call from `afterEach`). */
export function disposeWorkbenches(): void {
  for (const workbench of live.splice(0)) workbench.dispose();
}
