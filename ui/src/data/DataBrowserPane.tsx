import {
  useCallback,
  useEffect,
  useRef,
  useState,
  type FormEvent,
  type KeyboardEvent,
  type ReactNode,
} from "react";

import { ChevronIcon, TableIcon, TagIcon, TargetIcon } from "../chrome/icons";
import type {
  DatasetMeta,
  DatasetPageParams,
  FirstPanelGapResult,
  MergeCountEntry,
  MergeCountsResult,
} from "../protocol/types";
import { useStore, useWorkbench } from "../state/hooks";
import { TESTIDS } from "../testids";
import { DataGrid, type GridJump } from "./DataGrid";
import { formatCount, formatNumber } from "./format";

function canCheckPanelGap(meta: DatasetMeta | null): boolean {
  if (!meta?.panel) return false;
  const expected = meta.panel.panel_var
    ? [meta.panel.panel_var, meta.panel.time_var]
    : [meta.panel.time_var];
  return (
    meta.sort_keys.length >= expected.length &&
    expected.every((key, i) => meta.sort_keys[i] === key)
  );
}

function formatPanelGapReadout(gap: FirstPanelGapResult): string {
  if (!gap.found || gap.prev_time === null || gap.next_time === null) return "No time gaps";
  const prev = formatNumber(gap.prev_time, "%12.0g");
  const next = formatNumber(gap.next_time, "%12.0g");
  const delta = formatNumber(gap.delta, "%12.0g");
  if (gap.panel_var) {
    const panelVal =
      gap.panel_label ??
      (gap.panel_value !== null ? formatNumber(gap.panel_value, "%12.0g") : "");
    return `${gap.panel_var} ${panelVal} · ${prev} → ${next} · delta ${delta}`;
  }
  return `${prev} → ${next} · delta ${delta}`;
}

function mergeBucketText(entry: MergeCountEntry): { code: string; label: string } {
  if (entry.kind === "code" && entry.code !== null) {
    return { code: String(entry.code), label: entry.label ?? `Code ${entry.code}` };
  }
  if (entry.kind === "other") return { code: "*", label: "Other" };
  return { code: ".", label: "Missing" };
}

interface DataBrowserPaneProps {
  collapsed: boolean;
  onToggleCollapsed: () => void;
}

function EmptyState({ children, action }: { children: ReactNode; action?: ReactNode }) {
  return (
    <div className="flex h-full flex-col items-center justify-center gap-2 px-6 text-center">
      <p className="font-serif text-headline text-ink">{children}</p>
      {action}
    </div>
  );
}

