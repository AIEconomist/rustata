import { Fragment, memo, useContext, useState } from "react";

import { AlertIcon, CheckIcon, ChevronIcon, CopyIcon, TargetIcon } from "../chrome/icons";
import { copyText } from "../lib/browser";
import { emitWorkbenchTelemetry } from "../lib/telemetry";
import type { CardCoefficient, EstimationCard, ExportFormat } from "../protocol/types";
import { StoreContext } from "../state/hooks";
import { TESTIDS } from "../testids";
import {
  EXPORT_LABELS,
  cardVceLabel,
  exportCard,
  fmtEstimate,
  fmtFixed,
  fmtLevel,
  fmtP,
  fmtStat,
  seLabel,
  stars,
  type CardExtras,
} from "./exporters";

export type { CardExtras };

interface RegressionCardProps {
  card: EstimationCard;
  extras?: CardExtras | null;
  /** True while these are still the session's active estimates. */
  active: boolean;
  /** Whether `e(sample)` rows are currently highlighted in the data browser. */
  highlighting: boolean;
  onHighlightSample: () => void;
  /** Whether this card is ticked for combined LaTeX export. */
  selectedForTable?: boolean;
  /** Keep the "Include in table" checkbox visible (when at least one card is selected). */
  showTableCheckbox?: boolean;
  onToggleTableSelect?: () => void;
}

const COPY_BUTTONS: Array<{ format: ExportFormat; testid: string }> = [
  { format: "latex", testid: TESTIDS.copyLatexButton },
  { format: "markdown", testid: TESTIDS.copyMarkdownButton },
  { format: "csv", testid: TESTIDS.copyCsvButton },
];

const MINUS = "−";
const minus = (text: string) => text.replace(/^-/, MINUS);

function fmtDiagNumber(value: number): string {
  const fixed = fmtFixed(value, 2);
  const trimmed = fixed.replace(/(\.\d*?[1-9])0+$/, "$1").replace(/\.0+$/, "");
  return minus(trimmed);
}

function DiagnosticPopover({
  open,
  text,
  scalar,
}: {
  open: boolean;
  text: string;
  scalar: string;
}) {
  if (!open) return null;
  return (
    <div
      role="tooltip"
      data-testid={TESTIDS.cardDiagnosticTooltip}
      className="rs-popover pointer-events-none absolute bottom-full left-0 z-20 mb-1.5 flex items-baseline gap-2 px-2.5 py-1.5 text-dense whitespace-nowrap text-ink"
    >
      <span>{text}</span>
      <span className="rs-mono text-badge text-ink-3">{scalar}</span>
    </div>
  );
}

function CoefficientRow({ coefficient }: { coefficient: CardCoefficient }) {
  const mark = stars(coefficient.p_value);
  const hasInterval = coefficient.ci_low !== null && coefficient.ci_high !== null;
  return (
    <tr
      data-testid={TESTIDS.coefficientRow}
      data-term={coefficient.term}
      data-equation={coefficient.equation ?? ""}
      data-estimate={coefficient.estimate}
      data-omitted={coefficient.omitted}
      className="align-top"
    >
      <th scope="row" className="rs-mono py-1 pr-4 text-left font-normal text-ink">
        {coefficient.term}
      </th>
      <td className="rs-mono py-1 pl-3 text-right text-ink">
        {coefficient.omitted ? (
          <span className="font-ui text-ink-3">(omitted)</span>
        ) : (
          <>
            <div>
              <span data-field="estimate">{fmtEstimate(coefficient.estimate)}</span>
              <span data-field="stars" className="inline-block w-[3ch] text-left">
                {mark}
              </span>
            </div>
            {coefficient.std_error !== null && (
              <div className="text-ink-2">
                <span data-field="std_error">({fmtEstimate(coefficient.std_error)})</span>
                <span className="inline-block w-[3ch]" />
              </div>
            )}
          </>
        )}
      </td>
      <td data-field="statistic" className="rs-mono py-1 pl-3 text-right text-ink">
        {coefficient.omitted || coefficient.statistic === null
          ? ""
          : minus(fmtFixed(coefficient.statistic, 2))}
      </td>
      <td data-field="p_value" className="rs-mono py-1 pl-3 text-right text-ink">
        {coefficient.omitted ? "" : fmtP(coefficient.p_value)}
      </td>
      <td data-field="ci" className="rs-mono py-1 pl-3 text-right whitespace-nowrap text-ink-2">
        {coefficient.omitted || !hasInterval
          ? ""
          : `[${fmtEstimate(coefficient.ci_low)}, ${fmtEstimate(coefficient.ci_high)}]`}
      </td>
    </tr>
  );
}

