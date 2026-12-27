/**
 * The point marks of a figure with very many points: one picture instead of an element each, so
 * the browser has nothing to lay out, restyle or repaint point by point.
 *
 * The picture is drawn at the resolution of the screen and drawn again when that changes (a
 * resize, browser zoom, another monitor). Only the plot card uses it: downloads and copies are
 * drawn from the `PlotSpec` and keep vector marks.
 */

import { memo, useEffect, useRef } from "react";

import type { SvgNode } from "./plot/svg";

/** iOS gives no memory to a larger canvas; it stays blank. */
const MAX_PIXELS = 4096 * 4096;
/** Wait this long after the last change of size: until then the browser stretches the picture. */
const SETTLE_MS = 150;

/** How the figure lies on the screen: pixels per viewBox unit, and where its origin is. */
interface View {
  sx: number;
  sy: number;
  /** From the corner of the SVG element, in pixels. Next to nothing: what rounding leaves over. */
  dx: number;
  dy: number;
}

interface Picture {
  blob: Blob;
  /** Where it goes, in viewBox units. */
  x: number;
  y: number;
  width: number;
  height: number;
}

/** The view of `svg`, or null while it is hidden. */
function viewOf(svg: SVGSVGElement): View | null {
  const box = svg.getBoundingClientRect();
  const matrix = svg.getScreenCTM();
  if (!matrix || box.width <= 0 || box.height <= 0) return null;
  const ratio = (window.devicePixelRatio || 1) * (window.visualViewport?.scale ?? 1);
  return {
    sx: matrix.a * ratio,
    sy: matrix.d * ratio,
    dx: (matrix.e - box.left) * ratio,
    dy: (matrix.f - box.top) * ratio,
  };
}

let readable: boolean | undefined;

/** False in a browser that hands back noise when a page reads a canvas (fingerprint protection). */
function canReadCanvas(): boolean {
  if (readable === undefined) {
    const canvas = document.createElement("canvas");
    canvas.width = canvas.height = 8;
    const context = canvas.getContext("2d");
    if (!context) return (readable = false);
    context.fillStyle = "#204060";
    context.fillRect(0, 0, 8, 8);
    const expected = [0x20, 0x40, 0x60, 0xff];
    readable = context
      .getImageData(0, 0, 8, 8)
      .data.every((value, i) => Math.abs(value - expected[i % 4]) <= 2);
  }
  return readable;
}

/** The part of the figure that the circles of `groups` cover. */
function boundsOf(groups: SvgNode[], width: number, height: number) {
  let [x0, y0, x1, y1] = [width, height, 0, 0];
  for (const { dots, attrs } of groups) {
    const { xy, r } = dots!;
    const reach = r + Number(attrs["stroke-width"] ?? 0) / 2;
    for (let i = 0; i < xy.length; i += 2) {
      x0 = Math.min(x0, xy[i] - reach);
      x1 = Math.max(x1, xy[i] + reach);
      y0 = Math.min(y0, xy[i + 1] - reach);
      y1 = Math.max(y1, xy[i + 1] + reach);
    }
  }
  return {
    x0: Math.max(0, x0),
    y0: Math.max(0, y0),
    x1: Math.min(width, x1),
    y1: Math.min(height, y1),
  };
}

/** Draw the circles one after the other, as the browser would: fill, then ring. */
function drawDots(context: CanvasRenderingContext2D, { dots, attrs }: SvgNode): void {
  const { xy, r } = dots!;
  const opacity = Number(attrs["fill-opacity"] ?? 1);
  const ring = attrs.stroke !== undefined;
  context.fillStyle = String(attrs.fill);
  if (ring) {
    context.strokeStyle = String(attrs.stroke);
    context.lineWidth = Number(attrs["stroke-width"] ?? 1);
  }
  context.globalAlpha = opacity;
  for (let i = 0; i < xy.length; i += 2) {
    context.beginPath();
    context.arc(xy[i], xy[i + 1], r, 0, 2 * Math.PI);
    context.fill();
    if (ring) {
      context.globalAlpha = 1;
      context.stroke();
      context.globalAlpha = opacity;
    }
  }
}

