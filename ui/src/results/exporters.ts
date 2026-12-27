/**
 * Regression-card exporters: LaTeX, Markdown and CSV.
 *
 * These produce exactly the text `estimation.export` returns for the same card (the protocol
 * fixtures pin both to the same bytes). Formatting on the client means every card in the results
 * stream copies its own table, including cards whose estimates are no longer the active ones,
 * and a copy never waits on the session worker.
 */

import type { CardCoefficient, CardStat, EstimationCard, ExportFormat, PlotSpec } from "../protocol/types";

export interface CardExtras {
  /** Absorbed fixed effects (`e(absvars)`), when the estimator reports them. */
  absorbed: string | null;
  /** Cluster variable(s) (`e(clustvar)`). */
  clustvar: string | null;
  /** Singletons dropped (`e(num_singletons)`), when finite (including 0). */
  numSingletons?: number | null;
  /** Kleibergen–Paap rk Wald F (`e(rkf)`), when finite. */
  rkf?: number | null;
  /** Weak-identification statistic fallback (`e(widstat)`), when finite. */
  widstat?: number | null;
}

export function cardVceLabel(card: Pick<EstimationCard, "vce">, extras?: CardExtras | null): string | null {
  if (!card.vce) return null;
  if (card.vce === "cluster" && extras?.clustvar) return `cluster (${extras.clustvar})`;
  return card.vce;
}

function isNumber(value: number | null | undefined): value is number {
  return typeof value === "number" && Number.isFinite(value);
}

/**
 * Fixed-decimal rendering that matches the server: correctly rounded, exact ties to even, a
 * non-finite value as `.`, and `-0.000` normalized to `0.000`.
 */
export function fmtFixed(value: number | null | undefined, decimals: number): string {
  if (!isNumber(value)) return ".";
  let text: string;
  if (Math.abs(value) >= 1e21) {
    // `toFixed` switches to exponent notation here; such a value is an integer.
    text = BigInt(value).toString() + (decimals > 0 ? `.${"0".repeat(decimals)}` : "");
  } else {
    text = value.toFixed(decimals);
    // `toFixed` rounds an exact tie away from zero; the server rounds it to even. A binary
    // float can sit exactly on a tie only if it has at most `decimals + 1` binary fraction
    // digits, in which case `toFixed(decimals + 1)` is its exact expansion.
    const scaled = value * 2 ** (decimals + 1);
    if (Number.isInteger(scaled) && decimals + 1 <= 100) {
      const exact = value.toFixed(decimals + 1);
      if (exact.endsWith("5")) {
        const kept = exact.slice(0, -1);
        const lastDigit = Number(kept.replace(/\.$/, "").slice(-1));
        if (lastDigit % 2 === 0) text = decimals === 0 ? kept.replace(/\.$/, "") : kept;
      }
    }
  }
  if (text.startsWith("-") && /^[0.]*$/.test(text.slice(1))) return text.slice(1);
  return text;
}

/** Expand a JavaScript number string in exponent notation to positional notation. */
function positional(text: string): string {
  const match = /^(-?)(\d+)(?:\.(\d+))?e([+-]\d+)$/.exec(text);
  if (!match) return text;
  const [, sign, whole, fraction = "", exponentText] = match;
  const exponent = Number(exponentText);
  const digits = whole + fraction;
  const point = whole.length + exponent;
  if (point <= 0) return `${sign}0.${"0".repeat(-point)}${digits}`;
  if (point >= digits.length) return `${sign}${digits}${"0".repeat(point - digits.length)}`;
  return `${sign}${digits.slice(0, point)}.${digits.slice(point)}`;
}

/** Shortest round-trip decimal, never in exponent notation; empty for a missing value. */
export function fmtFull(value: number | null | undefined): string {
  if (!isNumber(value)) return "";
  if (Object.is(value, -0)) return "-0";
  return positional(String(value));
}

/** Significance stars at the 1%, 5% and 10% levels. */
export function stars(p: number | null | undefined): "" | "*" | "**" | "***" {
  if (typeof p !== "number" || Number.isNaN(p)) return "";
  if (p < 0.01) return "***";
  if (p < 0.05) return "**";
  if (p < 0.1) return "*";
  return "";
}

/** Observation counts print as integers; every other statistic with three decimals. */
export function fmtStat(stat: CardStat): string {
  if ((stat.name === "N" || stat.name === "N_clust") && Number.isInteger(stat.value)) {
    return String(stat.value);
  }
  return fmtFixed(stat.value, 3);
}

