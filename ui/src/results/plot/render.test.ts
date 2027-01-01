import { describe, expect, it } from "vitest";

import type { CoefEntry, Interval, PlotLayer, PlotSpec } from "../../protocol/types";
import { loadFixture, type RpcFixture } from "../../test/fixtures";
import {
  isDrawnSvg,
  plotFileName,
  plotSvgDocument,
  svgSize,
  svgToPngBlob,
} from "./export";
import { binHeight, plotToSvg, renderPlot, type RenderedPlot } from "./render";
import { countTags, findByClass, serializeSvg, type SvgNode } from "./svg";
import { FIGURE_DARK, FIGURE_LIGHT, CANVAS_H, CANVAS_W } from "./tokens";

const fixture = loadFixture<RpcFixture & { round_trip: PlotSpec[]; setup: { plots: PlotSpec[] } }>(
  "plot_spec.json",
);
const kitchenSink = fixture.round_trip[0];
const histogram = fixture.setup.plots[0];

const STYLE = { color: null, marker: null, line_pattern: null, line_width: null, fill_opacity: null };

function spec(overrides: Partial<PlotSpec>): PlotSpec {
  return {
    id: "plot-t",
    kind: "twoway",
    name: null,
    command: "twoway scatter y x",
    title: null,
    subtitle: null,
    note: null,
    x_title: "x",
    y_title: "y",
    x_lines: [],
    y_lines: [],
    x_ticks: [],
    y_ticks: [],
    x_range: null,
    y_range: null,
    x_log: false,
    y_log: false,
    x_axis: null,
    y_axis: null,
    legend: { show: true, labels: [], position: "bottom", rows: null, cols: null },
    by_groups: [],
    panels: [],
    orientation: "vertical",
    layers: [],
    svg: null,
    metadata: {},
    ...overrides,
  };
}

function layer(partial: Record<string, unknown>): PlotLayer {
  return { label: null, panel: null, style: STYLE, palette_slot: null, ...partial } as PlotLayer;
}

function one(root: SvgNode, name: string): SvgNode {
  const found = findByClass(root, name);
  expect(found, `.${name}`).not.toHaveLength(0);
  return found[0];
}

function allText(root: SvgNode): string[] {
  const out: string[] = [];
  const walk = (node: SvgNode) => {
    if (node.tag === "text" && node.text !== undefined) out.push(node.text);
    node.children.forEach(walk);
  };
  walk(root);
  return out;
}

const NON_VALUE = /NaN|null|undefined|Infinity/;

/** Every coordinate in the tree is finite and nothing prints a non-value, in the tree or the file. */
function expectFiniteTree(root: SvgNode): void {
  const walk = (node: SvgNode) => {
    for (const [name, value] of Object.entries(node.attrs)) {
      if (typeof value === "number") {
        expect(Number.isFinite(value), `<${node.tag} ${name}>`).toBe(true);
      } else {
        expect(value, `<${node.tag} ${name}>`).not.toMatch(NON_VALUE);
      }
    }
    if (node.text !== undefined) expect(node.text).not.toMatch(NON_VALUE);
    node.children.forEach(walk);
  };
  walk(root);
  expect(serializeSvg(root)).not.toMatch(NON_VALUE);
}

/** The vertices of a path's `d`, one list per subpath. */
function subpaths(d: unknown): Array<Array<[number, number]>> {
  return String(d)
    .split("M")
    .filter((part) => part.trim().length > 0)
    .map((part) =>
      part
        .replace(/Z/g, "")
        .split("L")
        .map((pair) => pair.trim().split(/\s+/).map(Number) as [number, number]),
    );
}

function expectVertices(actual: Array<[number, number]>, expected: Array<[number, number]>): void {
  expect(actual).toHaveLength(expected.length);
  actual.forEach(([x, y], i) => {
    // Path coordinates are written with two decimals.
    expect(x, `x of vertex ${i}`).toBeCloseTo(expected[i][0], 1);
    expect(y, `y of vertex ${i}`).toBeCloseTo(expected[i][1], 1);
  });
}

/** Kernel-resolved axes over [0, 10] x [0, 10], so a data point has a known position. */
const UNIT_AXES = {
  x_axis: {
    domain: [0, 10] as [number, number],
    ticks: [
      { value: 0, label: "0" },
      { value: 10, label: "10" },
    ],
  },
  y_axis: {
    domain: [0, 10] as [number, number],
    ticks: [
      { value: 0, label: "0" },
      { value: 10, label: "10" },
    ],
  },
};

/** Where (x, y) lands under `UNIT_AXES`: the domain sits one 12 px inset inside the rectangle. */
function at(plot: RenderedPlot, x: number, y: number): [number, number] {
  const [panel] = plot.panels;
  return [
    panel.x0 + 12 + (x / 10) * (panel.x1 - panel.x0 - 24),
    panel.y1 - 12 - (y / 10) * (panel.y1 - panel.y0 - 24),
  ];
}

