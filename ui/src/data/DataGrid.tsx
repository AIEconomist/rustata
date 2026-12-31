import {
  memo,
  useCallback,
  useEffect,
  useLayoutEffect,
  useMemo,
  useRef,
  useState,
  useSyncExternalStore,
  type KeyboardEvent,
  type MouseEvent,
} from "react";

import { TagIcon } from "../chrome/icons";
import type { ColumnHistogram, DatasetMeta, ValueCount, VariableMeta } from "../protocol/types";
import type { SampleHighlight } from "../state/store";
import { TESTIDS } from "../testids";
import { cellView, formatCompact, formatCount, formatNumber, storageFamily } from "./format";
import { PageCache, type PageLoader } from "./pageCache";
import {
  HEADER_HEIGHT,
  ROW_HEIGHT,
  clampOffset,
  columnLayout,
  columnWidth,
  columnWindow,
  gutterWidth,
  offsetForRow,
  offsetToScrollTop,
  rowWindow,
  scrollTopToOffset,
  verticalMetrics,
} from "./virtual";

/** Where to go: an observation, a variable, or both. `tick` changes to repeat a jump. */
export interface GridJump {
  /** One-based observation number. */
  row?: number;
  /** The variable to put first in view. */
  variable?: string;
  /** Give the grid the keyboard. */
  focus?: boolean;
  tick: number;
}

export interface DataGridProps {
  meta: DatasetMeta;
  /**
   * The session `meta` and the pages come from. Rows cached from one session are never shown
   * for another, even when both report the same schema and the same revisions.
   */
  sessionId?: string | null;
  /** Fetches one `dataset.page` window. */
  loadPage: PageLoader;
  /** Show value labels (true) or the numbers behind them (false). */
  valueLabels: boolean;
  /** Mark the rows that are in `e(sample)` (legacy boolean prop; superseded by `sampleHighlight`). */
  highlightEsample: boolean;
  /** Highlight mode for estimation sample flags: none, in-sample, or outside-sample (Dropped). */
  sampleHighlight?: SampleHighlight;
  /** Invoked when the user activates "Merge results" from a generated merge indicator header. */
  onInspectMerge?: (varName: string, anchor: { x: number; y: number }) => void;
  goto?: GridJump;
  /** Viewport size to assume where the DOM reports none (tests without a layout engine). */
  viewport?: { width: number; height: number };
  /** Reports the one-based range of visible observations. */
  onVisibleRows?: (first: number, last: number) => void;
  /** Gets what is typed into the grid, for the command line; empty for Escape. */
  onType?: (text: string) => void;
}

const SPARK_W = 52;
const SPARK_H = 14;

/** Histogram of a numeric column, or the top-value counts of a string column. */
export const Sparkline = memo(function Sparkline({
  histogram,
  topValues,
}: {
  histogram: ColumnHistogram | null;
  topValues: ValueCount[];
}) {
  const counts = histogram ? histogram.counts : topValues.slice(0, 8).map((item) => item.count);
  if (counts.length === 0) return <span style={{ width: SPARK_W, height: SPARK_H }} />;
  const peak = Math.max(1, ...counts);
  const step = SPARK_W / counts.length;
  const label = histogram
    ? `Distribution from ${formatNumber(histogram.min, "%9.0g")} to ${formatNumber(histogram.max, "%9.0g")}`
    : "Most frequent values";
  return (
    <svg
      data-testid={TESTIDS.sparkline}
      data-kind={histogram ? "histogram" : "top-values"}
      data-bins={counts.length}
      width={SPARK_W}
      height={SPARK_H}
      viewBox={`0 0 ${SPARK_W} ${SPARK_H}`}
      role="img"
      aria-label={label}
      className="shrink-0"
    >
      <title>{label}</title>
      {counts.map((count, index) => {
        const height = count === 0 ? 0 : Math.max(1, Math.round((count / peak) * SPARK_H));
        return (
          <rect
            key={index}
            x={index * step}
            y={SPARK_H - height}
            width={Math.max(1, step - 0.5)}
            height={height}
            fill={histogram ? "var(--rs-tint-0)" : "var(--rs-border-strong)"}
          />
        );
      })}
    </svg>
  );
});

