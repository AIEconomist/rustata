import { act, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";

import { ResolvedThemeContext } from "../lib/browser";
import type { PlotSpec } from "../protocol/types";
import { fixturePlot, kitchenSinkPlot } from "../test/session";
import { TESTIDS } from "../testids";
import { PlotCard } from "./PlotCard";
import { findTarget } from "./plot/hit";
import { renderPlot, type HitTarget } from "./plot/render";
import { CANVAS_H, CANVAS_W, FIGURE_DARK, FIGURE_LIGHT, HIT_RADIUS } from "./plot/tokens";

function show(spec: PlotSpec, theme: "light" | "dark" = "light") {
  return render(
    <ResolvedThemeContext.Provider value={theme}>
      <PlotCard spec={spec} />
    </ResolvedThemeContext.Provider>,
  );
}

/** Give the SVG a layout box (jsdom has none): `scale` screen pixels per viewBox unit. */
function layout(svg: Element, scale = 1) {
  svg.getBoundingClientRect = () =>
    ({
      left: 0,
      top: 0,
      x: 0,
      y: 0,
      width: CANVAS_W * scale,
      height: CANVAS_H * scale,
      right: CANVAS_W * scale,
      bottom: CANVAS_H * scale,
      toJSON() {},
    }) as DOMRect;
}

function hover(svg: Element, target: HitTarget, scale = 1) {
  const y = target.rect ? target.rect.y + target.rect.height / 2 : target.y;
  const x = target.rect ? target.rect.x + target.rect.width / 2 : target.x;
  fireEvent.pointerMove(svg, { clientX: x * scale, clientY: y * scale });
}

afterEach(() => {
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
});

describe("plot card", () => {
  it("draws the PlotSpec as a responsive SVG", () => {
    show(fixturePlot());
    const card = screen.getByTestId(TESTIDS.plotCard);
    expect(card).toHaveAttribute("data-plot-id", "plot-1");
    expect(card).toHaveAttribute("data-plot-kind", "histogram");
    expect(card).toHaveTextContent("histogram x, bin(2)");

    const svg = screen.getByTestId(TESTIDS.plotCardSvg);
    expect(svg.tagName.toLowerCase()).toBe("svg");
    expect(svg).toHaveAttribute("viewBox", `0 0 ${CANVAS_W} ${CANVAS_H}`);
    // Responsive: the viewBox scales to the card, no fixed pixel height.
    expect(svg).toHaveAttribute("width", "100%");
    expect(svg).not.toHaveAttribute("height");
    expect(svg).toHaveStyle({ width: "100%", height: "auto" });
    expect(svg).toHaveAttribute("role", "img");

    // Two bins, filled with the tint of the first series colour.
    const layer = svg.querySelector("g.rs-histogram")!;
    expect(layer).toHaveAttribute("fill", FIGURE_LIGHT.tint[0]);
    expect(layer).toHaveAttribute("data-layer", "0");
    expect(layer.querySelectorAll("rect")).toHaveLength(2);
    // The kernel's ticks are honoured verbatim (Stata's `.25`, not `0.25`).
    const labels = [...svg.querySelectorAll("text")].map((node) => node.textContent);
    expect(labels).toEqual(expect.arrayContaining(["0", "1", "2", ".25", ".5", ".75", "Density", "x"]));
  });

  it("maps palette slots onto the light and the dark palette", () => {
    const spec = kitchenSinkPlot();
    const light = show(spec, "light");
    const lightSvg = screen.getByTestId(TESTIDS.plotCardSvg);
    expect(lightSvg).toHaveAttribute("data-theme", "light");
    const lightDots = lightSvg.querySelector("g.rs-scatter")!;
    // The spec's own `style.color` (#1f77b4) is a Stata default: the slot decides.
    expect(lightDots).toHaveAttribute("fill", FIGURE_LIGHT.series[0]);
    expect(lightDots.querySelectorAll("circle").length).toBeGreaterThan(0);
    expect(lightSvg.querySelector("rect.rs-canvas")).toHaveAttribute("fill", FIGURE_LIGHT.canvas);
    light.unmount();

    show(spec, "dark");
    const darkSvg = screen.getByTestId(TESTIDS.plotCardSvg);
    expect(darkSvg).toHaveAttribute("data-theme", "dark");
    expect(darkSvg.querySelector("g.rs-scatter")).toHaveAttribute("fill", FIGURE_DARK.series[0]);
    expect(darkSvg.querySelector("rect.rs-canvas")).toHaveAttribute("fill", FIGURE_DARK.canvas);
    expect(FIGURE_DARK.series[0]).not.toBe(FIGURE_LIGHT.series[0]);

    // Every layer type of the fixture is drawn, in both by() panels.
    for (const layer of ["scatter", "line", "connected", "bar", "rcap", "area", "lfit", "histogram"]) {
      expect(darkSvg.querySelector(`g.rs-${layer}`), layer).not.toBeNull();
    }
    expect(darkSvg).toHaveTextContent("group = 1");
    expect(darkSvg).toHaveTextContent("group = 2");
    expect(darkSvg).toHaveTextContent("Outcome by dose");
  });

  it("reads out exact values under the pointer", () => {
    const spec = kitchenSinkPlot();
    show(spec);
    const svg = screen.getByTestId(TESTIDS.plotCardSvg);
    layout(svg);
    const plot = renderPlot(spec, "light");
    // Layer 0 of the fixture is the scatter series labelled "observed".
    const point = plot.targets.find((target) => target.layer === 0)!;

    expect(screen.queryByTestId(TESTIDS.plotTooltip)).toBeNull();
    hover(svg, point);
    const tooltip = screen.getByTestId(TESTIDS.plotTooltip);
    expect(tooltip).toHaveAttribute("data-layer", "0");
    expect(tooltip).toHaveAttribute("role", "tooltip");
    expect(tooltip).toHaveTextContent("observed");
    for (const [name, value] of point.rows) {
      expect(within(tooltip).getByText(name)).toBeInTheDocument();
      expect(tooltip).toHaveTextContent(value);
    }
    // The hovered mark is ringed.
    const ring = svg.querySelector("g.rs-hover .rs-hover-mark");
    expect(ring).toHaveAttribute("cx", String(point.x));
    expect(ring).toHaveAttribute("cy", String(point.y));

    // Away from every mark: nothing.
    fireEvent.pointerMove(svg, { clientX: 2, clientY: 2 });
    expect(screen.queryByTestId(TESTIDS.plotTooltip)).toBeNull();
    hover(svg, point);
    expect(screen.getByTestId(TESTIDS.plotTooltip)).toBeInTheDocument();
    fireEvent.pointerLeave(svg);
    expect(screen.queryByTestId(TESTIDS.plotTooltip)).toBeNull();
    expect(svg.querySelector("g.rs-hover")).toBeNull();
  });

  it("hit-tests in viewBox units whatever size the card is drawn at", () => {
    const spec = fixturePlot();
    show(spec);
    const svg = screen.getByTestId(TESTIDS.plotCardSvg);
    layout(svg, 0.5);
    const bin = renderPlot(spec, "light").targets[0];
    hover(svg, bin, 0.5);
    const tooltip = screen.getByTestId(TESTIDS.plotTooltip);
    expect(tooltip).toHaveAttribute("data-layer", "0");
    expect(tooltip).toHaveTextContent("[0, 1)");
    expect(tooltip).toHaveTextContent("0.75");
    // Bars are outlined rather than ringed.
    const outline = svg.querySelector("g.rs-hover rect.rs-hover-mark");
    expect(outline).toHaveAttribute("width", String(bin.rect!.width));
    // The tooltip sits at the mark's position in screen pixels.
    expect(tooltip.style.left).toBe(`${bin.x * 0.5}px`);
  });

  it("draws an lfitci ribbon beneath its fit line and reads out the interval", () => {
    const style = { color: null, marker: null, line_pattern: null, line_width: null, fill_opacity: null };
    const base = { panel: null, style, palette_slot: 0 };
    const ci: Array<[number, number, number]> = [
      [0, 0.5, 3.5],
      [5, 3.5, 5.5],
      [10, 5.5, 8.5],
    ];
    const fitted: Array<[number, number]> = [
      [0, 2],
      [10, 7],
    ];
    const spec: PlotSpec = {
      ...fixturePlot(),
      id: "plot-2",
      kind: "twoway",
      command: "twoway lfitci y x",
      x_title: "x",
      y_title: "y",
      x_axis: null,
      y_axis: null,
      legend: { show: true, labels: [], position: "bottom", rows: null, cols: null },
      layers: [
        { ...base, type: "rarea", label: "95% CI", intervals: ci },
        { ...base, type: "lfit", label: "Fitted values", points: fitted, slope: 0.5, intercept: 2 },
        { ...base, type: "rline", label: "range", palette_slot: 1, intervals: [[0, 0, 4], [10, 5, 9]] },
      ],
      svg: null,
      metadata: {},
    };
    show(spec);
    const svg = screen.getByTestId(TESTIDS.plotCardSvg);
    const ribbon = svg.querySelector("g.rs-rarea > path.rs-rarea-fill")!;
    expect(ribbon).toHaveAttribute("fill", FIGURE_LIGHT.series[0]);
    expect(ribbon).toHaveAttribute("fill-opacity", "0.16");
    expect(ribbon).not.toHaveAttribute("stroke");
    expect(ribbon.getAttribute("d")).toMatch(/^M[\d. L-]+Z$/);
    // The fit line is painted after (on top of) its band.
    const fit = svg.querySelector("g.rs-lfit")!;
    expect(ribbon.compareDocumentPosition(fit) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
    expect(fit).toHaveAttribute("stroke", FIGURE_LIGHT.series[0]);
    const lines = svg.querySelector("g.rs-rline")!;
    expect(lines).toHaveAttribute("fill", "none");
    expect(lines).toHaveAttribute("stroke", FIGURE_LIGHT.series[1]);
    expect(lines).toHaveAttribute("stroke-linejoin", "round");
    expect(lines.querySelectorAll("path")).toHaveLength(2);
    // The legend keys the band with the same translucent wash.
    expect(svg.querySelector("g.rs-legend rect")).toHaveAttribute("fill-opacity", "0.16");
    expect(svg.outerHTML).not.toMatch(/NaN|null|undefined|Infinity/);

    layout(svg);
    const bound = renderPlot(spec, "light").targets.find((target) => target.layer === 0)!;
    hover(svg, bound);
    const tooltip = screen.getByTestId(TESTIDS.plotTooltip);
    expect(tooltip).toHaveAttribute("data-layer", "0");
    expect(tooltip).toHaveTextContent("95% CI");
    expect(within(tooltip).getByText("lower")).toBeInTheDocument();
    expect(within(tooltip).getByText("upper")).toBeInTheDocument();
    expect(tooltip).toHaveTextContent("0.5");
    expect(tooltip).toHaveTextContent("3.5");
    // A range layer is followed like a line: a crosshair at the hovered x.
    expect(svg.querySelector("g.rs-hover line.rs-hover-crosshair")).toHaveAttribute("x1", String(bound.x));
  });

  it("draws a coefficient without a standard error as a bare point", () => {
    const style = { color: null, marker: null, line_pattern: null, line_width: null, fill_opacity: null };
    const spec: PlotSpec = {
      ...fixturePlot(),
      id: "plot-3",
      kind: "coefplot",
      command: "coefplot",
      x_title: null,
      y_title: null,
      x_axis: null,
      y_axis: null,
      orientation: "horizontal",
      layers: [
        {
          type: "coefplot",
          model: ".",
          horizontal: true,
          level: 95,
          label: null,
          panel: null,
          style,
          palette_slot: 0,
          entries: [
            { equation: null, term: "x", estimate: 2, se: null, ci_low: null, ci_high: null },
            { equation: null, term: "z", estimate: 5, se: 0.5, ci_low: 4, ci_high: 6 },
          ],
        },
      ],
      svg: null,
      metadata: {},
    };
    show(spec);
    const svg = screen.getByTestId(TESTIDS.plotCardSvg);
    expect(svg.querySelectorAll("g.rs-coef-points circle")).toHaveLength(2);
    expect(svg.querySelectorAll("g.rs-coef-ci line")).toHaveLength(1);
    for (const circle of svg.querySelectorAll("g.rs-coef-points circle")) {
      expect(Number.isFinite(Number(circle.getAttribute("cx")))).toBe(true);
      expect(Number.isFinite(Number(circle.getAttribute("cy")))).toBe(true);
    }
    expect(svg.outerHTML).not.toMatch(/NaN|null|undefined|Infinity/);

    layout(svg);
    const [bare, withInterval] = renderPlot(spec, "light").targets;
    hover(svg, bare);
    const tooltip = screen.getByTestId(TESTIDS.plotTooltip);
    expect(tooltip).toHaveTextContent("std. err.");
    expect(tooltip).toHaveTextContent("unavailable");
    expect(tooltip).not.toHaveTextContent("95% CI");
    expect(tooltip.textContent).not.toMatch(/NaN|null|undefined|\[/);
    hover(svg, withInterval);
    expect(screen.getByTestId(TESTIDS.plotTooltip)).toHaveTextContent("[4, 6]");
  });

  it("downloads the figure as SVG", async () => {
    const blobs: Blob[] = [];
    vi.stubGlobal("URL", {
      ...URL,
      createObjectURL: (blob: Blob) => {
        blobs.push(blob);
        return "blob:rustata/1";
      },
      revokeObjectURL: () => {},
    });
    const names: string[] = [];
    vi.spyOn(HTMLAnchorElement.prototype, "click").mockImplementation(function (
      this: HTMLAnchorElement,
    ) {
      names.push(this.download);
    });

    show(kitchenSinkPlot());
    fireEvent.click(screen.getByTestId(TESTIDS.downloadSvgButton));
    // Named after the graph (`name(fig1)`), else after its id.
    expect(names).toEqual(["fig1.svg"]);
    expect(blobs).toHaveLength(1);
    expect(blobs[0].type).toContain("image/svg+xml");
    const text = await blobs[0].text();
    // A standalone document: XML declaration, then the root element.
    expect(text).toMatch(/^<\?xml [^>]*\?>\n<svg /);
    expect(text).toContain('xmlns="http://www.w3.org/2000/svg"');
    // Files are always the light figure, whatever theme the workbench is in.
    expect(text).toContain(FIGURE_LIGHT.series[0]);
    expect(screen.getByRole("status")).toHaveTextContent("SVG saved");
  });

  it("downloads the figure as PNG through a canvas", async () => {
    const blobs: Blob[] = [];
    vi.stubGlobal("URL", {
      ...URL,
      createObjectURL: (blob: Blob) => {
        blobs.push(blob);
        return "blob:rustata/2";
      },
      revokeObjectURL: () => {},
    });
    const names: string[] = [];
    vi.spyOn(HTMLAnchorElement.prototype, "click").mockImplementation(function (
      this: HTMLAnchorElement,
    ) {
      names.push(this.download);
    });
    // jsdom neither decodes images nor draws: stand in for both.
    const sources: string[] = [];
    class FakeImage {
      onload: (() => void) | null = null;
      onerror: (() => void) | null = null;
      decoding = "";
      set src(value: string) {
        sources.push(value);
        queueMicrotask(() => this.onload?.());
      }
    }
    vi.stubGlobal("Image", FakeImage);
    const drawImage = vi.fn();
    vi.spyOn(HTMLCanvasElement.prototype, "getContext").mockReturnValue({
      drawImage,
    } as unknown as CanvasRenderingContext2D);
    const sizes: Array<[number, number]> = [];
    vi.spyOn(HTMLCanvasElement.prototype, "toBlob").mockImplementation(function (
      this: HTMLCanvasElement,
      callback: BlobCallback,
      type?: string,
    ) {
      sizes.push([this.width, this.height]);
      callback(new Blob(["png"], { type }));
    });

    show(fixturePlot());
    await act(async () => {
      fireEvent.click(screen.getByTestId(TESTIDS.downloadPngButton));
    });
    await waitFor(() => expect(names).toEqual(["plot-1.png"]));
    expect(blobs[0].type).toBe("image/png");
    expect(sizes).toEqual([[CANVAS_W * 2, CANVAS_H * 2]]);
    expect(drawImage).toHaveBeenCalledTimes(1);
    expect(sources[0].startsWith("data:image/svg+xml")).toBe(true);
    await waitFor(() => expect(screen.getByRole("status")).toHaveTextContent("PNG saved"));
  });

  it("falls back to the kernel's SVG when the spec has no layers to draw", () => {
    const kernelSvg =
      '<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 10 10"><rect width="10" height="10"/></svg>';
    show({ ...fixturePlot(), layers: [], svg: kernelSvg });
    const image = screen.getByTestId(TESTIDS.plotCardSvg);
    expect(image.tagName.toLowerCase()).toBe("img");
    expect(image).toHaveAttribute("data-source", "kernel");
    expect(decodeURIComponent(image.getAttribute("src")!)).toContain(kernelSvg);
    expect(screen.getByTestId(TESTIDS.downloadSvgButton)).toBeEnabled();
  });

  it("says so when there is nothing to draw", () => {
    show({ ...fixturePlot(), layers: [], svg: null });
    expect(screen.queryByTestId(TESTIDS.plotCardSvg)).toBeNull();
    expect(screen.getByTestId(TESTIDS.plotCard)).toHaveTextContent("nothing to draw");
    expect(screen.getByTestId(TESTIDS.downloadSvgButton)).toBeDisabled();
    expect(screen.getByTestId(TESTIDS.downloadPngButton)).toBeDisabled();
  });

  it("copies plotted coefplot estimates via context menu and hides the action for non-coefplots", async () => {
    const writeText = vi.fn(async (_text: string) => {});
    Object.defineProperty(navigator, "clipboard", { value: { writeText }, configurable: true });
    const style = { color: null, marker: null, line_pattern: null, line_width: null, fill_opacity: null };
    const coefSpec: PlotSpec = {
      ...fixturePlot(),
      id: "plot-coef",
      kind: "coefplot",
      command: "coefplot",
      orientation: "horizontal",
      layers: [
        {
          type: "coefplot",
          model: "event",
          horizontal: true,
          level: 95,
          label: null,
          panel: null,
          style,
          palette_slot: 0,
          entries: [
            { equation: null, term: "t_m1", estimate: -0.02, se: 0.01, ci_low: -0.04, ci_high: 0 },
            { equation: null, term: "t_0", estimate: 0.1, se: null, ci_low: null, ci_high: null },
          ],
        },
      ],
      svg: null,
      metadata: {},
    };

    const view = show(coefSpec);
    const svgFrame = screen.getByTestId(TESTIDS.plotCardSvg).parentElement!;
    fireEvent.keyDown(svgFrame, { key: "F10", shiftKey: true });
    const btn = screen.getByTestId(TESTIDS.copyPlottedCoefsButton);
    expect(btn).toHaveTextContent("Copy plotted coefficients");
    fireEvent.click(btn);
    await waitFor(() => expect(screen.getByRole("status")).toHaveTextContent("Coefficients copied"));
    expect(writeText).toHaveBeenCalledTimes(1);
    expect(writeText.mock.calls[0][0]).toContain("model\tpanel\tequation\tterm\testimate\tse\tlevel\tci_low\tci_high\n");
    expect(writeText.mock.calls[0][0]).toContain("event\t\t\tt_m1\t-0.02\t0.01\t95\t-0.04\t0\n");
    expect(writeText.mock.calls[0][0]).toContain("event\t\t\tt_0\t0.1\t\t95\t\t\n");
    view.unmount();

    // Non-coefplot histogram has no plotted coefficients menu.
    show(fixturePlot());
    const histFrame = screen.getByTestId(TESTIDS.plotCardSvg).parentElement!;
    fireEvent.contextMenu(histFrame);
    expect(screen.queryByTestId(TESTIDS.copyPlottedCoefsButton)).toBeNull();
    Reflect.deleteProperty(navigator, "clipboard");
  });
});

describe("findTarget", () => {
  const point = (x: number, y: number, extra: Partial<HitTarget> = {}): HitTarget => ({
    layer: 0,
    panel: null,
    x,
    y,
    color: "#000",
    title: null,
    rows: [],
    ...extra,
  });

  it("picks the nearest marker within the hit radius", () => {
    const near = point(100, 100);
    const far = point(106, 100);
    expect(findTarget([far, near], 101, 100)).toBe(near);
    expect(findTarget([far, near], 105, 100)).toBe(far);
    expect(findTarget([near], 100 + HIT_RADIUS + 1, 100)).toBeNull();
    expect(findTarget([near], 100, 100 + HIT_RADIUS)).toBe(near);
    expect(findTarget([], 0, 0)).toBeNull();
  });

  it("follows a series by horizontal position inside its panel", () => {
    const crosshair = { y0: 50, y1: 300 };
    const a = point(100, 200, { layer: 1, crosshair });
    const b = point(140, 120, { layer: 1, crosshair });
    // Far from the line vertically, but in its panel: the nearest x wins.
    expect(findTarget([a, b], 103, 60)).toBe(a);
    expect(findTarget([a, b], 138, 290)).toBe(b);
    // Between samples, beyond the radius of both.
    expect(findTarget([a, b], 120, 60)).toBeNull();
    // Outside the panel.
    expect(findTarget([a, b], 103, 20)).toBeNull();
    // A marker under the pointer beats the series readout.
    const marker = point(104, 61);
    expect(findTarget([a, b, marker], 103, 60)).toBe(marker);
  });

  it("matches bars by containment, smallest first", () => {
    const wide = point(50, 50, { rect: { x: 0, y: 0, width: 100, height: 100 } });
    const narrow = point(50, 50, { layer: 1, rect: { x: 40, y: 40, width: 20, height: 60 } });
    expect(findTarget([wide, narrow], 50, 50)).toBe(narrow);
    expect(findTarget([wide, narrow], 10, 10)).toBe(wide);
    expect(findTarget([wide, narrow], 150, 50)).toBeNull();
    // A marker inside a bar still wins.
    const marker = point(52, 52);
    expect(findTarget([wide, narrow, marker], 50, 50)).toBe(marker);
  });

  it("agrees with a look at every point, also between equally near ones", () => {
    // A lattice with repeated points, some of them off the canvas.
    const points = Array.from({ length: 4000 }, (_, i) =>
      point(((i * 37) % 131) * 6 - 30, ((i * 53) % 89) * 6 - 30),
    );
    const nearest = (x: number, y: number) => {
      const distances = points.map((p) => Math.hypot(x - p.x, y - p.y));
      const best = Math.min(...distances);
      return best <= HIT_RADIUS ? points[distances.indexOf(best)] : null;
    };
    for (let i = 0; i < 1500; i += 1) {
      const [x, y] = [((i * 71) % 241) * 3, ((i * 43) % 176) * 3];
      expect(findTarget(points, x, y), `${x}, ${y}`).toBe(nearest(x, y));
    }
  });

  it("reads only the points near the pointer", () => {
    let reads = 0;
    const points = Array.from({ length: 50_000 }, (_, i) => ({
      ...point(0, i % 450),
      get x() {
        reads += 1;
        return (i * 7) % 720;
      },
    }));
    findTarget(points, 10, 10);
    reads = 0;
    expect(findTarget(points, 300, 200)).not.toBeNull();
    expect(reads).toBeLessThan(500);
  });
});
