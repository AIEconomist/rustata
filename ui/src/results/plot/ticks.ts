/**
 * The 1-2-5 tick chooser of visual spec §4.4, implemented verbatim so the UI places the same
 * ticks as the kernel whenever a `PlotSpec` arrives without resolved axes.
 */

import type { AxisTick } from "../../protocol/types";

export interface TickChoice {
  step: number;
  /** Exponent `p` of the chosen step `m × 10^p`. */
  exponent: number;
  mantissa: 1 | 2 | 5;
  values: number[];
  /** Decimals to print: `max(0, −p)`. */
  decimals: number;
}

const MANTISSAS = [1, 2, 5] as const;

function stepOf(mantissa: number, exponent: number): number {
  // Build 10^p without accumulating binary error for negative exponents.
  return exponent >= 0 ? mantissa * 10 ** exponent : mantissa / 10 ** -exponent;
}

function tickValues(step: number, first: number, last: number, decimals: number): number[] {
  const values: number[] = [];
  for (let i = first; i <= last; i += 1) {
    const value = Number((i * step).toFixed(Math.min(100, decimals + 2)));
    values.push(Object.is(value, -0) ? 0 : value);
  }
  return values;
}

/**
 * Choose round tick values inside `[lo, hi]`, aiming for `target` of them. Returns null when
 * the domain is empty or not finite.
 */
export function chooseTicks(lo: number, hi: number, target: number): TickChoice | null {
  if (!Number.isFinite(lo) || !Number.isFinite(hi) || !(hi > lo) || target < 1) return null;
  const p0 = Math.floor(Math.log10((hi - lo) / target));
  let best:
    | { score: number; step: number; first: number; last: number; p: number; m: 1 | 2 | 5 }
    | undefined;
  for (const p of [p0 - 1, p0, p0 + 1]) {
    for (const m of MANTISSAS) {
      const step = stepOf(m, p);
      const first = Math.ceil(lo / step - 1e-9);
      const last = Math.floor(hi / step + 1e-9);
      const n = last - first + 1;
      if (n < 2) continue;
      const score = Math.abs(n - target);
      if (!best || score < best.score || (score === best.score && step > best.step)) {
        best = { score, step, first, last, p, m };
      }
    }
  }
  if (!best) return null;
  const decimals = Math.max(0, -best.p);
  return {
    step: best.step,
    exponent: best.p,
    mantissa: best.m,
    values: tickValues(best.step, best.first, best.last, decimals),
    decimals,
  };
}

/** The next larger step on the 1-2-5 ladder (collision guard for crowded x labels). */
export function coarserTicks(lo: number, hi: number, choice: TickChoice): TickChoice | null {
  const index = MANTISSAS.indexOf(choice.mantissa);
  const mantissa = MANTISSAS[(index + 1) % MANTISSAS.length];
  const exponent = index === MANTISSAS.length - 1 ? choice.exponent + 1 : choice.exponent;
  const step = stepOf(mantissa, exponent);
  const first = Math.ceil(lo / step - 1e-9);
  const last = Math.floor(hi / step + 1e-9);
  if (last - first + 1 < 2) return null;
  const decimals = Math.max(0, -exponent);
  return { step, exponent, mantissa, values: tickValues(step, first, last, decimals), decimals };
}

/** U+2212 MINUS SIGN: negative numbers in a figure never use the ASCII hyphen. */
export const MINUS = "−";

/**
 * Format one tick value with a fixed number of decimals. Thousands are grouped with a comma
 * when `group` is set (the caller sets it when the largest tick magnitude is >= 10,000, so
 * years still print as `2015`).
 */
export function formatTick(value: number, decimals: number, group: boolean): string {
  const rounded = Number(value.toFixed(decimals));
  const negative = rounded < 0;
  let text = Math.abs(rounded).toFixed(decimals);
  if (group) {
    const [whole, fraction] = text.split(".");
    const grouped = whole.replace(/\B(?=(\d{3})+(?!\d))/g, ",");
    text = fraction === undefined ? grouped : `${grouped}.${fraction}`;
  }
  return negative ? `${MINUS}${text}` : text;
}

/** Labelled ticks for a tick choice. */
export function labelTicks(choice: TickChoice): AxisTick[] {
  const largest = choice.values.reduce((max, value) => Math.max(max, Math.abs(value)), 0);
  const group = largest >= 10_000;
  return choice.values.map((value) => ({
    value,
    label: formatTick(value, choice.decimals, group),
  }));
}

/** A compact, exact-looking rendering of a data value for tooltips and readouts. */
export function formatValue(value: number): string {
  if (!Number.isFinite(value)) return ".";
  if (value === 0) return "0";
  const magnitude = Math.abs(value);
  let text: string;
  if (magnitude >= 1e15 || magnitude < 1e-6) {
    text = value.toExponential(5).replace(/\.?0+e/, "e");
  } else {
    text = String(Number(value.toPrecision(7)));
  }
  return text.replace(/-/g, MINUS);
}