/**
 * An estimation result typeset like a journal table, with one-click copies of the same table as
 * LaTeX, Markdown or CSV and a button that marks the estimation sample in the data browser.
 */
export const RegressionCard = memo(function RegressionCard({
  card,
  extras,
  active,
  highlighting,
  onHighlightSample,
  selectedForTable = false,
  showTableCheckbox = false,
  onToggleTableSelect,
}: RegressionCardProps) {
  const store = useContext(StoreContext);
  const [copied, setCopied] = useState<{ format: ExportFormat; ok: boolean } | null>(null);
  const [preview, setPreview] = useState<ExportFormat | null>(null);
  const [openDiag, setOpenDiag] = useState<"singletons" | "weakid" | null>(null);

  const copy = async (format: ExportFormat) => {
    const surface =
      store?.transport.kind === "wasm"
        ? "wasm"
        : store?.transport.kind === "tauri"
          ? "desktop"
          : "serve";
    emitWorkbenchTelemetry("export_clicked", surface, { kind: "regression", format });
    const ok = await copyText(exportCard(card, format));
    setCopied({ format, ok });
    // Without clipboard access (plain-HTTP origins), show the text so it can be selected.
    if (!ok) setPreview(format);
    window.setTimeout(
      () => setCopied((current) => (current?.format === format ? null : current)),
      2400,
    );
  };

  const equations = [...new Set(card.coefficients.map((item) => item.equation ?? ""))];
  const showEquations = equations.length > 1;
  const vce = cardVceLabel(card, extras);
  const title = card.title ?? card.cmd;
  const numSingletons =
    typeof extras?.numSingletons === "number" && Number.isFinite(extras.numSingletons)
      ? extras.numSingletons
      : null;
  const weakId =
    typeof extras?.rkf === "number" && Number.isFinite(extras.rkf)
      ? {
          text: `Kleibergen–Paap rk Wald F ${fmtDiagNumber(extras.rkf)}`,
          scalar: "e(rkf)",
        }
      : typeof extras?.widstat === "number" && Number.isFinite(extras.widstat)
        ? {
            text: `Weak identification statistic ${fmtDiagNumber(extras.widstat)}`,
            scalar: "e(widstat)",
          }
        : null;
  const hasModelF = card.stats.some((stat) => stat.name === "F");

  return (
    <article
      data-testid={TESTIDS.regressionCard}
      data-cmd={card.cmd}
      data-depvar={card.depvar ?? ""}
      data-generation={card.estimation_generation}
      data-active={active}
      aria-label={`${title}${card.depvar ? ` of ${card.depvar}` : ""}`}
      className="max-w-[746px] rounded-card border border-line bg-raised p-4"
    >
      <header className="mb-3 flex items-start gap-3">
        <div className="min-w-0 flex-1">
          <h3 className="relative font-serif text-caption font-semibold text-ink">
            {weakId && !hasModelF ? (
              <span
                tabIndex={0}
                className="cursor-help underline decoration-dotted decoration-ink-3 underline-offset-4"
                onMouseEnter={() => setOpenDiag("weakid")}
                onMouseLeave={() => setOpenDiag((c) => (c === "weakid" ? null : c))}
                onFocus={() => setOpenDiag("weakid")}
                onBlur={() => setOpenDiag((c) => (c === "weakid" ? null : c))}
                onKeyDown={(event) => {
                  if (event.key === "Escape") setOpenDiag(null);
                }}
              >
                {title}
                <DiagnosticPopover
                  open={openDiag === "weakid"}
                  text={weakId.text}
                  scalar={weakId.scalar}
                />
              </span>
            ) : (
              title
            )}
            {card.depvar && (
              <>
                <span className="font-normal text-ink-3"> · dependent variable </span>
                <span className="rs-mono text-[13px] font-medium">{card.depvar}</span>
              </>
            )}
          </h3>
          <p className="rs-mono truncate text-dense text-ink-3" title={card.cmdline ?? card.cmd}>
            {card.cmdline ?? card.cmd}
          </p>
        </div>
        {!active && (
          <span className="rs-badge shrink-0" title="A later estimation replaced these results">
            earlier estimates
          </span>
        )}
      </header>

      <div className="overflow-x-auto">
        <table
          data-testid={TESTIDS.coefficientTable}
          className="w-full border-collapse text-dense"
          style={{
            borderTop: "1.5px solid var(--rs-ink)",
            borderBottom: "1.5px solid var(--rs-ink)",
          }}
        >
          <thead>
            <tr style={{ borderBottom: "1px solid var(--rs-ink)" }}>
              <th scope="col" className="py-1.5 pr-4 text-left font-medium text-ink-2">
                {card.depvar ? <span className="rs-mono">{card.depvar}</span> : "Term"}
              </th>
              <th scope="col" className="py-1.5 pl-3 text-right font-medium text-ink-2">
                Coefficient
                <span className="inline-block w-[3ch]" />
              </th>
              <th scope="col" className="py-1.5 pl-3 text-right font-medium text-ink-2">
                <i>{card.statistic}</i>
              </th>
              <th scope="col" className="py-1.5 pl-3 text-right font-medium text-ink-2">
                P&gt;|<i>{card.statistic}</i>|
              </th>
              <th scope="col" className="py-1.5 pl-3 text-right font-medium text-ink-2">
                [{fmtLevel(card.level)}% conf. interval]
              </th>
            </tr>
          </thead>
          <tbody>
            {equations.map((equation) => (
              <Fragment key={equation}>
                {showEquations && (
                  <tr>
                    <th
                      scope="rowgroup"
                      colSpan={5}
                      className="rs-mono pt-2 pb-0.5 text-left font-semibold text-ink"
                    >
                      {equation || "(main)"}
                    </th>
                  </tr>
                )}
                {card.coefficients
                  .filter((item) => (item.equation ?? "") === equation)
                  .map((item) => (
                    <CoefficientRow key={`${equation}:${item.term}`} coefficient={item} />
                  ))}
              </Fragment>
            ))}
          </tbody>
        </table>
      </div>

      <p className="mt-1.5 text-badge text-ink-3">
        {seLabel(card)} in parentheses. <span className="rs-mono">*</span> p&lt;0.1,{" "}
        <span className="rs-mono">**</span> p&lt;0.05, <span className="rs-mono">***</span>{" "}
        p&lt;0.01
      </p>

      <dl
        data-testid={TESTIDS.fitStats}
        className="mt-3 grid grid-cols-[repeat(auto-fill,minmax(132px,1fr))] gap-x-4 gap-y-2"
      >
        {card.stats.map((stat) => {
          const diagKind =
            stat.name === "N" && numSingletons !== null
              ? ("singletons" as const)
              : stat.name === "F" && weakId !== null
                ? ("weakid" as const)
                : null;
          const diagText =
            diagKind === "singletons" && numSingletons !== null
              ? {
                  text: `Singletons dropped ${numSingletons.toLocaleString("en-US")}`,
                  scalar: "e(num_singletons)",
                }
              : diagKind === "weakid" && weakId !== null
                ? weakId
                : null;
          return (
            <div
              key={stat.name}
              data-stat={stat.name}
              data-value={stat.value}
              tabIndex={diagKind ? 0 : undefined}
              className={diagKind ? "relative cursor-help rounded-badge" : undefined}
              onMouseEnter={diagKind ? () => setOpenDiag(diagKind) : undefined}
              onMouseLeave={
                diagKind ? () => setOpenDiag((c) => (c === diagKind ? null : c)) : undefined
              }
              onFocus={diagKind ? () => setOpenDiag(diagKind) : undefined}
              onBlur={
                diagKind ? () => setOpenDiag((c) => (c === diagKind ? null : c)) : undefined
              }
              onKeyDown={
                diagKind
                  ? (event) => {
                      if (event.key === "Escape") setOpenDiag(null);
                    }
                  : undefined
              }
            >
              <dt
                className={`text-badge text-ink-3 ${
                  diagKind ? "underline decoration-dotted underline-offset-2" : ""
                }`}
              >
                {stat.label}
              </dt>
              <dd className="rs-mono text-ui text-ink">
                {stat.name === "N" || stat.name === "N_clust"
                  ? Number.isInteger(stat.value)
                    ? stat.value.toLocaleString("en-US")
                    : fmtStat(stat)
                  : minus(fmtStat(stat))}
              </dd>
              {diagText && (
                <DiagnosticPopover
                  open={openDiag === diagKind}
                  text={diagText.text}
                  scalar={diagText.scalar}
                />
              )}
            </div>
          );
        })}
        {extras?.absorbed && (
          <div data-stat="absorbed">
            <dt className="text-badge text-ink-3">Absorbed FE</dt>
            <dd className="rs-mono text-ui text-ink">{extras.absorbed}</dd>
          </div>
        )}
        {vce && (
          <div data-stat="vce">
            <dt className="text-badge text-ink-3">VCE</dt>
            <dd className="rs-mono text-ui text-ink">{vce}</dd>
          </div>
        )}
      </dl>

      <footer className="group/footer mt-3 flex flex-wrap items-center gap-2 border-t border-line pt-3">
        <span className="text-dense text-ink-3">Copy as</span>
        {COPY_BUTTONS.map(({ format, testid }) => {
          const done = copied?.format === format && copied.ok;
          return (
            <button
              key={format}
              type="button"
              data-testid={testid}
              data-copied={done}
              className="rs-btn rs-btn-sm"
              onClick={() => void copy(format)}
            >
              {done ? <CheckIcon size={13} className="text-ok" /> : <CopyIcon size={13} />}
              <span>{EXPORT_LABELS[format]}</span>
            </button>
          );
        })}
        {onToggleTableSelect && (
          <label
            className={`inline-flex cursor-pointer items-center gap-1.5 text-dense text-ink-2 transition-opacity select-none ${
              showTableCheckbox || selectedForTable
                ? "opacity-100"
                : "opacity-0 group-hover/footer:opacity-100 group-focus-within/footer:opacity-100 focus-within:opacity-100"
            }`}
          >
            <input
              type="checkbox"
              data-testid={TESTIDS.includeInTableCheckbox}
              checked={selectedForTable}
              onChange={onToggleTableSelect}
              className="h-3.5 w-3.5 accent-accent"
            />
            <span>Include in table</span>
          </label>
        )}
        <span
          role="status"
          aria-live="polite"
          data-testid={TESTIDS.copyStatus}
          className={`flex items-center gap-1 text-dense ${copied?.ok === false ? "text-warn" : "text-ok"}`}
        >
          {copied &&
            (copied.ok ? (
              `${EXPORT_LABELS[copied.format]} copied`
            ) : (
              <>
                <AlertIcon size={13} />
                Clipboard unavailable: select the text below
              </>
            ))}
        </span>
        <span className="flex-1" />
        <button
          type="button"
          data-testid={TESTIDS.exportPreviewToggle}
          className="rs-btn rs-btn-sm rs-btn-ghost"
          aria-expanded={preview !== null}
          onClick={() => setPreview(preview === null ? "latex" : null)}
        >
          <ChevronIcon direction={preview === null ? "right" : "down"} size={13} />
          <span>Preview</span>
        </button>
        <button
          type="button"
          data-testid={TESTIDS.highlightEsampleButton}
          className="rs-btn rs-btn-sm"
          aria-pressed={active && highlighting}
          disabled={!active}
          title={
            active
              ? "Mark the observations used by this estimation in the data browser"
              : "A later estimation replaced e(sample)"
          }
          onClick={onHighlightSample}
        >
          <TargetIcon size={13} />
          <span>
            Highlight <span className="rs-mono">e(sample)</span>
          </span>
        </button>
      </footer>

      {preview !== null && (
        <div className="mt-3">
          <div role="tablist" aria-label="Export format" className="flex border-b border-line bg-sunken">
            {COPY_BUTTONS.map(({ format }) => (
              <button
                key={format}
                type="button"
                role="tab"
                aria-selected={preview === format}
                className="rs-tab"
                onClick={() => setPreview(format)}
              >
                {EXPORT_LABELS[format]}
              </button>
            ))}
          </div>
          <pre
            data-testid={TESTIDS.exportPreview}
            data-format={preview}
            tabIndex={0}
            className="rs-mono max-h-64 overflow-auto bg-sunken p-3 text-dense text-ink select-all"
          >
            {exportCard(card, preview)}
          </pre>
        </div>
      )}
    </article>
  );
});
