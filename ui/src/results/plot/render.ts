/**
 * `PlotSpec` -> SVG. One renderer draws both the interactive plot card and the downloaded file,
 * following the visual spec's geometry (§4), marks (§5) and tokens (§1-§2).
 *
 * - Colour: each layer's `palette_slot` is resolved against the theme's series palette; the
 *   spec never carries a colour the renderer has to trust.
 * - Axes: a kernel-resolved `x_axis` / `y_axis` (domain, ticks, labels) is honoured as is; when
 *   one is absent the tight domain and the 1-2-5 ticks of §4.4 are derived here.
 * - Output: an element tree (`SvgNode`) plus hover targets. The tree uses presentation
 *   attributes only: no `<style>`, `<defs>`, ids, clip paths, gradients or filters.
 */

import type {
  AxisSpec,
  AxisTick,
  CoefEntry,
  HistogramBin,
  Interval,
  PlotLayer,
  PlotSpec,
  Point,
} from "../../protocol/types";
import { el, num, serializeSvg, type SvgAttrs, type SvgNode } from "./svg";
import { ellipsizeToChars, ellipsizeToWidth, textWidth } from "./textWidth";
import { chooseTicks, coarserTicks, formatValue, labelTicks } from "./ticks";
import * as T from "./tokens";
import { figureTokens, slotOfLightHex, type FigureTheme, type FigureTokens } from "./tokens";

// -------------------------------------------------------------------------------------------
// Public types
// -------------------------------------------------------------------------------------------

export interface PlotRect {
  x0: number;
  y0: number;
  x1: number;
  y1: number;
}

/** Something the pointer can land on in the plot card, with the exact values behind it. */
export interface HitTarget {
  layer: number;
  panel: string | null;
  /** Anchor in viewBox units. */
  x: number;
  y: number;
  /** Bars and histogram bins are hit by containment; everything else by distance. */
  rect?: { x: number; y: number; width: number; height: number };
  /** Line-type layers show a crosshair spanning the plot rectangle at the anchor's x. */
  crosshair?: { y0: number; y1: number };
  /** Highlight radius for point marks. */
  radius?: number;
  color: string;
  /** Series label, when the layer has one. */
  title: string | null;
  /** Name/value rows with the exact coordinates, bin, or interval bounds. */
  rows: Array<[string, string]>;
}

export interface RenderedPlot {
  width: number;
  height: number;
  root: SvgNode;
  targets: HitTarget[];
  /** Plot rectangles, one per panel. */
  panels: PlotRect[];
  /** Accessible description of the figure. */
  label: string;
}

interface Paint {
  slot: number;
  color: string;
  tint: string;
  /** Ninth and later series: dashed lines, hollow markers. */
  overflow: boolean;
}

interface Axis {
  lo: number;
  hi: number;
  ticks: AxisTick[];
  log: boolean;
}

interface Scale {
  (value: number): number;
}

// -------------------------------------------------------------------------------------------
// Small helpers
// -------------------------------------------------------------------------------------------

function clamp(value: number, lo: number, hi: number): number {
  return Math.min(hi, Math.max(lo, value));
}

function lines(text: string | null | undefined): string[] {
  if (!text) return [];
  return text
    .split(/\r?\n/)
    .map((line) => line.trim())
    .filter((line) => line.length > 0);
}

function isHex(color: string | null | undefined): color is string {
  return typeof color === "string" && /^#[0-9a-fA-F]{6}$/.test(color);
}

function dashFor(pattern: string | null | undefined): string | null {
  switch ((pattern ?? "").toLowerCase().replace(/[\s-]/g, "_")) {
    case "dash":
      return "5 3";
    case "shortdash":
      return "3 2";
    case "longdash":
      return "8 3";
    case "dot":
      return "1 3";
    case "dash_dot":
    case "dashdot":
      return "5 3 1 3";
    case "shortdash_dot":
      return "3 2 1 2";
    case "longdash_dot":
      return "8 3 1 3";
    default:
      return null;
  }
}

function lineWidth(layer: PlotLayer, fallback: number): number {
  const width = layer.style?.line_width;
  return typeof width === "number" && width > 0 ? clamp(width, 0.5, 6) : fallback;
}

function finite(value: unknown): value is number {
  return typeof value === "number" && Number.isFinite(value);
}

function finitePoints(points: Point[] | null | undefined): Point[] {
  return (points ?? []).filter((point) => finite(point?.[0]) && finite(point?.[1]));
}

function finiteInterval(interval: Interval | null | undefined): interval is Interval {
  return finite(interval?.[0]) && finite(interval?.[1]) && finite(interval?.[2]);
}

/**
 * Indices at which a missing value starts a new subpath of layer `index`: the kernel records
 * them per layer in `metadata.subpath_starts`, so a gap in the data is not bridged.
 */
function subpathStarts(metadata: PlotSpec["metadata"] | null | undefined, index: number): number[] {
  const byLayer = metadata?.subpath_starts;
  if (typeof byLayer !== "object" || byLayer === null) return [];
  const starts = (byLayer as Record<string, unknown>)[String(index)];
  if (!Array.isArray(starts)) return [];
  return starts.filter((start): start is number => Number.isInteger(start) && start > 0);
}

/** `items` split at the subpath `starts`; every run is non-empty. */
function subpathRuns<T>(items: T[], starts: number[]): T[][] {
  const bounds = [
    0,
    ...[...new Set(starts)].filter((start) => start < items.length).sort((a, b) => a - b),
    items.length,
  ];
  const runs: T[][] = [];
  for (let i = 1; i < bounds.length; i += 1) {
    if (bounds[i] > bounds[i - 1]) runs.push(items.slice(bounds[i - 1], bounds[i]));
  }
  return runs;
}

/** The bar height of a histogram bin under the layer's scale. */
export function binHeight(bin: HistogramBin, scale: string): number {
  switch (scale) {
    case "frequency":
      return bin.count;
    case "fraction":
      return bin.fraction;
    case "percent":
      return bin.fraction * 100;
    default:
      return bin.density;
  }
}

function pathThrough(points: Array<[number, number]>): string {
  return points
    .map(([x, y], index) => `${index === 0 ? "M" : "L"}${num(x)} ${num(y)}`)
    .join(" ");
}

// -------------------------------------------------------------------------------------------
// Palette slots (§2.2)
// -------------------------------------------------------------------------------------------

function resolvePaints(spec: PlotSpec, tokens: FigureTokens): Paint[] {
  const counters = new Map<string, number>();
  const previous = new Map<string, { type: PlotLayer["type"]; slot: number; overflow: boolean }>();
  return spec.layers.map((layer) => {
    const key = layer.panel ?? "";
    const prev = previous.get(key);
    let slot: number;
    let overflow = false;
    let custom: string | null = null;

    const explicit = layer.palette_slot;
    if (typeof explicit === "number" && Number.isInteger(explicit) && explicit >= 0) {
      slot = explicit % T.SERIES_SLOTS;
    } else {
      // Older specs stored a hex: map the eight light values back to their slots.
      const fromHex = slotOfLightHex(layer.style?.color);
      if (fromHex !== null) {
        slot = fromHex;
      } else if (layer.type === "histogram") {
        slot = 0;
      } else if (layer.type === "lfit" && prev?.type === "scatter") {
        slot = prev.slot;
        overflow = prev.overflow;
      } else if (layer.type === "rcap") {
        const inherits =
          prev && (prev.type === "scatter" || prev.type === "connected" || prev.type === "line");
        slot = inherits ? prev.slot : T.GRAPHITE_SLOT;
        overflow = inherits ? prev.overflow : false;
      } else {
        const index = counters.get(key) ?? 0;
        counters.set(key, index + 1);
        slot = index % T.SERIES_SLOTS;
        overflow = index >= T.SERIES_SLOTS;
      }
      if (fromHex === null && isHex(layer.style?.color)) custom = layer.style.color;
    }
    previous.set(key, { type: layer.type, slot, overflow });
    return {
      slot,
      color: custom ?? tokens.series[slot],
      tint: custom ?? tokens.tint[slot],
      overflow,
    };
  });
}

// -------------------------------------------------------------------------------------------
// Legend (§5.10)
// -------------------------------------------------------------------------------------------

type KeyKind = "marker" | "line" | "connected" | "bar" | "area" | "ribbon" | "rcap" | "coef";

interface LegendEntry {
  label: string;
  kind: KeyKind;
  paint: Paint;
  keyWidth: number;
  dash: string | null;
}

interface LegendItem {
  x: number;
  entry: LegendEntry | null;
  /** Set on the final "+N more" item. */
  more: number;
}

interface LegendLayout {
  rows: LegendItem[][];
  height: number;
}

const KEY_WIDTH: Record<KeyKind, number> = {
  marker: 10,
  line: 18,
  connected: 18,
  bar: 10,
  area: 12,
  ribbon: 12,
  rcap: 18,
  coef: 18,
};