export function isMergeIndicatorVariable(variable: VariableMeta): boolean {
  return (
    variable.is_numeric &&
    (variable.label === "Matching result from merge" || variable.value_label === "_merge")
  );
}

function formatMissingTags(variable: VariableMeta): string | null {
  const tags = variable.is_numeric ? (variable.summary?.missing_tags ?? []) : [];
  if (tags.length === 0) return null;
  return tags.map((item) => `${item.tag} ${formatCount(item.count)}`).join(" · ");
}

function headerTitle(variable: VariableMeta): string {
  const lines = [`${variable.name}  (${variable.storage_type}, ${variable.format})`];
  if (variable.label) lines.push(variable.label);
  if (variable.value_label) lines.push(`value label: ${variable.value_label}`);
  const summary = variable.summary;
  if (summary) {
    lines.push(`non-missing: ${formatCount(summary.non_missing_count)}`);
    const breakdown = formatMissingTags(variable);
    if (breakdown) {
      lines.push(`missing: ${breakdown}`);
    } else {
      if (summary.missing_count > 0) lines.push(`missing (.): ${formatCount(summary.missing_count)}`);
      if (summary.extended_missing_count > 0) {
        lines.push(`extended missing (.a-.z): ${formatCount(summary.extended_missing_count)}`);
      }
    }
    if (summary.mean !== null && summary.min !== null && summary.max !== null) {
      lines.push(
        `mean ${formatNumber(summary.mean, "%9.0g")}, range ${formatNumber(summary.min, "%9.0g")} to ${formatNumber(summary.max, "%9.0g")}`,
      );
    }
  }
  return lines.join("\n");
}

const ColumnHeader = memo(function ColumnHeader({
  variable,
  marked,
  left,
  width,
  onOpenMergeMenu,
  onShowMissingTags,
  onHideMissingTags,
}: {
  variable: VariableMeta;
  /** The last jump went here. */
  marked: boolean;
  left: number;
  width: number;
  onOpenMergeMenu?: (varName: string, anchor: { x: number; y: number }) => void;
  onShowMissingTags: (text: string, anchor: { x: number; y: number }) => void;
  onHideMissingTags: () => void;
}) {
  const summary = variable.summary;
  const missing = summary ? summary.missing_count + summary.extended_missing_count : 0;
  const missingBreakdown = formatMissingTags(variable);
  const mergeable = Boolean(onOpenMergeMenu && isMergeIndicatorVariable(variable));

  const openMergeAt = (x: number, y: number) => {
    onOpenMergeMenu?.(variable.name, { x, y });
  };

  const showBreakdownFor = (el: HTMLElement) => {
    if (!missingBreakdown) return;
    const rect = el.getBoundingClientRect();
    onShowMissingTags(missingBreakdown, { x: rect.left, y: rect.bottom + 4 });
  };

  return (
    <div
      role="columnheader"
      aria-colindex={variable.index + 2}
      data-testid={TESTIDS.columnHeader}
      data-var={variable.name}
      data-merge-indicator={mergeable ? "true" : undefined}
      tabIndex={mergeable ? 0 : undefined}
      title={headerTitle(variable)}
      aria-current={marked || undefined}
      className="absolute top-0 flex flex-col justify-center gap-0.5 border-r border-b border-line px-2"
      style={{
        left,
        width,
        height: HEADER_HEIGHT,
        boxShadow: marked ? "inset 0 -2px 0 var(--rs-accent)" : undefined,
      }}
      onContextMenu={
        mergeable
          ? (event: MouseEvent<HTMLDivElement>) => {
              event.preventDefault();
              openMergeAt(event.clientX, event.clientY);
            }
          : undefined
      }
      onKeyDown={
        mergeable
          ? (event: KeyboardEvent<HTMLDivElement>) => {
              if (event.key === "ContextMenu" || (event.shiftKey && event.key === "F10")) {
                event.preventDefault();
                const rect = event.currentTarget.getBoundingClientRect();
                openMergeAt(rect.left + 8, rect.bottom + 2);
              }
            }
          : undefined
      }
    >
      <div className="flex min-w-0 items-center gap-1.5">
        <span className="rs-mono min-w-0 truncate text-dense font-semibold text-ink">
          {variable.name}
        </span>
        {variable.value_label && (
          <TagIcon size={11} className="shrink-0 text-accent" aria-label="has value labels" />
        )}
        <span className="flex-1" />
        <span
          className="rs-badge shrink-0"
          data-testid={TESTIDS.storageBadge}
          data-storage={storageFamily(variable.storage_type)}
        >
          {variable.storage_type}
        </span>
      </div>
      <div className="flex items-center gap-1.5">
        {summary ? (
          <Sparkline histogram={summary.histogram} topValues={summary.top_values} />
        ) : (
          <span className="rs-skeleton" style={{ width: SPARK_W }} />
        )}
        {missing > 0 && (
          <span
            className={`rs-num flex min-w-0 items-center gap-1 text-badge text-ink-3 ${
              missingBreakdown ? "cursor-help rounded-badge" : ""
            }`}
            data-missing-count={missing}
            tabIndex={missingBreakdown ? 0 : undefined}
            aria-label={
              missingBreakdown
                ? `${formatCount(missing)} missing: ${missingBreakdown}`
                : `${formatCount(missing)} missing`
            }
            onMouseEnter={
              missingBreakdown ? (event) => showBreakdownFor(event.currentTarget) : undefined
            }
            onMouseLeave={missingBreakdown ? onHideMissingTags : undefined}
            onFocus={
              missingBreakdown ? (event) => showBreakdownFor(event.currentTarget) : undefined
            }
            onBlur={missingBreakdown ? onHideMissingTags : undefined}
            onKeyDown={
              missingBreakdown
                ? (event) => {
                    if (event.key === "Escape") onHideMissingTags();
                  }
                : undefined
            }
          >
            <span
              className="rs-missing"
              aria-hidden="true"
              style={{ background: "var(--rs-bg-panel)" }}
            >
              .
            </span>
            <span className="truncate">{formatCompact(missing)}</span>
          </span>
        )}
      </div>
    </div>
  );
});

