/**
 * What stays usable when something can't be drawn. Without a boundary, React empties the whole
 * window on the first error while drawing, whichever small part it was.
 */

import {
  Component,
  useContext,
  useEffect,
  useId,
  useRef,
  useState,
  type ContextType,
  type ReactNode,
  type RefObject,
} from "react";

import { copyText } from "../lib/browser";
import { emitWorkbenchTelemetry, scrubErrorText } from "../lib/telemetry";
import { StoreContext } from "../state/hooks";
import type { WorkbenchStore } from "../state/store";
import { TESTIDS } from "../testids";
import { AlertIcon } from "./icons";

/** Which part failed, in usage reports. Fixed names only: never the user's text. */
export type RenderErrorSource =
  | "result_card_plot"
  | "result_card_table"
  | "result_card"
  | "data_browser"
  | "inspector"
  | "app_root";

interface RenderBoundaryProps {
  source: RenderErrorSource;
  /** What is drawn. When it changes, drawing is tried again. */
  subject?: unknown;
  /** Shown instead of the children after an error; `retry` draws them again. */
  fallback: (retry: () => void) => ReactNode;
  children: ReactNode;
}

interface RenderBoundaryState {
  failed: boolean;
  subject: unknown;
}

export class RenderBoundary extends Component<RenderBoundaryProps, RenderBoundaryState> {
  static contextType = StoreContext;
  declare context: ContextType<typeof StoreContext>;

  state: RenderBoundaryState = { failed: false, subject: this.props.subject };
  private reported = false;

  static getDerivedStateFromError(): Partial<RenderBoundaryState> {
    return { failed: true };
  }

  static getDerivedStateFromProps(
    { subject }: RenderBoundaryProps,
    state: RenderBoundaryState,
  ): RenderBoundaryState | null {
    return subject === state.subject ? null : { failed: false, subject };
  }

  componentDidCatch(error: unknown) {
    // One report per place, however often drawing it is tried again.
    if (this.reported) return;
    this.reported = true;
    const kind = this.context?.transport.kind;
    emitWorkbenchTelemetry(
      "workbench_exception",
      kind === "wasm" ? "wasm" : kind === "tauri" ? "desktop" : "serve",
      {
        error_type: "react_render_error",
        source: this.props.source,
        error_message: scrubErrorText((error instanceof Error && error.message) || "Render error"),
      },
    );
  }

  private retry = () => this.setState({ failed: false });

  render() {
    return this.state.failed ? this.props.fallback(this.retry) : this.props.children;
  }
}

/** The card in place of something that couldn't be drawn. */
export function RenderProblem({
  title,
  action,
  children,
}: {
  title: string;
  action?: ReactNode;
  children: ReactNode;
}) {
  const headingId = useId();
  return (
    <article
      aria-labelledby={headingId}
      data-testid={TESTIDS.renderProblem}
      className="max-w-3xl min-w-0 rounded-card border border-line bg-raised p-3 text-ink"
    >
      <h3
        id={headingId}
        className="m-0 flex items-start gap-2 font-serif text-caption font-semibold text-ink"
      >
        <AlertIcon className="mt-0.5 shrink-0 text-warn" />
        <span className="min-w-0">{title}</span>
      </h3>
      <p className="mt-1.5 mb-0 max-w-prose text-ui leading-relaxed text-ink-2 text-pretty">
        {children}
      </p>
      {action && <div className="mt-3">{action}</div>}
    </article>
  );
}

function PaneProblem({
  name,
  collapsed,
  frame,
  retry,
}: {
  name: string;
  collapsed: boolean;
  frame: RefObject<HTMLDivElement | null>;
  retry: () => void;
}) {
  const button = useRef<HTMLButtonElement>(null);
  // Trying again failed, at once or when the data arrived: the focus goes back to the button.
  useEffect(() => {
    if (frame.current && frame.current === document.activeElement) button.current?.focus();
  }, [frame]);

  const title = `The ${name} couldn’t be drawn`;
  const action = (
    <button
      ref={button}
      type="button"
      className="rs-btn rs-btn-sm shrink-0"
      onClick={() => {
        // This button goes now, also when a new one takes its place. The pane keeps the focus.
        const pane = frame.current;
        if (pane) {
          pane.tabIndex = -1;
          pane.setAttribute("role", "group");
          pane.setAttribute("aria-label", name);
          pane.focus();
        }
        retry();
      }}
    >
      Try again
    </button>
  );
  if (collapsed) {
    return (
      <div role="alert" className="flex h-full items-center bg-panel px-3">
        <article
          aria-label={title}
          data-testid={TESTIDS.renderProblem}
          className="flex min-w-0 items-center gap-2"
        >
          <AlertIcon className="shrink-0 text-warn" />
          <span className="truncate text-ui text-ink">{title}</span>
          {action}
        </article>
      </div>
    );
  }
  return (
    <div role="alert" className="h-full overflow-auto bg-panel p-3">
      <RenderProblem title={title} action={action}>
        Your data is still in memory, and the rest of the window still works.
      </RenderProblem>
    </div>
  );
}