function keyKind(layer: PlotLayer): KeyKind | null {
  switch (layer.type) {
    case "scatter":
    case "binscatter":
      return "marker";
    case "line":
    case "lfit":
    case "rline":
      return "line";
    case "connected":
      return "connected";
    case "bar":
      return "bar";
    case "area":
      return "area";
    case "rarea":
      return "ribbon";
    case "rcap":
      return "rcap";
    case "coefplot":
      return "coef";
    default:
      return null; // histograms never get a legend
  }
}

function legendEntries(spec: PlotSpec, paints: Paint[]): LegendEntry[] {
  if (!spec.legend?.show) return [];
  const candidates: Array<{ layer: PlotLayer; paint: Paint; kind: KeyKind }> = [];
  const seen = new Set<string>();
  spec.layers.forEach((layer, index) => {
    const kind = keyKind(layer);
    if (!kind) return;
    // A by() graph repeats each series once per panel: one legend entry per series.
    const key = `${layer.type}|${paints[index].slot}|${layer.label ?? ""}`;
    if (seen.has(key)) return;
    seen.add(key);
    candidates.push({ layer, paint: paints[index], kind });
  });
  const overrides = spec.legend.labels ?? [];
  const anyOwnLabel = candidates.some((candidate) => candidate.layer.label);
  const entries: LegendEntry[] = [];
  candidates.forEach((candidate, index) => {
    // A coefplot series is named after its stored model; `.` (the active estimates) is no name.
    const own =
      candidate.layer.type === "coefplot"
        ? (candidate.layer.label ?? (candidate.layer.model === "." ? null : candidate.layer.model))
        : candidate.layer.label;
    // `legend(label(...))` text applies in layer order when layers carry no labels of their own.
    const label = own ?? (anyOwnLabel ? null : (overrides[index] ?? null));
    if (!label) return;
    entries.push({
      label: ellipsizeToChars(label, 28),
      kind: candidate.kind,
      paint: candidate.paint,
      keyWidth: KEY_WIDTH[candidate.kind],
      dash: candidate.paint.overflow ? T.OVERFLOW_DASH : dashFor(candidate.layer.style?.line_pattern),
    });
  });
  // A single series never gets a legend; the title or axis title names it.
  return entries.length >= 2 ? entries : [];
}

function layoutLegend(entries: LegendEntry[]): LegendLayout | null {
  if (entries.length === 0) return null;
  const limit = T.CANVAS_W - T.PAD_L - T.PAD_R;
  const rows: LegendItem[][] = [[]];
  let x = T.PAD_L;
  for (const entry of entries) {
    const labelWidth = textWidth(entry.label, T.LEGEND_PX);
    const row = rows[rows.length - 1];
    if (row.length > 0 && x + entry.keyWidth + T.LEG_KEY_GAP + labelWidth > limit) {
      rows.push([]);
      x = T.PAD_L;
    }
    rows[rows.length - 1].push({ x, entry, more: 0 });
    x += entry.keyWidth + T.LEG_KEY_GAP + labelWidth + T.LEG_ITEM_GAP;
  }
  if (rows.length > T.LEG_MAX_ROWS) {
    const kept = rows.slice(0, T.LEG_MAX_ROWS);
    const shown = kept.reduce((total, row) => total + row.length, 0);
    const last = kept[kept.length - 1];
    const replaced = last[last.length - 1];
    last[last.length - 1] = { x: replaced.x, entry: null, more: entries.length - shown + 1 };
    rows.length = 0;
    rows.push(...kept);
  }
  return {
    rows,
    height: rows.length * T.LEG_ROW + (rows.length - 1) * T.LEG_ROW_GAP,
  };
}

function legendKey(entry: LegendEntry, x: number, mid: number, tokens: FigureTokens): SvgNode[] {
  const { color, tint, overflow } = entry.paint;
  switch (entry.kind) {
    case "marker":
      return [
        el(
          "circle",
          overflow
            ? { cx: x + 5, cy: mid, r: 4, fill: tokens.canvas, stroke: color, "stroke-width": 1.5 }
            : { cx: x + 5, cy: mid, r: 4, fill: color },
        ),
      ];
    case "line":
      return [
        el("line", {
          x1: x + 1,
          y1: mid,
          x2: x + 17,
          y2: mid,
          stroke: color,
          "stroke-width": T.LINE_W,
          "stroke-linecap": "round",
          "stroke-dasharray": entry.dash,
        }),
      ];
    case "connected":
      return [
        el("line", {
          x1: x + 1,
          y1: mid,
          x2: x + 17,
          y2: mid,
          stroke: color,
          "stroke-width": T.LINE_W,
          "stroke-linecap": "round",
        }),
        el("circle", {
          cx: x + 9,
          cy: mid,
          r: T.CONNECTED_R,
          fill: color,
          stroke: tokens.canvas,
          "stroke-width": 1,
        }),
      ];
    case "bar":
      return [
        el("rect", {
          x: x + 0.5,
          y: mid - 4.5,
          width: 9,
          height: 9,
          fill: tint,
          stroke: color,
          "stroke-width": 1,
          "shape-rendering": "crispEdges",
        }),
      ];
    case "area":
      return [
        el("rect", {
          x,
          y: mid - 5,
          width: 12,
          height: 10,
          fill: color,
          "fill-opacity": T.AREA_FILL_OPACITY,
        }),
        el("line", {
          x1: x,
          y1: mid - 5,
          x2: x + 12,
          y2: mid - 5,
          stroke: color,
          "stroke-width": T.AREA_LINE_W,
        }),
      ];
    case "ribbon":
      // A confidence ribbon: the translucent wash alone, without the top line of an area key.
      return [
        el("rect", {
          x,
          y: mid - 5,
          width: 12,
          height: 10,
          fill: color,
          "fill-opacity": T.RIBBON_FILL_OPACITY,
        }),
      ];
    case "rcap":
      return [
        el("line", { x1: x, y1: mid, x2: x + 18, y2: mid, stroke: color, "stroke-width": T.RCAP_W }),
        el("line", { x1: x, y1: mid - 3, x2: x, y2: mid + 3, stroke: color, "stroke-width": T.RCAP_W }),
        el("line", {
          x1: x + 18,
          y1: mid - 3,
          x2: x + 18,
          y2: mid + 3,
          stroke: color,
          "stroke-width": T.RCAP_W,
        }),
      ];
    case "coef":
      return [
        el("line", {
          x1: x,
          y1: mid,
          x2: x + 18,
          y2: mid,
          stroke: color,
          "stroke-width": T.COEF_CI_W,
        }),
        el("circle", {
          cx: x + 9,
          cy: mid,
          r: T.COEF_R,
          fill: color,
          stroke: tokens.canvas,
          "stroke-width": 1,
        }),
      ];
  }
}

function drawLegend(layout: LegendLayout, top: number, tokens: FigureTokens): SvgNode {
  const items: SvgNode[] = [];
  layout.rows.forEach((row, rowIndex) => {
    const rowTop = top + rowIndex * (T.LEG_ROW + T.LEG_ROW_GAP);
    for (const item of row) {
      if (!item.entry) {
        items.push(
          el("g", { class: "rs-legend-item rs-legend-more" }, [
            el(
              "text",
              { class: "rs-legend-label", x: item.x, y: rowTop + 12, fill: tokens.ink3 },
              `+${item.more} more`,
            ),
          ]),
        );
        continue;
      }
      items.push(
        el("g", { class: "rs-legend-item" }, [
          ...legendKey(item.entry, item.x, rowTop + 8, tokens),
          el(
            "text",
            {
              class: "rs-legend-label",
              x: item.x + item.entry.keyWidth + T.LEG_KEY_GAP,
              y: rowTop + 12,
              fill: tokens.ink2,
            },
            item.entry.label,
          ),
        ]),
      );
    }
  });
  return el("g", { class: "rs-legend", "font-size": T.LEGEND_PX }, items);
}

// -------------------------------------------------------------------------------------------
// Header block and footer (§4.3)
// -------------------------------------------------------------------------------------------

interface Header {
  text: SvgNode[];
  legendTop: number | null;
  plotTop: number;
}

function headerBlock(
  spec: PlotSpec,
  tokens: FigureTokens,
  legend: LegendLayout | null,
  legendAtTop: boolean,
): Header {
  const text: SvgNode[] = [];
  let y = T.PAD_T;
  const maxWidth = T.CANVAS_W - T.PAD_L - T.PAD_R;
  for (const line of lines(spec.title)) {
    text.push(
      el(
        "text",
        {
          class: "rs-title",
          x: T.PAD_L,
          y: y + 15,
          "font-size": T.TITLE_PX,
          "font-weight": 700,
          fill: tokens.ink,
        },
        ellipsizeToWidth(line, T.TITLE_PX, maxWidth, true),
      ),
    );
    y += T.TITLE_LH;
  }
  lines(spec.subtitle).forEach((line, index) => {
    if (index === 0 && y > T.PAD_T) y += T.SUB_GAP;
    text.push(
      el(
        "text",
        { class: "rs-subtitle", x: T.PAD_L, y: y + 12, "font-size": T.SUBTITLE_PX, fill: tokens.ink2 },
        ellipsizeToWidth(line, T.SUBTITLE_PX, maxWidth),
      ),
    );
    y += T.SUB_LH;
  });
  let legendTop: number | null = null;
  if (legend && legendAtTop) {
    if (y > T.PAD_T) y += T.LEG_GAP;
    legendTop = y;
    y += legend.height;
  }
  return { text, legendTop, plotTop: y > T.PAD_T ? y + T.HEAD_GAP : T.PAD_T };
}

