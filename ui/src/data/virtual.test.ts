import { describe, expect, it } from "vitest";

import {
  MAX_SCROLL_HEIGHT,
  ROW_HEIGHT,
  clampOffset,
  columnLayout,
  MIN_COLUMN_WIDTH,
  columnWidth,
  columnWindow,
  gutterWidth,
  offsetForRow,
  offsetToScrollTop,
  rowWindow,
  scrollTopToOffset,
  verticalMetrics,
} from "./virtual";

const TEN_MILLION = 10_000_000;

describe("row windowing", () => {
  it("renders only the rows in view plus overscan", () => {
    const metrics = verticalMetrics(1_000, 260);
    expect(metrics.scaled).toBe(false);
    expect(metrics.scrollHeight).toBe(1_000 * ROW_HEIGHT);
    const window = rowWindow(metrics, 0, 3);
    expect(window).toMatchObject({ first: 0, end: 13, firstVisible: 0, lastVisible: 9, top: 0 });
    const scrolled = rowWindow(metrics, 26 * 100 + 13, 3);
    expect(scrolled.firstVisible).toBe(100);
    expect(scrolled.lastVisible).toBe(110);
    expect(scrolled.first).toBe(97);
    expect(scrolled.top).toBe(97 * 26 - (26 * 100 + 13));
  });

  it("handles empty and short datasets", () => {
    expect(rowWindow(verticalMetrics(0, 300), 0)).toMatchObject({
      first: 0,
      end: 0,
      firstVisible: -1,
    });
    const short = verticalMetrics(3, 300);
    expect(short.maxOffset).toBe(0);
    expect(rowWindow(short, 500)).toMatchObject({
      first: 0,
      end: 3,
      firstVisible: 0,
      lastVisible: 2,
    });
  });
});

describe("ten million rows", () => {
  const metrics = verticalMetrics(TEN_MILLION, 520);

  it("caps the spacer far below browser element-height limits", () => {
    expect(metrics.contentHeight).toBe(260_000_000);
    expect(metrics.scrollHeight).toBe(MAX_SCROLL_HEIGHT);
    expect(metrics.scrollHeight).toBeLessThan(16_000_000);
    expect(metrics.scaled).toBe(true);
  });

  it("maps the scrollbar ends to the first and last rows", () => {
    expect(scrollTopToOffset(metrics, 0)).toBe(0);
    expect(scrollTopToOffset(metrics, metrics.maxScrollTop)).toBe(metrics.maxOffset);
    const end = rowWindow(metrics, metrics.maxOffset);
    expect(end.lastVisible).toBe(TEN_MILLION - 1);
    expect(end.end).toBe(TEN_MILLION);
    expect(end.end - end.first).toBeLessThan(40);
  });

  it("round-trips offsets through the scaled scrollbar", () => {
    for (const row of [0, 1, 999, 123_456, 5_000_000, 9_999_979]) {
      const offset = offsetForRow(metrics, row);
      const back = scrollTopToOffset(metrics, offsetToScrollTop(metrics, offset));
      expect(Math.abs(back - offset)).toBeLessThan(1e-3);
      expect(rowWindow(metrics, offset).firstVisible).toBe(row);
    }
  });

  it("keeps exact offsets so one wheel notch is one row", () => {
    const start = offsetForRow(metrics, 4_000_000);
    const next = clampOffset(metrics, start + ROW_HEIGHT);
    expect(rowWindow(metrics, next).firstVisible).toBe(4_000_001);
    // The same notch moves the native scrollbar by less than a pixel.
    expect(offsetToScrollTop(metrics, next) - offsetToScrollTop(metrics, start)).toBeLessThan(1);
  });

  it("clamps jumps past the end", () => {
    expect(offsetForRow(metrics, 50_000_000)).toBe(metrics.maxOffset);
    expect(clampOffset(metrics, -10)).toBe(0);
    expect(clampOffset(metrics, Number.NaN)).toBe(0);
  });
});

describe("column windowing", () => {
  const layout = columnLayout(Array.from({ length: 2_000 }, () => 100));

  it("computes left edges and the total width", () => {
    expect(layout.total).toBe(200_000);
    expect(layout.lefts[3]).toBe(300);
    expect(layout.lefts[2_000]).toBe(200_000);
  });

  it("finds the columns in view", () => {
    expect(columnWindow(layout, 0, 450, 0)).toEqual({ first: 0, end: 5 });
    expect(columnWindow(layout, 1_250, 400, 0)).toEqual({ first: 12, end: 17 });
    expect(columnWindow(layout, 1_250, 400, 2)).toEqual({ first: 10, end: 19 });
    expect(columnWindow(layout, 199_950, 400, 2)).toEqual({ first: 1_997, end: 2_000 });
    expect(columnWindow(columnLayout([]), 0, 400)).toEqual({ first: 0, end: 0 });
  });

  it("sizes columns from the name, type and format", () => {
    expect(columnWidth("x", "byte", "%8.0g")).toBe(MIN_COLUMN_WIDTH);
    expect(columnWidth("race", "byte", "%8.0g", true)).toBeGreaterThan(
      columnWidth("race", "byte", "%8.0g"),
    );
    expect(columnWidth("household_income_2019", "double", "%10.0g")).toBeGreaterThan(200);
    expect(columnWidth("s", "str244", "%244s")).toBeLessThanOrEqual(300);
    expect(gutterWidth(TEN_MILLION)).toBeGreaterThan(gutterWidth(100));
  });
});
