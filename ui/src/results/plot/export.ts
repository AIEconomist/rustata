/**
 * Plot downloads. SVG is the figure's native format; PNG is rasterized in the browser by drawing
 * that SVG on a canvas (no server round trip).
 */

import type { PlotSpec } from "../../protocol/types";
import { hasDrawableLayers, plotToSvg } from "./render";
import { CANVAS_H, CANVAS_W } from "./tokens";

export interface SvgDocument {
  text: string;
  width: number;
  height: number;
  /** Where the markup came from: the kernel's `graph export` output or this renderer. */
  source: "kernel" | "renderer";
}

const DRAWING_TAG = /<(rect|path|circle|line|polyline|polygon|ellipse|text|image|use|g)[\s>/]/;

/** True when `svg` is a document with something drawn in it (not an empty `<svg/>` stub). */
export function isDrawnSvg(svg: string | null | undefined): svg is string {
  return typeof svg === "string" && /<svg[\s>]/.test(svg) && DRAWING_TAG.test(svg);
}

function lengthAttr(root: string, name: string): number | null {
  const match = new RegExp(`\\s${name}="([0-9.]+)(px)?"`).exec(root);
  if (!match) return null;
  const value = Number(match[1]);
  return Number.isFinite(value) && value > 0 ? value : null;
}

/** Intrinsic size of an SVG document, from `width`/`height` or its `viewBox`. */
export function svgSize(svg: string): { width: number; height: number } {
  const root = /<svg[^>]*>/.exec(svg)?.[0] ?? "";
  let width = lengthAttr(root, "width");
  let height = lengthAttr(root, "height");
  if (width === null || height === null) {
    const box = /\sviewBox="([^"]+)"/.exec(root)?.[1].trim().split(/[\s,]+/).map(Number);
    if (box && box.length === 4 && box.every(Number.isFinite) && box[2] > 0 && box[3] > 0) {
      width ??= box[2];
      height ??= box[3];
    }
  }
  return { width: width ?? CANVAS_W, height: height ?? CANVAS_H };
}

/**
 * The SVG document to download for `spec`: the kernel's own export when it produced one (so the
 * file is byte-identical to `graph export`), otherwise this renderer's light-theme output.
 */
export function plotSvgDocument(spec: PlotSpec): SvgDocument | null {
  if (isDrawnSvg(spec.svg)) {
    return { text: spec.svg, ...svgSize(spec.svg), source: "kernel" };
  }
  if (!hasDrawableLayers(spec)) return null;
  const text = plotToSvg(spec);
  return { text, ...svgSize(text), source: "renderer" };
}

/** A filesystem-safe base name for a plot's downloads. */
export function plotFileName(spec: Pick<PlotSpec, "id" | "name">, extension: "svg" | "png"): string {
  const base = (spec.name ?? spec.id ?? "plot")
    .trim()
    .replace(/[^A-Za-z0-9._-]+/g, "-")
    .replace(/^[-.]+|[-.]+$/g, "");
  return `${base || "plot"}.${extension}`;
}

export function svgDataUrl(svg: string): string {
  return `data:image/svg+xml;charset=utf-8,${encodeURIComponent(svg)}`;
}

/** Start a browser download of `blob` as `fileName`. */
export function downloadBlob(blob: Blob, fileName: string, doc: Document = document): void {
  const url = URL.createObjectURL(blob);
  const anchor = doc.createElement("a");
  anchor.href = url;
  anchor.download = fileName;
  anchor.rel = "noopener";
  anchor.style.display = "none";
  doc.body.appendChild(anchor);
  anchor.click();
  anchor.remove();
  // Revoke after the click has been handled.
  setTimeout(() => URL.revokeObjectURL(url), 0);
}

export function svgBlob(svg: string): Blob {
  return new Blob([svg], { type: "image/svg+xml;charset=utf-8" });
}

export interface RasterDeps {
  createImage?: () => HTMLImageElement;
  createCanvas?: () => HTMLCanvasElement;
}

/**
 * Rasterize an SVG document to a PNG blob at `scale` device pixels per SVG unit (2 by default,
 * so the PNG is crisp on high-density screens and in slides).
 */
export function svgToPngBlob(
  svg: SvgDocument,
  scale = 2,
  deps: RasterDeps = {},
): Promise<Blob> {
  const image = deps.createImage?.() ?? new Image();
  const canvas = deps.createCanvas?.() ?? document.createElement("canvas");
  return new Promise<Blob>((resolve, reject) => {
    image.onload = () => {
      try {
        canvas.width = Math.round(svg.width * scale);
        canvas.height = Math.round(svg.height * scale);
        const context = canvas.getContext("2d");
        if (!context) throw new Error("canvas 2D context unavailable");
        context.drawImage(image, 0, 0, canvas.width, canvas.height);
        canvas.toBlob((blob) => {
          if (blob) resolve(blob);
          else reject(new Error("PNG encoding failed"));
        }, "image/png");
      } catch (error) {
        reject(error instanceof Error ? error : new Error(String(error)));
      }
    };
    image.onerror = () => reject(new Error("the SVG could not be rasterized"));
    image.decoding = "async";
    image.src = svgDataUrl(svg.text);
  });
}

export function downloadPlotSvg(spec: PlotSpec): boolean {
  const doc = plotSvgDocument(spec);
  if (!doc) return false;
  downloadBlob(svgBlob(doc.text), plotFileName(spec, "svg"));
  return true;
}

export async function downloadPlotPng(spec: PlotSpec, scale = 2): Promise<boolean> {
  const doc = plotSvgDocument(spec);
  if (!doc) return false;
  downloadBlob(await svgToPngBlob(doc, scale), plotFileName(spec, "png"));
  return true;
}