/** The legend sits at the bottom only when the kernel says so; every other position is top. */
function legendAtBottom(spec: PlotSpec): boolean {
  return spec.legend?.position === "bottom";
}

// -------------------------------------------------------------------------------------------
// Domains, ticks and scales (§4.4)
// -------------------------------------------------------------------------------------------

interface Extent {
  lo: number;
  hi: number;
}

/** Widen `extent` to cover `values`; an absent (null) or non-finite value is skipped. */
function grow(extent: Extent, ...values: Array<number | null | undefined>): void {
  for (const value of values) {
    if (!finite(value)) continue;
    if (value < extent.lo) extent.lo = value;
    if (value > extent.hi) extent.hi = value;
  }
}

/** Smallest positive gap between distinct x values of a bar layer (1 when there is one bar). */
function barGap(bars: Point[]): number {
  const xs = [...new Set(bars.map((bar) => bar[0]))].sort((a, b) => a - b);
  let gap = Number.POSITIVE_INFINITY;
  for (let i = 1; i < xs.length; i += 1) gap = Math.min(gap, xs[i] - xs[i - 1]);
  return Number.isFinite(gap) && gap > 0 ? gap : 1;
}

function dataExtents(spec: PlotSpec): { x: Extent; y: Extent; baseline: boolean } {
  const x: Extent = { lo: Number.POSITIVE_INFINITY, hi: Number.NEGATIVE_INFINITY };
  const y: Extent = { lo: Number.POSITIVE_INFINITY, hi: Number.NEGATIVE_INFINITY };
  let baseline = false;
  for (const layer of spec.layers) {
    switch (layer.type) {
      case "scatter":
      case "line":
      case "connected":
      case "lfit":
        for (const [px, py] of finitePoints(layer.points)) {
          grow(x, px);
          grow(y, py);
        }
        break;
      case "area":
        baseline = true;
        grow(y, layer.baseline);
        for (const [px, py] of finitePoints(layer.points)) {
          grow(x, px);
          grow(y, py);
        }
        break;
      case "bar": {
        baseline = true;
        const bars = finitePoints(layer.bars);
        const half = (layer.bar_width && layer.bar_width > 0 ? layer.bar_width : barGap(bars)) / 2;
        grow(y, 0);
        for (const [px, height] of bars) {
          grow(x, px - half, px + half);
          grow(y, height);
        }
        break;
      }
      case "rcap":
      case "rarea":
      case "rline":
        for (const [px, y1, y2] of layer.intervals ?? []) {
          grow(x, px);
          grow(y, y1, y2);
        }
        break;
      case "histogram":
        baseline = true;
        grow(y, 0);
        for (const bin of layer.bins ?? []) {
          grow(x, bin.start, bin.end);
          grow(y, binHeight(bin, layer.scale));
        }
        break;
      case "binscatter":
        for (const [px, py] of [...finitePoints(layer.bins), ...finitePoints(layer.fit_line)]) {
          grow(x, px);
          grow(y, py);
        }
        break;
      case "coefplot":
        break; // drawn by the coefficient layout
    }
  }
  return { x, y, baseline };
}

function tidyExtent(extent: Extent, range: [number, number] | null, ticks: AxisTick[]): Extent {
  const out = { ...extent };
  if (range) grow(out, range[0], range[1]);
  for (const tick of ticks) grow(out, tick.value);
  if (!Number.isFinite(out.lo) || !Number.isFinite(out.hi)) return { lo: 0, hi: 1 };
  if (out.lo === out.hi) return { lo: out.lo - 0.5, hi: out.hi + 0.5 };
  return out;
}

function resolveAxis(
  resolved: AxisSpec | null | undefined,
  extent: Extent,
  range: [number, number] | null,
  custom: AxisTick[],
  log: boolean,
  target: number,
): Axis {
  // Preferred contract: the kernel resolved the domain and the tick labels; use them verbatim.
  if (
    resolved &&
    Array.isArray(resolved.domain) &&
    finite(resolved.domain[0]) &&
    finite(resolved.domain[1])
  ) {
    let [lo, hi] = resolved.domain;
    if (lo === hi) {
      lo -= 0.5;
      hi += 0.5;
    }
    const ticks = (resolved.ticks ?? []).filter((tick) => finite(tick.value));
    return { lo, hi, ticks, log: log && lo > 0 };
  }
  const tidy = tidyExtent(extent, range, custom);
  const useLog = log && tidy.lo > 0;
  if (custom.length > 0) {
    return { lo: tidy.lo, hi: tidy.hi, ticks: custom.filter((tick) => finite(tick.value)), log: useLog };
  }
  if (useLog) return { lo: tidy.lo, hi: tidy.hi, ticks: logTicks(tidy.lo, tidy.hi), log: true };
  const choice = chooseTicks(tidy.lo, tidy.hi, target);
  return { lo: tidy.lo, hi: tidy.hi, ticks: choice ? labelTicks(choice) : [], log: false };
}

function logTicks(lo: number, hi: number): AxisTick[] {
  const ticks: AxisTick[] = [];
  const first = Math.floor(Math.log10(lo));
  const last = Math.ceil(Math.log10(hi));
  const decades = last - first;
  const mantissas = decades <= 2 ? [1, 2, 5] : [1];
  for (let p = first; p <= last; p += 1) {
    for (const m of mantissas) {
      const value = p >= 0 ? m * 10 ** p : m / 10 ** -p;
      if (value >= lo * (1 - 1e-9) && value <= hi * (1 + 1e-9)) {
        ticks.push({ value, label: formatValue(value) });
      }
    }
  }
  return ticks;
}

/** Position of `value` in `[0, 1]` along `axis`. */
function unit(axis: Axis, value: number): number {
  if (axis.log) {
    const lo = Math.log10(axis.lo);
    const hi = Math.log10(axis.hi);
    return (Math.log10(Math.max(value, Number.MIN_VALUE)) - lo) / (hi - lo);
  }
  return (value - axis.lo) / (axis.hi - axis.lo);
}

function xScale(axis: Axis, rect: PlotRect): Scale {
  const span = rect.x1 - rect.x0 - 2 * T.INSET;
  return (value) => rect.x0 + T.INSET + unit(axis, value) * span;
}

function yScale(axis: Axis, rect: PlotRect, insetBottom: number): Scale {
  const span = rect.y1 - rect.y0 - insetBottom - T.INSET;
  return (value) => rect.y1 - insetBottom - unit(axis, value) * span;
}

/** If adjacent x labels would sit closer than 8 px, step up the 1-2-5 ladder and recompute. */
function guardXCollisions(axis: Axis, width: number, target: number): Axis {
  if (axis.log || axis.ticks.length < 2) return axis;
  let choice = chooseTicks(axis.lo, axis.hi, target);
  if (!choice) return axis;
  const scale = (value: number) => ((value - axis.lo) / (axis.hi - axis.lo)) * width;
  const collides = (ticks: AxisTick[]): boolean => {
    for (let i = 1; i < ticks.length; i += 1) {
      const gap =
        scale(ticks[i].value) -
        scale(ticks[i - 1].value) -
        (textWidth(ticks[i].label, T.TICK_PX) + textWidth(ticks[i - 1].label, T.TICK_PX)) / 2;
      if (gap < 8) return true;
    }
    return false;
  };
  let ticks = axis.ticks;
  for (let round = 0; round < 6 && collides(ticks); round += 1) {
    const next = coarserTicks(axis.lo, axis.hi, choice);
    if (!next) break;
    choice = next;
    ticks = labelTicks(choice);
  }
  return ticks === axis.ticks ? axis : { ...axis, ticks };
}

// -------------------------------------------------------------------------------------------
// Axes, grid, reference lines (§4.5)
// -------------------------------------------------------------------------------------------

interface PanelParts {
  grid: SvgNode[];
  refs: SvgNode[];
  axes: SvgNode[];
  text: SvgNode[];
}

