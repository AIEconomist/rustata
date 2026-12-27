import {
  createElement,
  memo,
  useContext,
  useEffect,
  useMemo,
  useRef,
  useState,
  type CSSProperties,
  type KeyboardEvent,
  type MouseEvent,
  type PointerEvent,
  type ReactElement,
} from "react";
import { flushSync } from "react-dom";

import { AlertIcon, CheckIcon, CopyIcon, DownloadIcon } from "../chrome/icons";
import { ResolvedThemeContext, copyText } from "../lib/browser";
import { emitWorkbenchTelemetry } from "../lib/telemetry";
import type { PlotSpec } from "../protocol/types";
import { StoreContext } from "../state/hooks";
import { TESTIDS } from "../testids";
import { DotsImage } from "./DotsImage";
import { coefplotToTsv } from "./exporters";
import {
  downloadPlotPng,
  downloadPlotSvg,
  isDrawnSvg,
  plotSvgDocument,
  svgDataUrl,
} from "./plot/export";
import { findTarget } from "./plot/hit";
import { hasDrawableLayers, renderPlot, type HitTarget } from "./plot/render";
import type { SvgNode } from "./plot/svg";
import { figureTokens } from "./plot/tokens";

const REACT_ATTRS: Record<string, string> = {
  class: "className",
  "text-anchor": "textAnchor",
  "font-size": "fontSize",
  "font-family": "fontFamily",
  "font-weight": "fontWeight",
  "fill-opacity": "fillOpacity",
  "stroke-width": "strokeWidth",
  "stroke-dasharray": "strokeDasharray",
  "stroke-linejoin": "strokeLinejoin",
  "stroke-linecap": "strokeLinecap",
  "shape-rendering": "shapeRendering",
};

function reactProps(attrs: SvgNode["attrs"]): Record<string, unknown> {
  const props: Record<string, unknown> = {};
  for (const [name, value] of Object.entries(attrs)) {
    if (name === "style" || name === "xmlns") continue;
    props[REACT_ATTRS[name] ?? name] = value;
  }
  return props;
}

/** Nodes as elements; `drawDots` draws a run of neighbouring nodes that carry `dots`. */
function toElements(
  nodes: SvgNode[],
  drawDots: (run: SvgNode[], key: number) => ReactElement,
): ReactElement[] {
  const elements: ReactElement[] = [];
  for (let i = 0; i < nodes.length; i += 1) {
    const node = nodes[i];
    if (node.dots) {
      const run = [node];
      while (nodes[i + 1]?.dots) run.push(nodes[(i += 1)]);
      elements.push(drawDots(run, i));
      continue;
    }
    const children = node.text ?? toElements(node.children, drawDots);
    elements.push(createElement(node.tag, { key: i, ...reactProps(node.attrs) }, children));
  }
  return elements;
}

/** A figure with more scatter and connected points than this draws them as one picture. */
const DOT_LIMIT = 2000;

function Tooltip({
  target,
  scale,
  width,
}: {
  target: HitTarget;
  scale: number;
  width: number;
}) {
  const left = target.x * scale;
  const top = (target.rect ? target.rect.y : target.y) * scale;
  const flip = left > width * 0.62;
  const style: CSSProperties = {
    left,
    top,
    transform: `translate(${flip ? "calc(-100% - 12px)" : "12px"}, calc(-100% - 8px))`,
  };
  return (
    <div
      role="tooltip"
      data-testid={TESTIDS.plotTooltip}
      data-layer={target.layer}
      style={style}
      className="rs-mono pointer-events-none absolute z-10 rounded-control border border-line bg-raised px-2 py-1.5 text-dense whitespace-nowrap text-ink shadow-popover"
    >
      {target.title && (
        <div className="mb-0.5 flex items-center gap-1.5 font-semibold">
          <span
            aria-hidden="true"
            className="inline-block h-2 w-2 rounded-full"
            style={{ background: target.color }}
          />
          <span className="font-ui">{target.title}</span>
        </div>
      )}
      <dl className="grid grid-cols-[auto_auto] gap-x-3">
        {target.rows.map(([name, value]) => (
          <div key={name} className="contents">
            <dt className="font-ui text-ink-3">{name}</dt>
            <dd className="rs-num text-right">{value}</dd>
          </div>
        ))}
      </dl>
    </div>
  );
}

/**
 * A plot in the results stream: the `PlotSpec` drawn as a responsive SVG in the current theme,
 * with hover readouts of exact values and one-click SVG and PNG downloads.
 */
