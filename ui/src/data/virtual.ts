/**
 * Windowing math for the data browser. Nothing here touches the DOM.
 *
 * Rows: a dataset can have tens of millions of observations, but browsers cap the height of an
 * element (about 33.5M px in Chromium, 17.9M px in Firefox). The scrollable spacer is therefore
 * capped and, past the cap, scrollbar position maps proportionally onto a larger virtual pixel
 * space. The grid keeps the exact virtual offset itself so wheel and keyboard scrolling still
 * move one row at a time.
 */

export const ROW_HEIGHT = 26;
export const HEADER_HEIGHT = 46;
/** Largest spacer height used; safely under every engine's element-height limit. */
export const MAX_SCROLL_HEIGHT = 8_000_000;

export interface VerticalMetrics {
  rowCount: number;
  rowHeight: number;
  viewportHeight: number;
  /** True pixel height of all rows. */
  contentHeight: number;
  /** Height of the spacer element (capped). */
  scrollHeight: number;
  /** Largest virtual offset: the last row sits at the bottom of the viewport. */
  maxOffset: number;
  /** Largest `scrollTop` of the scroller. */
  maxScrollTop: number;
  /** True when the spacer is shorter than the content and positions are scaled. */
  scaled: boolean;
}

export function verticalMetrics(
  rowCount: number,
  viewportHeight: number,
  rowHeight: number = ROW_HEIGHT,
): VerticalMetrics {
  const rows = Math.max(0, Math.floor(rowCount));
  const viewport = Math.max(0, viewportHeight);
  const contentHeight = rows * rowHeight;
  const scrollHeight = Math.min(contentHeight, Math.max(MAX_SCROLL_HEIGHT, viewport));
  return {
    rowCount: rows,
    rowHeight,
    viewportHeight: viewport,
    contentHeight,
    scrollHeight,
    maxOffset: Math.max(0, contentHeight - viewport),
    maxScrollTop: Math.max(0, scrollHeight - viewport),
    scaled: scrollHeight < contentHeight,
  };
}

export function clampOffset(metrics: VerticalMetrics, offset: number): number {
  if (!Number.isFinite(offset)) return 0;
  return Math.min(metrics.maxOffset, Math.max(0, offset));
}

/** Virtual pixel offset for a scroller position. */
export function scrollTopToOffset(metrics: VerticalMetrics, scrollTop: number): number {
  if (metrics.maxScrollTop <= 0) return 0;
  const top = Math.min(metrics.maxScrollTop, Math.max(0, scrollTop));
  if (!metrics.scaled) return top;
  return (top / metrics.maxScrollTop) * metrics.maxOffset;
}

/** Scroller position for a virtual pixel offset. */
export function offsetToScrollTop(metrics: VerticalMetrics, offset: number): number {
  if (metrics.maxOffset <= 0) return 0;
  const clamped = clampOffset(metrics, offset);
  if (!metrics.scaled) return clamped;
  return (clamped / metrics.maxOffset) * metrics.maxScrollTop;
}

export interface RowWindow {
  /** First row to render (inclusive). */
  first: number;
  /** One past the last row to render. */
  end: number;
  /** First and last rows that are at least partly visible (inclusive; -1 when empty). */
  firstVisible: number;
  lastVisible: number;
  /** Top of row `first` relative to the top of the viewport. */
  top: number;
}

export function rowWindow(metrics: VerticalMetrics, offset: number, overscan = 6): RowWindow {
  if (metrics.rowCount === 0) {
    return { first: 0, end: 0, firstVisible: -1, lastVisible: -1, top: 0 };
  }
  const at = clampOffset(metrics, offset);
  const firstVisible = Math.min(metrics.rowCount - 1, Math.floor(at / metrics.rowHeight));
  const lastVisible = Math.min(
    metrics.rowCount - 1,
    Math.max(firstVisible, Math.ceil((at + metrics.viewportHeight) / metrics.rowHeight) - 1),
  );
  const first = Math.max(0, firstVisible - overscan);
  const end = Math.min(metrics.rowCount, lastVisible + 1 + overscan);
  return { first, end, firstVisible, lastVisible, top: first * metrics.rowHeight - at };
}

/** Virtual offset that puts `row` at the top of the viewport (or as close as the end allows). */
export function offsetForRow(metrics: VerticalMetrics, row: number): number {
  const index = Math.min(Math.max(0, Math.floor(row)), Math.max(0, metrics.rowCount - 1));
  return clampOffset(metrics, index * metrics.rowHeight);
}

// --- Columns ------------------------------------------------------------------------------------

/** Room for the header sparkline and the missing-value count beside it. */
export const MIN_COLUMN_WIDTH = 116;

export interface ColumnLayout {
  /** Left edge of each column; one extra entry holds the total width. */
  lefts: number[];
  widths: number[];
  total: number;
}

export function columnLayout(widths: number[]): ColumnLayout {
  const lefts = new Array<number>(widths.length + 1);
  let x = 0;
  for (let i = 0; i < widths.length; i += 1) {
    lefts[i] = x;
    x += widths[i];
  }
  lefts[widths.length] = x;
  return { lefts, widths, total: x };
}

export interface ColumnWindow {
  first: number;
  end: number;
}

/** Columns intersecting `[scrollLeft, scrollLeft + viewportWidth)`, plus `overscan` each side. */
export function columnWindow(
  layout: ColumnLayout,
  scrollLeft: number,
  viewportWidth: number,
  overscan = 2,
): ColumnWindow {
  const count = layout.widths.length;
  if (count === 0) return { first: 0, end: 0 };
  const left = Math.max(0, scrollLeft);
  const right = left + Math.max(0, viewportWidth);
  // Last column whose left edge is <= left.
  let lo = 0;
  let hi = count - 1;
  while (lo < hi) {
    const mid = (lo + hi + 1) >> 1;
    if (layout.lefts[mid] <= left) lo = mid;
    else hi = mid - 1;
  }
  let end = lo;
  while (end < count && layout.lefts[end] < right) end += 1;
  return { first: Math.max(0, lo - overscan), end: Math.min(count, Math.max(end, lo + 1) + overscan) };
}

/**
 * Width of a column: wide enough for its header (name, value-label mark, storage badge) and for
 * values in its display format, within sensible bounds.
 */
export function columnWidth(
  name: string,
  storageType: string,
  format: string,
  hasValueLabel = false,
): number {
  const nameWidth = name.length * 7.4 + storageType.length * 6.6 + 48 + (hasValueLabel ? 18 : 0);
  const formatWidth = Number(/^%-?(\d+)/.exec(format)?.[1] ?? 9);
  const valueWidth = Math.min(formatWidth, 32) * 7.3 + 24;
  return Math.round(Math.min(300, Math.max(MIN_COLUMN_WIDTH, nameWidth, valueWidth)));
}

/** Width of the row-number gutter for a dataset of `rowCount` observations. */
export function gutterWidth(rowCount: number): number {
  const digits = Math.max(3, String(Math.max(1, rowCount)).length);
  const separators = Math.floor((digits - 1) / 3);
  return Math.round((digits + separators) * 7.3 + 24);
}