function drawFrame(
  rect: PlotRect,
  x: Axis,
  y: Axis,
  xs: Scale,
  ys: Scale,
  tokens: FigureTokens,
  options: {
    xLabels: boolean;
    yLabels: boolean;
    horizontalGrid: boolean;
    verticalGrid: boolean;
    xTickMarks: boolean;
    yTickMarks: boolean;
  },
): PanelParts {
  const parts: PanelParts = { grid: [], refs: [], axes: [], text: [] };
  parts.axes.push(
    el("line", { x1: rect.x0 - 0.5, y1: rect.y0, x2: rect.x0 - 0.5, y2: rect.y1 + 1 }),
    el("line", { x1: rect.x0 - 1, y1: rect.y1 + 0.5, x2: rect.x1, y2: rect.y1 + 0.5 }),
  );
  for (const tick of x.ticks) {
    const X = Math.floor(xs(tick.value)) + 0.5;
    if (options.verticalGrid) {
      parts.grid.push(el("line", { x1: X, y1: rect.y0, x2: X, y2: rect.y1 }));
    }
    if (options.xTickMarks) {
      parts.axes.push(el("line", { x1: X, y1: rect.y1 + 1, x2: X, y2: rect.y1 + 5 }));
    }
    if (options.xLabels) {
      parts.text.push(
        el(
          "text",
          { class: "rs-tick", x: X, y: rect.y1 + 19, "text-anchor": "middle", fill: tokens.ink2 },
          tick.label,
        ),
      );
    }
  }
  for (const tick of y.ticks) {
    const Y = Math.floor(ys(tick.value)) + 0.5;
    if (options.horizontalGrid) {
      parts.grid.push(el("line", { x1: rect.x0, y1: Y, x2: rect.x1, y2: Y }));
    }
    if (options.yTickMarks) {
      parts.axes.push(el("line", { x1: rect.x0 - 5, y1: Y, x2: rect.x0 - 1, y2: Y }));
    }
    if (options.yLabels) {
      parts.text.push(
        el(
          "text",
          {
            class: "rs-tick",
            x: rect.x0 - 9,
            y: Math.floor(ys(tick.value)) + 4,
            "text-anchor": "end",
            fill: tokens.ink2,
          },
          tick.label,
        ),
      );
    }
  }
  return parts;
}

/** `xline()` / `yline()`: drawn only when requested and only inside the domain. */
function drawRefLines(
  spec: PlotSpec,
  rect: PlotRect,
  x: Axis,
  y: Axis,
  xs: Scale,
  ys: Scale,
): SvgNode[] {
  const out: SvgNode[] = [];
  for (const value of spec.x_lines ?? []) {
    if (!finite(value) || value < x.lo || value > x.hi) continue;
    const X = Math.floor(xs(value)) + 0.5;
    out.push(el("line", { class: "rs-xline", x1: X, y1: rect.y0, x2: X, y2: rect.y1 }));
  }
  for (const value of spec.y_lines ?? []) {
    if (!finite(value) || value < y.lo || value > y.hi) continue;
    const Y = Math.floor(ys(value)) + 0.5;
    out.push(el("line", { class: "rs-yline", x1: rect.x0, y1: Y, x2: rect.x1, y2: Y }));
  }
  return out;
}

// -------------------------------------------------------------------------------------------
// Marks (§5.1-§5.8)
// -------------------------------------------------------------------------------------------

interface MarkContext {
  rect: PlotRect;
  xs: Scale;
  ys: Scale;
  tokens: FigureTokens;
  panel: string | null;
  xName: string;
  yName: string;
  metadata: PlotSpec["metadata"] | null | undefined;
  /** Give the point marks as numbers instead of one element each. */
  dots: boolean;
}

type RangeLayer = Extract<PlotLayer, { type: "rarea" | "rline" }>;

/**
 * The drawable runs of a range layer, as `[X, Y1, Y2]` pixel triples beside their data: the
 * intervals split at the kernel's subpath starts. A run of fewer than two points spans nothing
 * (no ribbon, no line), so it is dropped rather than drawn as a degenerate path.
 */
function rangeRuns(
  layer: RangeLayer,
  index: number,
  ctx: MarkContext,
): Array<Array<{ data: Interval; px: Interval }>> {
  return subpathRuns(layer.intervals ?? [], subpathStarts(ctx.metadata, index))
    .map((run) =>
      run.filter(finiteInterval).map((data) => ({
        data,
        px: [ctx.xs(data[0]), ctx.ys(data[1]), ctx.ys(data[2])] as Interval,
      })),
    )
    .filter((run) => run.length >= 2);
}

function pointRows(ctx: MarkContext, x: number, y: number): Array<[string, string]> {
  return [
    [ctx.xName, formatValue(x)],
    [ctx.yName, formatValue(y)],
  ];
}

/**
 * The target of one data point. A figure can hold a million of them and the reader hovers a few,
 * so what the points of a layer share is kept once and `rows` is formatted when it is read.
 */
class PointTarget implements HitTarget {
  constructor(
    private readonly shared: Omit<HitTarget, "x" | "y" | "rows"> & { ctx: MarkContext },
    readonly x: number,
    readonly y: number,
    private readonly point: Point,
  ) {}
  get layer() {
    return this.shared.layer;
  }
  get panel() {
    return this.shared.panel;
  }
  get radius() {
    return this.shared.radius;
  }
  get color() {
    return this.shared.color;
  }
  get title() {
    return this.shared.title;
  }
  get rows() {
    return pointRows(this.shared.ctx, this.point[0], this.point[1]);
  }
}

/** A group of equal circles centred on `pixels`. */
function circles(
  attrs: SvgAttrs,
  pixels: Array<[number, number]>,
  r: number,
  ctx: MarkContext,
): SvgNode {
  if (ctx.dots) {
    const xy = new Float64Array(2 * pixels.length);
    pixels.forEach((pixel, i) => xy.set(pixel, 2 * i));
    return { ...el("g", attrs), dots: { xy, r } };
  }
  return el("g", attrs, pixels.map(([cx, cy]) => el("circle", { cx, cy, r })));
}

