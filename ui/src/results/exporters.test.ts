import { describe, expect, it } from "vitest";

import type { EstimationCard, EstimationExport, PlotSpec } from "../protocol/types";
import { loadFixture } from "../test/fixtures";
import {
  coefplotToTsv,
  csvField,
  fmtEstimate,
  fmtFixed,
  fmtFull,
  fmtLevel,
  fmtP,
  fmtStat,
  latexEscape,
  markdownEscape,
  seLabel,
  stars,
  toCombinedLatex,
  toCsv,
  toLatex,
  toMarkdown,
} from "./exporters";

const fixture = loadFixture("estimation_card.json");
const step = (name: string) => fixture.steps.find((item) => item.name === name)!;
const card = {
  ...(step("card").response.result as EstimationCard),
  estimation_generation: 1,
};
const wire = (name: string) => (step(name).response.result as EstimationExport).content;

describe("regression card exporters match estimation.export byte for byte", () => {
  it("LaTeX", () => {
    expect(toLatex(card)).toBe(wire("latex"));
  });

  it("Markdown", () => {
    expect(toMarkdown(card)).toBe(wire("markdown"));
  });

  it("CSV", () => {
    expect(toCsv(card)).toBe(wire("csv"));
    expect(toCsv(card)).toContain("\r\n");
  });
});

describe("number formatting follows the server", () => {
  it("rounds correctly and normalizes negative zero", () => {
    expect(fmtFixed(1.885714285714285, 3)).toBe("1.886");
    expect(fmtFixed(-7.120714374834742, 3)).toBe("-7.121");
    expect(fmtFixed(-0.0001, 3)).toBe("0.000");
    expect(fmtFixed(-0, 3)).toBe("0.000");
    expect(fmtFixed(66, 3)).toBe("66.000");
    expect(fmtFixed(Number.NaN, 3)).toBe(".");
    expect(fmtFixed(null, 3)).toBe(".");
    expect(fmtFixed(Number.POSITIVE_INFINITY, 2)).toBe(".");
  });

  it("rounds exact binary ties to even, where toFixed would round away from zero", () => {
    expect((0.125).toFixed(2)).toBe("0.13");
    expect(fmtFixed(0.125, 2)).toBe("0.12");
    expect(fmtFixed(0.375, 2)).toBe("0.38");
    expect(fmtFixed(-0.125, 2)).toBe("-0.12");
    expect(fmtFixed(0.5, 0)).toBe("0");
    expect(fmtFixed(1.5, 0)).toBe("2");
    expect(fmtFixed(2.5, 0)).toBe("2");
    expect(fmtFixed(0.0625, 3)).toBe("0.062");
    expect(fmtFixed(2.0625, 3)).toBe("2.062");
    expect(fmtFixed(2.1875, 3)).toBe("2.188");
    // Not a tie: the double nearest 1.005 lies just below it.
    expect(fmtFixed(1.005, 2)).toBe("1.00");
    expect(fmtFixed(1e21, 1)).toBe("1000000000000000000000.0");
  });

  it("prints full precision without exponents", () => {
    expect(fmtFull(0.00124859290319768)).toBe("0.00124859290319768");
    expect(fmtFull(66)).toBe("66");
    expect(fmtFull(1e21)).toBe("1000000000000000000000");
    expect(fmtFull(1.5e-7)).toBe("0.00000015");
    expect(fmtFull(-2.5e-10)).toBe("-0.00000000025");
    expect(fmtFull(1.2345e25)).toBe("12345000000000000000000000");
    expect(fmtFull(-0)).toBe("-0");
    expect(fmtFull(null)).toBe("");
    expect(fmtFull(Number.NaN)).toBe("");
  });

  it("assigns stars at 1%, 5% and 10%", () => {
    expect(stars(0.009)).toBe("***");
    expect(stars(0.01)).toBe("**");
    expect(stars(0.049)).toBe("**");
    expect(stars(0.05)).toBe("*");
    expect(stars(0.0999)).toBe("*");
    expect(stars(0.1)).toBe("");
    expect(stars(null)).toBe("");
    expect(stars(Number.NaN)).toBe("");
  });

  it("prints counts as integers and everything else with three decimals", () => {
    expect(fmtStat({ name: "N", label: "Observations", value: 6 })).toBe("6");
    expect(fmtStat({ name: "N_clust", label: "Clusters", value: 12 })).toBe("12");
    expect(fmtStat({ name: "F", label: "F statistic", value: 66 })).toBe("66.000");
    expect(fmtStat({ name: "N", label: "Observations", value: 6.5 })).toBe("6.500");
    expect(fmtLevel(95)).toBe("95");
    expect(fmtLevel(99.5)).toBe("99.5");
  });
});

