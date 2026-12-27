import { fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";

import type { EstimationCard, EstimationExport } from "../protocol/types";
import { fixtureCard, fixtureResult } from "../test/session";
import { TESTIDS } from "../testids";
import { RegressionCard } from "./RegressionCard";

const wire = (format: string) =>
  fixtureResult<EstimationExport>("estimation_card.json", format).content;

function stubClipboard(writeText: (text: string) => Promise<void>) {
  Object.defineProperty(navigator, "clipboard", { value: { writeText }, configurable: true });
}

afterEach(() => {
  Reflect.deleteProperty(navigator, "clipboard");
  vi.restoreAllMocks();
});

function setup(card: EstimationCard = fixtureCard(), props: Partial<Parameters<typeof RegressionCard>[0]> = {}) {
  const onHighlightSample = vi.fn();
  render(
    <RegressionCard
      card={card}
      active
      highlighting={false}
      onHighlightSample={onHighlightSample}
      {...props}
    />,
  );
  return { onHighlightSample };
}

const field = (row: HTMLElement, name: string) =>
  row.querySelector(`[data-field="${name}"]`)?.textContent ?? null;

describe("regression card", () => {
  it("typesets the coefficient table", () => {
    setup();
    const card = screen.getByTestId(TESTIDS.regressionCard);
    expect(card).toHaveAttribute("data-cmd", "regress");
    expect(card).toHaveAttribute("data-depvar", "y");
    expect(card).toHaveAttribute("data-active", "true");
    expect(within(card).getByRole("heading")).toHaveTextContent(
      "Linear regression · dependent variable y",
    );

    const table = screen.getByTestId(TESTIDS.coefficientTable);
    expect(within(table).getAllByRole("columnheader").map((cell) => cell.textContent?.trim())).toEqual([
      "y",
      "Coefficient",
      "t",
      "P>|t|",
      "[95% conf. interval]",
    ]);
    // Journal rules: heavy above and below, light under the header.
    expect(table.style.borderTop).toContain("1.5px");
    expect(table.style.borderBottom).toContain("1.5px");
    expect((table.querySelector("thead tr") as HTMLElement).style.borderBottom).toContain("1px");

    const [x, cons] = screen.getAllByTestId(TESTIDS.coefficientRow);
    expect(x).toHaveAttribute("data-term", "x");
    expect(field(x, "estimate")).toBe("1.886");
    expect(field(x, "stars")).toBe("***");
    expect(field(x, "std_error")).toBe("(0.232)");
    expect(field(x, "statistic")).toBe("8.12");
    expect(field(x, "p_value")).toBe("0.001");
    expect(field(x, "ci")).toBe("[1.241, 2.530]");

    expect(cons).toHaveAttribute("data-term", "_cons");
    expect(field(cons, "estimate")).toBe("2.400");
    expect(field(cons, "stars")).toBe("*");
    expect(field(cons, "std_error")).toBe("(0.904)");
    expect(field(cons, "statistic")).toBe("2.65");
    expect(field(cons, "p_value")).toBe("0.057");
    // A true minus sign, not a hyphen.
    expect(field(cons, "ci")).toBe("[−0.110, 4.910]");

    expect(card).toHaveTextContent("Standard errors in parentheses. * p<0.1, ** p<0.05, *** p<0.01");
  });

  it("lists the fit statistics, absorbed effects and the variance estimator", () => {
    const card: EstimationCard = {
      ...fixtureCard(),
      cmd: "reghdfe",
      title: "HDFE linear regression",
      vce: "cluster",
      stats: [
        { name: "N", label: "Observations", value: 9_230_000 },
        { name: "N_clust", label: "Clusters", value: 500 },
        { name: "r2", label: "R-squared", value: 0.4127 },
        { name: "F", label: "F statistic", value: 128.44 },
        { name: "ll", label: "Log likelihood", value: -7.1207 },
      ],
    };
    setup(card, { extras: { absorbed: "firm year", clustvar: "firm" } });
    const stats = screen.getByTestId(TESTIDS.fitStats);
    const stat = (name: string) => stats.querySelector(`[data-stat="${name}"] dd`)?.textContent;
    expect(stat("N")).toBe("9,230,000");
    expect(stat("N_clust")).toBe("500");
    expect(stat("r2")).toBe("0.413");
    expect(stat("F")).toBe("128.440");
    expect(stat("ll")).toBe("−7.121");
    expect(stat("absorbed")).toBe("firm year");
    expect(stat("vce")).toBe("cluster (firm)");
    expect(screen.getByTestId(TESTIDS.regressionCard)).toHaveTextContent(
      "Clustered standard errors in parentheses",
    );
  });

  it("groups coefficients by equation and marks omitted terms", () => {
    const base = fixtureCard();
    const card: EstimationCard = {
      ...base,
      statistic: "z",
      coefficients: [
        { ...base.coefficients[0], equation: "y1" },
        {
          equation: "y1",
          term: "2.group",
          estimate: 0,
          std_error: null,
          statistic: null,
          p_value: null,
          ci_low: null,
          ci_high: null,
          omitted: true,
        },
        { ...base.coefficients[1], equation: "y2", estimate: 4.2e-4, ci_low: -1.2e-7 },
      ],
    };
    setup(card);
    const table = screen.getByTestId(TESTIDS.coefficientTable);
    expect(within(table).getAllByRole("rowheader").map((cell) => cell.textContent)).toEqual([
      "y1",
      "x",
      "2.group",
      "y2",
      "_cons",
    ]);
    const [, omitted, small] = screen.getAllByTestId(TESTIDS.coefficientRow);
    expect(omitted).toHaveAttribute("data-omitted", "true");
    expect(omitted).toHaveTextContent("(omitted)");
    expect(field(omitted, "ci")).toBe("");
    expect(field(omitted, "p_value")).toBe("");
    // Small estimates keep their significant digits instead of printing 0.000.
    expect(field(small, "estimate")).toBe("0.000420");
    expect(field(small, "ci")).toBe("[−1.20e−7, 4.910]");
    expect(within(table).getAllByRole("columnheader")[3]).toHaveTextContent("P>|z|");
  });

  it.each([
    ["latex", TESTIDS.copyLatexButton, "LaTeX copied"],
    ["markdown", TESTIDS.copyMarkdownButton, "Markdown copied"],
    ["csv", TESTIDS.copyCsvButton, "CSV copied"],
  ])("copies the table as %s in one click", async (format, testid, status) => {
    const writeText = vi.fn(async (_text: string) => {});
    stubClipboard(writeText);
    setup();

    fireEvent.click(screen.getByTestId(testid));
    await waitFor(() => expect(screen.getByTestId(TESTIDS.copyStatus)).toHaveTextContent(status));
    expect(writeText).toHaveBeenCalledTimes(1);
    // Exactly what `estimation.export` returns for this card.
    expect(writeText.mock.calls[0][0]).toBe(wire(format));
    expect(screen.getByTestId(testid)).toHaveAttribute("data-copied", "true");
    // No clipboard problem, so no preview was forced open.
    expect(screen.queryByTestId(TESTIDS.exportPreview)).toBeNull();
  });

  it("shows the text to select when the clipboard is unavailable", async () => {
    stubClipboard(async () => {
      throw new DOMException("denied", "NotAllowedError");
    });
    setup();
    fireEvent.click(screen.getByTestId(TESTIDS.copyCsvButton));
    await waitFor(() =>
      expect(screen.getByTestId(TESTIDS.copyStatus)).toHaveTextContent("Clipboard unavailable"),
    );
    const preview = screen.getByTestId(TESTIDS.exportPreview);
    expect(preview).toHaveAttribute("data-format", "csv");
    expect(preview.textContent).toBe(wire("csv"));
    expect(screen.getByTestId(TESTIDS.copyCsvButton)).toHaveAttribute("data-copied", "false");
  });

  it("previews each export format", () => {
    setup();
    const toggle = screen.getByTestId(TESTIDS.exportPreviewToggle);
    expect(toggle).toHaveAttribute("aria-expanded", "false");
    fireEvent.click(toggle);
    expect(toggle).toHaveAttribute("aria-expanded", "true");
    const preview = () => screen.getByTestId(TESTIDS.exportPreview);
    expect(preview().textContent).toBe(wire("latex"));

    fireEvent.click(screen.getByRole("tab", { name: "Markdown" }));
    expect(preview()).toHaveAttribute("data-format", "markdown");
    expect(preview().textContent).toBe(wire("markdown"));
    fireEvent.click(screen.getByRole("tab", { name: "CSV" }));
    expect(preview().textContent).toBe(wire("csv"));

    fireEvent.click(toggle);
    expect(screen.queryByTestId(TESTIDS.exportPreview)).toBeNull();
  });

  it("asks to highlight e(sample) while its estimates are the active ones", () => {
    const { onHighlightSample } = setup(fixtureCard(), { highlighting: true });
    const button = screen.getByTestId(TESTIDS.highlightEsampleButton);
    expect(button).toBeEnabled();
    expect(button).toHaveAttribute("aria-pressed", "true");
    fireEvent.click(button);
    expect(onHighlightSample).toHaveBeenCalledTimes(1);
  });

  it("disables the highlight for estimates that were replaced", () => {
    const { onHighlightSample } = setup(fixtureCard(), { active: false, highlighting: true });
    const button = screen.getByTestId(TESTIDS.highlightEsampleButton);
    expect(button).toBeDisabled();
    expect(button).toHaveAttribute("aria-pressed", "false");
    fireEvent.click(button);
    expect(onHighlightSample).not.toHaveBeenCalled();
    expect(screen.getByTestId(TESTIDS.regressionCard)).toHaveTextContent("earlier estimates");
    expect(screen.getByTestId(TESTIDS.regressionCard)).toHaveAttribute("data-active", "false");
  });

  it("reveals singleton counts on Observations and weak-ID diagnostics on F or model title", () => {
    const card: EstimationCard = {
      ...fixtureCard(),
      cmd: "ivreghdfe",
      title: "IV (2SLS) estimation",
      stats: [
        { name: "N", label: "Observations", value: 963 },
        { name: "F", label: "F statistic", value: 21.5 },
      ],
    };
    setup(card, {
      extras: { absorbed: "firm", clustvar: "firm", numSingletons: 37, rkf: 14.2, widstat: 14.2 },
    });

    const stats = screen.getByTestId(TESTIDS.fitStats);
    const nStat = stats.querySelector('[data-stat="N"]') as HTMLElement;
    fireEvent.focus(nStat);
    expect(screen.getByTestId(TESTIDS.cardDiagnosticTooltip)).toHaveTextContent(
      "Singletons dropped 37e(num_singletons)",
    );
    fireEvent.keyDown(nStat, { key: "Escape" });
    expect(screen.queryByTestId(TESTIDS.cardDiagnosticTooltip)).toBeNull();

    const fStat = stats.querySelector('[data-stat="F"]') as HTMLElement;
    fireEvent.mouseEnter(fStat);
    expect(screen.getByTestId(TESTIDS.cardDiagnosticTooltip)).toHaveTextContent(
      "Kleibergen–Paap rk Wald F 14.2e(rkf)",
    );
    fireEvent.mouseLeave(fStat);
    expect(screen.queryByTestId(TESTIDS.cardDiagnosticTooltip)).toBeNull();
  });

  it("falls back to e(widstat) on the model title when F is absent and e(rkf) is not reported", () => {
    const card: EstimationCard = {
      ...fixtureCard(),
      cmd: "ivreg2",
      title: "IV (2SLS) estimation",
      stats: [{ name: "N", label: "Observations", value: 500 }],
    };
    setup(card, {
      extras: { absorbed: null, clustvar: null, numSingletons: 0, widstat: 9.85 },
    });
    const titleTrigger = within(screen.getByRole("heading")).getByText("IV (2SLS) estimation");
    fireEvent.focus(titleTrigger);
    const tip = screen.getByTestId(TESTIDS.cardDiagnosticTooltip);
    expect(tip).toHaveTextContent("Weak identification statistic 9.85");
    expect(tip).toHaveTextContent("e(widstat)");
    expect(tip).not.toHaveTextContent("Kleibergen");
  });
});