function drawLayer(
  layer: PlotLayer,
  index: number,
  paint: Paint,
  ctx: MarkContext,
  targets: HitTarget[],
): SvgNode[] {
  const { xs, ys, tokens, rect } = ctx;
  const base = { layer: index, panel: ctx.panel, color: paint.color, title: layer.label };
  const crosshair = { y0: rect.y0, y1: rect.y1 };
  const dash = paint.overflow ? T.OVERFLOW_DASH : dashFor(layer.style?.line_pattern);

  switch (layer.type) {
    case "scatter": {
      const points = finitePoints(layer.points);
      const [, radius, opacity, ring] =
        T.SCATTER_TIERS.find(([max]) => points.length <= max) ?? T.SCATTER_TIERS[2];
      const fillOpacity = layer.style?.fill_opacity ?? opacity;
      const pixels = points.map(([px, py]) => [xs(px), ys(py)] as [number, number]);
      const shared = { ...base, radius, ctx };
      points.forEach((point, i) => {
        targets.push(new PointTarget(shared, pixels[i][0], pixels[i][1], point));
      });
      const group = circles(
        paint.overflow
          ? {
              class: "rs-layer rs-scatter",
              "data-layer": index,
              fill: tokens.canvas,
              stroke: paint.color,
              "stroke-width": 1.5,
            }
          : {
              class: "rs-layer rs-scatter",
              "data-layer": index,
              fill: paint.color,
              "fill-opacity": fillOpacity,
              stroke: ring === null ? null : tokens.canvas,
              "stroke-width": ring,
            },
        pixels,
        radius,
        ctx,
      );
      return [group];
    }

    case "line":
    case "connected":
    case "lfit": {
      const points = finitePoints(layer.points);
      const pixels = points.map(([px, py]) => [xs(px), ys(py)] as [number, number]);
      const kind = layer.type;
      const nodes: SvgNode[] = [
        el(
          "g",
          {
            class: `rs-layer rs-${kind}`,
            "data-layer": index,
            fill: "none",
            stroke: paint.color,
            "stroke-width": lineWidth(layer, T.LINE_W),
            "stroke-linejoin": "round",
            "stroke-linecap": "round",
            "stroke-dasharray": dash,
          },
          pixels.length > 0 ? [el("path", { d: pathThrough(pixels) })] : [],
        ),
      ];
      if (layer.type === "lfit") {
        if (pixels.length >= 2) {
          const first = pixels[0];
          const last = pixels[pixels.length - 1];
          targets.push({
            ...base,
            title: layer.label ?? "Fitted values",
            x: (first[0] + last[0]) / 2,
            y: (first[1] + last[1]) / 2,
            radius: 3,
            rows: [
              ["slope", formatValue(layer.slope)],
              ["intercept", formatValue(layer.intercept)],
            ],
          });
        }
        return nodes;
      }
      points.forEach(([px, py], i) => {
        targets.push({
          ...base,
          x: pixels[i][0],
          y: pixels[i][1],
          radius: T.CONNECTED_R,
          crosshair,
          rows: pointRows(ctx, px, py),
        });
      });
      if (layer.type === "connected") {
        nodes.push(
          circles(
            paint.overflow
              ? {
                  class: "rs-connected-markers",
                  "data-layer": index,
                  fill: tokens.canvas,
                  stroke: paint.color,
                  "stroke-width": 1.5,
                }
              : {
                  class: "rs-connected-markers",
                  "data-layer": index,
                  fill: paint.color,
                  stroke: tokens.canvas,
                  "stroke-width": 1,
                },
            pixels,
            T.CONNECTED_R,
            ctx,
          ),
        );
      }
      return nodes;
    }

    case "bar": {
      const bars = finitePoints(layer.bars);
      const gap = barGap(bars);
      const zero = ys(0);
      return [
        el(
          "g",
          {
            class: "rs-layer rs-bar",
            "data-layer": index,
            fill: paint.tint,
            "fill-opacity": layer.style?.fill_opacity,
            stroke: paint.color,
            "stroke-width": 1,
            "shape-rendering": "crispEdges",
          },
          bars.map(([px, height]) => {
            const stepPx =
              layer.bar_width && layer.bar_width > 0
                ? xs(px + layer.bar_width) - xs(px)
                : (xs(px + gap) - xs(px)) * T.BAR_WIDTH_RATIO;
            const bw = Math.max(2, Math.round(stepPx));
            const x = Math.round(xs(px) - bw / 2) + 0.5;
            const y = Math.round(Math.min(ys(height), zero)) + 0.5;
            const barHeight = Math.abs(Math.round(zero) - Math.round(ys(height)));
            targets.push({
              ...base,
              x: x + (bw - 1) / 2,
              y,
              rect: { x, y, width: bw - 1, height: Math.max(barHeight, 2) },
              rows: pointRows(ctx, px, height),
            });
            return el("rect", { x, y, width: bw - 1, height: barHeight });
          }),
        ),
      ];
    }

    case "rcap": {
      const children: SvgNode[] = [];
      for (const [px, low, high] of layer.intervals ?? []) {
        if (!finite(px) || !finite(low) || !finite(high)) continue;
        const X = xs(px);
        const top = ys(high);
        const bottom = ys(low);
        children.push(
          el("line", { x1: X, y1: bottom, x2: X, y2: top }),
          el("line", { x1: X - T.RCAP_HALF_CAP, y1: bottom, x2: X + T.RCAP_HALF_CAP, y2: bottom }),
          el("line", { x1: X - T.RCAP_HALF_CAP, y1: top, x2: X + T.RCAP_HALF_CAP, y2: top }),
        );
        targets.push({
          ...base,
          x: X,
          y: (top + bottom) / 2,
          rect: {
            x: X - T.RCAP_HALF_CAP - 2,
            y: Math.min(top, bottom),
            width: 2 * T.RCAP_HALF_CAP + 4,
            height: Math.max(Math.abs(bottom - top), 2),
          },
          rows: [
            [ctx.xName, formatValue(px)],
            ["lower", formatValue(low)],
            ["upper", formatValue(high)],
          ],
        });
      }
      return [
        el(
          "g",
          {
            class: "rs-layer rs-rcap",
            "data-layer": index,
            stroke: paint.color,
            "stroke-width": T.RCAP_W,
            "stroke-linecap": "butt",
          },
          children,
        ),
      ];
    }

    case "rarea":
    case "rline": {
      const runs = rangeRuns(layer, index, ctx);
      // Either bound reads out the whole interval at its x; the ring lands on the nearer one.
      for (const { data, px } of runs.flat()) {
        const rows: Array<[string, string]> = [
          [ctx.xName, formatValue(data[0])],
          ["lower", formatValue(Math.min(data[1], data[2]))],
          ["upper", formatValue(Math.max(data[1], data[2]))],
        ];
        for (const Y of px[1] === px[2] ? [px[1]] : [px[1], px[2]]) {
          targets.push({ ...base, x: px[0], y: Y, radius: 3, crosshair, rows });
        }
      }
      if (layer.type === "rarea") {
        // One closed polygon per run: along y1, back along y2. A ribbon has no stroke.
        const d = runs
          .map((run) => {
            const forward = run.map(({ px }) => [px[0], px[1]] as [number, number]);
            const back = run.map(({ px }) => [px[0], px[2]] as [number, number]).reverse();
            return `${pathThrough([...forward, ...back])} Z`;
          })
          .join(" ");
        return [
          el(
            "g",
            { class: "rs-layer rs-rarea", "data-layer": index },
            runs.length > 0
              ? [
                  el("path", {
                    class: "rs-rarea-fill",
                    d,
                    fill: paint.color,
                    "fill-opacity": layer.style?.fill_opacity ?? T.RIBBON_FILL_OPACITY,
                  }),
                ]
              : [],
          ),
        ];
      }
      // The y1 path, then the y2 path.
      const side = (bound: 1 | 2) =>
        runs
          .map((run) => pathThrough(run.map(({ px }) => [px[0], px[bound]] as [number, number])))
          .join(" ");
      return [
        el(
          "g",
          {
            class: "rs-layer rs-rline",
            "data-layer": index,
            fill: "none",
            stroke: paint.color,
            "stroke-width": lineWidth(layer, T.AREA_LINE_W),
            "stroke-linejoin": "round",
            "stroke-linecap": "round",
            "stroke-dasharray": dash,
          },
          runs.length > 0 ? [el("path", { d: side(1) }), el("path", { d: side(2) })] : [],
        ),
      ];
    }

    case "area": {
      const points = finitePoints(layer.points);
      if (points.length === 0) {
        return [el("g", { class: "rs-layer rs-area", "data-layer": index })];
      }
      const pixels = points.map(([px, py]) => [xs(px), ys(py)] as [number, number]);
      const floor = ys(layer.baseline ?? 0);
      const top = pathThrough(pixels);
      points.forEach(([px, py], i) => {
        targets.push({
          ...base,
          x: pixels[i][0],
          y: pixels[i][1],
          radius: 3,
          crosshair,
          rows: pointRows(ctx, px, py),
        });
      });
      return [
        el("g", { class: "rs-layer rs-area", "data-layer": index }, [
          el("path", {
            class: "rs-area-fill",
            d: `${top} L${num(pixels[pixels.length - 1][0])} ${num(floor)} L${num(pixels[0][0])} ${num(floor)} Z`,
            fill: paint.color,
            "fill-opacity": layer.style?.fill_opacity ?? T.AREA_FILL_OPACITY,
          }),
          el("path", {
            class: "rs-area-line",
            d: top,
            fill: "none",
            stroke: paint.color,
            "stroke-width": lineWidth(layer, T.AREA_LINE_W),
            "stroke-linejoin": "round",
            "stroke-dasharray": dash,
          }),
        ]),
      ];
    }

    case "histogram": {
      const bins = layer.bins ?? [];
      const zero = ys(0);
      return [
        el(
          "g",
          {
            class: "rs-layer rs-histogram",
            "data-layer": index,
            fill: paint.tint,
            stroke: tokens.canvas,
            "stroke-width": 1,
          },
          // One rect per bin, including empty bins, so the rect count equals the bin count.
          bins.map((bin, i) => {
            const height = binHeight(bin, layer.scale);
            const x = xs(bin.start);
            const width = xs(bin.end) - x;
            const y = ys(height);
            const closed = i === bins.length - 1;
            targets.push({
              ...base,
              x: x + width / 2,
              y,
              rect: { x, y: Math.min(y, zero - 2), width, height: Math.max(zero - y, 2) },
              rows: [
                ["bin", `[${formatValue(bin.start)}, ${formatValue(bin.end)}${closed ? "]" : ")"}`],
                ["count", formatValue(bin.count)],
                ["density", formatValue(bin.density)],
                ["fraction", formatValue(bin.fraction)],
              ],
            });
            return el("rect", { x, y, width, height: Math.max(0, zero - y) });
          }),
        ),
      ];
    }

    case "binscatter": {
      const nodes: SvgNode[] = [];
      const fit = finitePoints(layer.fit_line);
      if (fit.length >= 2) {
        // The fit line comes first so the markers sit on it.
        nodes.push(
          el(
            "g",
            {
              class: "rs-binscatter-fit",
              "data-layer": index,
              fill: "none",
              stroke: paint.color,
              "stroke-width": T.LINE_W,
              "stroke-linejoin": "round",
              "stroke-linecap": "round",
              "stroke-dasharray": paint.overflow ? T.OVERFLOW_DASH : null,
            },
            [el("path", { d: pathThrough(fit.map(([px, py]) => [xs(px), ys(py)])) })],
          ),
        );
      }
      nodes.push(
        el(
          "g",
          paint.overflow
            ? {
                class: "rs-layer rs-binscatter",
                "data-layer": index,
                fill: tokens.canvas,
                stroke: paint.color,
                "stroke-width": 1.5,
              }
            : {
                class: "rs-layer rs-binscatter",
                "data-layer": index,
                fill: paint.color,
                stroke: tokens.canvas,
                "stroke-width": 1,
              },
          finitePoints(layer.bins).map(([px, py]) => {
            const cx = xs(px);
            const cy = ys(py);
            targets.push({
              ...base,
              x: cx,
              y: cy,
              radius: T.BINSCATTER_R,
              rows: [
                [`mean ${ctx.xName}`, formatValue(px)],
                [`mean ${ctx.yName}`, formatValue(py)],
              ],
            });
            return el("circle", { cx, cy, r: T.BINSCATTER_R });
          }),
        ),
      );
      return nodes;
    }

    case "coefplot":
      return [];

    default: {
      // A layer type this build does not know (a newer kernel): draw nothing rather than throw.
      const unknown: never = layer;
      void unknown;
      return [];
    }
  }
}