describe("escaping", () => {
  it("escapes LaTeX specials", () => {
    expect(latexEscape("_cons")).toBe("\\_cons");
    expect(latexEscape("1.x#c.y")).toBe("1.x\\#c.y");
    expect(latexEscape("50% & $ {a} ~ ^ \\")).toBe(
      "50\\% \\& \\$ \\{a\\} \\textasciitilde{} \\textasciicircum{} \\textbackslash{}",
    );
  });

  it("escapes Markdown specials", () => {
    expect(markdownEscape("_cons")).toBe("\\_cons");
    expect(markdownEscape("a|b*c[e]<f>\\")).toBe("a\\|b\\*c\\[e\\]\\<f\\>\\\\");
    expect(markdownEscape("co`de")).toBe("co\\`de");
  });

  it("quotes CSV fields only when needed", () => {
    expect(csvField("x")).toBe("x");
    expect(csvField("a,b")).toBe('"a,b"');
    expect(csvField('say "hi"')).toBe('"say ""hi"""');
    expect(csvField("two\nlines")).toBe('"two\nlines"');
  });
});

describe("cards with equations, omitted terms and other VCEs", () => {
  const multi: EstimationCard = {
    ...card,
    cmd: "ivreg2",
    depvar: "ln_wage",
    vce: "cluster",
    statistic: "z",
    df_r: null,
    level: 90,
    coefficients: [
      {
        equation: "main",
        term: "1.union#c.tenure",
        estimate: 0.125,
        std_error: 0.05,
        statistic: 2.5,
        p_value: 0.0124,
        ci_low: 0.04,
        ci_high: 0.21,
        omitted: false,
      },
      {
        equation: "main",
        term: "2.race",
        estimate: 0,
        std_error: 0,
        statistic: null,
        p_value: null,
        ci_low: null,
        ci_high: null,
        omitted: true,
      },
    ],
    stats: [{ name: "N_clust", label: "Clusters", value: 40 }],
  };

  it("labels terms with their equation and skips the SE row of omitted terms", () => {
    const latex = toLatex(multi);
    expect(latex).toContain(" & ln\\_wage \\\\\n");
    // 0.125 is an exact tie at three decimals... it prints as is; the SE row follows.
    expect(latex).toContain("main:1.union\\#c.tenure & 0.125$^{**}$ \\\\\n & (0.050) \\\\\n");
    expect(latex).toContain("main:2.race & 0.000 \\\\\n\\hline\n");
    expect(latex).toContain("Clustered standard errors in parentheses");
    expect(latex).toContain("Clusters & 40 \\\\\n");
  });

  it("leaves missing cells empty in Markdown and CSV", () => {
    const markdown = toMarkdown(multi);
    expect(markdown).toContain("| Term | Estimate | Std. err. | z | p | 90% CI |");
    expect(markdown).toContain(
      "| main:1.union#c.tenure | 0.125\\*\\* | 0.050 | 2.50 | 0.012 | [0.040, 0.210] |",
    );
    expect(markdown).toContain("| main:2.race | 0.000 | 0.000 |  |  |  |");
    expect(toCsv(multi)).toContain("main,2.race,0,0,,,,\r\n");
  });

  it("names the standard errors after the VCE", () => {
    expect(seLabel({ vce: "robust" })).toBe("Robust standard errors");
    expect(seLabel({ vce: "cluster" })).toBe("Clustered standard errors");
    expect(seLabel({ vce: "ols" })).toBe("Standard errors");
    expect(seLabel({ vce: null })).toBe("Standard errors");
  });
});

describe("card display helpers", () => {
  it("formats p-values and estimates for the table", () => {
    expect(fmtP(0.00124859290319768)).toBe("0.001");
    expect(fmtP(0.0001)).toBe("<0.001");
    expect(fmtP(null)).toBe("");
    expect(fmtEstimate(-0.10979405116524577)).toBe("−0.110");
    expect(fmtEstimate(2.400000000000002)).toBe("2.400");
    expect(fmtEstimate(0)).toBe("0.000");
    expect(fmtEstimate(1.2e-7)).toBe("1.20e−7");
    expect(fmtEstimate(4.2e-4)).toBe("0.000420");
    expect(fmtEstimate(-4.2e-4)).toBe("−0.000420");
    expect(fmtEstimate(0.0005)).toBe("0.001");
    expect(fmtEstimate(12345678.9)).toBe("12345678.900");
    expect(fmtEstimate(-2.5e12)).toBe("−2.50e12");
    expect(fmtEstimate(null)).toBe("");
  });
});