/** A pane that can fail alone, so that the editor and the results stay in use. */
export function PaneBoundary({
  source,
  name,
  collapsed = false,
  children,
}: {
  source: RenderErrorSource;
  /** The pane in a sentence, such as "data browser". */
  name: string;
  /** Only one line of the pane shows. */
  collapsed?: boolean;
  children: ReactNode;
}) {
  const frame = useRef<HTMLDivElement>(null);
  return (
    <div ref={frame} className="rs-pane-frame h-full min-h-0">
      <RenderBoundary
        source={source}
        fallback={(retry) => (
          <PaneProblem name={name} collapsed={collapsed} frame={frame} retry={retry} />
        )}
      >
        {children}
      </RenderBoundary>
    </div>
  );
}

/** The do-file, when a reload would lose some of it. */
function textAtRisk(store: WorkbenchStore | null): string {
  try {
    const { text, savedText } = store!.getState().doc;
    // The browser version saves into the tab, so there a saved do-file goes as well.
    const lost = store!.transport.kind === "wasm" ? text.trim() !== "" : text !== savedText;
    return lost ? text : "";
  } catch {
    // The state may be what can't be drawn. This screen has to appear all the same.
    return "";
  }
}

/** Instead of the whole window. The session goes on without it: only the drawing stopped. */
function WindowProblem({ onRetry }: { onRetry: () => void }) {
  const store = useContext(StoreContext);
  const text = textAtRisk(store);
  const [note, setNote] = useState("");
  const dialog = useRef<HTMLDivElement>(null);
  useEffect(() => dialog.current?.focus(), []);

  return (
    <main className="flex h-full items-center justify-center overflow-auto bg-app p-6">
      <div
        ref={dialog}
        role="alertdialog"
        aria-labelledby="rs-window-problem-title"
        aria-describedby="rs-window-problem-help"
        tabIndex={-1}
        data-testid={TESTIDS.windowProblem}
        className="my-auto w-full max-w-[440px] rounded-card border border-line bg-raised p-6 shadow-popover outline-none"
      >
        <h1 id="rs-window-problem-title" className="font-serif text-headline font-semibold text-ink">
          Rustata couldn’t draw this window
        </h1>
        <div id="rs-window-problem-help" className="text-ui text-ink-2 text-pretty">
          <p className="mt-1 mb-0">
            Your data, results and do-file are still there. Try again first: that keeps them.
          </p>
          <p className="mt-2 mb-0">
            If that doesn’t help, reload the window. Reloading clears{" "}
            {store?.transport.kind === "wasm"
              ? `the data, files and results in this tab${text && ", so copy your do-file first"}`
              : `the results on screen${text && " and the unsaved changes to your do-file, so copy it first"}`}
            .
          </p>
        </div>
        <div className="mt-5 flex flex-wrap items-center justify-end gap-2">
          <span role="status" className="mr-auto text-dense text-ink-2">
            {note}
          </span>
          {text && (
            <button
              type="button"
              className="rs-btn"
              onClick={() =>
                void copyText(text).then((copied) => setNote(copied ? "Copied" : "Copy failed"))
              }
            >
              Copy do-file
            </button>
          )}
          <button type="button" className="rs-btn" onClick={() => window.location.reload()}>
            Reload
          </button>
          <button type="button" className="rs-btn" onClick={onRetry}>
            Try again
          </button>
        </div>
      </div>
    </main>
  );
}

/** The last resort, around the whole app. */
export function WindowBoundary({ children }: { children: ReactNode }) {
  return (
    <RenderBoundary source="app_root" fallback={(retry) => <WindowProblem onRetry={retry} />}>
      {children}
    </RenderBoundary>
  );
}
