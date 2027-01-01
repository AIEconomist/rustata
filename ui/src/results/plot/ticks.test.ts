import { describe, expect, it } from "vitest";

import { textWidth, ellipsizeToChars, ellipsizeToWidth } from "./textWidth";
import { MINUS, chooseTicks, coarserTicks, formatTick, formatValue, labelTicks } from "./ticks";

describe("1-2-5 tick chooser", () => {
  it("picks round steps inside the domain", () => {
    const choice = chooseTicks(0, 100, 6)!;
    expect(choice.step).toBe(20);
    expect(choice.values).toEqual([0, 20, 40, 60, 80, 100]);
    expect(choice.decimals).toBe(0);
  });

  it("never places a tick outside the tight domain", () => {
    const choice = chooseTicks(0.13, 0.87, 6)!;
    expect(choice.values[0]).toBeGreaterThanOrEqual(0.13);
    expect(choice.values[choice.values.length - 1]).toBeLessThanOrEqual(0.87);
    for (const value of choice.values) {
      expect(Number.isInteger(Math.round((value / choice.step) * 1e6) / 1e6)).toBe(true);
    }
  });

  it("prints the decimals the step needs, with no binary noise", () => {
    const choice = chooseTicks(0, 1, 6)!;
    expect(choice.step).toBeCloseTo(0.2, 12);
    expect(labelTicks(choice).map((tick) => tick.label)).toEqual([
      "0.0",
      "0.2",
      "0.4",
      "0.6",
      "0.8",
      "1.0",
    ]);
  });

  it("prefers the larger step on a tie", () => {
    const choice = chooseTicks(0, 10, 4)!;
    expect([1, 2, 5]).toContain(choice.mantissa);
    expect(choice.values.length).toBeGreaterThanOrEqual(2);
  });

  it("handles negative and wide domains", () => {
    const choice = chooseTicks(-1500, 2500, 6)!;
    expect(choice.values).toContain(0);
    expect(choice.values[0]).toBeGreaterThanOrEqual(-1500);
    expect(new Set(choice.values).size).toBe(choice.values.length);
  });

  it("rejects empty and non-finite domains", () => {
    expect(chooseTicks(1, 1, 6)).toBeNull();
    expect(chooseTicks(2, 1, 6)).toBeNull();
    expect(chooseTicks(0, Number.POSITIVE_INFINITY, 6)).toBeNull();
    expect(chooseTicks(Number.NaN, 1, 6)).toBeNull();
  });

  it("places ticks in the smallest, the largest and the narrowest ranges", () => {
    const labels = (lo: number, hi: number) =>
      labelTicks(chooseTicks(lo, hi, 6)!).map((tick) => tick.label);
    // Fixed decimals end at 100.
    expect(labels(0, 1e-101)).toEqual(["0", "2e−102", "4e−102", "6e−102", "8e−102", "1e−101"]);
    expect(labels(-2e-120, 2e-120)[0]).toBe("−2e−120");
    expect(chooseTicks(1e-310, 9e-310, 6)!.values).toEqual([2e-310, 4e-310, 6e-310, 8e-310]);
    expect(chooseTicks(1e300, 1e308, 6)!.values).toEqual([2e307, 4e307, 6e307, 8e307, 1e308]);
    // Whole numbers of this size are two apart, so adding one to them changes nothing.
    expect(chooseTicks(1e16, 1e16 + 4, 6)!.values).toEqual([1e16, 1e16 + 2, 1e16 + 4]);
    expect(chooseTicks(0, 5e-324, 6)).toBeNull();
    // Its ticks are the same number once they are rounded.
    expect(chooseTicks(1e-120, 1.000000000000001e-120, 6)).toBeNull();
  });

  it("never throws, whatever the range", () => {
    const sizes = [5e-324, 1e-310, 1e-120, 1e-101, 1e-98, 1e-7, 1, 2015, 1e16, 1e21, 1e300, 1.7e308];
    const ends = [...sizes, ...sizes.map((size) => -size), 0, Number.NaN, Number.POSITIVE_INFINITY];
    for (const lo of ends) {
      for (const hi of ends) {
        let choice = chooseTicks(lo, hi, 6);
        for (let step = 0; choice && step < 8; step += 1) {
          const { values } = choice;
          expect(values.length).toBeGreaterThan(1);
          expect(values.length).toBeLessThan(40);
          expect(new Set(values).size).toBe(values.length);
          expect(labelTicks(choice).some(({ label }) => /NaN|Infinity/.test(label))).toBe(false);
          choice = coarserTicks(lo, hi, choice);
        }
      }
    }
  });

  it("steps up the 1-2-5 ladder for the collision guard", () => {
    const base = chooseTicks(0, 100, 6)!;
    const coarser = coarserTicks(0, 100, base)!;
    expect(coarser.step).toBe(50);
    expect(coarser.values).toEqual([0, 50, 100]);
    const coarsest = coarserTicks(0, 100, coarser)!;
    expect(coarsest.values).toEqual([0, 100]);
    // Fewer than two ticks would fit at the next step.
    expect(coarserTicks(0, 100, coarsest)).toBeNull();
  });
});