// -------------------------------------------------------------------------------------------
// Document assembly (§5.0)
// -------------------------------------------------------------------------------------------

function describePlot(spec: PlotSpec): string {
  if (spec.title) return lines(spec.title).join(" ");
  const kind = spec.kind === "graph" ? "graph" : `${spec.kind} plot`;
  const names = [spec.y_title, spec.x_title].filter(Boolean);
  return names.length === 2 ? `${kind} of ${names[0]} against ${names[1]}` : kind;
}

interface Groups {
  grid: SvgNode[];
  refs: SvgNode[];
  marks: SvgNode[];
  axes: SvgNode[];
  text: SvgNode[];
  legend: SvgNode | null;
}

function assemble(
  spec: PlotSpec,
  tokens: FigureTokens,
  height: number,
  groups: Groups,
): SvgNode {
  const children: SvgNode[] = [
    el("title", {}, describePlot(spec)),
    el("desc", {}, spec.command ?? ""),
    el("rect", { class: "rs-canvas", width: T.CANVAS_W, height, fill: tokens.canvas }),
    el(
      "g",
      {
        class: "rs-grid",
        stroke: tokens.grid,
        "stroke-width": 1,
        "shape-rendering": "crispEdges",
      },
      groups.grid,
    ),
  ];
  // Group order is the z-order; empty optional groups are omitted.
  if (groups.refs.length > 0) {
    children.push(
      el(
        "g",
        {
          class: "rs-refs",
          stroke: tokens.refline,
          "stroke-width": 1,
          "stroke-dasharray": T.REFLINE_DASH,
          "shape-rendering": "crispEdges",
        },
        groups.refs,
      ),
    );
  }
  children.push(
    el("g", { class: "rs-marks" }, groups.marks),
    el(
      "g",
      {
        class: "rs-axes",
        stroke: tokens.spine,
        "stroke-width": 1,
        "shape-rendering": "crispEdges",
      },
      groups.axes,
    ),
    el("g", { class: "rs-text" }, groups.text),
  );
  if (groups.legend) children.push(groups.legend);
  return el(
    "svg",
    {
      xmlns: "http://www.w3.org/2000/svg",
      width: T.CANVAS_W,
      height,
      viewBox: `0 0 ${T.CANVAS_W} ${num(height)}`,
      role: "img",
      "font-family": T.FONT_SANS,
      "font-size": T.TICK_PX,
      style: "font-variant-numeric: tabular-nums",
    },
    children,
  );
}

function axisTitles(
  spec: PlotSpec,
  tokens: FigureTokens,
  area: PlotRect,
  xTitleBaseline: number,
): SvgNode[] {
  const out: SvgNode[] = [];
  if (spec.x_title) {
    out.push(
      el(
        "text",
        {
          class: "rs-xtitle",
          x: (area.x0 + area.x1) / 2,
          y: xTitleBaseline,
          "text-anchor": "middle",
          "font-size": T.AXIS_TITLE_PX,
          fill: tokens.ink,
        },
        ellipsizeToWidth(spec.x_title, T.AXIS_TITLE_PX, area.x1 - area.x0),
      ),
    );
  }
  if (spec.y_title) {
    const x = T.PAD_L + 12;
    const y = (area.y0 + area.y1) / 2;
    out.push(
      el(
        "text",
        {
          class: "rs-ytitle",
          x,
          y,
          "text-anchor": "middle",
          "font-size": T.AXIS_TITLE_PX,
          fill: tokens.ink,
          transform: `rotate(-90 ${num(x)} ${num(y)})`,
        },
        ellipsizeToWidth(spec.y_title, T.AXIS_TITLE_PX, area.y1 - area.y0),
      ),
    );
  }
  return out;
}

function bottomMargin(spec: PlotSpec, legend: LegendLayout | null, legendBottom: boolean): number {
  const notes = lines(spec.note).length;
  return (
    1 +
    T.TICK +
    T.TICK_GAP +
    T.XLAB_LH +
    (spec.x_title ? T.XTITLE_GAP + T.XTITLE_LH : 0) +
    (notes > 0 ? T.NOTE_GAP + notes * T.NOTE_LH : 0) +
    T.PAD_B +
    (legend && legendBottom ? 10 + legend.height : 0)
  );
}

function noteText(spec: PlotSpec, tokens: FigureTokens, plotBottom: number): SvgNode[] {
  const top =
    plotBottom +
    1 +
    T.TICK +
    T.TICK_GAP +
    T.XLAB_LH +
    (spec.x_title ? T.XTITLE_GAP + T.XTITLE_LH : 0) +
    T.NOTE_GAP;
  return lines(spec.note).map((line, index) =>
    el(
      "text",
      { class: "rs-note", x: T.PAD_L, y: top + index * T.NOTE_LH + 11, fill: tokens.ink3 },
      ellipsizeToWidth(line, T.NOTE_PX, T.CANVAS_W - T.PAD_L - T.PAD_R),
    ),
  );
}

function widestLabel(ticks: AxisTick[]): number {
  return ticks.reduce((max, tick) => Math.max(max, textWidth(tick.label, T.TICK_PX)), 0);
}

// -------------------------------------------------------------------------------------------
// Cartesian plots: twoway, histogram, binscatter, and by() grids (§4.6)
// -------------------------------------------------------------------------------------------

/** How many scatter and connected points the figure draws. */
function countDots(spec: PlotSpec): number {
  let count = 0;
  for (const layer of spec.layers) {
    if (layer.type !== "scatter" && layer.type !== "connected") continue;
    // In a by() graph a layer without a panel is drawn in every panel.
    count += (layer.points ?? []).length * (layer.panel === null ? spec.panels?.length || 1 : 1);
  }
  return count;
}

