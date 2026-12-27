import { readFileSync } from "node:fs";
import { dirname, resolve } from "node:path";
import { fileURLToPath } from "node:url";

import { describe, expect, it } from "vitest";

import { cellView, formatCount, formatNumber, storageFamily } from "./format";

describe("Stata display formats", () => {
  it("formats %g without a leading zero or trailing zeros", () => {
    expect(formatNumber(0.1, "%9.0g")).toBe(".1");
    expect(formatNumber(-0.5, "%9.0g")).toBe("-.5");
    expect(formatNumber(1.5, "%10.0g")).toBe("1.5");
    expect(formatNumber(3, "%8.0g")).toBe("3");
    expect(formatNumber(1000.5, "%10.0g")).toBe("1000.5");
    expect(formatNumber(1 / 3, "%9.0g")).toBe(".3333333");
    expect(formatNumber(123456789012, "%9.0g")).toBe("1.23e+11");
    expect(formatNumber(0, "%9.0g")).toBe("0");
  });

  it("shows what Stata shows for %g, and never rounded digits as an exact number", () => {
    const here = dirname(fileURLToPath(import.meta.url));
    const golden = JSON.parse(
      readFileSync(
        resolve(here, "../../../tests/differential/golden/aie314_general_format_strings.json"),
        "utf8",
      ),
    );
    const [x, ...strings] = golden.observation.dataset.variables;
    expect(strings).toHaveLength(8);
    for (const column of strings) {
      column.values.forEach((cell: { value: string }, row: number) => {
        const value: number = x.values[row].value.value;
        expect(`${value} ${formatNumber(value, column.label)}`).toBe(`${value} ${cell.value}`);
      });
    }
  });

  it("formats %f with fixed decimals and optional commas", () => {
    expect(formatNumber(0.5, "%9.2f")).toBe("0.50");
    expect(formatNumber(1234567.891, "%12.2fc")).toBe("1,234,567.89");
    expect(formatNumber(-1234.5, "%9.0fc")).toBe("-1,235");
    expect(formatNumber(-0.001, "%9.2f")).toBe("0.00");
    expect(formatNumber(42, "%05.0f")).toBe("42");
  });

  it("formats %e", () => {
    expect(formatNumber(12345.678, "%10.3e")).toBe("1.235e+04");
    expect(formatNumber(0.00012, "%9.1e")).toBe("1.2e-04");
  });

  it("formats dates and times counted from 1960", () => {
    expect(formatNumber(0, "%td")).toBe("01jan1960");
    expect(formatNumber(22281, "%td")).toBe("01jan2021");
    expect(formatNumber(-1, "%td")).toBe("31dec1959");
    expect(formatNumber(22281, "%tdCCYY-NN-DD")).toBe("2021-01-01");
    expect(formatNumber(22281, "%tdMon_DD,_CCYY")).toBe("Jan 01, 2021");
    expect(formatNumber(86_400_000 + 3_723_000, "%tc")).toBe("02jan1960 01:02:03");
    expect(formatNumber(0, "%tm")).toBe("1960m1");
    expect(formatNumber(733, "%tm")).toBe("2021m2");
    expect(formatNumber(245, "%tq")).toBe("2021q2");
    expect(formatNumber(2021, "%ty")).toBe("2021");
    expect(formatNumber(-1, "%tq")).toBe("1959q4");
  });

  it("falls back to %9.0g for formats it does not know", () => {
    expect(formatNumber(2.5, "%odd")).toBe("2.5");
    expect(formatNumber(Number.NaN, "%9.0g")).toBe(".");
  });
});

describe("cell classification", () => {
  it("distinguishes system and extended missing values", () => {
    expect(cellView({ missing: "." }, "%9.0g", true)).toEqual({
      kind: "missing",
      code: ".",
      extended: false,
    });
    for (const code of [".a", ".m", ".z"]) {
      expect(cellView({ missing: code }, "%9.0g", true)).toEqual({
        kind: "missing",
        code,
        extended: true,
      });
    }
    expect(cellView(null, "%9.0g", true)).toMatchObject({ kind: "missing", code: "." });
  });

  it("shows a value label or the number behind it", () => {
    const cell = { value: 1, label: "yes" };
    expect(cellView(cell, "%8.0g", true)).toEqual({ kind: "label", text: "yes", value: 1 });
    expect(cellView(cell, "%8.0g", false)).toEqual({ kind: "number", text: "1", value: 1 });
  });

  it("formats numbers, keeps strings, and summarizes binary strLs", () => {
    expect(cellView(0.25, "%9.0g", true)).toEqual({ kind: "number", text: ".25", value: 0.25 });
    expect(cellView("s1", "%9s", true)).toEqual({ kind: "string", text: "s1" });
    expect(cellView("", "%9s", true)).toEqual({ kind: "string", text: "" });
    expect(cellView({ binary_bytes: 2048 }, "%9s", true)).toEqual({
      kind: "binary",
      text: "binary · 2,048 bytes",
    });
    expect(cellView(undefined, "%9.0g", true)).toEqual({ kind: "empty" });
  });

  it("groups storage types into badge families", () => {
    expect(
      ["byte", "int", "long", "float", "double", "str12", "str2045", "strL"].map(storageFamily),
    ).toEqual(["byte", "int", "long", "float", "double", "str", "str", "strL"]);
    expect(formatCount(10_000_000)).toBe("10,000,000");
  });
});