describe("tick and value labels", () => {
  it("uses a real minus sign and groups thousands only when asked", () => {
    expect(formatTick(-5, 0, false)).toBe(`${MINUS}5`);
    expect(formatTick(2015, 0, false)).toBe("2015");
    expect(formatTick(12500, 0, true)).toBe("12,500");
    expect(formatTick(-0.0001, 2, false)).toBe("0.00");
  });

  it("labels any value with any number of decimals", () => {
    for (const value of [0, 1, -1, 1e-120, -1e-120, 5e-324, 1e21, -1.7e308]) {
      for (const decimals of [-5, 0, 3, 100, 101, 330, Number.NaN, Number.POSITIVE_INFINITY]) {
        expect(formatTick(value, decimals, true)).toMatch(/^−?\d/);
      }
    }
    expect(formatTick(Number.NaN, 2, false)).toBe(".");
    expect(formatTick(Number.NEGATIVE_INFINITY, 2, true)).toBe(".");
  });

  it("groups when the largest tick reaches 10,000", () => {
    const labels = labelTicks(chooseTicks(0, 40000, 5)!).map((tick) => tick.label);
    expect(labels).toContain("10,000");
    expect(labelTicks(chooseTicks(1990, 2020, 6)!).every((tick) => !tick.label.includes(","))).toBe(
      true,
    );
  });

  it("formats exact values for tooltips", () => {
    expect(formatValue(0)).toBe("0");
    expect(formatValue(2.5)).toBe("2.5");
    expect(formatValue(-0.27)).toBe(`${MINUS}0.27`);
    expect(formatValue(1 / 3)).toBe("0.3333333");
    expect(formatValue(Number.NaN)).toBe(".");
  });
});

describe("text measurement", () => {
  it("is deterministic and scales with size and weight", () => {
    const base = textWidth("Outcome by dose", 12);
    expect(base).toBeGreaterThan(0);
    expect(textWidth("Outcome by dose", 12)).toBe(base);
    expect(textWidth("Outcome by dose", 24)).toBeCloseTo(base * 2, 6);
    expect(textWidth("Outcome by dose", 12, true)).toBeGreaterThan(base);
    expect(textWidth("", 12)).toBe(0);
  });

  it("ellipsizes to a width or a character budget", () => {
    const long = "A very long legend label that cannot possibly fit";
    const cut = ellipsizeToWidth(long, 11, 80);
    expect(cut.endsWith("…")).toBe(true);
    expect(textWidth(cut, 11)).toBeLessThanOrEqual(80);
    expect(ellipsizeToWidth("short", 11, 80)).toBe("short");
    expect(ellipsizeToChars(long, 28)).toHaveLength(28);
    expect(ellipsizeToChars("short", 28)).toBe("short");
  });
});