/** The data browser pane: toolbar over the virtualized grid. */
export function DataBrowserPane({ collapsed, onToggleCollapsed }: DataBrowserPaneProps) {
  const store = useStore();
  const meta = useWorkbench((state) => state.meta);
  const sessionId = useWorkbench((state) => state.sessionId);
  const valueLabels = useWorkbench((state) => state.valueLabels);
  const sampleHighlight = useWorkbench((state) => state.sampleHighlight);
  const dataFocus = useWorkbench((state) => state.dataFocus);
  const dataView = useWorkbench((state) => state.dataView);
  const connected = useWorkbench((state) => state.connection.state === "connected");
  const [goto, setGoto] = useState<GridJump | undefined>(undefined);
  const [gotoText, setGotoText] = useState("");
  const [visible, setVisible] = useState<[number, number] | null>(null);
  const [mergePopover, setMergePopover] = useState<{
    varName: string;
    x: number;
    y: number;
    loading: boolean;
    result: MergeCountsResult | null;
    error: string | null;
  } | null>(null);
  const [gapMenu, setGapMenu] = useState<{ x: number; y: number } | null>(null);
  const [gapReadout, setGapReadout] = useState<string | null>(null);
  const mergeCache = useRef(new Map<string, MergeCountsResult>());
  const gapCache = useRef(new Map<string, FirstPanelGapResult>());
  const gapClearTimer = useRef<ReturnType<typeof setTimeout> | null>(null);
  const pane = useRef<HTMLElement>(null);
  const latestRevision = useRef<string>("");
  const currentRevisionKey = `${sessionId ?? ""}:${meta?.dataset_revision ?? -1}`;
  latestRevision.current = currentRevisionKey;

  const jumpToRow = useCallback((row1Based: number) => {
    const target = Math.floor(row1Based);
    if (!Number.isFinite(target) || target < 1) return;
    setGotoText(String(target));
    setGoto((previous) => ({ row: target, tick: (previous?.tick ?? 0) + 1 }));
  }, []);

  const loadPage = useCallback(
    (params: DatasetPageParams) => store.client.datasetPage(params),
    [store],
  );
  const onVisibleRows = useCallback((first: number, last: number) => setVisible([first, last]), []);

  // "Highlight e(sample)" on a regression card, or opening a dataset, brings the grid into view.
  const seenFocus = useRef(dataFocus);
  useEffect(() => {
    if (seenFocus.current === dataFocus) return;
    seenFocus.current = dataFocus;
    if (collapsed) onToggleCollapsed();
    pane.current?.scrollIntoView?.({ block: "nearest" });
  }, [dataFocus, collapsed, onToggleCollapsed]);

  // Clear any stale observation jump draft when the active dataset structure or session changes.
  const datasetKey = `${sessionId ?? ""}:${meta?.structural_revision ?? -1}`;
  const seenDatasetKey = useRef(datasetKey);
  useEffect(() => {
    if (seenDatasetKey.current === datasetKey) return;
    seenDatasetKey.current = datasetKey;
    setGotoText("");
    setGoto(undefined);
  }, [datasetKey]);

  // `browse` names a variable or rows. After the effect above: what it asks for is about the new
  // data.
  const seenView = useRef(dataView.tick);
  useEffect(() => {
    if (seenView.current === dataView.tick) return;
    seenView.current = dataView.tick;
    const { variable, focus } = dataView;
    // A later command of the same run may have dropped the row.
    const observation = dataView.observation ?? 0;
    const row = observation > 0 && observation <= (meta?.n_obs ?? 0) ? observation : undefined;
    setGotoText(row === undefined ? "" : String(row));
    setGoto((previous) => ({
      row,
      variable: variable ?? undefined,
      focus,
      tick: (previous?.tick ?? 0) + 1,
    }));
  }, [dataView, meta]);

  // Close transient merge/panel popovers whenever the dataset revision or session changes.
  useEffect(() => {
    setMergePopover(null);
    setGapMenu(null);
    setGapReadout(null);
    if (gapClearTimer.current) {
      clearTimeout(gapClearTimer.current);
      gapClearTimer.current = null;
    }
  }, [currentRevisionKey]);

  useEffect(() => {
    if (!mergePopover && !gapMenu) return;
    const close = () => {
      setMergePopover(null);
      setGapMenu(null);
    };
    const onKey = (event: globalThis.KeyboardEvent) => {
      if (event.key === "Escape") close();
    };
    window.addEventListener("mousedown", close);
    window.addEventListener("keydown", onKey);
    return () => {
      window.removeEventListener("mousedown", close);
      window.removeEventListener("keydown", onKey);
    };
  }, [mergePopover, gapMenu]);

  const onInspectMerge = useCallback(
    (varName: string, anchor: { x: number; y: number }) => {
      if (!meta) return;
      const revKey = `${sessionId ?? ""}:${meta.dataset_revision}`;
      const cacheKey = `${revKey}:${varName}`;
      const cached = mergeCache.current.get(cacheKey);
      if (cached) {
        setMergePopover({
          varName,
          x: anchor.x,
          y: anchor.y,
          loading: false,
          result: cached,
          error: null,
        });
        return;
      }
      setMergePopover({
        varName,
        x: anchor.x,
        y: anchor.y,
        loading: true,
        result: null,
        error: null,
      });
      void store.client.datasetMergeCounts(varName).then(
        (reply) => {
          if (latestRevision.current !== revKey || reply.dataset_revision !== meta.dataset_revision) {
            return;
          }
          mergeCache.current.set(cacheKey, reply);
          setMergePopover((cur) =>
            cur && cur.varName === varName
              ? { ...cur, loading: false, result: reply, error: null }
              : cur,
          );
        },
        (err: unknown) => {
          if (latestRevision.current !== revKey) return;
          const message = err instanceof Error ? err.message : "Could not inspect merge results";
          setMergePopover((cur) =>
            cur && cur.varName === varName ? { ...cur, loading: false, error: message } : cur,
          );
        },
      );
    },
    [meta, sessionId, store],
  );

  const runFirstPanelGap = useCallback(() => {
    setGapMenu(null);
    if (!meta || !canCheckPanelGap(meta) || !meta.panel) return;
    const revKey = `${sessionId ?? ""}:${meta.dataset_revision}`;
    const cacheKey = `${revKey}:${meta.panel.panel_var ?? ""}:${meta.panel.time_var}:${meta.panel.delta}`;
    const applyResult = (gap: FirstPanelGapResult) => {
      if (gapClearTimer.current) {
        clearTimeout(gapClearTimer.current);
        gapClearTimer.current = null;
      }
      if (gap.found && gap.row_1based !== null) {
        jumpToRow(gap.row_1based);
        setGapReadout(formatPanelGapReadout(gap));
      } else {
        setGapReadout("No time gaps");
        gapClearTimer.current = setTimeout(() => setGapReadout(null), 4000);
      }
    };
    const cached = gapCache.current.get(cacheKey);
    if (cached) {
      applyResult(cached);
      return;
    }
    void store.client.datasetFirstPanelGap().then(
      (reply) => {
        if (latestRevision.current !== revKey || reply.dataset_revision !== meta.dataset_revision) {
          return;
        }
        gapCache.current.set(cacheKey, reply);
        applyResult(reply);
      },
      () => {
        if (latestRevision.current !== revKey) return;
        setGapReadout(null);
      },
    );
  }, [jumpToRow, meta, sessionId, store]);

  const submitGoto = (event: FormEvent) => {
    event.preventDefault();
    const row = Number(gotoText.replace(/[,\s_]/g, ""));
    if (!Number.isFinite(row) || row < 1) return;
    setGoto((previous) => ({ row: Math.floor(row), tick: (previous?.tick ?? 0) + 1 }));
  };

  const hasData = meta !== null && meta.n_vars > 0;
  const hasLabels = meta?.variables.some((variable) => variable.value_label !== null) ?? false;
  const hasEsample = meta?.has_esample ?? false;
  const panelGapReady = canCheckPanelGap(meta);

  return (
    <section
      ref={pane}
      data-testid={TESTIDS.dataBrowser}
      data-collapsed={collapsed}
      aria-label="Data browser"
      className="flex h-full min-h-0 flex-col bg-panel"
    >
      <div className="flex h-9 shrink-0 items-center gap-2 border-b border-line px-2">
        <button
          type="button"
          className="rs-btn rs-btn-sm rs-btn-ghost w-6 px-0"
          aria-expanded={!collapsed}
          aria-label={collapsed ? "Show the data browser" : "Hide the data browser"}
          onClick={onToggleCollapsed}
        >
          <ChevronIcon direction={collapsed ? "right" : "down"} size={14} />
        </button>
        <h2 className="rs-pane-title">Data</h2>
        {meta && (
          <span
            data-testid={TESTIDS.datasetShape}
            data-obs={meta.n_obs}
            data-vars={meta.n_vars}
            className="rs-num text-dense text-ink-2"
          >
            {formatCount(meta.n_obs)} obs × {formatCount(meta.n_vars)} vars
          </span>
        )}
        {meta?.label && <span className="truncate text-dense text-ink-3">{meta.label}</span>}
        {meta && meta.sort_keys.length > 0 && (
          panelGapReady ? (
            <button
              type="button"
              data-testid={TESTIDS.sortGapButton}
              className="rs-badge cursor-pointer border-0 hover:bg-hover"
              aria-haspopup="menu"
              aria-expanded={gapMenu !== null}
              title="Declared panel sort order — click for First time gap"
              onClick={(event) => {
                const rect = event.currentTarget.getBoundingClientRect();
                setGapMenu((cur) => (cur ? null : { x: rect.left, y: rect.bottom + 4 }));
              }}
              onKeyDown={(event: KeyboardEvent<HTMLButtonElement>) => {
                if (event.key === "ContextMenu" || (event.shiftKey && event.key === "F10")) {
                  event.preventDefault();
                  const rect = event.currentTarget.getBoundingClientRect();
                  setGapMenu({ x: rect.left, y: rect.bottom + 4 });
                } else if (event.key === "Escape") {
                  setGapMenu(null);
                }
              }}
            >
              sorted by {meta.sort_keys.join(" ")}
            </button>
          ) : (
            <span className="rs-badge" title="Sort order">
              sorted by {meta.sort_keys.join(" ")}
            </span>
          )
        )}
        <span className="flex-1" />

        {hasData && !collapsed && (
          <>
            {gapReadout && (
              <span
                role="status"
                data-testid={TESTIDS.panelGapReadout}
                className="rs-badge max-w-[260px] truncate"
                title={gapReadout}
              >
                {gapReadout}
              </span>
            )}
            {visible && (
              <span className="rs-num hidden text-dense text-ink-3 xl:inline">
                rows {formatCount(visible[0])}–{formatCount(visible[1])}
              </span>
            )}
            <form onSubmit={submitGoto} className="flex items-center">
              <label htmlFor="rs-goto-row" className="sr-only">
                Go to observation
              </label>
              <input
                id="rs-goto-row"
                data-testid={TESTIDS.gotoRowInput}
                className="rs-input rs-mono h-6 w-28 px-2 text-dense"
                placeholder="Go to obs…"
                inputMode="numeric"
                value={gotoText}
                onChange={(event) => setGotoText(event.target.value)}
              />
            </form>
            <button
              type="button"
              data-testid={TESTIDS.valueLabelToggle}
              className="rs-btn rs-btn-sm"
              aria-pressed={valueLabels}
              disabled={!hasLabels}
              title={
                hasLabels
                  ? valueLabels
                    ? "Showing value labels. Click to show the numbers."
                    : "Showing numbers. Click to show value labels."
                  : "No variable has value labels"
              }
              onClick={() => store.setValueLabels(!valueLabels)}
            >
              <TagIcon size={13} />
              <span>{valueLabels ? "Labels" : "Values"}</span>
            </button>
            <button
              type="button"
              data-testid={TESTIDS.esampleToggle}
              className="rs-btn rs-btn-sm"
              aria-pressed={sampleHighlight === "included"}
              disabled={!hasEsample}
              title={
                hasEsample
                  ? "Highlight the observations used by the last estimation"
                  : "No estimation sample: run an estimation command first"
              }
              onClick={() =>
                store.setSampleHighlight(sampleHighlight === "included" ? "none" : "included")
              }
            >
              <TargetIcon size={13} />
              <span className="rs-mono">e(sample)</span>
            </button>
            {hasEsample && (
              <button
                type="button"
                data-testid={TESTIDS.droppedToggle}
                className="rs-btn rs-btn-sm"
                aria-pressed={sampleHighlight === "dropped"}
                aria-description="Outside current e(sample)"
                title="Outside current e(sample)"
                onClick={() =>
                  store.setSampleHighlight(sampleHighlight === "dropped" ? "none" : "dropped")
                }
              >
                <span>Dropped</span>
              </button>
            )}
            {sampleHighlight === "included" && hasEsample && (
              <span
                data-testid={TESTIDS.esampleBadge}
                className="rs-badge"
                style={{
                  background: "var(--rs-esample)",
                  boxShadow: "inset 2px 0 0 var(--rs-accent)",
                }}
              >
                in e(sample)
              </span>
            )}
            {sampleHighlight === "dropped" && hasEsample && (
              <span
                data-testid={TESTIDS.droppedBadge}
                className="rs-badge"
                style={{
                  background: "var(--rs-dropped)",
                  boxShadow: "inset 2px 0 0 var(--rs-brand-strong)",
                }}
              >
                outside e(sample)
              </span>
            )}
          </>
        )}
      </div>

      {!collapsed && (
        <div className="rs-grid-frame min-h-0 flex-1">
          {hasData && meta ? (
            <DataGrid
              meta={meta}
              sessionId={sessionId}
              loadPage={loadPage}
              valueLabels={valueLabels}
              highlightEsample={sampleHighlight === "included"}
              sampleHighlight={sampleHighlight}
              onInspectMerge={onInspectMerge}
              goto={goto}
              onVisibleRows={onVisibleRows}
              onType={(text) => store.insertInConsole(text)}
            />
          ) : (
            <EmptyState
              action={
                <button
                  type="button"
                  className="rs-btn"
                  disabled={!connected}
                  onClick={() => store.setFilesOpen(true)}
                >
                  <TableIcon />
                  <span>Open Dataset…</span>
                </button>
              }
            >
              No data in memory
            </EmptyState>
          )}
        </div>
      )}

      {gapMenu && (
        <div
          role="menu"
          aria-label="Panel sort actions"
          className="rs-popover fixed z-50 min-w-[156px] py-1"
          style={{
            left: Math.max(8, Math.min(gapMenu.x, (typeof window !== "undefined" ? window.innerWidth : 1200) - 180)),
            top: Math.max(8, Math.min(gapMenu.y, (typeof window !== "undefined" ? window.innerHeight : 800) - 48)),
          }}
          onMouseDown={(event) => event.stopPropagation()}
        >
          <button
            type="button"
            role="menuitem"
            autoFocus
            className="rs-menu-item"
            onClick={runFirstPanelGap}
          >
            <span>First time gap</span>
          </button>
        </div>
      )}

      {mergePopover && (
        <div
          role="dialog"
          aria-label={`Merge results for ${mergePopover.varName}`}
          data-testid={TESTIDS.mergeResultsPopover}
          className="rs-popover fixed z-50 min-w-[240px] max-w-[320px] py-1.5"
          style={{
            left: Math.max(8, Math.min(mergePopover.x, (typeof window !== "undefined" ? window.innerWidth : 1200) - 332)),
            top: Math.max(8, Math.min(mergePopover.y, (typeof window !== "undefined" ? window.innerHeight : 800) - 240)),
          }}
          onMouseDown={(event) => event.stopPropagation()}
        >
          <div className="flex items-center justify-between gap-2 border-b border-line px-2.5 pb-1.5">
            <span className="rs-mono text-dense font-semibold text-ink">
              {mergePopover.varName}
            </span>
            <span className="rs-badge">Current data</span>
          </div>
          {mergePopover.loading ? (
            <p className="m-0 px-2.5 py-2 text-dense text-ink-3">Counting…</p>
          ) : mergePopover.error ? (
            <p className="m-0 px-2.5 py-2 text-dense text-danger">{mergePopover.error}</p>
          ) : mergePopover.result && mergePopover.result.counts.length > 0 ? (
            <ul className="m-0 list-none p-0 pt-1">
              {mergePopover.result.counts.map((entry, idx) => {
                const { code, label } = mergeBucketText(entry);
                return (
                  <li key={`${entry.kind}:${entry.code ?? ""}`}>
                    <button
                      type="button"
                      autoFocus={idx === 0}
                      className="rs-menu-item"
                      onClick={() => {
                        jumpToRow(entry.first_obs);
                        setMergePopover(null);
                      }}
                    >
                      <span className="flex min-w-0 items-center gap-2">
                        <span className="rs-badge">{code}</span>
                        <span className="truncate text-ink">{label}</span>
                      </span>
                      <span className="rs-mono rs-num shrink-0 text-ink-2">
                        {formatCount(entry.count)}
                      </span>
                    </button>
                  </li>
                );
              })}
            </ul>
          ) : (
            <p className="m-0 px-2.5 py-2 text-dense text-ink-3">No observations.</p>
          )}
        </div>
      )}
    </section>
  );
}
