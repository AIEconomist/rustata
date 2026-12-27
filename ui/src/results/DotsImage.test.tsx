import { act, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import { ResolvedThemeContext } from "../lib/browser";
import type { PlotLayer, PlotSpec } from "../protocol/types";
import { fixturePlot } from "../test/session";
import { TESTIDS } from "../testids";
import type { RenderedPlot } from "./plot/render";
import { countTags, type SvgNode } from "./plot/svg";
import { CANVAS_H, CANVAS_W, FIGURE_DARK, FIGURE_LIGHT } from "./plot/tokens";

/** How often a card read the tree of its figure to build elements from it. */
const reads = vi.hoisted(() => ({ count: 0 }));
vi.mock("./plot/render", async (original) => {
  const actual = await original<typeof import("./plot/render")>();
  return {
    ...actual,
    renderPlot: (...args: Parameters<typeof actual.renderPlot>): RenderedPlot => {
      const plot = actual.renderPlot(...args);
      const { children } = plot.root;
      Object.defineProperty(plot.root, "children", {
        get: (): SvgNode[] => {
          reads.count += 1;
          return children;
        },
      });
      return plot;
    },
  };
});

const { plotToSvg, renderPlot } = await import("./plot/render");
const { PlotCard } = await import("./PlotCard");

const STYLE = { color: null, marker: null, line_pattern: null, line_width: null, fill_opacity: null };

function scatter(n: number, partial: Record<string, unknown> = {}): PlotLayer {
  return {
    type: "scatter",
    label: null,
    panel: null,
    style: STYLE,
    palette_slot: 0,
    points: Array.from({ length: n }, (_, i) => [i % 97, (i * 31) % 89]),
    ...partial,
  } as PlotLayer;
}

function twoway(layers: PlotLayer[]): PlotSpec {
  return { ...fixturePlot(), kind: "twoway", x_axis: null, y_axis: null, layers, svg: null };
}

interface Painted {
  width: number;
  height: number;
  transform: number[];
  /** One entry per filled or stroked circle, in order. */
  marks: string[];
}

/** What the canvases of the page were asked to draw. jsdom has none, so a stub takes notes. */
let painted: Painted[];
let blobs: Map<string, "live" | "revoked">;
let resized: Array<() => void>;
/** Screen pixels per viewBox unit. */
let scale: number;
let noise: boolean;

beforeEach(() => {
  painted = [];
  blobs = new Map();
  resized = [];
  scale = 1;
  noise = false;
  reads.count = 0;
  vi.useFakeTimers();
  vi.stubGlobal(
    "ResizeObserver",
    class {
      constructor(callback: () => void) {
        resized.push(callback);
      }
      observe() {}
      disconnect() {}
    },
  );
  // jsdom has neither of the two.
  Object.assign(URL, {
    createObjectURL: () => {
      const url = `blob:dots/${blobs.size}`;
      blobs.set(url, "live");
      return url;
    },
    revokeObjectURL: (url: string) => blobs.set(url, "revoked"),
  });
  vi.spyOn(Element.prototype, "getBoundingClientRect").mockImplementation(
    () => new DOMRect(0, 0, CANVAS_W * scale, CANVAS_H * scale),
  );
  Object.defineProperty(SVGElement.prototype, "getScreenCTM", {
    configurable: true,
    value: () => ({ a: scale, d: scale, e: 0, f: 0 }),
  });
  vi.spyOn(HTMLCanvasElement.prototype, "getContext").mockImplementation(function (
    this: HTMLCanvasElement,
  ) {
    const note: Painted = { width: this.width, height: this.height, transform: [], marks: [] };
    const context = {
      fillStyle: "",
      strokeStyle: "",
      globalAlpha: 1,
      lineWidth: 1,
      fillRect() {},
      getImageData: () => ({
        data: Uint8ClampedArray.from({ length: 256 }, (_, i) =>
          noise ? (i * 37) % 256 : [0x20, 0x40, 0x60, 0xff][i % 4],
        ),
      }),
      setTransform: (...values: number[]) => {
        note.transform = values;
        painted.push(note);
      },
      beginPath() {},
      arc() {},
      fill: () => note.marks.push(`fill ${context.fillStyle} ${context.globalAlpha}`),
      stroke: () => note.marks.push(`ring ${context.strokeStyle} ${context.globalAlpha}`),
    };
    return context as unknown as CanvasRenderingContext2D;
  } as never);
  vi.spyOn(HTMLCanvasElement.prototype, "toBlob").mockImplementation((callback) =>
    callback(new Blob(["png"])),
  );
});

afterEach(() => {
  vi.useRealTimers();
  vi.unstubAllGlobals();
  Reflect.deleteProperty(SVGElement.prototype, "getScreenCTM");
  Reflect.deleteProperty(URL, "createObjectURL");
  Reflect.deleteProperty(URL, "revokeObjectURL");
});

function card(spec: PlotSpec, theme: "light" | "dark" = "light") {
  return (
    <ResolvedThemeContext.Provider value={theme}>
      <PlotCard spec={spec} />
    </ResolvedThemeContext.Provider>
  );
}

const svg = () => screen.getByTestId(TESTIDS.plotCardSvg);
const images = () => [...svg().querySelectorAll("image")];
/** Let the pending pictures be painted, and by default let the browser load them. */
async function settle(load = true) {
  await act(() => vi.advanceTimersByTimeAsync(200));
  if (load) for (const image of images()) fireEvent.load(image);
}

describe("a figure with very many points", () => {
  it("draws its dots as one picture between the grid and the axes", async () => {
    render(card(twoway([scatter(3000)])));
    await settle();
    expect(svg().querySelectorAll("circle")).toHaveLength(0);
    expect(images()).toHaveLength(1);
    expect(images()[0]).not.toHaveAttribute("visibility");
    expect(images()[0].closest(".rs-marks")).not.toBeNull();
    expect(images()[0].closest('[pointer-events="none"]')).not.toBeNull();

    // Every point, with the colour and the transparency the SVG would give it.
    expect(painted).toHaveLength(1);
    expect(painted[0].marks).toHaveLength(3000);
    expect(new Set(painted[0].marks)).toEqual(new Set([`fill ${FIGURE_LIGHT.series[0]} 0.4`]));
  });

  it("keeps circles up to 2,000 points", async () => {
    render(card(twoway([scatter(1200), scatter(800)])));
    await settle();
    expect(svg().querySelectorAll("circle")).toHaveLength(2000);
    expect(painted).toHaveLength(0);
  });

  it("keeps the order of the layers and rings the dots that have a ring", async () => {
    const line = { type: "line", label: null, panel: null, style: STYLE, palette_slot: 2 };
    const small = scatter(600, { palette_slot: 1 });
    render(
      card(
        twoway([
          scatter(1500),
          small,
          { ...line, points: [[0, 0], [90, 80]] } as unknown as PlotLayer,
          scatter(5, { palette_slot: 3 }),
        ]),
      ),
    );
    await settle();
    // The first two layers share a picture, the line lies on it, the last layer on the line.
    const marks = [...svg().querySelector(".rs-marks")!.children];
    expect(marks.map((node) => node.getAttribute("class"))).toEqual([
      "rs-dots",
      "rs-layer rs-line",
      "rs-dots",
    ]);
    expect(painted.map((canvas) => canvas.marks.length)).toEqual([2 * 1500 + 2 * 600, 2 * 5]);
    expect(painted[0].marks.slice(0, 2)).toEqual([
      `fill ${FIGURE_LIGHT.series[0]} 0.6`,
      `ring ${FIGURE_LIGHT.canvas} 1`,
    ]);
    expect(painted[0].marks[3000]).toBe(`fill ${FIGURE_LIGHT.series[1]} 0.6`);
  });

  it("paints at the resolution of the screen, and again when that changes", async () => {
    scale = 1.5;
    render(card(twoway([scatter(3000)])));
    await settle();
    const [first] = images();
    expect(painted[0].transform[0]).toBe(1.5);
    expect(Number(first.getAttribute("width"))).toBeCloseTo(painted[0].width / 1.5, 9);
    // The corner of the picture lies on a whole pixel of the screen.
    const corner = Number(first.getAttribute("x")) * 1.5;
    expect(corner).toBeCloseTo(Math.round(corner), 9);

    resized.forEach((report) => report());
    await settle();
    expect(painted).toHaveLength(1);

    scale = 0.75;
    resized.forEach((report) => report());
    await settle(false);
    expect(painted).toHaveLength(2);
    // The old picture stays until the new one can be shown, then it is given back.
    expect(images()).toHaveLength(2);
    expect(images()[1]).toHaveAttribute("visibility", "hidden");
    fireEvent.load(images()[1]);
    expect(images()).toHaveLength(1);
    expect([...blobs.values()]).toEqual(["revoked", "live"]);
  });

  it("follows the theme and gives its pictures back at the end", async () => {
    const spec = twoway([scatter(3000)]);
    const view = render(card(spec));
    await settle();
    view.rerender(card(spec, "dark"));
    await settle();
    expect(painted[1].marks[0]).toBe(`fill ${FIGURE_DARK.series[0]} 0.4`);
    view.unmount();
    expect([...blobs.values()]).toEqual(["revoked", "revoked"]);
  });

  it("falls back to circles when the picture cannot be shown", async () => {
    render(card(twoway([scatter(2500)])));
    await settle(false);
    fireEvent.error(images()[0]);
    expect(svg().querySelectorAll("circle")).toHaveLength(2500);
    expect(images()).toHaveLength(0);
  });

  it.each(["hands back noise", "has no canvas", "cannot encode a picture"])(
    "falls back to circles when the browser %s",
    async (reason) => {
      if (reason === "hands back noise") noise = true;
      if (reason === "has no canvas") {
        vi.mocked(HTMLCanvasElement.prototype.getContext).mockReturnValue(null);
      }
      if (reason === "cannot encode a picture") {
        vi.mocked(HTMLCanvasElement.prototype.toBlob).mockImplementation((done) => done(null));
      }
      // Whether a canvas can be read is checked once per page: start with a fresh module.
      vi.resetModules();
      const fresh = await import("./PlotCard");
      const view = render(<fresh.PlotCard spec={twoway([scatter(2500)])} />);
      await settle(false);
      expect(painted).toHaveLength(reason === "cannot encode a picture" ? 1 : 0);
      expect(svg().querySelectorAll("circle")).toHaveLength(2500);
      expect(images()).toHaveLength(0);

      // The plots after it are not held up.
      view.rerender(<fresh.PlotCard key="next" spec={twoway([scatter(2600)])} />);
      await settle(false);
      expect(svg().querySelectorAll("circle")).toHaveLength(2600);
    },
  );

  it("still reads out the point under the pointer", async () => {
    const spec = twoway([scatter(3000)]);
    render(card(spec));
    await settle();
    const point = renderPlot(spec, "light").targets[1234];
    fireEvent.pointerMove(svg(), { clientX: point.x, clientY: point.y });
    const tooltip = screen.getByTestId(TESTIDS.plotTooltip);
    for (const [, value] of point.rows) expect(tooltip).toHaveTextContent(value);
    expect(svg().querySelector(".rs-hover-mark")).toHaveAttribute("cx", String(point.x));
  });

  it("prints circles and then shows a picture again", async () => {
    render(card(twoway([scatter(3000)])));
    await settle();
    // The browser takes the page as it is when the last listener returns.
    let printed = 0;
    const last = () => (printed = svg().querySelectorAll("circle").length);
    window.addEventListener("beforeprint", last, { once: true });
    fireEvent(window, new Event("beforeprint"));
    expect(printed).toBe(3000);
    expect(images()).toHaveLength(0);
    fireEvent(window, new Event("afterprint"));
    await settle();
    expect(svg().querySelectorAll("circle")).toHaveLength(0);
    expect(images()).toHaveLength(1);
  });

  it("exports every point as a circle", () => {
    const text = plotToSvg(twoway([scatter(3000)]));
    expect(text.match(/<circle /g)).toHaveLength(3000);
    expect(text).not.toContain("<image");
  });
});

describe("moving the pointer over a plot", () => {
  it("renders the hover layer and not the figure", () => {
    const spec = twoway([scatter(500)]);
    render(card(spec));
    const { targets } = renderPlot(spec, "light");
    const before = reads.count;
    for (const target of targets.slice(0, 20)) {
      fireEvent.pointerMove(svg(), { clientX: target.x, clientY: target.y });
      expect(svg().querySelector(".rs-hover-mark")).toHaveAttribute("cx", String(target.x));
    }
    expect(reads.count).toBe(before);
  });
});

describe("renderPlot with a dot limit", () => {
  it("gives the same circles as numbers", () => {
    const spec = twoway([scatter(30), scatter(20)]);
    const drawn = renderPlot(spec, "light");
    expect(countTags(drawn.root, "circle")).toBe(50);
    expect(countTags(renderPlot(spec, "light", 50).root, "circle")).toBe(50);

    const counted = renderPlot(spec, "light", 49);
    expect(countTags(counted.root, "circle")).toBe(0);
    const layers = (plot: RenderedPlot) =>
      plot.root.children.find((node) => node.attrs.class === "rs-marks")!.children;
    layers(counted).forEach((group, i) => {
      const { children, attrs } = layers(drawn)[i];
      expect(group.attrs).toEqual(attrs);
      expect([...group.dots!.xy]).toEqual(children.flatMap(({ attrs: { cx, cy } }) => [cx, cy]));
      expect(group.dots!.r).toBe(children[0].attrs.r);
    });
  });
});
