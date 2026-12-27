import { createContext, useContext, useSyncExternalStore } from "react";

import type { WorkbenchState, WorkbenchStore } from "./store";

export const StoreContext = createContext<WorkbenchStore | null>(null);

export function useStore(): WorkbenchStore {
  const store = useContext(StoreContext);
  if (!store) throw new Error("useStore must be used inside <StoreContext.Provider>");
  return store;
}

/**
 * Read a slice of workbench state. The selector must return a value that is referentially stable
 * while the state it reads is unchanged (select fields, do not build new objects).
 */
export function useWorkbench<T>(selector: (state: WorkbenchState) => T): T {
  const store = useStore();
  return useSyncExternalStore(
    store.subscribe,
    () => selector(store.getState()),
    () => selector(store.getState()),
  );
}