describe("combined LaTeX and plotted coefficient TSV exporters", () => {
  it("builds a multi-column LaTeX table in given order joining on exact (equation, term)", () => {
    const model1: EstimationCard = {
      ...card,
      depvar: "ln_wage",
      vce: "robust",
      coefficients: [
        {
          equation: null,
          term: "treat",
          estimate: 0.15,
          std_error: 0.04,
          statistic: 3.75,
          p_value: 0.001,
          ci_low: 0.07,
          ci_high: 0.23,
          omitted: false,
        },
        {
          equation: null,
          term: "_cons",
          estimate: 2.1,
          std_error: 0.1,
          statistic: 21,
          p_value: 0.0001,
          ci_low: 1.9,
          ci_high: 2.3,
          omitted: false,
        },
      ],
      stats: [
        { name: "N", label: "Observations", value: 1200 },
        { name: "r2", label: "R-squared", value: 0.12 },
      ],
    };
    const model2: EstimationCard = {
      ...card,
      cmd: "reghdfe",
      depvar: "ln_wage",
      vce: "cluster",
      coefficients: [
        {
          equation: null,
          term: "treat",
          estimate: 0.11,
          std_error: 0.05,
          statistic: 2.2,
          p_value: 0.03,
          ci_low: 0.01,
          ci_high: 0.21,
          omitted: false,
        },
        {
          equation: null,
          term: "1.region",
          estimate: 0,
          std_error: null,
          statistic: null,
          p_value: null,
          ci_low: null,
          ci_high: null,
          omitted: true,
        },
      ],
      stats: [
        { name: "N", label: "Observations", value: 1163 },
        { name: "r2_within", label: "Within R-squared", value: 0.084 },
      ],
    };

    const tex = toCombinedLatex([
      { card: model1, extras: null },
      { card: model2, extras: { absorbed: "firm year", clustvar: "firm" } },
    ]);
    expect(tex).toContain("\\begin{tabular}{lcc}");
    expect(tex).toContain(" & (1) & (2) \\\\");
    expect(tex).toContain(" & ln\\_wage & ln\\_wage \\\\");
    expect(tex).toContain("treat & 0.150$^{***}$ & 0.110$^{**}$ \\\\");
    expect(tex).toContain(" & (0.040) & (0.050) \\\\");
    // `_cons` absent in model 2 -> blank cell; `1.region` omitted in model 2 -> explicit (omitted).
    expect(tex).toContain("\\_cons & 2.100$^{***}$ &  \\\\");
    expect(tex).toContain("1.region &  & (omitted) \\\\");
    expect(tex).toContain("Observations & 1200 & 1163 \\\\");
    expect(tex).toContain("R-squared & 0.120 &  \\\\");
    expect(tex).toContain("Within R-squared &  & 0.084 \\\\");
    expect(tex).toContain("Absorbed FE &  & firm year \\\\");
    expect(tex).toContain("VCE & robust & cluster (firm) \\\\");
  });

  it("formats coefplot layers as TSV in figure order and returns null when none exist", () => {
    const style = { color: null, marker: null, line_pattern: null, line_width: null, fill_opacity: null };
    const spec: PlotSpec = {
      id: "p1",
      kind: "coefplot",
      name: null,
      command: "coefplot",
      title: null,
      subtitle: null,
      note: null,
      x_title: null,
      y_title: null,
      x_lines: [],
      y_lines: [],
      x_ticks: [],
      y_ticks: [],
      x_range: null,
      y_range: null,
      x_log: false,
      y_log: false,
      x_axis: null,
      y_axis: null,
      legend: { show: false, labels: [], position: "bottom", rows: null, cols: null },
      by_groups: [],
      panels: [],
      orientation: "horizontal",
      layers: [
        {
          type: "coefplot",
          model: "m1",
          horizontal: true,
          level: 95,
          label: null,
          panel: "pA",
          style,
          palette_slot: 0,
          entries: [
            { equation: "eq1", term: "t_m1", estimate: -0.025, se: 0.01, ci_low: -0.045, ci_high: -0.005 },
            { equation: null, term: "t_0", estimate: 0, se: null, ci_low: null, ci_high: null },
          ],
        },
      ],
      svg: null,
      metadata: {},
    };
    const tsv = coefplotToTsv(spec);
    expect(tsv).toBe(
      "model\tpanel\tequation\tterm\testimate\tse\tlevel\tci_low\tci_high\n" +
        "m1\tpA\teq1\tt_m1\t-0.025\t0.01\t95\t-0.045\t-0.005\n" +
        "m1\tpA\t\tt_0\t0\t\t95\t\t\n",
    );
    expect(coefplotToTsv({ ...spec, layers: [], svg: "<svg></svg>" })).toBeNull();
  });
});
