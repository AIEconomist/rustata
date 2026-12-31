/**
 * Cell presentation for the data browser: classify a wire cell and format numbers the way their
 * Stata display format asks (`%9.0g`, `%8.2f`, `%12.0fc`, `%td`, ...).
 */

import type { Cell } from "../protocol/types";

export type CellView =
  | { kind: "number"; text: string; value: number }
  | { kind: "string"; text: string }
  | { kind: "label"; text: string; value: number }
  /** `.` (system missing) or `.a`-`.z` (extended missing). */
  | { kind: "missing"; code: string; extended: boolean }
  | { kind: "binary"; text: string }
  | { kind: "empty" };

const MONTHS = ["jan", "feb", "mar", "apr", "may", "jun", "jul", "aug", "sep", "oct", "nov", "dec"];
const MONTH_NAMES = [
  "January",
  "February",
  "March",
  "April",
  "May",
  "June",
  "July",
  "August",
  "September",
  "October",
  "November",
  "December",
];
const DAY_MS = 86_400_000;
const EPOCH_1960 = Date.UTC(1960, 0, 1);

function pad(value: number, width: number): string {
  return String(Math.abs(Math.trunc(value))).padStart(width, "0");
}

function group(text: string): string {
  const [whole, fraction] = text.split(".");
  const sign = whole.startsWith("-") ? "-" : "";
  const digits = sign ? whole.slice(1) : whole;
  const grouped = digits.replace(/\B(?=(\d{3})+(?!\d))/g, ",");
  return fraction === undefined ? `${sign}${grouped}` : `${sign}${grouped}.${fraction}`;
}

function exponent(value: number, decimals: number): string {
  const [mantissa, power] = value.toExponential(decimals).split("e");
  const sign = power.startsWith("-") ? "-" : "+";
  return `${mantissa}e${sign}${pad(Number(power), 2)}`;
}

/** Stata shows no more significant digits than this, however wide the format is. */
const MOST_DIGITS = 19;

/**
 * `%w.0g` keeps `w - 2` significant digits and `%w.dg` keeps `d`, up to 19 of them. A number whose
 * integer digits or leading zeros do not fit is shown with an exponent, never with zeros in place
 * of digits.
 */
function general(value: number, width: number, digits: number): string {
  if (value === 0) return "0";
  const room = Math.max(1, width - 2);
  const widest = Math.min(MOST_DIGITS, room);
  const significant = digits > 0 ? Math.max(2, Math.min(digits, widest)) : widest;
  const power = Number(value.toExponential(20).split("e")[1]);
  const kept = Math.max(significant, power + 1);
  const fits = kept <= widest && Math.min(room, width - 1 + power) > Math.max(1, width - 7);
  let text = "e";
  if (fits) {
    text =
      power >= 0
        ? value.toPrecision(kept)
        : value.toFixed(Math.min(room, significant - 1 - power));
  }
  // Rounding up can add a digit; `toPrecision` then answers with an exponent.
  if (text.includes("e")) {
    const wide = Math.abs(power) >= 100 ? 1 : 0;
    const most = fits && digits > 0 ? power - 4 : significant - 1;
    const decimals = Math.max(1 - wide, Math.min(most, width - 7 - wide));
    return exponent(value, decimals).replace(/^(-?\d)e/, "$1.e");
  }
  if (text.includes(".")) text = text.replace(/\.?0+$/, "");
  return text.replace(/^(-?)0\./, "$1.");
}

function dateParts(ms: number) {
  const date = new Date(ms);
  return {
    year: date.getUTCFullYear(),
    month: date.getUTCMonth(),
    day: date.getUTCDate(),
    hours: date.getUTCHours(),
    minutes: date.getUTCMinutes(),
    seconds: date.getUTCSeconds(),
  };
}

/** Stata's calendar runs from the year 100 to 9999. Outside of it a date is a plain number. */
function inCalendar(ms: number): boolean {
  const year = new Date(ms).getUTCFullYear();
  return year >= 100 && year <= 9999;
}

/** A `%td`/`%tc` detail mask (`CCYY-NN-DD`, `DDmonCCYY`, `Mon_DD,_CCYY`, ...). */
function maskedDate(ms: number, mask: string): string {
  const p = dateParts(ms);
  const codes: Array<[string, () => string]> = [
    ["CCYY", () => String(p.year)],
    ["Month", () => MONTH_NAMES[p.month]],
    ["month", () => MONTH_NAMES[p.month].toLowerCase()],
    ["Mon", () => MONTHS[p.month][0].toUpperCase() + MONTHS[p.month].slice(1)],
    ["mon", () => MONTHS[p.month]],
    ["YY", () => pad(p.year % 100, 2)],
    ["NN", () => pad(p.month + 1, 2)],
    ["DD", () => pad(p.day, 2)],
    ["HH", () => pad(p.hours, 2)],
    ["MM", () => pad(p.minutes, 2)],
    ["SS", () => pad(p.seconds, 2)],
    ["nn", () => String(p.month + 1)],
    ["dd", () => String(p.day)],
  ];
  let out = "";
  let i = 0;
  while (i < mask.length) {
    const code = codes.find(([name]) => mask.startsWith(name, i));
    if (code) {
      out += code[1]();
      i += code[0].length;
    } else if (mask[i] === "_") {
      out += " ";
      i += 1;
    } else if (mask[i] === "!" && i + 1 < mask.length) {
      out += mask[i + 1];
      i += 2;
    } else {
      out += mask[i];
      i += 1;
    }
  }
  return out;
}

