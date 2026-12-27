/**
 * Figure tokens and layout constants (visual spec §1-§4, Appendix A). A figure is a document:
 * the plot card and the exported file are the same drawing, so these values are shared with
 * the kernel's SVG writer and must not drift from it.
 */

export type FigureTheme = "light" | "dark";

export interface FigureTokens {
  canvas: string;
  ink: string;
  ink2: string;
  ink3: string;
  spine: string;
  grid: string;
  refline: string;
  /** `SERIES_PALETTE[0..8]`: fixed order, never reordered. */
  series: readonly string[];
  /** The series colour at 72% over the canvas, stored opaque. */
  tint: readonly string[];
}

/** Light tokens: the in-app light theme and every export. */
export const FIGURE_LIGHT: FigureTokens = {
  canvas: "#FFFFFF",
  ink: "#14181F",
  ink2: "#4A5361",
  ink3: "#667080",
  spine: "#8B93A0",
  grid: "#E4E7EB",
  refline: "#5B6470",
  series: ["#2953B4", "#C55638", "#2BA19D", "#B49100", "#7E3E75", "#325909", "#777DD2", "#303745"],
  tint: ["#6583C9", "#D58570", "#66BBB8", "#C9B047", "#A2749C", "#6B874E", "#9DA1DF", "#6A6F79"],
};

/** Dark tokens: in-app only, never exported. Harmonized with Monograph Dark charcoal. */
export const FIGURE_DARK: FigureTokens = {
  canvas: "#181815",
  ink: "#F2EFE8",
  ink2: "#B5B1A7",
  ink3: "#8E8A80",
  spine: "#737067",
  grid: "#292823",
  refline: "#8E8A80",
  series: ["#5A94EB", "#E34B2B", "#54BDB2", "#DBB632", "#B36EA1", "#5F9424", "#A4A8F7", "#DCD8CE"],
  tint: ["#3D6CB0", "#A64632", "#3F8A84", "#A28723", "#804F75", "#40631B", "#7C7FBA", "#A19E95"],
};

export function figureTokens(theme: FigureTheme): FigureTokens {
  return theme === "dark" ? FIGURE_DARK : FIGURE_LIGHT;
}

/** Number of palette slots; a ninth series reuses `slot mod 8` with a secondary encoding. */
export const SERIES_SLOTS = 8;
/** Graphite: the neutral used by an `rcap` that follows a bar or stands alone. */
export const GRAPHITE_SLOT = 7;

/** Map one of the eight light series hex values back to its slot. */
export function slotOfLightHex(color: string | null | undefined): number | null {
  if (!color) return null;
  const index = FIGURE_LIGHT.series.indexOf(color.toUpperCase());
  return index >= 0 ? index : null;
}

export const FONT_SANS =
  "Helvetica, Arial, 'Liberation Sans', 'Nimbus Sans', 'DejaVu Sans', sans-serif";
export const FONT_MONO =
  "Menlo, Consolas, 'Liberation Mono', 'DejaVu Sans Mono', 'Courier New', monospace";

// Canvas
export const CANVAS_W = 720;
export const CANVAS_H = 450;

// Type
export const TITLE_PX = 15;
export const SUBTITLE_PX = 12;
export const AXIS_TITLE_PX = 12;
export const TICK_PX = 11;
export const FACET_PX = 11;
export const LEGEND_PX = 11;
export const NOTE_PX = 11;

// Layout
export const PAD_L = 16;
export const PAD_R = 20;
export const PAD_T = 16;
export const PAD_B = 12;
export const TITLE_LH = 20;
export const SUB_GAP = 2;
export const SUB_LH = 16;
export const LEG_GAP = 8;
export const LEG_ROW = 16;
export const LEG_ROW_GAP = 4;
export const LEG_KEY_GAP = 6;
export const LEG_ITEM_GAP = 16;
export const LEG_MAX_ROWS = 3;
export const HEAD_GAP = 14;
export const YTITLE_BOX = 16;
export const YTITLE_GAP = 8;
export const TICK = 4;
export const TICK_GAP = 4;
export const XLAB_LH = 14;
export const XTITLE_GAP = 6;
export const XTITLE_LH = 16;
export const NOTE_GAP = 6;
export const NOTE_LH = 14;
export const INSET = 12;
export const MIN_PLOT_H = 120;
export const TICK_TARGET = 6;
export const TICK_TARGET_BY_X = 4;
export const TICK_TARGET_BY_Y = 5;

// by() grid
export const BY_GAP_X = 28;
export const BY_GAP_Y = 12;
export const BY_FACET_H = 20;
export const BY_ASPECT = 0.72;

// Marks
export const LINE_W = 2;
export const AREA_LINE_W = 1.5;
export const AREA_FILL_OPACITY = 0.2;
/** Confidence ribbons (`rarea`, the `lfitci` band): a wash without a stroke. */
export const RIBBON_FILL_OPACITY = 0.16;
export const BAR_WIDTH_RATIO = 0.64;
export const RCAP_W = 1.25;
export const RCAP_HALF_CAP = 4;
export const CONNECTED_R = 3;
export const BINSCATTER_R = 4;
export const COEF_R = 3.5;
export const COEF_CI_W = 1.5;
export const COEF_TERM_MAX_W = 220;
export const COEF_EQ_HEADER_H = 22;
export const REFLINE_DASH = "4 3";
export const OVERFLOW_DASH = "5 3";
/** Scatter tiers: (max points, r, fill-opacity, ring width or null). */
export const SCATTER_TIERS: ReadonlyArray<readonly [number, number, number, number | null]> = [
  [300, 3, 0.8, 0.75],
  [2000, 2.5, 0.6, 0.75],
  [Number.POSITIVE_INFINITY, 1.75, 0.4, null],
];
/** Workbench hover hit radius around markers (not part of exports). */
export const HIT_RADIUS = 12;
