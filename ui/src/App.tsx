import {
  useCallback,
  useEffect,
  useRef,
  useState,
  useSyncExternalStore,
  type DragEvent,
} from "react";

import { DiscardDialog } from "./chrome/DiscardDialog";
import { ErrorBanner } from "./chrome/ErrorBanner";
import { FileBrowser } from "./chrome/FileBrowser";
import { InstallingNotice } from "./chrome/InstallingNotice";
import { LoginModal } from "./chrome/LoginModal";
import { PaneBoundary } from "./chrome/RenderBoundary";
import { SettingsDialog } from "./chrome/SettingsDialog";
import { Splitter } from "./chrome/Splitter";
import { TopBar } from "./chrome/TopBar";
import { DataBrowserPane } from "./data/DataBrowserPane";
import { EditorPane } from "./editor/EditorPane";
import { Inspector } from "./inspector/Inspector";
import { ResolvedThemeContext, usePreference, useTheme } from "./lib/browser";
import {
  emitWorkbenchTelemetry,
  getDesktopTelemetryState,
  scrubErrorText,
  setDesktopTelemetryState,
  type DesktopTelemetryState,
} from "./lib/telemetry";
import { useMenuBridge } from "./menu/useMenuBridge";
import { isTauriRuntime } from "./protocol/tauri";
import { ResultsPane } from "./results/ResultsPane";
import { StoreContext } from "./state/hooks";
import type { WorkbenchStore } from "./state/store";
import { TESTIDS } from "./testids";

const COLLAPSED_DATA_HEIGHT = 37;
const WASM_ACCEPT_FILES = ".dta,.csv,.tsv,.xlsx,.xls,.do,.ado,.doh,.mata,.txt";

/**
 * The four-pane workbench.
 *
 *   editor  | results | inspector
 *   --------+---------|
 *   data browser      |
 *
 * Splitters are hairlines; sizes and the collapsed state of the data browser are remembered.
 */