export function fmtLevel(level: number): string {
  return Number.isInteger(level) ? String(level) : fmtFull(level);
}

export function termLabel(coefficient: Pick<CardCoefficient, "equation" | "term">): string {
  return coefficient.equation !== null && coefficient.equation !== undefined
    ? `${coefficient.equation}:${coefficient.term}`
    : coefficient.term;
}

export function headerModel(card: Pick<EstimationCard, "depvar" | "cmd">): string {
  return card.depvar ?? card.cmd;
}

export function seLabel(card: Pick<EstimationCard, "vce">): string {
  switch (card.vce) {
    case "robust":
      return "Robust standard errors";
    case "cluster":
      return "Clustered standard errors";
    default:
      return "Standard errors";
  }
}

export function latexEscape(text: string): string {
  let out = "";
  for (const ch of text) {
    switch (ch) {
      case "\\":
        out += "\\textbackslash{}";
        break;
      case "&":
      case "%":
      case "$":
      case "#":
      case "_":
      case "{":
      case "}":
        out += `\\${ch}`;
        break;
      case "~":
        out += "\\textasciitilde{}";
        break;
      case "^":
        out += "\\textasciicircum{}";
        break;
      default:
        out += ch;
    }
  }
  return out;
}

export function markdownEscape(text: string): string {
  return text.replace(/[|*_`\\[\]<>]/g, (ch) => `\\${ch}`);
}

export function csvField(text: string): string {
  return /[,"\n\r]/.test(text) ? `"${text.replace(/"/g, '""')}"` : text;
}

/** A self-contained `tabular` with no package or macro dependencies. */
export function toLatex(card: EstimationCard): string {
  let out = "\\begin{tabular}{lc}\n\\hline\\hline\n";
  out += " & (1) \\\\\n";
  out += ` & ${latexEscape(headerModel(card))} \\\\\n`;
  out += "\\hline\n";
  for (const coefficient of card.coefficients) {
    const mark = stars(coefficient.p_value);
    const starTex = mark === "" ? "" : `$^{${mark}}$`;
    out += `${latexEscape(termLabel(coefficient))} & ${fmtFixed(coefficient.estimate, 3)}${starTex} \\\\\n`;
    if (
      coefficient.std_error !== null &&
      coefficient.std_error !== undefined &&
      !coefficient.omitted
    ) {
      out += ` & (${fmtFixed(coefficient.std_error, 3)}) \\\\\n`;
    }
  }
  out += "\\hline\n";
  for (const stat of card.stats) {
    out += `${latexEscape(stat.label)} & ${fmtStat(stat)} \\\\\n`;
  }
  out += "\\hline\\hline\n";
  out += `\\multicolumn{2}{l}{\\footnotesize ${seLabel(card)} in parentheses} \\\\\n`;
  out +=
    "\\multicolumn{2}{l}{\\footnotesize $^{*}$ $p<0.1$, $^{**}$ $p<0.05$, $^{***}$ $p<0.01$} \\\\\n";
  out += "\\end{tabular}\n";
  return out;
}

export interface CombinedModelInput {
  card: EstimationCard;
  extras?: CardExtras | null;
}

/**
 * Combine multiple estimation cards into one self-contained `tabular` with columns `(1), (2), ...`
 * in the order provided. Joins on exact `(equation, term)` in first-seen order, leaves absent
 * terms blank, marks omitted terms explicitly, and reports each column's own outcome, N, fit
 * statistics, absorbed FE, and VCE without implying equal samples from equal N.
 */