function renderCartesian(
  spec: PlotSpec,
  tokens: FigureTokens,
  paints: Paint[],
  dotLimit: number,
): RenderedPlot {
  const byPanels = spec.panels ?? [];
  const isGrid = byPanels.length > 0;
  const dots = countDots(spec) > dotLimit;
  const legend = layoutLegend(legendEntries(spec, paints));
  const legendBottom = legendAtBottom(spec);
  const header = headerBlock(spec, tokens, legend, !legendBottom);

  const extents = dataExtents(spec);
  let x = resolveAxis(
    spec.x_axis,
    extents.x,
    spec.x_range,
    spec.x_ticks ?? [],
    spec.x_log,
    isGrid ? T.TICK_TARGET_BY_X : T.TICK_TARGET,
  );
  const y = resolveAxis(
    spec.y_axis,
    extents.y,
    spec.y_range,
    spec.y_ticks ?? [],
    spec.y_log,
    isGrid ? T.TICK_TARGET_BY_Y : T.TICK_TARGET,
  );

  const mTop = header.plotTop;
  const wY = clamp(widestLabel(y.ticks), 12, 96);
  const mLeft =
    T.PAD_L + (spec.y_title ? T.YTITLE_BOX + T.YTITLE_GAP : 0) + wY + T.TICK_GAP + T.TICK + 1;
  const mBottom = bottomMargin(spec, legend, legendBottom);

  // Panel rectangles.
  let height = T.CANVAS_H;
  let mRight = T.PAD_R;
  const rects: Array<{ id: string | null; label: string | null; rect: PlotRect; xLabels: boolean; yLabels: boolean }> =
    [];
  if (isGrid) {
    const n = byPanels.length;
    const cols = Math.ceil(Math.sqrt(n));
    const rows = Math.ceil(n / cols);
    const pw = Math.floor((T.CANVAS_W - mLeft - mRight - (cols - 1) * T.BY_GAP_X) / cols);
    const ph = clamp(Math.round(T.BY_ASPECT * pw), 120, 300);
    height = mTop + rows * (T.BY_FACET_H + ph) + (rows - 1) * T.BY_GAP_Y + mBottom;
    if (spec.x_axis == null && (spec.x_ticks ?? []).length === 0) {
      x = guardXCollisions(x, pw - 2 * T.INSET, T.TICK_TARGET_BY_X);
    }
    byPanels.forEach((panel, i) => {
      const col = i % cols;
      const row = Math.floor(i / cols);
      const x0 = mLeft + col * (pw + T.BY_GAP_X);
      const y0 = mTop + row * (T.BY_FACET_H + ph + T.BY_GAP_Y) + T.BY_FACET_H;
      rects.push({
        id: panel.id,
        label: panel.label,
        rect: { x0, y0, x1: x0 + pw, y1: y0 + ph },
        xLabels: i + cols >= n,
        yLabels: col === 0,
      });
    });
  } else {
    if (spec.x_axis == null && (spec.x_ticks ?? []).length === 0) {
      x = guardXCollisions(x, T.CANVAS_W - mLeft - mRight - 2 * T.INSET, T.TICK_TARGET);
    }
    const lastLabel = x.ticks.length > 0 ? x.ticks[x.ticks.length - 1].label : "";
    mRight = Math.max(T.PAD_R, Math.ceil(textWidth(lastLabel, T.TICK_PX) / 2) + 4);
    const plotHeight = height - mBottom - mTop;
    if (plotHeight < T.MIN_PLOT_H) height += T.MIN_PLOT_H - plotHeight;
    rects.push({
      id: null,
      label: null,
      rect: { x0: mLeft, y0: mTop, x1: T.CANVAS_W - mRight, y1: height - mBottom },
      xLabels: true,
      yLabels: true,
    });
  }

  const insetBottom = extents.baseline && y.lo === 0 ? 0 : T.INSET;
  const groups: Groups = { grid: [], refs: [], marks: [], axes: [], text: [...header.text], legend: null };
  const targets: HitTarget[] = [];

  for (const panel of rects) {
    const xs = xScale(x, panel.rect);
    const ys = yScale(y, panel.rect, insetBottom);
    const frame = drawFrame(panel.rect, x, y, xs, ys, tokens, {
      xLabels: panel.xLabels,
      yLabels: panel.yLabels,
      horizontalGrid: true,
      verticalGrid: false,
      xTickMarks: true,
      yTickMarks: true,
    });
    groups.grid.push(...frame.grid);
    groups.axes.push(...frame.axes);
    groups.text.push(...frame.text);
    groups.refs.push(...drawRefLines(spec, panel.rect, x, y, xs, ys));
    if (panel.label !== null) {
      groups.text.push(
        el(
          "text",
          {
            class: "rs-facet",
            x: panel.rect.x0,
            y: panel.rect.y0 - 7,
            "font-size": T.FACET_PX,
            "font-weight": 700,
            fill: tokens.ink,
          },
          ellipsizeToWidth(panel.label, T.FACET_PX, panel.rect.x1 - panel.rect.x0, true),
        ),
      );
    }
    const ctx: MarkContext = {
      rect: panel.rect,
      xs,
      ys,
      tokens,
      panel: panel.id,
      xName: spec.x_title ?? "x",
      yName: spec.y_title ?? "y",
      metadata: spec.metadata,
      dots,
    };
    spec.layers.forEach((layer, index) => {
      // In a by() graph a layer without a panel is drawn in every panel.
      if (isGrid && layer.panel !== null && layer.panel !== panel.id) return;
      groups.marks.push(...drawLayer(layer, index, paints[index], ctx, targets));
    });
  }

  const first = rects[0].rect;
  const last = rects[rects.length - 1].rect;
  const area: PlotRect = isGrid
    ? { x0: first.x0, y0: first.y0, x1: T.CANVAS_W - mRight, y1: height - mBottom }
    : first;
  groups.text.push(...axisTitles(spec, tokens, area, (isGrid ? height - mBottom : last.y1) + 41));
  groups.text.push(...noteText(spec, tokens, isGrid ? height - mBottom : last.y1));
  if (legend) {
    const top = legendBottom ? height - T.PAD_B - legend.height : (header.legendTop ?? T.PAD_T);
    groups.legend = drawLegend(legend, top, tokens);
  }

  return {
    width: T.CANVAS_W,
    height,
    root: assemble(spec, tokens, height, groups),
    targets,
    panels: rects.map((panel) => panel.rect),
    label: describePlot(spec),
  };
}

// -------------------------------------------------------------------------------------------
// Coefficient plots (§5.9)
// -------------------------------------------------------------------------------------------

type CoefLayer = Extract<PlotLayer, { type: "coefplot" }>;

interface CoefRow {
  kind: "header" | "term";
  equation: string | null;
  term: string;
  label: string;
}

function coefRows(models: CoefLayer[]): CoefRow[] {
  const rows: CoefRow[] = [];
  const seen = new Set<string>();
  const equations = new Set<string>();
  for (const model of models) {
    for (const entry of model.entries ?? []) equations.add(entry.equation ?? "");
  }
  const multiEquation = equations.size > 1;
  let currentEquation: string | null | undefined;
  const ordered: CoefEntry[] = [];
  for (const model of models) {
    for (const entry of model.entries ?? []) {
      const key = `${entry.equation ?? ""}\u0000${entry.term}`;
      if (seen.has(key)) continue;
      seen.add(key);
      ordered.push(entry);
    }
  }
  // Keep the terms of one equation together, in first-appearance order.
  const byEquation = new Map<string, CoefEntry[]>();
  for (const entry of ordered) {
    const key = entry.equation ?? "";
    byEquation.set(key, [...(byEquation.get(key) ?? []), entry]);
  }
  for (const [equation, entries] of byEquation) {
    if (multiEquation && equation !== currentEquation) {
      rows.push({ kind: "header", equation, term: "", label: equation || "(main)" });
      currentEquation = equation;
    }
    for (const entry of entries) {
      rows.push({ kind: "term", equation: entry.equation, term: entry.term, label: entry.term });
    }
  }
  return rows;
}