export const PlotCard = memo(function PlotCard({ spec }: { spec: PlotSpec }) {
  const store = useContext(StoreContext);
  const theme = useContext(ResolvedThemeContext);
  const surface =
    store?.transport.kind === "wasm"
      ? "wasm"
      : store?.transport.kind === "tauri"
        ? "desktop"
        : "serve";
  const drawable = hasDrawableLayers(spec);
  const [dotLimit, setDotLimit] = useState(DOT_LIMIT);
  // Paper is finer than the screen that the picture is made for, so the page prints circles.
  const [printing, setPrinting] = useState(false);
  useEffect(() => {
    // The browser takes the page as it is when the event ends.
    const before = () => flushSync(() => setPrinting(true));
    const after = () => setPrinting(false);
    window.addEventListener("beforeprint", before);
    window.addEventListener("afterprint", after);
    return () => {
      window.removeEventListener("beforeprint", before);
      window.removeEventListener("afterprint", after);
    };
  }, []);
  const limit = printing ? Number.POSITIVE_INFINITY : dotLimit;
  const plot = useMemo(
    () => (drawable ? renderPlot(spec, theme, limit) : null),
    [spec, theme, drawable, limit],
  );
  // Built once per figure: moving the pointer only renders the hover layer.
  const figure = useMemo(() => {
    if (!plot) return null;
    const { root, width, height } = plot;
    const drawCircles = () => setDotLimit(Number.POSITIVE_INFINITY);
    return toElements(root.children, (run, key) => (
      <DotsImage key={key} groups={run} width={width} height={height} onFail={drawCircles} />
    ));
  }, [plot]);
  const tokens = figureTokens(theme);
  const frame = useRef<HTMLDivElement>(null);
  const [hover, setHover] = useState<{ target: HitTarget; scale: number; width: number } | null>(
    null,
  );
  const [note, setNote] = useState<{ tone: "ok" | "error"; text: string } | null>(null);
  const [menu, setMenu] = useState<{ x: number; y: number } | null>(null);
  const coefTsv = useMemo(() => coefplotToTsv(spec), [spec]);

  useEffect(() => {
    if (!menu) return;
    const close = () => setMenu(null);
    const onKey = (event: globalThis.KeyboardEvent) => {
      if (event.key === "Escape") setMenu(null);
    };
    window.addEventListener("mousedown", close);
    window.addEventListener("keydown", onKey);
    return () => {
      window.removeEventListener("mousedown", close);
      window.removeEventListener("keydown", onKey);
    };
  }, [menu]);

  const openCoefMenu = (x: number, y: number) => {
    if (!coefTsv) return;
    setMenu({ x: Math.max(8, x), y: Math.max(8, y) });
  };

  const onFrameContextMenu = (event: MouseEvent<HTMLDivElement>) => {
    if (!coefTsv) return;
    event.preventDefault();
    const rect = frame.current?.getBoundingClientRect();
    openCoefMenu(
      rect ? event.clientX - rect.left : 16,
      rect ? event.clientY - rect.top : 16,
    );
  };

  const onFrameKeyDown = (event: KeyboardEvent<HTMLDivElement>) => {
    if (!coefTsv) return;
    if (event.key === "ContextMenu" || (event.shiftKey && event.key === "F10")) {
      event.preventDefault();
      openCoefMenu(16, 16);
    } else if (event.key === "Escape") {
      setMenu(null);
    }
  };

  const copyPlottedCoefs = () => {
    if (!coefTsv) return;
    setMenu(null);
    emitWorkbenchTelemetry("export_clicked", surface, { kind: "plot", format: "coefplot_tsv" });
    void copyText(coefTsv).then((copied) =>
      copied ? say("ok", "Coefficients copied") : say("error", "Copy failed"),
    );
  };

  const say = (tone: "ok" | "error", text: string) => {
    setNote({ tone, text });
    window.setTimeout(() => setNote((current) => (current?.text === text ? null : current)), 2400);
  };

  const onPointerMove = (event: PointerEvent<SVGSVGElement>) => {
    if (!plot) return;
    const rect = event.currentTarget.getBoundingClientRect();
    if (rect.width <= 0) return;
    const scale = rect.width / plot.width;
    const x = (event.clientX - rect.left) / scale;
    const y = (event.clientY - rect.top) / scale;
    const target = findTarget(plot.targets, x, y);
    setHover((current) =>
      target === null
        ? null
        : current?.target === target && current.scale === scale
          ? current
          : { target, scale, width: rect.width },
    );
  };

  const canExport = plotSvgDocument(spec) !== null;

  const overlay: ReactElement[] = [];
  if (hover && plot) {
    const { target } = hover;
    if (target.crosshair) {
      overlay.push(
        <line
          key="crosshair"
          className="rs-hover-crosshair"
          x1={target.x}
          x2={target.x}
          y1={target.crosshair.y0}
          y2={target.crosshair.y1}
          stroke={tokens.refline}
          strokeWidth={1}
        />,
      );
    }
    overlay.push(
      target.rect ? (
        <rect
          key="mark"
          className="rs-hover-mark"
          x={target.rect.x}
          y={target.rect.y}
          width={target.rect.width}
          height={target.rect.height}
          fill="none"
          stroke={tokens.ink}
          strokeWidth={1.25}
        />
      ) : (
        <circle
          key="mark"
          className="rs-hover-mark"
          cx={target.x}
          cy={target.y}
          r={(target.radius ?? 3) + 2.5}
          fill="none"
          stroke={tokens.ink}
          strokeWidth={1.25}
        />
      ),
    );
  }

  const label = spec.title ?? spec.name ?? `${spec.kind} plot`;

  return (
    <figure
      data-testid={TESTIDS.plotCard}
      data-plot-id={spec.id}
      data-plot-kind={spec.kind}
      aria-label={label}
      className="m-0 max-w-[746px] rounded-card border border-line bg-raised p-3"
    >
      <div className="mb-2 flex items-center gap-2">
        <figcaption className="rs-mono min-w-0 flex-1 truncate text-dense text-ink-3" title={spec.command ?? undefined}>
          {spec.command ?? spec.name ?? spec.id}
        </figcaption>
        {note && (
          <span
            role="status"
            className={`flex items-center gap-1 text-dense ${note.tone === "ok" ? "text-ok" : "text-danger"}`}
          >
            {note.tone === "ok" ? <CheckIcon size={13} /> : <AlertIcon size={13} />}
            {note.text}
          </span>
        )}
        <button
          type="button"
          data-testid={TESTIDS.downloadSvgButton}
          className="rs-btn rs-btn-sm"
          disabled={!canExport}
          title="Download as SVG"
          onClick={() => {
            emitWorkbenchTelemetry("export_clicked", surface, { kind: "plot", format: "svg" });
            if (downloadPlotSvg(spec)) say("ok", "SVG saved");
          }}
        >
          <DownloadIcon size={13} />
          <span>SVG</span>
        </button>
        <button
          type="button"
          data-testid={TESTIDS.downloadPngButton}
          className="rs-btn rs-btn-sm"
          disabled={!canExport}
          title="Download as PNG (2×)"
          onClick={() => {
            emitWorkbenchTelemetry("export_clicked", surface, { kind: "plot", format: "png" });
            downloadPlotPng(spec).then(
              (saved) => saved && say("ok", "PNG saved"),
              () => say("error", "PNG export failed"),
            );
          }}
        >
          <DownloadIcon size={13} />
          <span>PNG</span>
        </button>
        <button
          type="button"
          className="rs-btn rs-btn-sm"
          disabled={!canExport}
          title="Copy the SVG markup"
          onClick={() => {
            const doc = plotSvgDocument(spec);
            if (!doc) return;
            emitWorkbenchTelemetry("export_clicked", surface, { kind: "plot", format: "svg_copy" });
            void copyText(doc.text).then((copied) =>
              copied ? say("ok", "SVG copied") : say("error", "Copy failed"),
            );
          }}
        >
          <CopyIcon size={13} />
          <span>Copy</span>
        </button>
      </div>

      <div
        ref={frame}
        className="relative"
        style={{ maxWidth: plot?.width ?? 720 }}
        tabIndex={coefTsv ? 0 : undefined}
        onContextMenu={coefTsv ? onFrameContextMenu : undefined}
        onKeyDown={coefTsv ? onFrameKeyDown : undefined}
      >
        {plot ? (
          <svg
            {...reactProps(plot.root.attrs)}
            data-testid={TESTIDS.plotCardSvg}
            data-theme={theme}
            width="100%"
            height={undefined}
            aria-label={plot.label}
            style={{
              display: "block",
              width: "100%",
              height: "auto",
              fontVariantNumeric: "tabular-nums",
              borderRadius: 4,
            }}
            onPointerMove={onPointerMove}
            onPointerLeave={() => setHover(null)}
          >
            {figure}
            {overlay.length > 0 && (
              <g className="rs-hover" pointerEvents="none">
                {overlay}
              </g>
            )}
          </svg>
        ) : isDrawnSvg(spec.svg) ? (
          <img
            data-testid={TESTIDS.plotCardSvg}
            data-source="kernel"
            src={svgDataUrl(spec.svg)}
            alt={label}
            style={{ display: "block", width: "100%", height: "auto" }}
          />
        ) : (
          <p className="py-6 text-center text-dense text-ink-3">This graph has nothing to draw.</p>
        )}
        {hover && <Tooltip target={hover.target} scale={hover.scale} width={hover.width} />}
        {menu && coefTsv && (
          <div
            role="menu"
            aria-label="Plot actions"
            className="rs-popover absolute z-30 min-w-[196px] py-1"
            style={{ left: Math.min(menu.x, 420), top: menu.y }}
            onMouseDown={(event) => event.stopPropagation()}
          >
            <button
              type="button"
              role="menuitem"
              autoFocus
              data-testid={TESTIDS.copyPlottedCoefsButton}
              className="rs-menu-item"
              onClick={copyPlottedCoefs}
            >
              <span>Copy plotted coefficients</span>
            </button>
          </div>
        )}
      </div>
    </figure>
  );
});