describe("PlotSpec -> SVG: the histogram fixture", () => {
  const plot = renderPlot(histogram, "light");

  it("draws a 720 x 450 figure in the fixed group order", () => {
    expect(plot.width).toBe(CANVAS_W);
    expect(plot.height).toBe(CANVAS_H);
    expect(plot.root.attrs.viewBox).toBe("0 0 720 450");
    const order = plot.root.children.map((child) => String(child.attrs.class ?? child.tag));
    expect(order).toEqual(["title", "desc", "rs-canvas", "rs-grid", "rs-marks", "rs-axes", "rs-text"]);
    expect(one(plot.root, "rs-canvas").attrs.fill).toBe(FIGURE_LIGHT.canvas);
  });

  it("draws one rect per bin, in the slot-0 tint", () => {
    const bars = one(plot.root, "rs-histogram");
    expect(bars.children).toHaveLength(2);
    expect(bars.attrs.fill).toBe(FIGURE_LIGHT.tint[0]);
    const [first, second] = bars.children;
    expect(Number(first.attrs.height)).toBeGreaterThan(Number(second.attrs.height));
    // 0.75 density is exactly three times 0.25.
    expect(Number(first.attrs.height) / Number(second.attrs.height)).toBeCloseTo(3, 6);
    // Bins share an edge at x = 1.
    expect(Number(first.attrs.x) + Number(first.attrs.width)).toBeCloseTo(Number(second.attrs.x), 6);
  });

  it("honours the kernel-resolved axes verbatim", () => {
    const labels = allText(one(plot.root, "rs-text"));
    // x: 0, 1, 2; y: Stata-formatted .25/.5/.75, which the 1-2-5 fallback would never print.
    expect(labels).toEqual(expect.arrayContaining(["0", "1", "2", ".25", ".5", ".75"]));
    expect(labels).not.toContain("0.25");
    expect(one(plot.root, "rs-grid").children).toHaveLength(4);
  });

  it("titles the axes and omits the legend for a single series", () => {
    expect(one(plot.root, "rs-xtitle").text).toBe("x");
    expect(one(plot.root, "rs-ytitle").text).toBe("Density");
    expect(String(one(plot.root, "rs-ytitle").attrs.transform)).toMatch(/^rotate\(-90 /);
    expect(findByClass(plot.root, "rs-legend")).toHaveLength(0);
  });

  it("exposes each bin as a hover target with its exact bounds", () => {
    expect(plot.targets).toHaveLength(2);
    expect(plot.targets[0].rows).toEqual([
      ["bin", "[0, 1)"],
      ["count", "3"],
      ["density", "0.75"],
      ["fraction", "0.75"],
    ]);
    expect(plot.targets[1].rows[0]).toEqual(["bin", "[1, 2]"]);
    expect(plot.targets[0].rect).toBeDefined();
  });
});

describe("PlotSpec -> SVG: palette slots and themes", () => {
  it("maps palette_slot to the light and the dark series palette", () => {
    const light = renderPlot(kitchenSink, "light");
    const dark = renderPlot(kitchenSink, "dark");
    expect(one(light.root, "rs-canvas").attrs.fill).toBe(FIGURE_LIGHT.canvas);
    expect(one(dark.root, "rs-canvas").attrs.fill).toBe(FIGURE_DARK.canvas);
    for (const [name, slot] of [
      ["rs-scatter", 0],
      ["rs-bar", 2],
      ["rs-rcap", 7],
      ["rs-binscatter", 4],
    ] as const) {
      const lightNode = one(light.root, name);
      const darkNode = one(dark.root, name);
      const attr = name === "rs-scatter" || name === "rs-binscatter" ? "fill" : "stroke";
      expect(lightNode.attrs[attr], `${name} light`).toBe(FIGURE_LIGHT.series[slot]);
      expect(darkNode.attrs[attr], `${name} dark`).toBe(FIGURE_DARK.series[slot]);
    }
    expect(one(light.root, "rs-line").attrs.stroke).toBe(FIGURE_LIGHT.series[1]);
    expect(one(dark.root, "rs-area-fill").attrs.fill).toBe(FIGURE_DARK.series[3]);
  });

  it("never emits a colour the spec carried in a style", () => {
    // The fixture's scatter layer stores a foreign hex; palette_slot wins.
    const svg = serializeSvg(renderPlot(kitchenSink, "light").root);
    expect(svg).not.toContain("#1f77b4");
  });

  it("assigns slots by layer order when the spec has none", () => {
    const plot = renderPlot(
      spec({
        layers: [
          layer({ type: "line", label: "a", points: [[0, 0], [1, 1]] }),
          layer({ type: "line", label: "b", points: [[0, 1], [1, 0]] }),
          layer({ type: "scatter", label: "c", points: [[0, 0.5]] }),
          layer({ type: "lfit", label: "fit", points: [[0, 0], [1, 1]], slope: 1, intercept: 0 }),
          layer({ type: "rcap", label: "ci", intervals: [[0, 0, 1]] }),
        ],
      }),
    );
    const lines = findByClass(plot.root, "rs-line");
    expect(lines.map((node) => node.attrs.stroke)).toEqual([
      FIGURE_LIGHT.series[0],
      FIGURE_LIGHT.series[1],
    ]);
    expect(one(plot.root, "rs-scatter").attrs.fill).toBe(FIGURE_LIGHT.series[2]);
    // A fit line shares its scatter's slot; an rcap that annotates no series is graphite.
    expect(one(plot.root, "rs-lfit").attrs.stroke).toBe(FIGURE_LIGHT.series[2]);
    expect(one(plot.root, "rs-rcap").attrs.stroke).toBe(FIGURE_LIGHT.series[7]);
  });

  it("gives an rcap the slot of the series it annotates", () => {
    const plot = renderPlot(
      spec({
        layers: [
          layer({ type: "line", points: [[0, 0], [1, 1]] }),
          layer({ type: "connected", points: [[0, 1], [1, 0]] }),
          layer({ type: "rcap", intervals: [[0, 0.5, 1.5]] }),
        ],
      }),
    );
    expect(one(plot.root, "rs-rcap").attrs.stroke).toBe(FIGURE_LIGHT.series[1]);
  });
});

describe("PlotSpec -> SVG: every layer type", () => {
  const plot = renderPlot(kitchenSink, "light");

  it("renders the by() grid with one facet per panel", () => {
    expect(plot.panels).toHaveLength(2);
    const facets = findByClass(plot.root, "rs-facet").map((node) => node.text);
    expect(facets).toEqual(["group = 1", "group = 2"]);
    // A layer bound to a panel is drawn once; an unbound layer is drawn in both panels.
    expect(findByClass(plot.root, "rs-scatter")).toHaveLength(1);
    expect(findByClass(plot.root, "rs-line")).toHaveLength(1);
    expect(findByClass(plot.root, "rs-connected")).toHaveLength(2);
    expect(findByClass(plot.root, "rs-bar")).toHaveLength(2);
  });

  it("draws the marks of each layer type", () => {
    expect(one(plot.root, "rs-scatter").children).toHaveLength(2);
    expect(one(plot.root, "rs-connected-markers").children).toHaveLength(2);
    expect(one(plot.root, "rs-bar").children).toHaveLength(2);
    expect(one(plot.root, "rs-rcap").children).toHaveLength(6); // stem + two caps per interval
    expect(one(plot.root, "rs-histogram").children).toHaveLength(2);
    expect(one(plot.root, "rs-binscatter").children).toHaveLength(2);
    expect(one(plot.root, "rs-binscatter-fit").children).toHaveLength(1);
    expect(String(one(plot.root, "rs-line").attrs["stroke-dasharray"])).toBe("5 3");
    expect(one(plot.root, "rs-line").attrs["stroke-width"]).toBe(1.5);
    expect(one(plot.root, "rs-area-fill").attrs["fill-opacity"]).toBe(0.25);
  });

  it("prints the title, subtitle, note and the kernel's x tick labels", () => {
    expect(one(plot.root, "rs-title").text).toBe("Outcome by dose");
    expect(one(plot.root, "rs-subtitle").text).toBe("Pilot sample");
    expect(one(plot.root, "rs-note").text).toBe("Source: fixture");
    expect(one(plot.root, "rs-xtitle").text).toBe("Dose");
    const ticks = findByClass(plot.root, "rs-tick").map((node) => node.text);
    expect(ticks).toEqual(expect.arrayContaining(["0", "2", "4"]));
  });

  it("draws requested reference lines inside the domain", () => {
    const refs = one(plot.root, "rs-refs");
    expect(refs.attrs["stroke-dasharray"]).toBe("4 3");
    expect(findByClass(plot.root, "rs-xline")).toHaveLength(2); // one per panel
  });

  it("puts a bottom legend below the plot with one entry per labelled series", () => {
    const legend = one(plot.root, "rs-legend");
    const labels = findByClass(legend, "rs-legend-label").map((node) => node.text);
    expect(labels).toEqual(["observed", "counts", "95% CI", "fit"]);
    const y = Number(findByClass(legend, "rs-legend-label")[0].attrs.y);
    expect(y).toBeGreaterThan(plot.panels[0].y1);
    expect(plot.root.children[plot.root.children.length - 1]).toBe(legend);
  });

  it("falls back to a linear axis when a log axis has non-positive data", () => {
    // y_log is set but the layers include 0, so the y scale must stay finite.
    for (const target of plot.targets) {
      expect(Number.isFinite(target.x)).toBe(true);
      expect(Number.isFinite(target.y)).toBe(true);
    }
  });

  it("gives hover targets the exact coordinates and interval bounds", () => {
    const scatter = plot.targets.find((target) => target.layer === 0)!;
    expect(scatter.title).toBe("observed");
    expect(scatter.rows).toEqual([
      ["Dose", "1"],
      ["Outcome", "2.5"],
    ]);
    const interval = plot.targets.find((target) => target.layer === 4)!;
    expect(interval.rows).toEqual([
      ["Dose", "1"],
      ["lower", "0.5"],
      ["upper", "1.5"],
    ]);
    const fit = plot.targets.find((target) => target.layer === 6)!;
    expect(fit.rows).toEqual([
      ["slope", "2"],
      ["intercept", "1"],
    ]);
    const line = plot.targets.find((target) => target.layer === 1)!;
    expect(line.crosshair).toBeDefined();
  });
});

describe("PlotSpec -> SVG: axis fallback", () => {
  const scatter = spec({
    layers: [layer({ type: "scatter", points: [[0, 0], [50, 12], [100, 40]], palette_slot: 0 })],
  });

  it("derives 1-2-5 ticks from the tight data domain when no axis is resolved", () => {
    const plot = renderPlot(scatter);
    const labels = findByClass(plot.root, "rs-tick").map((node) => node.text);
    expect(labels).toEqual(expect.arrayContaining(["0", "20", "40", "60", "80", "100"]));
    // Tight domain: the extreme points sit exactly one inset inside the plot rectangle.
    const [panel] = plot.panels;
    const xs = plot.targets.map((target) => target.x);
    expect(Math.min(...xs)).toBeCloseTo(panel.x0 + 12, 6);
    expect(Math.max(...xs)).toBeCloseTo(panel.x1 - 12, 6);
  });

  it("uses a resolved axis instead of the fallback when one is present", () => {
    const plot = renderPlot({
      ...scatter,
      x_axis: {
        domain: [0, 200],
        ticks: [
          { value: 0, label: "none" },
          { value: 200, label: "all" },
        ],
      },
    });
    const labels = findByClass(plot.root, "rs-tick").map((node) => node.text);
    expect(labels).toEqual(expect.arrayContaining(["none", "all"]));
    expect(labels).not.toContain("60");
    expect(labels).not.toContain("100");
    const [panel] = plot.panels;
    const last = plot.targets[plot.targets.length - 1];
    // x = 100 is the middle of the resolved [0, 200] domain.
    expect(last.x).toBeCloseTo((panel.x0 + panel.x1) / 2, 6);
  });

  it("draws a range smaller than any number of decimals can show", () => {
    const tiny = [1, 2, 3].map((x): [number, number] => [x * 1e-120, x * 1e-300]);
    const plot = renderPlot(spec({ layers: [layer({ type: "scatter", points: tiny })] }));
    const labels = findByClass(plot.root, "rs-tick").map((node) => node.text ?? "");
    expect(labels).toEqual(expect.arrayContaining(["1e−120", "2e−120", "1e−300", "2e−300"]));
    expect(plot.targets).toHaveLength(3);
  });

  it("anchors bars and histograms on the baseline", () => {
    const bars = renderPlot(
      spec({ layers: [layer({ type: "bar", bars: [[1, 4], [2, 6]], bar_width: null })] }),
    );
    const [panel] = bars.panels;
    for (const rect of one(bars.root, "rs-bar").children) {
      // Crisp bars sit on the half pixel of the baseline.
      const bottom = Number(rect.attrs.y) + Number(rect.attrs.height);
      expect(Math.abs(bottom - panel.y1)).toBeLessThanOrEqual(0.5);
    }
  });

  it("uses dashed lines and hollow markers past the eighth series", () => {
    const layers = Array.from({ length: 9 }, (_, i) =>
      layer({ type: "line", label: `s${i}`, points: [[0, i], [1, i + 1]] }),
    );
    const plot = renderPlot(spec({ layers }));
    const lines = findByClass(plot.root, "rs-line");
    expect(lines[7].attrs["stroke-dasharray"]).toBeUndefined();
    expect(lines[8].attrs["stroke-dasharray"]).toBe("5 3");
    expect(lines[8].attrs.stroke).toBe(FIGURE_LIGHT.series[0]);
  });
});

describe("PlotSpec -> SVG: coefficient plots", () => {
  const entries = [
    { equation: null, term: "x", estimate: 1.25, se: 0.5, ci_low: 0.27, ci_high: 2.23 },
    { equation: null, term: "z", estimate: -0.5, se: 0.2, ci_low: -0.89, ci_high: -0.11 },
  ];
  const coefplot = spec({
    kind: "coefplot",
    x_title: "Estimate",
    y_title: null,
    x_lines: [0],
    orientation: "horizontal",
    layers: [
      layer({ type: "coefplot", model: ".", horizontal: true, level: 95, entries, palette_slot: 0 }),
    ],
  });

  it("draws an interval and a point per term, with term labels on the left", () => {
    const plot = renderPlot(coefplot);
    expect(one(plot.root, "rs-coef-ci").children).toHaveLength(2);
    expect(one(plot.root, "rs-coef-points").children).toHaveLength(2);
    expect(findByClass(plot.root, "rs-term").map((node) => node.text)).toEqual(["x", "z"]);
    expect(findByClass(plot.root, "rs-xline")).toHaveLength(1);
    const [first, second] = plot.targets;
    expect(first.y).toBeLessThan(second.y);
    expect(first.x).toBeGreaterThan(second.x);
    expect(first.rows).toEqual([
      ["estimate", "1.25"],
      ["std. err.", "0.5"],
      ["95% CI", "[0.27, 2.23]"],
    ]);
  });

  it("dodges models and adds a legend when there are several", () => {
    const plot = renderPlot({
      ...coefplot,
      layers: [
        layer({ type: "coefplot", model: "m1", horizontal: true, level: 95, entries, palette_slot: 0 }),
        layer({ type: "coefplot", model: "m2", horizontal: true, level: 95, entries, palette_slot: 1 }),
      ],
    });
    expect(findByClass(plot.root, "rs-coef")).toHaveLength(2);
    expect(findByClass(plot.root, "rs-legend-label").map((node) => node.text)).toEqual(["m1", "m2"]);
    const [a, b] = [plot.targets[0], plot.targets[2]];
    expect(a.x).toBeCloseTo(b.x, 6);
    expect(a.y).not.toBe(b.y);
  });

  it("supports the vertical orientation", () => {
    const plot = renderPlot({
      ...coefplot,
      orientation: "vertical",
      x_lines: [],
      y_lines: [0],
      layers: [
        layer({ type: "coefplot", model: ".", horizontal: false, level: 90, entries, palette_slot: 0 }),
      ],
    });
    const [first, second] = plot.targets;
    expect(first.x).toBeLessThan(second.x);
    expect(first.y).toBeLessThan(second.y); // 1.25 is above -0.5
    expect(findByClass(plot.root, "rs-yline")).toHaveLength(1);
    expect(first.rows[2][0]).toBe("90% CI");
  });
});

describe("PlotSpec -> SVG: coefficient plots without a standard error or an interval", () => {
  const entry = (term: string, estimate: number, rest: Partial<CoefEntry> = {}): CoefEntry => ({
    equation: null,
    term,
    estimate,
    se: null,
    ci_low: null,
    ci_high: null,
    ...rest,
  });
  // No usable e(V): the kernel sends null for the standard error and for both bounds.
  const bare = [entry("x", 2), entry("z", 5)];
  const coefplot = (entries: CoefEntry[], horizontal = true) =>
    renderPlot(
      spec({
        kind: "coefplot",
        command: "coefplot",
        x_title: horizontal ? "Estimate" : null,
        y_title: horizontal ? null : "Estimate",
        orientation: horizontal ? "horizontal" : "vertical",
        layers: [
          layer({ type: "coefplot", model: ".", horizontal, level: 95, entries, palette_slot: 0 }),
        ],
      }),
    );

  it.each([
    ["horizontal", true],
    ["vertical", false],
  ])("draws every point marker and no whisker (%s)", (_name, horizontal) => {
    const plot = coefplot(bare, horizontal);
    expect(one(plot.root, "rs-coef-ci").children).toHaveLength(0);
    expect(countTags(one(plot.root, "rs-coef"), "line")).toBe(0);
    const points = one(plot.root, "rs-coef-points").children;
    expect(points.map((point) => point.tag)).toEqual(["circle", "circle"]);
    for (const point of points) {
      expect(Number.isFinite(point.attrs.cx)).toBe(true);
      expect(Number.isFinite(point.attrs.cy)).toBe(true);
      expect(point.attrs.r).toBe(3.5);
    }
    expect(one(plot.root, "rs-coef-points").attrs.fill).toBe(FIGURE_LIGHT.series[0]);
    expectFiniteTree(plot.root);
  });

  it("fits the estimate axis to the estimates alone", () => {
    const plot = coefplot(bare);
    const [panel] = plot.panels;
    const xs = plot.targets.map((target) => target.x);
    // A null bound read as a number (0) would pull the domain below the smallest estimate, 2.
    expect(Math.min(...xs)).toBeCloseTo(panel.x0 + 12, 6);
    expect(Math.max(...xs)).toBeCloseTo(panel.x1 - 12, 6);
    const ticks = findByClass(plot.root, "rs-tick").map((node) => Number(node.text));
    expect(ticks.length).toBeGreaterThan(1);
    expect(Math.min(...ticks)).toBe(2);
    expect(Math.max(...ticks)).toBe(5);
  });

  it("reads out an unavailable standard error and no interval", () => {
    const plot = coefplot(bare);
    expect(plot.targets.map((target) => target.rows)).toEqual([
      [
        ["estimate", "2"],
        ["std. err.", "unavailable"],
      ],
      [
        ["estimate", "5"],
        ["std. err.", "unavailable"],
      ],
    ]);
  });

  it("keeps the standard error when only the interval is off (noci)", () => {
    const plot = coefplot([entry("x", 2, { se: 0.5 })]);
    expect(one(plot.root, "rs-coef-ci").children).toHaveLength(0);
    expect(one(plot.root, "rs-coef-points").children).toHaveLength(1);
    expect(plot.targets[0].rows).toEqual([
      ["estimate", "2"],
      ["std. err.", "0.5"],
    ]);
    expectFiniteTree(plot.root);
  });

  it("draws a whisker only for an entry that carries both bounds", () => {
    const plot = coefplot([
      entry("both", 1, { se: 0.5, ci_low: 0, ci_high: 2 }),
      entry("none", 2),
      entry("half", 3, { se: 0.5, ci_high: 4 }),
      // A zero posted in e(V) is a real standard error: a zero-width interval, not a missing one.
      entry("zero", 4, { se: 0, ci_low: 4, ci_high: 4 }),
    ]);
    const whiskers = one(plot.root, "rs-coef-ci").children;
    expect(whiskers).toHaveLength(2);
    expect(one(plot.root, "rs-coef-points").children).toHaveLength(4);
    const [both, none, half, zero] = plot.targets;
    // Each whisker lies on its own term's row.
    expect(whiskers.map((line) => line.attrs.y1)).toEqual([both.y, zero.y]);
    expect(Number(whiskers[0].attrs.x1)).toBeLessThan(both.x);
    expect(Number(whiskers[0].attrs.x2)).toBeGreaterThan(both.x);
    expect(whiskers[1].attrs.x1).toBe(zero.x);
    expect(whiskers[1].attrs.x2).toBe(zero.x);
    expect(both.rows[2]).toEqual(["95% CI", "[0, 2]"]);
    expect(none.rows).toHaveLength(2);
    expect(half.rows).toEqual([
      ["estimate", "3"],
      ["std. err.", "0.5"],
    ]);
    expect(zero.rows).toEqual([
      ["estimate", "4"],
      ["std. err.", "0"],
      ["95% CI", "[4, 4]"],
    ]);
    expectFiniteTree(plot.root);
  });

  it("dodges several models when one of them has no intervals", () => {
    const model = (name: string, entries: CoefEntry[], palette_slot: number) =>
      layer({ type: "coefplot", model: name, horizontal: true, level: 95, entries, palette_slot });
    const plot = renderPlot(
      spec({
        kind: "coefplot",
        orientation: "horizontal",
        layers: [
          model("m1", [entry("x", 2, { se: 0.5, ci_low: 1, ci_high: 3 })], 0),
          model("m2", [entry("x", 2.5)], 1),
        ],
      }),
    );
    const [first, second] = findByClass(plot.root, "rs-coef-ci");
    expect(first.children).toHaveLength(1);
    expect(second.children).toHaveLength(0);
    expect(findByClass(plot.root, "rs-coef-points").map((group) => group.children.length)).toEqual([1, 1]);
    expect(plot.targets[1].rows).toEqual([
      ["term", "x"],
      ["estimate", "2.5"],
      ["std. err.", "unavailable"],
    ]);
    expect(findByClass(plot.root, "rs-legend-label").map((node) => node.text)).toEqual(["m1", "m2"]);
    expectFiniteTree(plot.root);
  });
});

describe("PlotSpec -> SVG: range plots (rarea, rline)", () => {
  const band: Interval[] = [
    [0, 1, 3],
    [5, 2, 6],
    [10, 4, 10],
  ];

  it("fills an rarea as one closed, unstroked ribbon between the y1 and y2 paths", () => {
    const ribbon = spec({
      ...UNIT_AXES,
      layers: [layer({ type: "rarea", intervals: band, palette_slot: 2 })],
    });
    const plot = renderPlot(ribbon);
    const group = one(plot.root, "rs-rarea");
    expect(group.attrs).toEqual({ class: "rs-layer rs-rarea", "data-layer": 0 });
    expect(group.children).toHaveLength(1);
    const fill = one(plot.root, "rs-rarea-fill");
    expect(fill.tag).toBe("path");
    expect(fill.attrs.fill).toBe(FIGURE_LIGHT.series[2]);
    expect(fill.attrs["fill-opacity"]).toBe(0.16);
    expect(fill.attrs.stroke).toBeUndefined();
    expect(String(fill.attrs.d)).toMatch(/^M[^MZ]+Z$/);
    // Along y1 left to right, then back along y2.
    expectVertices(subpaths(fill.attrs.d)[0], [
      at(plot, 0, 1),
      at(plot, 5, 2),
      at(plot, 10, 4),
      at(plot, 10, 10),
      at(plot, 5, 6),
      at(plot, 0, 3),
    ]);
    expectFiniteTree(plot.root);
    expect(one(renderPlot(ribbon, "dark").root, "rs-rarea-fill").attrs.fill).toBe(
      FIGURE_DARK.series[2],
    );
  });

  it("strokes an rline as the y1 path and the y2 path", () => {
    const plot = renderPlot(
      spec({
        ...UNIT_AXES,
        layers: [layer({ type: "rline", intervals: band, palette_slot: 1 })],
      }),
    );
    const group = one(plot.root, "rs-rline");
    expect(group.attrs).toEqual({
      class: "rs-layer rs-rline",
      "data-layer": 0,
      fill: "none",
      stroke: FIGURE_LIGHT.series[1],
      "stroke-width": 1.5,
      "stroke-linejoin": "round",
      "stroke-linecap": "round",
    });
    expect(group.children.map((child) => child.tag)).toEqual(["path", "path"]);
    const [y1, y2] = group.children.map((child) => String(child.attrs.d));
    expect(y1).not.toContain("Z");
    expect(y2).not.toContain("Z");
    expectVertices(subpaths(y1)[0], [at(plot, 0, 1), at(plot, 5, 2), at(plot, 10, 4)]);
    expectVertices(subpaths(y2)[0], [at(plot, 0, 3), at(plot, 5, 6), at(plot, 10, 10)]);
    expectFiniteTree(plot.root);
  });

  it("dashes an rline that carries a line pattern", () => {
    const plot = renderPlot(
      spec({
        layers: [
          layer({
            type: "rline",
            intervals: band,
            palette_slot: 0,
            style: { ...STYLE, line_pattern: "dash" },
          }),
        ],
      }),
    );
    expect(one(plot.root, "rs-rline").attrs["stroke-dasharray"]).toBe("5 3");
  });

  it.each(["rarea", "rline"])("fits the unresolved axes to both bounds of an %s", (type) => {
    const plot = renderPlot(
      spec({
        layers: [
          layer({
            type,
            intervals: [
              [2, 5, 9],
              [4, 1, 7],
            ],
          }),
        ],
      }),
    );
    const [panel] = plot.panels;
    const xs = plot.targets.map((target) => target.x);
    const ys = plot.targets.map((target) => target.y);
    // Tight domain: x in [2, 4], y from the lowest y1 (1) to the highest y2 (9).
    expect(Math.min(...xs)).toBeCloseTo(panel.x0 + 12, 6);
    expect(Math.max(...xs)).toBeCloseTo(panel.x1 - 12, 6);
    expect(Math.min(...ys)).toBeCloseTo(panel.y0 + 12, 6);
    expect(Math.max(...ys)).toBeCloseTo(panel.y1 - 12, 6);
    expectFiniteTree(plot.root);
  });

  it("reads out the interval from either bound, lower before upper", () => {
    const plot = renderPlot(
      spec({
        ...UNIT_AXES,
        x_title: "Dose",
        layers: [
          // y1 above y2 at the second x: the readout still orders the bounds.
          layer({
            type: "rarea",
            label: "range",
            intervals: [
              [0, 1, 3],
              [10, 8, 4],
            ],
            palette_slot: 3,
          }),
        ],
      }),
    );
    expect(plot.targets).toHaveLength(4);
    const [low0, high0, y1Late, y2Late] = plot.targets;
    expect([low0.x, low0.y]).toEqual(at(plot, 0, 1));
    expect([high0.x, high0.y]).toEqual(at(plot, 0, 3));
    expect(low0.rows).toEqual([
      ["Dose", "0"],
      ["lower", "1"],
      ["upper", "3"],
    ]);
    expect(high0.rows).toEqual(low0.rows);
    expect(y1Late.rows).toEqual([
      ["Dose", "10"],
      ["lower", "4"],
      ["upper", "8"],
    ]);
    expect(y2Late.rows).toEqual(y1Late.rows);
    for (const target of plot.targets) {
      expect(target).toMatchObject({ layer: 0, title: "range", color: FIGURE_LIGHT.series[3] });
      expect(target.crosshair).toBeDefined();
      expect(target.rect).toBeUndefined();
    }
  });

  it("breaks the ribbon and the lines where the kernel marks a gap", () => {
    const gapped: Interval[] = [
      [0, 1, 3],
      [2, 2, 4],
      [6, 3, 6],
      [8, 4, 8],
      [10, 5, 9],
    ];
    const plot = renderPlot(
      spec({
        ...UNIT_AXES,
        layers: [
          layer({ type: "rarea", intervals: gapped, palette_slot: 0 }),
          layer({ type: "rline", intervals: gapped, palette_slot: 1 }),
        ],
        // A missing value between x = 2 and x = 6, recorded per layer index.
        metadata: { subpath_starts: { "0": [2], "1": [2] } },
      }),
    );
    const ribbon = String(one(plot.root, "rs-rarea-fill").attrs.d);
    expect(ribbon.match(/Z/g)).toHaveLength(2);
    const polygons = subpaths(ribbon);
    expect(polygons.map((polygon) => polygon.length)).toEqual([4, 6]);
    expectVertices(polygons[0], [at(plot, 0, 1), at(plot, 2, 2), at(plot, 2, 4), at(plot, 0, 3)]);
    for (const path of one(plot.root, "rs-rline").children) {
      expect(subpaths(path.attrs.d).map((run) => run.length)).toEqual([2, 3]);
    }
    expectFiniteTree(plot.root);
  });

  it.each([
    ["no interval", [] as Interval[]],
    ["a single interval", [[5, 2, 6]] as Interval[]],
  ])("draws no ribbon and no line for %s", (_name, intervals) => {
    const plot = renderPlot(
      spec({
        layers: [
          layer({ type: "rarea", label: "band", intervals, palette_slot: 0 }),
          layer({ type: "rline", label: "range", intervals, palette_slot: 1 }),
        ],
      }),
    );
    // The layer groups stay (one per layer), empty: a lone point spans neither an area nor a line.
    expect(one(plot.root, "rs-rarea").children).toHaveLength(0);
    expect(one(plot.root, "rs-rline").children).toHaveLength(0);
    expect(countTags(one(plot.root, "rs-marks"), "path")).toBe(0);
    expect(plot.targets).toHaveLength(0);
    // The frame is still drawn on a finite domain.
    expect(one(plot.root, "rs-axes").children.length).toBeGreaterThanOrEqual(2);
    expect(findByClass(plot.root, "rs-tick").length).toBeGreaterThan(0);
    expectFiniteTree(plot.root);
  });

  it("skips a one-point run between two gaps", () => {
    const plot = renderPlot(
      spec({
        ...UNIT_AXES,
        layers: [
          layer({
            type: "rarea",
            intervals: [
              [0, 1, 3],
              [2, 2, 4],
              [5, 3, 5],
              [8, 4, 8],
              [10, 5, 9],
            ],
            palette_slot: 0,
          }),
        ],
        metadata: { subpath_starts: { "0": [2, 3] } },
      }),
    );
    expect(subpaths(one(plot.root, "rs-rarea-fill").attrs.d).map((run) => run.length)).toEqual([4, 4]);
    // The isolated x = 5 is neither drawn nor hoverable.
    expect(plot.targets.map((target) => target.rows[0][1])).not.toContain("5");
    expect(plot.targets).toHaveLength(8);
  });

  it("keys an rarea with a translucent swatch and an rline with a line", () => {
    const plot = renderPlot(
      spec({
        layers: [
          layer({ type: "rarea", label: "band", intervals: band, palette_slot: 0 }),
          layer({ type: "rline", label: "range", intervals: band, palette_slot: 1 }),
        ],
      }),
    );
    const [swatch, line] = findByClass(plot.root, "rs-legend-item");
    expect(swatch.children.map((child) => child.tag)).toEqual(["rect", "text"]);
    expect(swatch.children[0].attrs).toMatchObject({
      width: 12,
      height: 10,
      fill: FIGURE_LIGHT.series[0],
      "fill-opacity": 0.16,
    });
    expect(swatch.children[0].attrs.stroke).toBeUndefined();
    expect(swatch.children[1].text).toBe("band");
    expect(line.children.map((child) => child.tag)).toEqual(["line", "text"]);
    expect(line.children[0].attrs.stroke).toBe(FIGURE_LIGHT.series[1]);
    expect(line.children[1].text).toBe("range");
  });

  it("draws a range layer only in its own by() panel", () => {
    const panels = [
      { id: "g1", label: "group = 1", by_values: ["1"] },
      { id: "g2", label: "group = 2", by_values: ["2"] },
    ];
    const plot = renderPlot(
      spec({
        by_groups: ["group"],
        panels,
        layers: [
          layer({ type: "rarea", intervals: band, panel: "g1", palette_slot: 0 }),
          layer({ type: "rarea", intervals: band, panel: "g2", palette_slot: 0 }),
          layer({ type: "rline", intervals: band, panel: "g2", palette_slot: 1 }),
        ],
      }),
    );
    expect(findByClass(plot.root, "rs-rarea-fill")).toHaveLength(2);
    expect(findByClass(plot.root, "rs-rline")).toHaveLength(1);
    const [left, right] = plot.panels;
    const ribbons = findByClass(plot.root, "rs-rarea-fill").map((path) => subpaths(path.attrs.d)[0]);
    expect(ribbons[0].every(([x]) => x >= left.x0 && x <= left.x1)).toBe(true);
    expect(ribbons[1].every(([x]) => x >= right.x0 && x <= right.x1)).toBe(true);
    expect(plot.targets.filter((target) => target.layer === 2).every((t) => t.panel === "g2")).toBe(true);
    expectFiniteTree(plot.root);
  });
});

describe("PlotSpec -> SVG: twoway lfitci (rarea + lfit)", () => {
  // `twoway scatter y x || lfitci y x`: the band and the fit line carry their scatter's slot.
  const ci: Interval[] = [
    [0, 0.5, 3.5],
    [5, 3.5, 5.5],
    [10, 5.5, 8.5],
  ];
  const lfitci = spec({
    ...UNIT_AXES,
    command: "twoway scatter y x || lfitci y x",
    layers: [
      layer({ type: "scatter", label: "y", points: [[0, 2.5], [5, 3.5], [10, 7.5]], palette_slot: 0 }),
      layer({ type: "rarea", label: "95% CI", intervals: ci, palette_slot: 0 }),
      layer({
        type: "lfit",
        label: "Fitted values",
        points: [[0, 2], [10, 7]],
        slope: 0.5,
        intercept: 2,
        palette_slot: 0,
      }),
    ],
  });
  const plot = renderPlot(lfitci);

  it("draws the ribbon directly beneath its fit line, in the same colour", () => {
    const marks = one(plot.root, "rs-marks").children.map((child) => child.attrs.class);
    expect(marks).toEqual(["rs-layer rs-scatter", "rs-layer rs-rarea", "rs-layer rs-lfit"]);
    const ribbon = one(plot.root, "rs-rarea-fill");
    const fit = one(plot.root, "rs-lfit");
    expect(ribbon.attrs.fill).toBe(FIGURE_LIGHT.series[0]);
    expect(ribbon.attrs["fill-opacity"]).toBe(0.16);
    expect(ribbon.attrs.stroke).toBeUndefined();
    expect(fit.attrs.stroke).toBe(FIGURE_LIGHT.series[0]);
    expect(fit.attrs["stroke-width"]).toBe(2);
    expect(fit.children).toHaveLength(1);
  });

  it("encloses the fit line in the band", () => {
    const polygon = subpaths(one(plot.root, "rs-rarea-fill").attrs.d)[0];
    const [start, end] = subpaths(one(plot.root, "rs-lfit").children[0].attrs.d)[0];
    expectVertices([start, end], [at(plot, 0, 2), at(plot, 10, 7)]);
    // Pixel y grows downwards: lower bound below, upper bound above, at both ends.
    expect(polygon[0][1]).toBeGreaterThan(start[1]);
    expect(polygon[5][1]).toBeLessThan(start[1]);
    expect(polygon[2][1]).toBeGreaterThan(end[1]);
    expect(polygon[3][1]).toBeLessThan(end[1]);
  });

  it("lists the scatter, the band and the fit in the legend, each with its own key", () => {
    const items = findByClass(plot.root, "rs-legend-item");
    expect(items.map((item) => item.children[item.children.length - 1].text)).toEqual([
      "y",
      "95% CI",
      "Fitted values",
    ]);
    expect(items.map((item) => item.children[0].tag)).toEqual(["circle", "rect", "line"]);
    expect(items[1].children[0].attrs["fill-opacity"]).toBe(0.16);
  });

  it("reads out the interval at each x and keeps the fit's own readout", () => {
    const band = plot.targets.filter((target) => target.layer === 1);
    expect(band).toHaveLength(6);
    expect(band[0].title).toBe("95% CI");
    expect(band[0].rows).toEqual([
      ["x", "0"],
      ["lower", "0.5"],
      ["upper", "3.5"],
    ]);
    expect(plot.targets.find((target) => target.layer === 2)!.rows).toEqual([
      ["slope", "0.5"],
      ["intercept", "2"],
    ]);
    expect(plot.targets.filter((target) => target.layer === 0)).toHaveLength(3);
  });

  it("draws ciplot(rline) as two bound lines around the fit", () => {
    const lines = renderPlot({
      ...lfitci,
      layers: [layer({ type: "rline", label: "95% CI", intervals: ci, palette_slot: 0 }), lfitci.layers[2]],
    });
    expect(one(lines.root, "rs-rline").children).toHaveLength(2);
    expect(one(lines.root, "rs-rline").attrs.stroke).toBe(one(lines.root, "rs-lfit").attrs.stroke);
    expect(findByClass(lines.root, "rs-rarea")).toHaveLength(0);
    expectFiniteTree(lines.root);
  });

  it("exports a standalone SVG with the ribbon and no non-values", () => {
    const svg = plotToSvg(lfitci);
    expect(svg).toContain('<path class="rs-rarea-fill" d="M');
    expect(svg).toContain('fill-opacity="0.16"');
    expect(svg).not.toMatch(NON_VALUE);
    expect(svg).not.toMatch(/<style|<defs|<clipPath|<filter|linearGradient|\sid="/);
    expectFiniteTree(plot.root);
  });
});

describe("standalone SVG output", () => {
  it("is deterministic, self-contained and free of styles, defs and ids", () => {
    const first = plotToSvg(kitchenSink);
    expect(plotToSvg(kitchenSink)).toBe(first);
    expect(first.startsWith('<?xml version="1.0" encoding="UTF-8"?>\n<svg xmlns=')).toBe(true);
    expect(first.endsWith("</svg>\n")).toBe(true);
    expect(first).not.toMatch(/<style|<defs|<clipPath|<filter|linearGradient|\sid="/);
    expect(first).not.toMatch(/NaN|Infinity|undefined/);
    expect(first).toContain("<title>Outcome by dose</title>");
  });

  it("always exports with the light tokens", () => {
    expect(plotToSvg(histogram)).toContain(`fill="${FIGURE_LIGHT.canvas}"`);
    expect(plotToSvg(histogram)).not.toContain(FIGURE_DARK.canvas);
  });

  it("escapes text", () => {
    const svg = plotToSvg(
      spec({
        title: 'Wage & "tenure" <1990>',
        layers: [layer({ type: "scatter", points: [[0, 0], [1, 1]] })],
      }),
    );
    expect(svg).toContain("Wage &amp; &quot;tenure&quot; &lt;1990&gt;");
  });

  it("counts elements for the smoke checks an end-to-end test can make", () => {
    const plot = renderPlot(histogram);
    expect(countTags(plot.root, "svg")).toBe(1);
    expect(countTags(plot.root, "rect")).toBe(3); // canvas + two bins
  });

  it("scales histogram bars by the requested statistic", () => {
    const bin = { start: 0, end: 1, count: 3, density: 0.75, fraction: 0.25 };
    expect(binHeight(bin, "frequency")).toBe(3);
    expect(binHeight(bin, "fraction")).toBe(0.25);
    expect(binHeight(bin, "percent")).toBe(25);
    expect(binHeight(bin, "density")).toBe(0.75);
  });
});

describe("plot downloads", () => {
  it("recognizes an empty kernel SVG stub and renders the spec itself", () => {
    expect(isDrawnSvg(histogram.svg)).toBe(false);
    const doc = plotSvgDocument(histogram)!;
    expect(doc.source).toBe("renderer");
    expect(doc.width).toBe(720);
    expect(doc.height).toBe(450);
    expect(doc.text).toContain('class="rs-layer rs-histogram"');
  });

  it("prefers the kernel's graph-export SVG when it has content", () => {
    const svg = '<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 400 300"><rect width="400" height="300"/></svg>';
    const doc = plotSvgDocument({ ...histogram, svg })!;
    expect(doc).toMatchObject({ source: "kernel", text: svg, width: 400, height: 300 });
  });

  it("has nothing to download for a spec with neither layers nor SVG", () => {
    expect(plotSvgDocument(spec({ layers: [], svg: null }))).toBeNull();
  });

  it("reads sizes from width/height or the viewBox", () => {
    expect(svgSize('<svg width="640" height="480">')).toEqual({ width: 640, height: 480 });
    expect(svgSize('<svg viewBox="0 0 300 200">')).toEqual({ width: 300, height: 200 });
    expect(svgSize("<svg>")).toEqual({ width: 720, height: 450 });
  });

  it("names files after the graph", () => {
    expect(plotFileName({ id: "plot-3", name: null }, "svg")).toBe("plot-3.svg");
    expect(plotFileName({ id: "plot-3", name: "Fig 1: wages/tenure" }, "png")).toBe(
      "Fig-1-wages-tenure.png",
    );
  });

  it("rasterizes to PNG on a canvas at twice the SVG size", async () => {
    const drawn: number[][] = [];
    const canvas = {
      width: 0,
      height: 0,
      getContext: () => ({
        drawImage: (_image: unknown, ...rest: number[]) => {
          drawn.push(rest);
        },
      }),
      toBlob: (callback: (blob: Blob | null) => void, type: string) => {
        callback(new Blob(["png"], { type }));
      },
    };
    const image: Record<string, unknown> = {};
    Object.defineProperty(image, "src", {
      set(value: string) {
        expect(value.startsWith("data:image/svg+xml;charset=utf-8,")).toBe(true);
        queueMicrotask(() => (image.onload as () => void)());
      },
    });
    const blob = await svgToPngBlob(plotSvgDocument(histogram)!, 2, {
      createImage: () => image as unknown as HTMLImageElement,
      createCanvas: () => canvas as unknown as HTMLCanvasElement,
    });
    expect(blob.type).toBe("image/png");
    expect([canvas.width, canvas.height]).toEqual([1440, 900]);
    expect(drawn).toEqual([[0, 0, 1440, 900]]);
  });
});