export function App({ store }: { store: WorkbenchStore }) {
  const theme = useTheme();
  useMenuBridge(store, theme);
  // Fractions: editor of the main column's width, inspector of the window's width, data browser
  // of the main column's height.
  const [editor, setEditor] = usePreference("split.editor", 0.41);
  const [inspector, setInspector] = usePreference("split.inspector", 0.2);
  const [data, setData] = usePreference("split.data", 0.36);
  const [collapsed, setCollapsed] = usePreference("data.collapsed", false);
  const toggleCollapsed = useCallback(() => setCollapsed(!collapsed), [collapsed, setCollapsed]);

  const installing = useSyncExternalStore(
    store.subscribe,
    () => store.getState().update?.phase === "installing",
  );

  const isWasm = store.transport.kind === "wasm";
  const surface =
    store.transport.kind === "wasm"
      ? "wasm"
      : store.transport.kind === "tauri"
        ? "desktop"
        : "serve";
  const fileInputRef = useRef<HTMLInputElement>(null);
  const dragDepthRef = useRef(0);
  const [dragging, setDragging] = useState(false);
  const [desktopTelemetry, setDesktopTelemetry] = useState<DesktopTelemetryState | null>(null);

  useEffect(() => {
    emitWorkbenchTelemetry("workbench_loaded", surface, { theme: theme.resolved });
    const onError = (event: ErrorEvent) => {
      emitWorkbenchTelemetry("workbench_exception", surface, {
        error_type: "window_error",
        error_message: scrubErrorText(event.message || "Unhandled window error"),
      });
    };
    const onRejection = (event: PromiseRejectionEvent) => {
      const msg =
        event.reason instanceof Error
          ? event.reason.message
          : typeof event.reason === "string"
            ? event.reason
            : "Unhandled promise rejection";
      emitWorkbenchTelemetry("workbench_exception", surface, {
        error_type: "unhandled_rejection",
        error_message: scrubErrorText(msg),
      });
    };
    window.addEventListener("error", onError);
    window.addEventListener("unhandledrejection", onRejection);
    return () => {
      window.removeEventListener("error", onError);
      window.removeEventListener("unhandledrejection", onRejection);
    };
    // Run once per mounted store/surface.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [store, surface]);

  useEffect(() => {
    if (surface !== "desktop" || !isTauriRuntime()) return;
    let active = true;
    void getDesktopTelemetryState().then((snap) => {
      if (active && snap) setDesktopTelemetry(snap);
    });
    return () => {
      active = false;
    };
  }, [surface]);

  const updateDesktopTelemetry = useCallback(
    async (patch: { enabled?: boolean; noticeDismissed?: boolean }) => {
      const next = await setDesktopTelemetryState(patch);
      if (next) setDesktopTelemetry(next);
    },
    [],
  );

  const pickFiles = useCallback(() => {
    fileInputRef.current?.click();
  }, []);

  const onDragEnter = useCallback(
    (event: DragEvent<HTMLDivElement>) => {
      if (!isWasm || !event.dataTransfer?.types?.includes("Files")) return;
      event.preventDefault();
      dragDepthRef.current += 1;
      setDragging(true);
    },
    [isWasm],
  );

  const onDragOver = useCallback(
    (event: DragEvent<HTMLDivElement>) => {
      if (!isWasm || !event.dataTransfer?.types?.includes("Files")) return;
      event.preventDefault();
      event.dataTransfer.dropEffect = "copy";
    },
    [isWasm],
  );

  const onDragLeave = useCallback(
    (event: DragEvent<HTMLDivElement>) => {
      if (!isWasm) return;
      event.preventDefault();
      dragDepthRef.current = Math.max(0, dragDepthRef.current - 1);
      if (dragDepthRef.current === 0) setDragging(false);
    },
    [isWasm],
  );

  const onDrop = useCallback(
    (event: DragEvent<HTMLDivElement>) => {
      if (!isWasm) return;
      event.preventDefault();
      dragDepthRef.current = 0;
      setDragging(false);
      if (event.dataTransfer?.files && event.dataTransfer.files.length > 0) {
        void store.importBrowserFiles(event.dataTransfer.files);
      }
    },
    [isWasm, store],
  );

  return (
    <StoreContext.Provider value={store}>
      <ResolvedThemeContext.Provider value={theme.resolved}>
        <div
          className="relative flex h-full min-h-0 flex-col bg-app text-ink"
          inert={installing}
          onDragEnter={onDragEnter}
          onDragOver={onDragOver}
          onDragLeave={onDragLeave}
          onDrop={onDrop}
        >
          {isWasm && (
            <input
              ref={fileInputRef}
              type="file"
              multiple
              accept={WASM_ACCEPT_FILES}
              data-testid={TESTIDS.wasmFileInput}
              className="hidden"
              onChange={(event) => {
                if (event.target.files && event.target.files.length > 0) {
                  void store.importBrowserFiles(event.target.files);
                  event.target.value = "";
                }
              }}
            />
          )}
          <TopBar theme={theme} onPickFiles={isWasm ? pickFiles : undefined} />
          {desktopTelemetry?.configured &&
            !desktopTelemetry.notice_dismissed &&
            !desktopTelemetry.env_disabled && (
              <div
                role="status"
                className="flex shrink-0 items-center justify-between gap-3 border-b border-line bg-sunken px-3 py-1.5 text-dense text-ink-2"
              >
                <span>
                  Rustata sends anonymous crash reports and the names of the commands you run, never
                  your code, file paths or data. You can turn this off here, or later in Settings.
                </span>
                <div className="flex shrink-0 items-center gap-1.5">
                  <button
                    type="button"
                    className="rs-btn rs-btn-sm rs-btn-ghost"
                    onClick={() =>
                      void updateDesktopTelemetry({ enabled: false, noticeDismissed: true })
                    }
                  >
                    Turn off
                  </button>
                  <button
                    type="button"
                    className="rs-btn rs-btn-sm"
                    onClick={() => void updateDesktopTelemetry({ noticeDismissed: true })}
                  >
                    Got it
                  </button>
                </div>
              </div>
            )}
          <ErrorBanner />
          <FileBrowser onPickFiles={isWasm ? pickFiles : undefined} />

          <main className="flex min-h-0 flex-1">
            <div className="flex min-w-0 flex-col" style={{ width: `${(1 - inspector) * 100}%` }}>
              <div
                className="flex min-h-0"
                style={
                  collapsed
                    ? { flex: "1 1 0" }
                    : { height: `${(1 - data) * 100}%`, flex: "0 0 auto" }
                }
              >
                <div className="min-w-0" style={{ width: `${editor * 100}%` }}>
                  <EditorPane />
                </div>
                <Splitter
                  orientation="vertical"
                  label="Resize the editor"
                  value={editor}
                  min={0.2}
                  max={0.75}
                  onChange={setEditor}
                />
                <div className="min-w-0 flex-1">
                  <ResultsPane onPickFiles={isWasm ? pickFiles : undefined} />
                </div>
              </div>
              {!collapsed && (
                <Splitter
                  orientation="horizontal"
                  label="Resize the data browser"
                  value={data}
                  min={0.15}
                  max={0.75}
                  invert
                  onChange={setData}
                />
              )}
              <div
                className={collapsed ? "shrink-0 border-t border-line" : "min-h-0 flex-1"}
                style={collapsed ? { height: COLLAPSED_DATA_HEIGHT } : undefined}
              >
                <PaneBoundary source="data_browser" name="data browser" collapsed={collapsed}>
                  <DataBrowserPane collapsed={collapsed} onToggleCollapsed={toggleCollapsed} />
                </PaneBoundary>
              </div>
            </div>
            <Splitter
              orientation="vertical"
              label="Resize the inspector"
              value={inspector}
              min={0.12}
              max={0.45}
              invert
              onChange={setInspector}
            />
            <div className="min-w-0 flex-1">
              <PaneBoundary source="inspector" name="inspector">
                <Inspector />
              </PaneBoundary>
            </div>
          </main>

          {isWasm && dragging && (
            <div
              data-testid={TESTIDS.wasmDropOverlay}
              className="pointer-events-none absolute inset-0 z-50 flex items-center justify-center bg-app/85 backdrop-blur-xs"
            >
              <div className="rounded-card border-2 border-dashed border-brand bg-panel px-8 py-6 text-center shadow-popover">
                <p className="m-0 font-serif text-headline font-semibold text-ink">
                  Drop files into your private browser workspace
                </p>
                <p className="mt-1.5 mb-0 text-ui text-ink-2">
                  Supports .dta, .csv, .xlsx, .do, .ado, and .mata — stays 100% local on your device.
                </p>
              </div>
            </div>
          )}

          <SettingsDialog
            theme={theme}
            telemetry={desktopTelemetry}
            onReportsChange={(enabled) =>
              void updateDesktopTelemetry({ enabled, noticeDismissed: true })
            }
          />
          <DiscardDialog />
          <LoginModal />
        </div>
        {installing && <InstallingNotice />}
      </ResolvedThemeContext.Provider>
    </StoreContext.Provider>
  );
}