export function toCombinedLatex(models: ReadonlyArray<CombinedModelInput>): string {
  if (models.length === 0) return "";
  if (models.length === 1) return toLatex(models[0].card);
  const cols = models.length;
  const colSpec = `l${"c".repeat(cols)}`;
  let out = `\\begin{tabular}{${colSpec}}\n\\hline\\hline\n`;
  out += ` & ${models.map((_, i) => `(${i + 1})`).join(" & ")} \\\\\n`;
  out += ` & ${models.map(({ card }) => latexEscape(headerModel(card))).join(" & ")} \\\\\n`;
  out += "\\hline\n";

  // Collect exact (equation, term) keys in first-seen chronological order.
  const rowOrder: Array<{ key: string; label: string }> = [];
  const seenRows = new Set<string>();
  const modelMaps = models.map(({ card }) => {
    const map = new Map<string, CardCoefficient>();
    for (const coefficient of card.coefficients) {
      const key = `${coefficient.equation ?? ""}\0${coefficient.term}`;
      if (!seenRows.has(key)) {
        seenRows.add(key);
        rowOrder.push({ key, label: termLabel(coefficient) });
      }
      if (!map.has(key)) map.set(key, coefficient);
    }
    return map;
  });

  for (const row of rowOrder) {
    const cells = modelMaps.map((map) => {
      const coef = map.get(row.key);
      if (!coef) return "";
      if (coef.omitted) return "(omitted)";
      const mark = stars(coef.p_value);
      const starTex = mark === "" ? "" : `$^{${mark}}$`;
      return `${fmtFixed(coef.estimate, 3)}${starTex}`;
    });
    out += `${latexEscape(row.label)} & ${cells.join(" & ")} \\\\\n`;

    const seCells = modelMaps.map((map) => {
      const coef = map.get(row.key);
      if (!coef || coef.omitted || coef.std_error === null || coef.std_error === undefined) {
        return "";
      }
      return `(${fmtFixed(coef.std_error, 3)})`;
    });
    if (seCells.some((cell) => cell !== "")) {
      out += ` & ${seCells.join(" & ")} \\\\\n`;
    }
  }

  out += "\\hline\n";

  // Collect reported statistics in first-seen order.
  const statOrder: Array<{ name: string; label: string }> = [];
  const seenStats = new Set<string>();
  const statMaps = models.map(({ card }) => {
    const map = new Map<string, CardStat>();
    for (const stat of card.stats) {
      if (!seenStats.has(stat.name)) {
        seenStats.add(stat.name);
        statOrder.push({ name: stat.name, label: stat.label });
      }
      if (!map.has(stat.name)) map.set(stat.name, stat);
    }
    return map;
  });

  for (const stat of statOrder) {
    const cells = statMaps.map((map) => {
      const value = map.get(stat.name);
      return value ? fmtStat(value) : "";
    });
    out += `${latexEscape(stat.label)} & ${cells.join(" & ")} \\\\\n`;
  }

  const absorbedCells = models.map(({ extras }) =>
    extras?.absorbed ? latexEscape(extras.absorbed) : "",
  );
  if (absorbedCells.some((cell) => cell !== "")) {
    out += `Absorbed FE & ${absorbedCells.join(" & ")} \\\\\n`;
  }

  const vceCells = models.map(({ card, extras }) => {
    const label = cardVceLabel(card, extras);
    return label ? latexEscape(label) : "";
  });
  if (vceCells.some((cell) => cell !== "")) {
    out += `VCE & ${vceCells.join(" & ")} \\\\\n`;
  }

  out += "\\hline\\hline\n";
  const seLabels = new Set(models.map(({ card }) => seLabel(card)));
  const seNote =
    seLabels.size === 1
      ? `${[...seLabels][0]} in parentheses`
      : "Standard errors in parentheses";
  out += `\\multicolumn{${cols + 1}}{l}{\\footnotesize ${seNote}} \\\\\n`;
  out += `\\multicolumn{${cols + 1}}{l}{\\footnotesize $^{*}$ $p<0.1$, $^{**}$ $p<0.05$, $^{***}$ $p<0.01$} \\\\\n`;
  out += "\\end{tabular}\n";
  return out;
}

function tsvField(text: string): string {
  return text.replace(/[\t\r\n]+/g, " ");
}

/**
 * Tab-separated table of plotted `coefplot` entries from `spec.layers` in figure order.
 * Returns null when `spec` has no `coefplot` entries (e.g. non-coefplot or SVG-only figures).
 */
export function coefplotToTsv(spec: PlotSpec): string | null {
  const rows: string[] = [];
  for (const layer of spec.layers) {
    if (layer.type !== "coefplot") continue;
    for (const entry of layer.entries) {
      rows.push(
        [
          tsvField(layer.model),
          tsvField(layer.panel ?? ""),
          tsvField(entry.equation ?? ""),
          tsvField(entry.term),
          fmtFull(entry.estimate),
          fmtFull(entry.se),
          fmtFull(layer.level),
          fmtFull(entry.ci_low),
          fmtFull(entry.ci_high),
        ].join("\t"),
      );
    }
  }
  if (rows.length === 0) return null;
  const header = "model\tpanel\tequation\tterm\testimate\tse\tlevel\tci_low\tci_high";
  return `${header}\n${rows.join("\n")}\n`;
}