/**
 * A windowed grid over `dataset.page`. Only the rows and columns in view exist in the DOM, and
 * only the pages behind them are fetched, so the cost is the same for forty observations or
 * forty million.
 */
export function DataGrid({
  meta,
  sessionId = null,
  loadPage,
  valueLabels,
  highlightEsample,
  sampleHighlight,
  onInspectMerge,
  goto,
  viewport,
  onVisibleRows,
  onType,
}: DataGridProps) {
  const scroller = useRef<HTMLDivElement>(null);
  const [size, setSize] = useState({
    width: viewport?.width ?? 0,
    height: viewport?.height ?? 0,
  });
  const [offset, setOffset] = useState(0);
  const [scrollLeft, setScrollLeft] = useState(0);
  const [headerMenu, setHeaderMenu] = useState<{ varName: string; x: number; y: number } | null>(
    null,
  );
  const [missingTip, setMissingTip] = useState<{ text: string; x: number; y: number } | null>(null);
  /** The scrollTop this component last set itself, to tell its own scrolling from the user's. */
  const expectedTop = useRef(0);
  const offsetRef = useRef(0);
  /** Target offset of an explicit `goto` jump that should bypass the 80 ms scroll fetch throttle. */
  const urgentOffset = useRef<number | null>(null);

  useEffect(() => {
    if (!headerMenu) return;
    const close = () => setHeaderMenu(null);
    const onKey = (event: globalThis.KeyboardEvent) => {
      if (event.key === "Escape") setHeaderMenu(null);
    };
    window.addEventListener("mousedown", close);
    window.addEventListener("keydown", onKey);
    return () => {
      window.removeEventListener("mousedown", close);
      window.removeEventListener("keydown", onKey);
    };
  }, [headerMenu]);

  useEffect(() => {
    setHeaderMenu(null);
    setMissingTip(null);
  }, [sessionId, meta.dataset_revision]);

  const onOpenMergeMenu = useCallback(
    (varName: string, anchor: { x: number; y: number }) => {
      if (!onInspectMerge) return;
      setHeaderMenu({ varName, x: anchor.x, y: anchor.y });
    },
    [onInspectMerge],
  );
  const onShowMissingTags = useCallback((text: string, anchor: { x: number; y: number }) => {
    setMissingTip({ text, x: anchor.x, y: anchor.y });
  }, []);
  const onHideMissingTags = useCallback(() => {
    setMissingTip(null);
  }, []);

  const cache = useMemo(() => new PageCache(loadPage), [loadPage]);
  const variables = meta.variables;
  const names = useMemo(() => variables.map((variable) => variable.name), [variables]);
  const highlightMode: SampleHighlight =
    sampleHighlight ?? (highlightEsample ? "included" : "none");
  const esample = highlightMode !== "none" && meta.has_esample;
  cache.configure({
    session: sessionId,
    revision: `${meta.dataset_revision}:${meta.structural_revision}:${meta.n_obs}:${
      esample ? meta.estimation_generation : ""
    }`,
    variables: names,
    valueLabels,
    esample,
  });
  const subscribe = useCallback((listener: () => void) => cache.subscribe(listener), [cache]);
  const version = useCallback(() => cache.version, [cache]);
  useSyncExternalStore(subscribe, version, version);

  const gutter = gutterWidth(meta.n_obs);
  const layout = useMemo(
    () =>
      columnLayout(
        variables.map((variable) =>
          columnWidth(
            variable.name,
            variable.storage_type,
            variable.format,
            variable.value_label !== null && variable.value_label !== "",
          ),
        ),
      ),
    [variables],
  );
  const bodyHeight = Math.max(0, size.height - HEADER_HEIGHT);
  const metrics = useMemo(() => verticalMetrics(meta.n_obs, bodyHeight), [meta.n_obs, bodyHeight]);
  const rows = rowWindow(metrics, offset);
  const columns = columnWindow(layout, Math.max(0, scrollLeft - gutter), size.width);

  // Measure the viewport.
  useLayoutEffect(() => {
    const element = scroller.current;
    if (!element) return;
    const measure = () => {
      const width = element.clientWidth || viewport?.width || 0;
      const height = element.clientHeight || viewport?.height || 0;
      setSize((previous) =>
        previous.width === width && previous.height === height ? previous : { width, height },
      );
    };
    measure();
    const observer = new ResizeObserver(measure);
    observer.observe(element);
    return () => observer.disconnect();
  }, [viewport?.width, viewport?.height]);

  const scrollTo = useCallback(
    (next: number) => {
      const clamped = clampOffset(metrics, next);
      offsetRef.current = clamped;
      expectedTop.current = offsetToScrollTop(metrics, clamped);
      if (scroller.current) scroller.current.scrollTop = expectedTop.current;
      setOffset(clamped);
    },
    [metrics],
  );

  // A new dataset, or one that shrank: keep the offset inside it.
  useEffect(() => {
    if (offsetRef.current > metrics.maxOffset) scrollTo(metrics.maxOffset);
  }, [metrics, scrollTo]);

  const gotoTick = goto?.tick;
  useEffect(() => {
    if (goto === undefined) return;
    if (goto.row !== undefined) {
      const target = clampOffset(metrics, offsetForRow(metrics, goto.row - 1));
      urgentOffset.current = target;
      scrollTo(target);
    }
    const element = scroller.current;
    const column = goto.variable === undefined ? -1 : names.indexOf(goto.variable);
    if (element && column >= 0) {
      element.scrollLeft = layout.lefts[column];
      setScrollLeft(element.scrollLeft);
    }
    if (goto.focus) element?.focus();
    // Only a new tick is a new request; the other inputs are read as they are at that moment.
  }, [gotoTick]);

  const onScroll = () => {
    const element = scroller.current;
    if (!element) return;
    setScrollLeft(element.scrollLeft);
    // Ignore the scroll events caused by our own scrollTop writes (they would lose precision).
    if (Math.abs(element.scrollTop - expectedTop.current) <= 1) return;
    expectedTop.current = element.scrollTop;
    const next = scrollTopToOffset(metrics, element.scrollTop);
    urgentOffset.current = null;
    offsetRef.current = next;
    setOffset(next);
  };

  // Past the spacer cap one scrollbar pixel is many rows, so wheel deltas are applied to the
  // exact offset instead. The listener is non-passive because it must call preventDefault.
  useEffect(() => {
    const element = scroller.current;
    if (!element || !metrics.scaled) return;
    const onWheel = (event: WheelEvent) => {
      if (event.ctrlKey || event.shiftKey || Math.abs(event.deltaX) > Math.abs(event.deltaY)) return;
      event.preventDefault();
      const unit =
        event.deltaMode === 1 ? ROW_HEIGHT : event.deltaMode === 2 ? metrics.viewportHeight : 1;
      scrollTo(offsetRef.current + event.deltaY * unit);
    };
    element.addEventListener("wheel", onWheel, { passive: false });
    return () => element.removeEventListener("wheel", onWheel);
  }, [metrics, scrollTo]);

  const onKeyDown = (event: KeyboardEvent<HTMLDivElement>) => {
    const page = Math.max(ROW_HEIGHT, metrics.viewportHeight - ROW_HEIGHT);
    const moves: Record<string, number> = {
      ArrowDown: offsetRef.current + ROW_HEIGHT,
      ArrowUp: offsetRef.current - ROW_HEIGHT,
      PageDown: offsetRef.current + page,
      PageUp: offsetRef.current - page,
      Home: 0,
      End: metrics.maxOffset,
    };
    if (event.key in moves) {
      event.preventDefault();
      scrollTo(moves[event.key]);
      return;
    }
    // The grid has no use for letters: they start the next command. Space may scroll.
    const { key, target, currentTarget, ctrlKey, metaKey, altKey, nativeEvent } = event;
    if (!onType || target !== currentTarget || headerMenu) return;
    if (ctrlKey || metaKey || altKey || nativeEvent.isComposing) return;
    if (key !== "Escape" && (key.length !== 1 || key === " ")) return;
    event.preventDefault();
    onType(key === "Escape" ? "" : key);
  };

  // Fetch what is in view: at once when idle or on explicit `goto` jumps, at most every 80 ms
  // while continuously scrolling.
  const lastEnsure = useRef(0);
  const ensureTimer = useRef<ReturnType<typeof setTimeout> | null>(null);
  useEffect(() => {
    if (urgentOffset.current !== null && offset !== urgentOffset.current) {
      // `goto` just queued the render for `urgentOffset.current`; skip fetching (and stamping
      // `lastEnsure`) for the outgoing viewport so the target slice fires immediately at 0 ms.
      return;
    }
    const immediate = urgentOffset.current !== null;
    const run = () => {
      ensureTimer.current = null;
      lastEnsure.current = Date.now();
      urgentOffset.current = null;
      cache.ensure(rows.first, rows.end, columns.first, columns.end);
    };
    if (ensureTimer.current) clearTimeout(ensureTimer.current);
    const wait = immediate ? 0 : 80 - (Date.now() - lastEnsure.current);
    if (wait <= 0) run();
    else ensureTimer.current = setTimeout(run, wait);
    return () => {
      if (ensureTimer.current) clearTimeout(ensureTimer.current);
    };
  });

  useEffect(() => {
    if (rows.firstVisible >= 0) onVisibleRows?.(rows.firstVisible + 1, rows.lastVisible + 1);
  }, [rows.firstVisible, rows.lastVisible, onVisibleRows]);

  // Where the last jump went. A column near the right end cannot come first, so it is marked.
  const markedRow = goto?.row === undefined ? undefined : goto.row - 1;
  const markedVariable = names.includes(goto?.variable ?? "") ? goto?.variable : undefined;
  const place = [
    markedVariable && `At ${markedVariable}.`,
    markedRow !== undefined && `At observation ${formatCount(markedRow + 1)}.`,
    onType && "Type a command or press Escape for the command line.",
  ];

  const visibleColumns = variables.slice(columns.first, columns.end);
  const totalWidth = gutter + layout.total;
  const rowIndexes: number[] = [];
  for (let row = rows.first; row < rows.end; row += 1) rowIndexes.push(row);

  return (
    <div
      ref={scroller}
      role="grid"
      tabIndex={0}
      aria-label="Dataset"
      aria-description={place.filter(Boolean).join(" ") || undefined}
      aria-rowcount={meta.n_obs + 1}
      aria-colcount={meta.n_vars + 1}
      data-testid={TESTIDS.dataGridScroller}
      data-scaled={metrics.scaled}
      onScroll={onScroll}
      onKeyDown={onKeyDown}
      className="relative h-full min-h-0 w-full overflow-auto bg-panel focus-visible:-outline-offset-2"
    >
      <div
        style={{
          width: Math.max(totalWidth, size.width),
          height: HEADER_HEIGHT + metrics.scrollHeight,
          minHeight: "100%",
          position: "relative",
        }}
      >
        <div
          data-testid={TESTIDS.dataGrid}
          data-first-row={rows.firstVisible + 1}
          data-last-row={rows.lastVisible + 1}
          className="sticky top-0"
          style={{ height: size.height || "100%", width: "100%", overflow: "clip" }}
        >
          <div
            role="row"
            aria-rowindex={1}
            className="absolute top-0 left-0 z-20 bg-sunken"
            style={{ height: HEADER_HEIGHT, width: Math.max(totalWidth, size.width) }}
          >
            <div
              role="columnheader"
              className="sticky left-0 z-10 flex h-full items-end justify-end border-r border-b border-line bg-sunken px-2 pb-1 text-badge text-ink-3"
              style={{ width: gutter }}
            >
              obs
            </div>
            {visibleColumns.map((variable, i) => (
              <ColumnHeader
                key={variable.name}
                variable={variable}
                marked={variable.name === markedVariable}
                left={gutter + layout.lefts[columns.first + i]}
                width={layout.widths[columns.first + i]}
                onOpenMergeMenu={onInspectMerge ? onOpenMergeMenu : undefined}
                onShowMissingTags={onShowMissingTags}
                onHideMissingTags={onHideMissingTags}
              />
            ))}
          </div>

          {/* Clip the transformed rows container strictly below HEADER_HEIGHT using `overflow: clip`
              (which preserves horizontal `position: sticky; left: 0` on row headers without creating
              a scroll container) + `isolation: isolate` so macOS WKWebView CoreAnimation layers for
              negative overscan rows can never paint over the sticky column header. */}
          <div
            data-testid={TESTIDS.dataGridBody}
            className="absolute inset-x-0 bottom-0 z-0"
            style={{ top: HEADER_HEIGHT, overflow: "clip", isolation: "isolate" }}
          >
            <div
              className="absolute top-0 left-0"
              style={{
                width: totalWidth,
                transform: `translateY(${rows.top}px)`,
              }}
            >
              {rowIndexes.map((row, index) => {
              const inSample = esample ? cache.inSample(row) : undefined;
              const markedIncluded = highlightMode === "included" && inSample === true;
              const markedDropped = highlightMode === "dropped" && inSample === false;
              const rowBg = markedIncluded
                ? "bg-esample"
                : markedDropped
                  ? "bg-dropped"
                  : "";
              const gutterBg = markedIncluded
                ? "bg-esample"
                : markedDropped
                  ? "bg-dropped"
                  : "bg-sunken";
              const atRow = row === markedRow;
              const gutterStripe = markedIncluded || (atRow && !markedDropped)
                ? "inset 2px 0 0 var(--rs-accent)"
                : markedDropped
                  ? "inset 2px 0 0 var(--rs-brand-strong)"
                  : undefined;
              return (
                <div
                  key={row}
                  role="row"
                  aria-rowindex={row + 2}
                  data-testid={TESTIDS.dataRow}
                  data-row={row + 1}
                  data-esample={inSample === undefined ? undefined : String(inSample)}
                  data-dropped={markedDropped ? "true" : undefined}
                  className={`absolute left-0 border-b border-line ${rowBg}`}
                  style={{ top: index * ROW_HEIGHT, height: ROW_HEIGHT, width: totalWidth }}
                >
                  <div
                    role="rowheader"
                    aria-current={atRow || undefined}
                    className={`rs-num sticky left-0 z-10 flex h-full items-center justify-end border-r border-line px-2 text-badge ${atRow ? "font-semibold text-ink" : "text-ink-3"} ${gutterBg}`}
                    style={{
                      width: gutter,
                      boxShadow: gutterStripe,
                    }}
                  >
                    {formatCount(row + 1)}
                    {markedDropped && <span className="sr-only"> (outside e(sample))</span>}
                    {markedIncluded && <span className="sr-only"> (in e(sample))</span>}
                  </div>
                  {visibleColumns.map((variable, i) => {
                    const column = columns.first + i;
                    const { cell, pending } = cache.cell(row, column);
                    const view = cellView(cell, variable.format, valueLabels);
                    const align =
                      view.kind === "string" || view.kind === "label" || view.kind === "binary"
                        ? "justify-start"
                        : "justify-end";
                    return (
                      <div
                        key={variable.name}
                        role="gridcell"
                        aria-colindex={column + 2}
                        data-testid={TESTIDS.dataCell}
                        data-var={variable.name}
                        data-kind={view.kind}
                        className={`rs-mono absolute top-0 flex h-full items-center overflow-hidden border-r border-line px-2 text-dense whitespace-nowrap ${align}`}
                        style={{
                          left: gutter + layout.lefts[column],
                          width: layout.widths[column],
                          opacity: pending && view.kind !== "empty" ? 0.72 : undefined,
                        }}
                      >
                        {view.kind === "empty" ? (
                          <span className="rs-skeleton" style={{ width: "55%" }} />
                        ) : view.kind === "missing" ? (
                          <span
                            className="rs-missing"
                            data-testid={TESTIDS.missingPill}
                            data-missing={view.code}
                            data-extended={view.extended}
                            title={
                              view.extended
                                ? `Extended missing value ${view.code}`
                                : "System missing value"
                            }
                          >
                            {view.code}
                          </span>
                        ) : view.kind === "label" ? (
                          <span className="truncate text-accent" title={`${view.text} = ${view.value}`}>
                            {view.text}
                          </span>
                        ) : view.kind === "string" ? (
                          view.text === "" ? (
                            <span className="text-ink-disabled">""</span>
                          ) : (
                            <span className="truncate" title={view.text.length > 24 ? view.text : undefined}>
                              {view.text}
                            </span>
                          )
                        ) : view.kind === "binary" ? (
                          <span className="truncate text-ink-3">{view.text}</span>
                        ) : (
                          <span className="rs-num truncate">{view.text}</span>
                        )}
                      </div>
                    );
                  })}
                </div>
              );
            })}
            </div>
          </div>
        </div>
      </div>
      {missingTip && (
        <div
          role="tooltip"
          data-testid={TESTIDS.missingTagsPopover}
          className="rs-popover rs-mono pointer-events-none fixed z-50 px-2 py-1 text-badge whitespace-nowrap text-ink"
          style={{
            left: Math.max(8, Math.min(missingTip.x, (typeof window !== "undefined" ? window.innerWidth : 1200) - 240)),
            top: Math.max(8, Math.min(missingTip.y, (typeof window !== "undefined" ? window.innerHeight : 800) - 40)),
          }}
        >
          {missingTip.text}
        </div>
      )}
      {headerMenu && onInspectMerge && (
        <div
          role="menu"
          aria-label={`Column actions for ${headerMenu.varName}`}
          className="rs-popover fixed z-50 min-w-[156px] py-1"
          style={{
            left: Math.max(8, Math.min(headerMenu.x, (typeof window !== "undefined" ? window.innerWidth : 1200) - 180)),
            top: Math.max(8, Math.min(headerMenu.y, (typeof window !== "undefined" ? window.innerHeight : 800) - 48)),
          }}
          onMouseDown={(event) => event.stopPropagation()}
        >
          <button
            type="button"
            role="menuitem"
            autoFocus
            className="rs-menu-item"
            onClick={() => {
              const target = headerMenu;
              setHeaderMenu(null);
              onInspectMerge(target.varName, { x: target.x, y: target.y });
            }}
          >
            <span>Merge results</span>
          </button>
        </div>
      )}
    </div>
  );
}