/** Paint `groups` in order; "empty" when none of it shows. Rejects when this browser cannot. */
async function paint(
  groups: SvgNode[],
  width: number,
  height: number,
  view: View,
): Promise<Picture | "empty"> {
  if (!canReadCanvas()) throw new Error("this browser does not let a page read a canvas");
  const box = boundsOf(groups, width, height);
  if (!(box.x1 > box.x0 && box.y1 > box.y0)) return "empty";
  const area = (box.x1 - box.x0) * view.sx * (box.y1 - box.y0) * view.sy;
  const shrink = Math.min(1, Math.sqrt(MAX_PIXELS / area));
  const [sx, sy, dx, dy] = [view.sx, view.sy, view.dx, view.dy].map((value) => value * shrink);
  // The picture covers whole pixels of the screen, counted from the corner of the SVG element,
  // which browsers put on a whole pixel. So they copy the picture and do not resample it.
  const left = Math.floor(box.x0 * sx + dx);
  const top = Math.floor(box.y0 * sy + dy);
  const canvas = document.createElement("canvas");
  canvas.width = Math.ceil(box.x1 * sx + dx) - left;
  canvas.height = Math.ceil(box.y1 * sy + dy) - top;
  // The picture is read back at once, so it is drawn in memory rather than on the graphics card.
  const context = canvas.getContext("2d", { willReadFrequently: true });
  if (!context) throw new Error("canvas 2D context unavailable");
  context.setTransform(sx, 0, 0, sy, dx - left, dy - top);
  for (const group of groups) drawDots(context, group);
  const blob = await new Promise<Blob | null>((resolve) => canvas.toBlob(resolve, "image/png"));
  const place = {
    x: (left - dx) / sx,
    y: (top - dy) / sy,
    width: canvas.width / sx,
    height: canvas.height / sy,
  };
  // Safari holds on to the memory of a canvas until it is collected.
  canvas.width = canvas.height = 0;
  if (!blob) throw new Error("PNG encoding failed");
  return { blob, ...place };
}

interface Job {
  svg: SVGSVGElement;
  /** Never rejects. */
  draw: () => Promise<unknown>;
}

/** Pictures still to draw, one at a time, so that a page full of plots stays responsive. */
const waiting = new Set<Job>();
let drawing = false;

function onScreen({ svg }: Job): boolean {
  const { top, bottom } = svg.getBoundingClientRect();
  return bottom > 0 && top < window.innerHeight;
}

async function drawWaiting(): Promise<void> {
  if (drawing) return;
  drawing = true;
  while (waiting.size > 0) {
    const jobs = [...waiting];
    const next = jobs.find(onScreen) ?? jobs[0];
    waiting.delete(next);
    await next.draw();
  }
  drawing = false;
}

function removeImages(images: Iterable<Element>): void {
  for (const image of [...images] as SVGImageElement[]) {
    image.onload = image.onerror = null;
    URL.revokeObjectURL(image.getAttribute("href")!);
    image.remove();
  }
}

/** Put `picture` in `host`; what is there now goes when the new one can be shown. */
function show(host: SVGGElement, { blob, ...place }: Picture, onFail: () => void): void {
  const old = [...host.children];
  const image = document.createElementNS("http://www.w3.org/2000/svg", "image");
  for (const [name, value] of Object.entries(place)) image.setAttribute(name, String(value));
  image.setAttribute("preserveAspectRatio", "none");
  image.setAttribute("decoding", "sync");
  image.setAttribute("visibility", "hidden");
  image.onload = () => {
    removeImages(old);
    image.removeAttribute("visibility");
  };
  image.onerror = onFail;
  image.setAttribute("href", URL.createObjectURL(blob));
  host.append(image);
}

/**
 * `groups` (nodes with `dots`, neighbours in drawing order) of a figure `width` x `height`, as a
 * child of its SVG. `onFail` is called when this browser cannot make or show the picture.
 */
export const DotsImage = memo(function DotsImage({
  groups,
  width,
  height,
  onFail,
}: {
  groups: SvgNode[];
  width: number;
  height: number;
  onFail: () => void;
}) {
  const ref = useRef<SVGGElement>(null);

  useEffect(() => {
    const host = ref.current;
    const svg = host?.ownerSVGElement;
    if (!host || !svg) return;
    let drawn: View | null = null;
    let live = true;
    let timer: number | undefined;

    const redraw = async () => {
      const view = viewOf(svg);
      if (!view || (drawn?.sx === view.sx && drawn.sy === view.sy)) return;
      drawn = view;
      const picture = await paint(groups, width, height, view);
      if (!live) return;
      if (picture === "empty") removeImages(host.children);
      else show(host, picture, onFail);
    };
    const job: Job = { svg, draw: () => redraw().catch(() => live && onFail()) };
    const refresh = () => {
      window.clearTimeout(timer);
      timer = window.setTimeout(
        () => {
          waiting.add(job);
          void drawWaiting();
        },
        drawn ? SETTLE_MS : 0,
      );
    };

    refresh();
    const observer = new ResizeObserver(refresh);
    try {
      // Also reports a move to a screen with other pixels. Safari does not know this box.
      observer.observe(svg, { box: "device-pixel-content-box" });
    } catch {
      observer.observe(svg);
    }
    // Browser zoom and pinch zoom.
    window.visualViewport?.addEventListener("resize", refresh);
    return () => {
      live = false;
      window.clearTimeout(timer);
      waiting.delete(job);
      observer.disconnect();
      window.visualViewport?.removeEventListener("resize", refresh);
    };
  }, [groups, width, height, onFail]);

  useEffect(() => {
    const host = ref.current;
    return () => removeImages(host?.children ?? []);
  }, []);

  // Not a target itself: no "Save image as" for a picture of the dots alone.
  return <g ref={ref} className="rs-dots" pointerEvents="none" />;
});