function temporal(value: number, unit: string, mask: string): string | null {
  if (!Number.isFinite(value)) return null;
  const whole = Math.floor(value);
  switch (unit) {
    case "d": {
      const ms = EPOCH_1960 + whole * DAY_MS;
      if (!inCalendar(ms)) return null;
      if (mask) return maskedDate(ms, mask);
      const p = dateParts(ms);
      return `${pad(p.day, 2)}${MONTHS[p.month]}${p.year}`;
    }
    case "c":
    case "C": {
      const ms = EPOCH_1960 + whole;
      if (!inCalendar(ms)) return null;
      if (mask) return maskedDate(ms, mask);
      const p = dateParts(ms);
      return `${pad(p.day, 2)}${MONTHS[p.month]}${p.year} ${pad(p.hours, 2)}:${pad(p.minutes, 2)}:${pad(p.seconds, 2)}`;
    }
    case "w":
      return `${1960 + Math.floor(whole / 52)}w${(((whole % 52) + 52) % 52) + 1}`;
    case "m":
      return `${1960 + Math.floor(whole / 12)}m${(((whole % 12) + 12) % 12) + 1}`;
    case "q":
      return `${1960 + Math.floor(whole / 4)}q${(((whole % 4) + 4) % 4) + 1}`;
    case "h":
      return `${1960 + Math.floor(whole / 2)}h${(((whole % 2) + 2) % 2) + 1}`;
    case "y":
      return String(whole);
    default:
      return null;
  }
}

/** Format a non-missing numeric value with a Stata display format. */
export function formatNumber(value: number, format: string): string {
  if (!Number.isFinite(value)) return ".";
  const time = /^%-?(?:\d+)?t([dcCwmqhy])(.*)$/.exec(format);
  if (time) {
    const text = temporal(value, time[1], time[2]);
    if (text !== null) return text;
  }
  const numeric = /^%(-)?(0)?(\d+)?(?:\.(\d+))?([gfe])(c)?$/.exec(format);
  if (!numeric) return general(value, 9, 0);
  const width = Number(numeric[3] ?? 9);
  const digits = Number(numeric[4] ?? 0);
  const commas = numeric[6] === "c";
  switch (numeric[5]) {
    case "f": {
      const text = Math.abs(value) >= 1e21 ? general(value, width, 0) : value.toFixed(Math.min(digits, 20));
      const cleaned = /^-0(\.0*)?$/.test(text) ? text.slice(1) : text;
      return commas ? group(cleaned) : cleaned;
    }
    case "e":
      return exponent(value, Math.min(digits, 20));
    default: {
      const text = general(value, width, digits);
      return commas && !/e/.test(text) ? group(text) : text;
    }
  }
}

const EXTENDED = /^\.[a-z]$/;

/** Classify a wire cell for display. */
export function cellView(cell: Cell | null | undefined, format: string, showLabels: boolean): CellView {
  if (cell === undefined) return { kind: "empty" };
  if (cell === null) return { kind: "missing", code: ".", extended: false };
  if (typeof cell === "number") {
    return { kind: "number", text: formatNumber(cell, format), value: cell };
  }
  if (typeof cell === "string") return { kind: "string", text: cell };
  if ("missing" in cell) {
    const code = typeof cell.missing === "string" && cell.missing ? cell.missing : ".";
    return { kind: "missing", code, extended: EXTENDED.test(code) };
  }
  if ("label" in cell) {
    return showLabels
      ? { kind: "label", text: cell.label, value: cell.value }
      : { kind: "number", text: formatNumber(cell.value, format), value: cell.value };
  }
  if ("binary_bytes" in cell) {
    return { kind: "binary", text: `binary · ${cell.binary_bytes.toLocaleString("en-US")} bytes` };
  }
  return { kind: "empty" };
}

/** Observation and variable counts with thousands separators. */
export function formatCount(value: number): string {
  return Number.isFinite(value) ? Math.trunc(value).toLocaleString("en-US") : "0";
}

/** A count in at most four characters: `812`, `2.3K`, `48K`, `1.2M`, `3.4B`. */
export function formatCompact(value: number): string {
  if (!Number.isFinite(value)) return "0";
  const count = Math.trunc(Math.abs(value));
  if (count < 1000) return String(count);
  const units = ["K", "M", "B", "T"];
  let scaled = count;
  let unit = -1;
  while (scaled >= 1000 && unit < units.length - 1) {
    scaled /= 1000;
    unit += 1;
  }
  // Truncate rather than round so 999,950 never reads as "1000K".
  const text = scaled < 10 ? (Math.floor(scaled * 10) / 10).toFixed(1) : String(Math.floor(scaled));
  return `${text.replace(/\.0$/, "")}${units[unit]}`;
}

/** `byte`, `int`, `long`, `float`, `double`, `str` (any `str#`) or `strL`. */
export function storageFamily(storageType: string): string {
  if (storageType === "strL") return "strL";
  if (/^str\d+$/.test(storageType)) return "str";
  return storageType;
}