function optionalFixed(value: number | null | undefined, decimals: number): string {
  return value === null || value === undefined ? "" : fmtFixed(value, decimals);
}

/** A GitHub-flavored Markdown coefficient table followed by a statistics table. */
export function toMarkdown(card: EstimationCard): string {
  let out = `**${markdownEscape(card.cmd)}** \u2014 dependent variable: ${markdownEscape(headerModel(card))}\n\n`;
  out += `| Term | Estimate | Std. err. | ${card.statistic} | p | ${fmtLevel(card.level)}% CI |\n`;
  out += "|:---|---:|---:|---:|---:|:---:|\n";
  for (const coefficient of card.coefficients) {
    const hasInterval =
      coefficient.ci_low !== null &&
      coefficient.ci_low !== undefined &&
      coefficient.ci_high !== null &&
      coefficient.ci_high !== undefined;
    const interval = hasInterval
      ? `[${fmtFixed(coefficient.ci_low, 3)}, ${fmtFixed(coefficient.ci_high, 3)}]`
      : "";
    out +=
      `| ${markdownEscape(termLabel(coefficient))} ` +
      `| ${fmtFixed(coefficient.estimate, 3)}${markdownEscape(stars(coefficient.p_value))} ` +
      `| ${optionalFixed(coefficient.std_error, 3)} ` +
      `| ${optionalFixed(coefficient.statistic, 2)} ` +
      `| ${optionalFixed(coefficient.p_value, 3)} ` +
      `| ${interval} |\n`;
  }
  if (card.stats.length > 0) {
    out += "\n| Statistic | Value |\n|:---|---:|\n";
    for (const stat of card.stats) {
      out += `| ${markdownEscape(stat.label)} | ${fmtStat(stat)} |\n`;
    }
  }
  out += "\n\\* p<0.1, \\*\\* p<0.05, \\*\\*\\* p<0.01\n";
  return out;
}

/** RFC 4180 CSV of the coefficient rows at full (round-trip) precision. */
export function toCsv(card: EstimationCard): string {
  let out = "equation,term,estimate,std_error,statistic,p_value,ci_low,ci_high\r\n";
  for (const coefficient of card.coefficients) {
    out +=
      [
        csvField(coefficient.equation ?? ""),
        csvField(coefficient.term),
        fmtFull(coefficient.estimate),
        fmtFull(coefficient.std_error),
        fmtFull(coefficient.statistic),
        fmtFull(coefficient.p_value),
        fmtFull(coefficient.ci_low),
        fmtFull(coefficient.ci_high),
      ].join(",") + "\r\n";
  }
  return out;
}

export function exportCard(card: EstimationCard, format: ExportFormat): string {
  switch (format) {
    case "latex":
      return toLatex(card);
    case "markdown":
      return toMarkdown(card);
    case "csv":
      return toCsv(card);
  }
}

export const EXPORT_LABELS: Record<ExportFormat, string> = {
  latex: "LaTeX",
  markdown: "Markdown",
  csv: "CSV",
};

// --- Display helpers for the card itself --------------------------------------------------------

/** A p-value for the table: three decimals, `<0.001` below that. */
export function fmtP(p: number | null | undefined): string {
  if (p === null || p === undefined) return "";
  if (!Number.isFinite(p)) return ".";
  return p < 0.0005 ? "<0.001" : fmtFixed(p, 3);
}

/** A coefficient-scale number for the table: three decimals, exponent form when tiny or huge. */
export function fmtEstimate(value: number | null | undefined): string {
  if (value === null || value === undefined) return "";
  if (!Number.isFinite(value)) return ".";
  const magnitude = Math.abs(value);
  // Three decimals would print a small estimate as 0.000 and a huge one as a wall of digits, so
  // both fall back to three significant digits (positional down to 1e-6, an exponent beyond).
  const text =
    magnitude !== 0 && (magnitude < 0.0005 || magnitude >= 1e9)
      ? value.toPrecision(3).replace("e+", "e")
      : fmtFixed(value, 3);
  return text.replaceAll("-", "\u2212");
}

/** A count with thousands separators. */
export function fmtCount(value: number | null | undefined): string {
  if (!isNumber(value)) return ".";
  return Number.isInteger(value) ? value.toLocaleString("en-US") : fmtFixed(value, 3);
}
