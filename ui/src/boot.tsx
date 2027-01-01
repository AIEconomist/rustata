import { StrictMode } from "react";
import { createRoot } from "react-dom/client";

import { App } from "./App";
import { WindowBoundary } from "./chrome/RenderBoundary";
import { applyTheme, readPreference, type ThemeChoice } from "./lib/browser";
import { createTransport, takeTokenFromUrl, type ProtocolTransport } from "./protocol";
import { StoreContext } from "./state/hooks";
import { WorkbenchStore } from "./state/store";

export interface Workbench {
  store: WorkbenchStore;
  /** Close the connection and remove the app from the page. */
  unmount(): void;
}

/**
 * Start the workbench in `container`.
 *
 * A one-time `#token=` bootstrap link is handled first: the token is read from the fragment and
 * scrubbed from the address bar and the session history before anything else runs, so it cannot
 * leak through a referrer, a reload or a screenshot. It is then exchanged for the session
 * cookie; it is never stored and never sent on the WebSocket URL. A `?token=` in the query
 * string is scrubbed too but never used: the request for the page already carried it to the
 * server's logs, so the sign-in form asks for the token instead.
 */
export function boot(
  container: HTMLElement,
  transport: ProtocolTransport = createTransport(),
): Workbench {
  const token = takeTokenFromUrl();

  applyTheme(readPreference<ThemeChoice>("theme", "system"));

  const store = new WorkbenchStore(transport);
  const root = createRoot(container);
  root.render(
    <StrictMode>
      <StoreContext.Provider value={store}>
        <WindowBoundary>
          <App store={store} />
        </WindowBoundary>
      </StoreContext.Provider>
    </StrictMode>,
  );
  void store.start(token);

  return {
    store,
    unmount() {
      store.stop();
      root.unmount();
    },
  };
}