function renderCoefplot(spec: PlotSpec, tokens: FigureTokens, paints: Paint[]): RenderedPlot {
  const indexed = spec.layers
    .map((layer, index) => ({ layer, index }))
    .filter((item): item is { layer: CoefLayer; index: number } => item.layer.type === "coefplot");
  const models = indexed.map((item) => item.layer);
  const K = models.length;
  const horizontal = models[0].horizontal ?? spec.orientation === "horizontal";
  const rows = coefRows(models);
  const terms = rows.filter((row) => row.kind === "term");

  const legend = layoutLegend(legendEntries(spec, paints));
  const legendBottom = legendAtBottom(spec);
  const header = headerBlock(spec, tokens, legend, !legendBottom);
  const mTop = header.plotTop;

  // Estimate axis: min lower bound to max upper bound across models.
  const extent: Extent = { lo: Number.POSITIVE_INFINITY, hi: Number.NEGATIVE_INFINITY };
  for (const model of models) {
    for (const entry of model.entries ?? []) grow(extent, entry.estimate, entry.ci_low, entry.ci_high);
  }
  const estimate = resolveAxis(
    horizontal ? spec.x_axis : spec.y_axis,
    extent,
    horizontal ? spec.x_range : spec.y_range,
    (horizontal ? spec.x_ticks : spec.y_ticks) ?? [],
    false,
    T.TICK_TARGET,
  );

  const groups: Groups = { grid: [], refs: [], marks: [], axes: [], text: [...header.text], legend: null };
  const targets: HitTarget[] = [];
  const noAxis: Axis = { lo: 0, hi: 1, ticks: [], log: false };
  const levelName = (model: CoefLayer) => `${formatValue(model.level)}% CI`;

  const drawModels = (
    place: (row: number, value: number, offset: number) => { x: number; y: number },
    rowOf: Map<string, number>,
    band: number,
  ) => {
    const d = clamp((0.62 * band) / K, 5, 9);
    indexed.forEach(({ layer, index }, k) => {
      const paint = paints[index];
      const offset = K === 1 ? 0 : (k - (K - 1) / 2) * d;
      const ciLines: SvgNode[] = [];
      const points: SvgNode[] = [];
      for (const entry of layer.entries ?? []) {
        const row = rowOf.get(`${entry.equation ?? ""}\u0000${entry.term}`);
        if (row === undefined || !finite(entry.estimate)) continue;
        const point = place(row, entry.estimate, offset);
        // No interval (`noci`, or no standard error): the point is drawn without a whisker.
        const interval: [number, number] | null =
          finite(entry.ci_low) && finite(entry.ci_high) ? [entry.ci_low, entry.ci_high] : null;
        if (interval) {
          const low = place(row, interval[0], offset);
          const high = place(row, interval[1], offset);
          ciLines.push(el("line", { x1: low.x, y1: low.y, x2: high.x, y2: high.y }));
        }
        points.push(el("circle", { cx: point.x, cy: point.y, r: T.COEF_R }));
        targets.push({
          layer: index,
          panel: null,
          x: point.x,
          y: point.y,
          radius: T.COEF_R,
          color: paint.color,
          title: K > 1 ? (layer.label ?? layer.model) : entry.term,
          rows: [
            ...(K > 1 ? ([["term", entry.term]] as Array<[string, string]>) : []),
            ["estimate", formatValue(entry.estimate)],
            ["std. err.", finite(entry.se) ? formatValue(entry.se) : "unavailable"],
            ...(interval
              ? ([
                  [levelName(layer), `[${formatValue(interval[0])}, ${formatValue(interval[1])}]`],
                ] as Array<[string, string]>)
              : []),
          ],
        });
      }
      groups.marks.push(
        el("g", { class: "rs-layer rs-coef", "data-layer": index, "data-model": layer.model }, [
          el(
            "g",
            {
              class: "rs-coef-ci",
              stroke: paint.color,
              "stroke-width": T.COEF_CI_W,
              "stroke-linecap": "butt",
            },
            ciLines,
          ),
          el(
            "g",
            {
              class: "rs-coef-points",
              fill: paint.color,
              stroke: tokens.canvas,
              "stroke-width": 1,
            },
            points,
          ),
        ]),
      );
    });
  };

  let height: number;
  let rect: PlotRect;

  if (horizontal) {
    const wTerm = Math.min(
      T.COEF_TERM_MAX_W,
      rows.reduce(
        (max, row) => Math.max(max, textWidth(row.label, T.TICK_PX, row.kind === "header")),
        12,
      ),
    );
    const mLeft = T.PAD_L + wTerm + T.TICK_GAP + T.TICK + 1;
    const band = Math.max(30, 7 * K + 12);
    const mBottom = bottomMargin(spec, legend, legendBottom);
    const bodyHeight = rows.reduce(
      (total, row) => total + (row.kind === "header" ? T.COEF_EQ_HEADER_H : band),
      0,
    );
    const lastLabel = estimate.ticks.length > 0 ? estimate.ticks[estimate.ticks.length - 1].label : "";
    const mRight = Math.max(T.PAD_R, Math.ceil(textWidth(lastLabel, T.TICK_PX) / 2) + 4);
    height = mTop + Math.max(bodyHeight, band) + mBottom;
    rect = { x0: mLeft, y0: mTop, x1: T.CANVAS_W - mRight, y1: height - mBottom };
    const xs = xScale(estimate, rect);

    const frame = drawFrame(rect, estimate, noAxis, xs, () => rect.y1, tokens, {
      xLabels: true,
      yLabels: false,
      horizontalGrid: false,
      verticalGrid: true,
      xTickMarks: true,
      yTickMarks: false,
    });
    groups.grid.push(...frame.grid);
    groups.axes.push(...frame.axes);
    groups.text.push(...frame.text);

    // Row centres: no inset on the term axis, no tick marks.
    const centers: number[] = [];
    const rowOf = new Map<string, number>();
    let cursor = rect.y0;
    rows.forEach((row) => {
      if (row.kind === "header") {
        groups.text.push(
          el(
            "text",
            {
              class: "rs-equation",
              x: rect.x0 - 9,
              y: cursor + T.COEF_EQ_HEADER_H / 2 + 4,
              "text-anchor": "end",
              "font-weight": 700,
              fill: tokens.ink,
            },
            ellipsizeToWidth(row.label, T.TICK_PX, T.COEF_TERM_MAX_W, true),
          ),
        );
        cursor += T.COEF_EQ_HEADER_H;
        return;
      }
      const center = cursor + band / 2;
      rowOf.set(`${row.equation ?? ""}\u0000${row.term}`, centers.length);
      centers.push(center);
      groups.text.push(
        el(
          "text",
          { class: "rs-term", x: rect.x0 - 9, y: center + 4, "text-anchor": "end", fill: tokens.ink },
          ellipsizeToWidth(row.label, T.TICK_PX, T.COEF_TERM_MAX_W),
        ),
      );
      cursor += band;
    });
    drawModels((row, value, offset) => ({ x: xs(value), y: centers[row] + offset }), rowOf, band);

    for (const value of spec.x_lines ?? []) {
      if (!finite(value) || value < estimate.lo || value > estimate.hi) continue;
      const X = Math.floor(xs(value)) + 0.5;
      groups.refs.push(el("line", { class: "rs-xline", x1: X, y1: rect.y0, x2: X, y2: rect.y1 }));
    }
    if (spec.x_title) {
      groups.text.push(
        ...axisTitles({ ...spec, y_title: null }, tokens, rect, rect.y1 + 41),
      );
    }
  } else {
    const n = Math.max(terms.length, 1);
    const wY = clamp(widestLabel(estimate.ticks), 12, 96);
    const mLeft =
      T.PAD_L + (spec.y_title ? T.YTITLE_BOX + T.YTITLE_GAP : 0) + wY + T.TICK_GAP + T.TICK + 1;
    const mRight = T.PAD_R;
    const band = (T.CANVAS_W - mLeft - mRight) / n;
    const wTerm = Math.min(
      T.COEF_TERM_MAX_W,
      terms.reduce((max, row) => Math.max(max, textWidth(row.label, T.TICK_PX)), 0),
    );
    const rotate = wTerm > band - 8;
    const mBottom =
      bottomMargin(spec, legend, legendBottom) +
      (rotate ? Math.min(96, Math.ceil(0.643 * wTerm) + 4) : 0);
    height = T.CANVAS_H;
    if (height - mBottom - mTop < T.MIN_PLOT_H) height = mTop + T.MIN_PLOT_H + mBottom;
    rect = { x0: mLeft, y0: mTop, x1: T.CANVAS_W - mRight, y1: height - mBottom };
    const ys = yScale(estimate, rect, T.INSET);

    const frame = drawFrame(rect, noAxis, estimate, () => rect.x0, ys, tokens, {
      xLabels: false,
      yLabels: true,
      horizontalGrid: true,
      verticalGrid: false,
      xTickMarks: false,
      yTickMarks: true,
    });
    groups.grid.push(...frame.grid);
    groups.axes.push(...frame.axes);
    groups.text.push(...frame.text);

    const rowOf = new Map<string, number>();
    const centers: number[] = [];
    terms.forEach((row, i) => {
      const center = rect.x0 + band * (i + 0.5);
      rowOf.set(`${row.equation ?? ""}\u0000${row.term}`, i);
      centers.push(center);
      const label = ellipsizeToWidth(row.label, T.TICK_PX, T.COEF_TERM_MAX_W);
      groups.text.push(
        el(
          "text",
          rotate
            ? {
                class: "rs-term",
                x: center,
                y: rect.y1 + 19,
                "text-anchor": "end",
                fill: tokens.ink,
                transform: `rotate(-40 ${num(center)} ${num(rect.y1 + 19)})`,
              }
            : { class: "rs-term", x: center, y: rect.y1 + 19, "text-anchor": "middle", fill: tokens.ink },
          label,
        ),
      );
    });
    drawModels((row, value, offset) => ({ x: centers[row] + offset, y: ys(value) }), rowOf, band);

    for (const value of spec.y_lines ?? []) {
      if (!finite(value) || value < estimate.lo || value > estimate.hi) continue;
      const Y = Math.floor(ys(value)) + 0.5;
      groups.refs.push(el("line", { class: "rs-yline", x1: rect.x0, y1: Y, x2: rect.x1, y2: Y }));
    }
    groups.text.push(
      ...axisTitles(spec, tokens, rect, height - bottomMargin(spec, legend, legendBottom) + 41),
    );
  }

  groups.text.push(...noteText(spec, tokens, rect.y1));
  if (legend) {
    const top = legendBottom ? height - T.PAD_B - legend.height : (header.legendTop ?? T.PAD_T);
    groups.legend = drawLegend(legend, top, tokens);
  }
  return {
    width: T.CANVAS_W,
    height,
    root: assemble(spec, tokens, height, groups),
    targets,
    panels: [rect],
    label: describePlot(spec),
  };
}

// -------------------------------------------------------------------------------------------
// Entry points
// -------------------------------------------------------------------------------------------

/**
 * Render `spec` with the tokens of `theme`. The same spec always yields the same tree.
 *
 * In a figure with more than `dotLimit` scatter and connected points these marks come as numbers
 * (`SvgNode.dots`), for a caller that paints them itself. Without a limit, as in every export,
 * each one is a `circle`.
 */
export function renderPlot(
  spec: PlotSpec,
  theme: FigureTheme = "light",
  dotLimit = Number.POSITIVE_INFINITY,
): RenderedPlot {
  const tokens = figureTokens(theme);
  const paints = resolvePaints(spec, tokens);
  const isCoefplot =
    spec.kind === "coefplot" && spec.layers.some((layer) => layer.type === "coefplot");
  return isCoefplot
    ? renderCoefplot(spec, tokens, paints)
    : renderCartesian(spec, tokens, paints, dotLimit);
}

/**
 * The standalone SVG file for `spec`. Exports always use the light tokens, whatever theme the
 * workbench is in, so a saved figure matches what `graph export` writes.
 */
export function plotToSvg(spec: PlotSpec): string {
  return serializeSvg(renderPlot(spec, "light").root);
}

/** True when the spec has layers this renderer can draw. */
export function hasDrawableLayers(spec: PlotSpec): boolean {
  return Array.isArray(spec.layers) && spec.layers.length > 0;
}
