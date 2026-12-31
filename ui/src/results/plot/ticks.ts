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

/** The most decimals `Number.prototype.toFixed` writes; it throws when asked for more. */
const MOST_DECIMALS = 100;

function stepOf(mantissa: number, exponent: number): number {
  // Reading the text gives the nearest number for every exponent. `10 ** 310` is infinite.
  return Number(`${mantissa}e${exponent}`);
}

/** The first and last multiple of `step` in `[lo, hi]`, or null when fewer than two fit. */
function multiplesWithin(lo: number, hi: number, step: number): { first: number; last: number } | null {
  const first = Math.ceil(lo / step - 1e-9);
  const last = Math.floor(hi / step + 1e-9);
  if (!Number.isFinite(first) || !Number.isFinite(last) || last - first < 1) return null;
  return { first, last };
}

/** The ticks, or null when rounding leaves fewer than two of them. */
function tickValues(
  step: number,
  first: number,
  last: number,
  decimals: number,
): number[] | null {
  const values: number[] = [];
  // Counted from zero: above 2^53, adding one to a number gives the same number again.
  for (let i = 0; i <= last - first; i += 1) {
    const exact = (first + i) * step;
    const value =
      decimals + 2 <= MOST_DECIMALS
        ? Number(exact.toFixed(decimals + 2))
        : Number(exact.toPrecision(15));
    if (value !== values.at(-1)) values.push(Object.is(value, -0) ? 0 : value);
  }
  return values.length < 2 ? null : values;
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
      const range = multiplesWithin(lo, hi, step);
      if (!range) continue;
      const { first, last } = range;
      const score = Math.abs(last - first + 1 - target);
      if (!best || score < best.score || (score === best.score && step > best.step)) {
        best = { score, step, first, last, p, m };
      }
    }
  }
  if (!best) return null;
  const decimals = Math.max(0, -best.p);
  const values = tickValues(best.step, best.first, best.last, decimals);
  return values && { step: best.step, exponent: best.p, mantissa: best.m, values, decimals };
}

/** The next larger step on the 1-2-5 ladder (collision guard for crowded x labels). */
export function coarserTicks(lo: number, hi: number, choice: TickChoice): TickChoice | null {
  const index = MANTISSAS.indexOf(choice.mantissa);
  const mantissa = MANTISSAS[(index + 1) % MANTISSAS.length];
  const exponent = index === MANTISSAS.length - 1 ? choice.exponent + 1 : choice.exponent;
  const step = stepOf(mantissa, exponent);
  const range = multiplesWithin(lo, hi, step);
  if (!range) return null;
  const decimals = Math.max(0, -exponent);
  const values = tickValues(step, range.first, range.last, decimals);
  return values && { step, exponent, mantissa, values, decimals };
}

/** U+2212 MINUS SIGN: negative numbers in a figure never use the ASCII hyphen. */
export const MINUS = "−";

/**
 * Format one tick value with a fixed number of decimals. Thousands are grouped with a comma
 * when `group` is set (the caller sets it when the largest tick magnitude is >= 10,000, so
 * years still print as `2015`). A step too small for fixed decimals gives `2e−121`.
 */
export function formatTick(value: number, decimals: number, group: boolean): string {
  if (!Number.isFinite(value)) return ".";
  if (!(decimals >= 0 && decimals <= MOST_DECIMALS)) return String(value).replace(/-/g, MINUS);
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
