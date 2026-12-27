/**
 * The r-hat mark is one drawing in three places: the top bar (`BrandMark`), the browser tab
 * (`public/favicon.svg`) and the app icon (`crates/rustata-app/icons/icon.svg`, 16 times the
 * size). The r is a single closed outline, so there is no join for a notch to appear at.
 */

import { readFileSync } from "node:fs";
import { dirname, resolve } from "node:path";
import { fileURLToPath } from "node:url";

import { render, screen } from "@testing-library/react";
import { describe, expect, it } from "vitest";

import { BRAND_HAT_PATH, BRAND_R_PATH, BrandMark } from "./TopBar";

const uiDir = resolve(dirname(fileURLToPath(import.meta.url)), "../..");
const favicon = readFileSync(resolve(uiDir, "public/favicon.svg"), "utf8");
const appIcon = readFileSync(resolve(uiDir, "../crates/rustata-app/icons/icon.svg"), "utf8");

/** A path as its commands, each with its numbers divided by `scale`. */
function commands(d: string, scale = 1): Array<{ op: string; values: number[] }> {
  return [...d.matchAll(/([A-Za-z])([^A-Za-z]*)/g)].map((match) => ({
    op: match[1],
    values: (match[2].match(/-?\d*\.?\d+/g) ?? []).map((value, index) => {
      // An arc's rotation and its two flags are not lengths.
      const flag = match[1] === "A" && index >= 2 && index <= 4;
      return flag ? Number(value) : Number(value) / scale;
    }),
  }));
}

function attribute(svg: string, selector: RegExp, name: string): string {
  const element = selector.exec(svg)?.[0] ?? "";
  return new RegExp(`\\b${name}="([^"]*)"`).exec(element)?.[1] ?? "";
}

describe("BrandMark", () => {
  it("draws the tile, the r and the hat as three filled shapes on a 64 grid", () => {
    render(<BrandMark />);
    const svg = screen.getByRole("img", { name: "Rustata" });
    expect(svg).toHaveAttribute("viewBox", "0 0 64 64");
    expect([...svg.children].map((child) => child.tagName.toLowerCase())).toEqual([
      "rect",
      "path",
      "path",
    ]);

    const [tile, r, hat] = [...svg.children];
    expect(tile).toHaveAttribute("rx", "14");
    expect(tile).toHaveAttribute("fill", "var(--rs-ink)");
    expect(r).toHaveAttribute("d", "M22 52V40A12 12 0 0 1 34 28H42V36H34A4 4 0 0 0 30 40V52Z");
    expect(r).toHaveAttribute("fill", "var(--rs-bg-panel)");
    expect(hat).toHaveAttribute("d", "M21 20.428L32 12L43 20.428L40.263 24L32 17.669L23.737 24Z");
    expect(hat).toHaveAttribute("fill", "var(--rs-brand)");

    // Outlines, not strokes: the two-stroke draft is gone.
    expect(svg.querySelector("[stroke], [stroke-width], [stroke-linejoin]")).toBeNull();
    expect(svg.innerHTML).not.toContain("M26 52V42");
  });

  it("scales with its size prop and keeps the grid", () => {
    render(<BrandMark size={48} />);
    const svg = screen.getByRole("img", { name: "Rustata" });
    expect(svg).toHaveAttribute("width", "48");
    expect(svg).toHaveAttribute("height", "48");
    expect(svg).toHaveAttribute("viewBox", "0 0 64 64");
  });
});

describe("the same mark everywhere", () => {
  it("favicon.svg is the same drawing in the literal colours", () => {
    expect(attribute(favicon, /<svg[^>]*>/, "viewBox")).toBe("0 0 64 64");
    expect(attribute(favicon, /<rect[^>]*>/, "rx")).toBe("14");
    expect(attribute(favicon, /<rect[^>]*>/, "fill")).toBe("#161616");

    const paths = [...favicon.matchAll(/<path[^>]*>/g)].map((match) => match[0]);
    expect(paths).toHaveLength(2);
    expect(paths[0]).toContain(`d="${BRAND_R_PATH}"`);
    expect(paths[0]).toContain('fill="#F8F6F0"');
    expect(paths[1]).toContain(`d="${BRAND_HAT_PATH}"`);
    expect(paths[1]).toContain('fill="#D4381A"');
    expect(favicon).not.toMatch(/stroke/);
  });

  it("is the app icon's outline at one sixteenth of its size", () => {
    expect(attribute(appIcon, /<svg[^>]*>/, "viewBox")).toBe("0 0 1024 1024");
    const iconR = attribute(appIcon, /<path id="r"[^>]*>/, "d");
    const iconHat = attribute(appIcon, /<path id="hat"[^>]*>/, "d");
    expect(iconR).not.toBe("");
    expect(iconHat).not.toBe("");

    for (const [ours, theirs] of [
      [BRAND_R_PATH, iconR],
      [BRAND_HAT_PATH, iconHat],
    ]) {
      const scaled = commands(theirs, 16);
      const drawn = commands(ours);
      expect(drawn.map((command) => command.op)).toEqual(scaled.map((command) => command.op));
      drawn.forEach((command, index) => {
        command.values.forEach((value, at) => {
          // The 64-grid hat is written to three decimals.
          expect(Math.abs(value - scaled[index].values[at])).toBeLessThan(0.001);
        });
      });
    }
    // The icon's tile and colours are the favicon's.
    expect(Number(attribute(appIcon, /<rect id="tile"[^>]*>/, "rx")) / 16).toBe(14);
    expect(attribute(appIcon, /<rect id="tile"[^>]*>/, "fill")).toBe("#161616");
    expect(attribute(appIcon, /<path id="r"[^>]*>/, "fill")).toBe("#F8F6F0");
    expect(attribute(appIcon, /<path id="hat"[^>]*>/, "fill")).toBe("#D4381A");
  });
});
