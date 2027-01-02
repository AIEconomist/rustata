import {
  memo,
  useCallback,
  useEffect,
  useId,
  useLayoutEffect,
  useMemo,
  useRef,
  useState,
  type FormEvent,
  type KeyboardEvent,
} from "react";

import {
  AlertIcon,
  CheckIcon,
  CopyIcon,
  EnterIcon,
  StopIcon,
  TableIcon,
  TrashIcon,
  UploadIcon,
} from "../chrome/icons";
import { RenderBoundary, RenderProblem } from "../chrome/RenderBoundary";
import { computeCompletions, type StataCompletionMatch } from "../editor/completions";
import { copyText, shortcutLabel } from "../lib/browser";
import { isBetaEmbedMode, supportTarget, useCatalogRequest } from "../lib/embedBridge";
import { useStore, useWorkbench } from "../state/hooks";
import { cardExtrasFromWire, MAX_EARLIER_CARDS, type StreamEntry } from "../state/store";
import { TESTIDS } from "../testids";
import { BinaryPackageGuidanceCard } from "./BinaryPackageGuidanceCard";
import { toCombinedLatex } from "./exporters";
import { hostPath } from "./hostPath";
import { comesWithStata, missingSysuseFile } from "./missingSysuse";
import { OutputText } from "./OutputText";
import { PlotCard } from "./PlotCard";
import { RegressionCard } from "./RegressionCard";

const COLLAPSED_LINES = 8;

/** A small button that wraps its label instead of overflowing a narrow results pane. */
const HINT_BUTTON = "rs-btn rs-btn-sm h-auto min-h-6 max-w-full py-0.5 text-left whitespace-normal";

function formatDuration(ms: number | null): string {
  if (ms === null) return "";
  if (ms < 1000) return `${Math.round(ms)} ms`;
  if (ms < 60_000) return `${(ms / 1000).toFixed(ms < 10_000 ? 2 : 1)} s`;
  const minutes = Math.floor(ms / 60_000);
  return `${minutes} min ${Math.round((ms - minutes * 60_000) / 1000)} s`;
}

/** The command as Stata would echo it: `. ` on the first line, `> ` on continuations. */
function CommandEcho({ code }: { code: string }) {
  const [expanded, setExpanded] = useState(false);
  const lines = code.split("\n");
  const shown = expanded || lines.length <= COLLAPSED_LINES ? lines : lines.slice(0, COLLAPSED_LINES);
  return (
    <div className="min-w-0 flex-1">
      <pre
        data-testid={TESTIDS.streamCommand}
        className="rs-mono m-0 overflow-x-auto text-ui whitespace-pre text-ink"
      >
        {shown.map((line, index) => (
          <span key={index} className="block">
            <span aria-hidden="true" className="text-ink-3 select-none">
              {index === 0 ? ". " : "> "}
            </span>
            {line}
          </span>
        ))}
      </pre>
      {lines.length > COLLAPSED_LINES && (
        <button
          type="button"
          className="mt-0.5 text-dense text-accent hover:underline"
          aria-expanded={expanded}
          onClick={() => setExpanded(!expanded)}
        >
          {expanded ? "Show less" : `Show all ${lines.length} lines`}
        </button>
      )}
    </div>
  );
}

function entryModels(entry: StreamEntry) {
  const earlier = (entry.earlierCards ?? []).slice(0, MAX_EARLIER_CARDS).map((card, index) => ({
    key: `${entry.key}:model:${index}`,
    card,
    extras: cardExtrasFromWire(card),
  }));
  return entry.card
    ? [
        ...earlier,
        {
          key: entry.key,
          card: entry.card,
          extras: entry.cardExtras ?? cardExtrasFromWire(entry.card),
        },
      ]
    : earlier;
}

interface EntryViewProps {
  entry: StreamEntry;
  activeSessionId: string | null;
  activeGeneration: number | null;
  highlighting: boolean;
  onHighlight: () => void;
  canJumpError: boolean;
  onJumpError: (entryKey: string) => void;
  selectedSet: ReadonlySet<string>;
  showTableCheckbox: boolean;
  onToggleTableSelect: (entryKey: string) => void;
  /** Set in the browser version, which has only the files the user picks. */
  onPickFiles?: () => void;
}

const messages = {
  idle: "",
  pending: "Submitting…",
  created: "Request received.",
  already_voted: "You’ve already asked for this.",
  covered: "Already supported.",
  denied: "We can’t take this request right now.",
  limited: "Request limit reached. Try again later.",
  retry: "Your request didn’t go through. Try again.",
};
function Support({ entry }: { entry: StreamEntry }) {
  const { enabled, status, request } = useCatalogRequest();
  const [typed, setTyped] = useState("");
  const target = supportTarget(entry);
  if (!enabled || !target) return null;
  const { kind } = target;
  const value = target.value || typed.toLowerCase();
  const valid = (kind === "package" ? /^[a-z0-9_]{1,64}$/ : /^[a-z_][a-z0-9_]{0,31}$/).test(value);
  const done = ["created", "already_voted", "covered"].includes(status);
  const known = entry.diagnostic?.native_equivalent || status === "covered";
  return (
    <div className="mt-2 text-ui text-ink">
      {!known && !done && (
        <>
          {!target.value && (
            <label>
              Enter a {kind} name{" "}
              <input
                className="rs-mono min-h-11 max-w-full border border-line bg-transparent p-1"
                value={typed}
                onChange={(e) => setTyped(e.target.value)}
                disabled={status === "pending"}
              />
            </label>
          )}
          <p>We keep your request with your account. Other visitors don’t see it.</p>
          <button
            type="button"
            className="rs-btn my-1 h-auto min-h-11 max-w-full py-1.5 whitespace-normal [overflow-wrap:anywhere]"
            disabled={!valid || status === "pending"}
            onClick={() => request({ kind, value })}
          >
            Request native support{valid ? " for " + value : ""}
          </button>
        </>
      )}
      <p role="status">{messages[status]}</p>
      <a
        className="inline-flex min-h-11 items-center underline"
        href={known ? "/packages" : "/packages#requests"}
        target="_blank"
        rel="noopener noreferrer"
      >
        {known ? "View supported commands" : "See the docket"}
      </a>
    </div>
  );
}

/**
 * Under the engine's `file "auto.dta" not found`: why `sysuse` cannot find it, and what to open
 * instead. The tutorials are in the browser's workspace only.
 */
function SysuseHint({ file }: { file: string }) {
  const store = useStore();
  const connected = useWorkbench((state) => state.connection.state === "connected");
  const isWasm = useWorkbench((state) => state.transportKind === "wasm");
  const headingId = useId();
  const tutorialsId = useId();
  const known = comesWithStata(file);
  return (
    <div className="@container mt-3 max-w-3xl min-w-0">
      <article
        aria-labelledby={headingId}
        data-testid={TESTIDS.sysuseHint}
        data-file={file}
        className="min-w-0 rounded-card border border-line bg-raised p-3 text-ink @[360px]:p-4"
      >
        <h3
          id={headingId}
          className="m-0 font-serif text-caption font-semibold text-ink wrap-anywhere"
        >
          {known ? (
            <>
              <span className="rs-mono text-ui font-semibold">{file}</span> isn’t
            </>
          ) : (
            <>
              Stata’s <span className="rs-mono text-ui font-semibold">sysuse</span> datasets aren’t
            </>
          )}{" "}
          included in Rustata
        </h3>
        <p className="mt-2 mb-0 max-w-prose text-ui leading-relaxed text-ink-2 text-pretty">
          {known && "It comes with Stata. "}
          {isWasm
            ? "Start from a tutorial or your own data instead."
            : "Open a dataset of your own instead."}
        </p>
        {isWasm && (
          <div className="mt-3 flex flex-wrap items-center gap-2">
            <span id={tutorialsId} className="text-dense text-ink-2">
              Tutorials:
            </span>
            <ul
              role="list"
              aria-labelledby={tutorialsId}
              className="m-0 flex min-w-0 list-none flex-wrap gap-2 p-0"
            >
              {WASM_TUTORIALS.map((tut) => (
                <li key={tut.path} className="max-w-full">
                  <button
                    type="button"
                    data-testid={TESTIDS.sysuseHintTutorial}
                    data-path={tut.path}
                    className={HINT_BUTTON}
                    disabled={!connected}
                    onClick={() => void store.openDo(tut.path)}
                  >
                    {tut.label}
                  </button>
                </li>
              ))}
            </ul>
          </div>
        )}
        <div className={isWasm ? "mt-3 border-t border-line pt-3" : "mt-3"}>
          <button
            type="button"
            data-testid={TESTIDS.sysuseHintOpenDataset}
            className={HINT_BUTTON}
            disabled={!connected}
            onClick={() => store.setFilesOpen(true)}
          >
            <TableIcon size={13} className="shrink-0" />
            <span>Open Dataset…</span>
          </button>
        </div>
      </article>
    </div>
  );
}

/**
 * Under an error of the browser version about a path on a computer: that it has no such folder,
 * and the two ways on. One is to import the files; the other is a version that has the folders.
 */
function HostPathHint({ path, onPickFiles }: { path: string; onPickFiles?: () => void }) {
  const connected = useWorkbench((state) => state.connection.state === "connected");
  const headingId = useId();
  return (
    <div className="@container mt-3 max-w-3xl min-w-0">
      <article
        aria-labelledby={headingId}
        data-testid={TESTIDS.hostPathHint}
        data-path={path}
        className="min-w-0 rounded-card border border-line bg-raised p-3 text-ink @[360px]:p-4"
      >
        <h3 id={headingId} className="m-0 font-serif text-caption font-semibold text-ink">
          The browser can’t open folders on your computer
        </h3>
        <p className="mt-2 mb-0 max-w-prose text-ui leading-relaxed text-ink-2 text-pretty">
          <code className="rs-mono wrap-anywhere text-ink">{path}</code> is a path on a computer,
          and this page only has the files you import. Import what the do-file needs, take out its{" "}
          <code className="rs-mono text-ink">cd</code> line and use plain names, such as{" "}
          <code className="rs-mono text-ink">use "mydata.dta"</code>.
        </p>
        <p className="mt-2 mb-0 max-w-prose text-ui leading-relaxed text-ink-2 text-pretty">
          The desktop app and the command line can open any folder, so there the do-file runs as it
          is.
        </p>
        <div className="mt-3 flex flex-wrap items-center gap-x-4 gap-y-2">
          {onPickFiles && (
            <button
              type="button"
              data-testid={TESTIDS.hostPathHintImport}
              className={HINT_BUTTON}
              disabled={!connected}
              onClick={onPickFiles}
            >
              <UploadIcon size={13} className="shrink-0" />
              <span>Import files…</span>
            </button>
          )}
          <a
            className="inline-flex min-h-6 items-center text-ui underline"
            href="https://rustata.org/downloads"
            target="_blank"
            rel="noopener noreferrer"
          >
            Get the desktop app
          </a>
        </div>
      </article>
    </div>
  );
}

const tableProblem = () => (
  <RenderProblem title="This table couldn’t be drawn">
    The command ran, and its results are in memory. The rest of your session still works.
  </RenderProblem>
);

const graphProblem = () => (
  <RenderProblem title="This graph couldn’t be drawn">
    The command ran, and the rest of your session still works.{" "}
    <code className="rs-mono text-ink">graph export</code> can still save the graph as a file.
  </RenderProblem>
);

/** One result of the stream, which can fail without the ones around it. */
const Entry = memo(function Entry(props: EntryViewProps) {
  const { entry } = props;
  return (
    <RenderBoundary
      source="result_card"
      // Not the entry itself: a running command replaces it with every line of its output.
      subject={entry.status}
      fallback={() => (
        <li
          data-testid={TESTIDS.streamEntry}
          data-status={entry.status}
          className="border-b border-line px-4 py-3"
        >
          <RenderProblem title="This result couldn’t be drawn">
            It belongs to{" "}
            <code className="rs-mono wrap-anywhere text-ink">{entry.code.split("\n", 1)[0]}</code>. The
            rest of your session still works.
          </RenderProblem>
        </li>
      )}
    >
      <EntryView {...props} />
    </RenderBoundary>
  );
});

function EntryView({
  entry,
  activeSessionId,
  activeGeneration,
  highlighting,
  onHighlight,
  canJumpError,
  onJumpError,
  selectedSet,
  showTableCheckbox,
  onToggleTableSelect,
  onPickFiles,
}: EntryViewProps) {
  const failed = entry.status === "error";
  const cancelled = entry.status === "cancelled";
  const missingDataset = useMemo(() => missingSysuseFile(entry), [entry]);
  const isWasm = useWorkbench((state) => state.transportKind === "wasm");
  const outsidePath = isWasm ? hostPath(entry) : null;
  const sameSession =
    activeSessionId === null || entry.sessionId === null || entry.sessionId === activeSessionId;
  return (
    <li
      data-testid={TESTIDS.streamEntry}
      data-status={entry.status}
      data-source={entry.source}
      data-rc={entry.rc ?? ""}
      className="border-b border-line px-4 py-3"
    >
      <div className="flex items-start gap-3">
        <CommandEcho code={entry.code} />
        <span className="rs-num shrink-0 pt-0.5 text-badge text-ink-3">
          {entry.status === "running" ? (
            <span className="animate-pulse-soft text-brand">running</span>
          ) : (
            formatDuration(entry.durationMs)
          )}
        </span>
      </div>

      {entry.output !== "" && (
        // The widths are those of 78 characters, the longest line of a table, at each size.
        <div className="@container mt-1.5">
          <pre
            data-testid={TESTIDS.streamOutput}
            tabIndex={0}
            className="rs-mono rs-cut-edges m-0 overflow-x-auto text-ui whitespace-pre text-ink @max-[624px]:text-dense @max-[562px]:text-badge"
          >
            <OutputText text={entry.output} />
          </pre>
        </div>
      )}
      {entry.outputTruncated && (
        <p className="mt-1 text-dense text-warn">
          This output is too long to show in full. To keep all of it, start a log with{" "}
          <code className="rs-mono">log using</code> before you run it.
        </p>
      )}

      {failed &&
        (entry.diagnostic?.kind === "binary_only_package" ? (
          <BinaryPackageGuidanceCard diagnostic={entry.diagnostic} rc={entry.rc} />
        ) : (
          <p
            role="alert"
            data-testid={TESTIDS.streamError}
            data-rc={entry.rc ?? ""}
            className="mt-1.5 mb-0 flex items-start gap-2 text-ui text-danger"
          >
            <AlertIcon className="mt-0.5 shrink-0" />
            <span className="rs-mono min-w-0 flex-1 [overflow-wrap:anywhere] whitespace-pre-wrap">
              {entry.message ?? "The command failed."}
            </span>
            {entry.rc !== null &&
              (canJumpError ? (
                <button
                  type="button"
                  data-testid={TESTIDS.errorJumpButton}
                  title="Select the missing variable in the open do-file"
                  className="rs-mono shrink-0 border-0 bg-transparent p-0 font-semibold text-danger underline decoration-dotted underline-offset-2 hover:decoration-solid"
                  onClick={() => onJumpError(entry.key)}
                >
                  r({entry.rc})
                </button>
              ) : (
                <span className="rs-mono shrink-0 font-semibold">r({entry.rc})</span>
              ))}
          </p>
        ))}
      {failed && sameSession && isBetaEmbedMode() && (entry.rc === 199 || entry.diagnostic) && (
        <Support entry={entry} />
      )}
      {missingDataset && <SysuseHint file={missingDataset} />}
      {outsidePath && <HostPathHint path={outsidePath} onPickFiles={onPickFiles} />}
      {cancelled && (
        <p
          role="status"
          data-testid={TESTIDS.streamError}
          data-rc={entry.rc ?? ""}
          data-cancelled="true"
          className="mt-1.5 mb-0 flex items-center gap-2 text-ui text-ink-2"
        >
          <StopIcon className="shrink-0" />
          <span className="rs-mono flex-1">{entry.message ?? "Break"}</span>
          {entry.rc !== null && <span className="rs-mono shrink-0 font-semibold">r({entry.rc})</span>}
        </p>
      )}

      {entryModels(entry).map(({ key, card, extras }) => (
        <div key={key} className="mt-3">
          <RenderBoundary source="result_card_table" subject={card} fallback={tableProblem}>
            <RegressionCard
              card={card}
              extras={extras}
              active={sameSession && card.estimation_generation === activeGeneration}
              highlighting={highlighting}
              onHighlightSample={onHighlight}
              selectedForTable={selectedSet.has(key)}
              showTableCheckbox={showTableCheckbox}
              onToggleTableSelect={() => onToggleTableSelect(key)}
            />
          </RenderBoundary>
        </div>
      ))}
      {entry.plots.map((plot) => (
        <div key={plot.id} className="mt-3">
          <RenderBoundary source="result_card_plot" subject={plot} fallback={graphProblem}>
            <PlotCard spec={plot} />
          </RenderBoundary>
        </div>
      ))}
    </li>
  );
}

/** The single-line command prompt under the stream, with Up/Down history and live completion. */
function CommandLine() {
  const store = useStore();
  const history = useWorkbench((state) => state.history);
  const draft = useWorkbench((state) => state.consoleDraft);
  const insertReq = useWorkbench((state) => state.consoleInsert);
  const meta = useWorkbench((state) => state.meta);
  const metaLoading = useWorkbench((state) => state.metaLoading);
  const inspect = useWorkbench((state) => state.inspect);
  const busy = useWorkbench((state) => state.running !== null);
  const connected = useWorkbench((state) => state.connection.state === "connected");
  const [text, setText] = useState("");
  const [cursor, setCursor] = useState<number | null>(null);
  const [caret, setCaret] = useState(0);
  const [completionState, setCompletionState] = useState<{
    open: boolean;
    explicit: boolean;
    listFocused: boolean;
    activeIndex: number;
  }>({ open: false, explicit: false, listFocused: false, activeIndex: 0 });
  const input = useRef<HTMLTextAreaElement>(null);
  const selectionRef = useRef<{ start: number; end: number }>({ start: 0, end: 0 });
  const pendingSelectionRef = useRef<number | null>(null);
  const textRef = useRef(text);
  textRef.current = text;

  useLayoutEffect(() => {
    const pos = pendingSelectionRef.current;
    if (pos === null) return;
    pendingSelectionRef.current = null;
    const el = input.current;
    if (!el) return;
    el.focus();
    el.setSelectionRange(pos, pos);
  }, [text]);

  const variables = useMemo(() => meta?.variables.map((v) => v.name) ?? [], [meta?.variables]);

  const match: StataCompletionMatch | null = useMemo(() => {
    if (!completionState.open) return null;
    return computeCompletions(
      text,
      caret,
      { variables, inspect, stale: metaLoading, mode: "console" },
      completionState.explicit,
    );
  }, [completionState.open, completionState.explicit, text, caret, variables, inspect, metaLoading]);

  const activeIndex = match
    ? Math.min(completionState.activeIndex, Math.max(0, match.options.length - 1))
    : 0;

  const closeCompletions = () =>
    setCompletionState({ open: false, explicit: false, listFocused: false, activeIndex: 0 });

  const syncSelection = () => {
    const el = input.current;
    if (!el) return;
    const start = el.selectionStart ?? el.value.length;
    const end = el.selectionEnd ?? start;
    selectionRef.current = { start, end };
    setCaret(end);
  };

  // Single-click History recall (existing behavior: first line replaces draft).
  const seenDraft = useRef(draft.tick);
  useEffect(() => {
    if (seenDraft.current === draft.tick) return;
    seenDraft.current = draft.tick;
    const recalled = draft.text.split("\n")[0];
    setText(recalled);
    selectionRef.current = { start: recalled.length, end: recalled.length };
    setCaret(recalled.length);
    setCursor(null);
    closeCompletions();
    input.current?.focus();
  }, [draft]);

  // Inspector double-click / context-menu insertion at saved caret (preserves surrounding text & newlines).
  const seenInsert = useRef(insertReq.tick);
  useEffect(() => {
    if (seenInsert.current === insertReq.tick) return;
    seenInsert.current = insertReq.tick;
    if (insertReq.text === "") {
      input.current?.focus();
      return;
    }
    const current = textRef.current;
    const start = Math.min(Math.max(0, selectionRef.current.start), current.length);
    const end = Math.min(Math.max(start, selectionRef.current.end), current.length);
    const next = current.slice(0, start) + insertReq.text + current.slice(end);
    const nextPos = start + insertReq.text.length;
    setText(next);
    selectionRef.current = { start: nextPos, end: nextPos };
    pendingSelectionRef.current = nextPos;
    setCaret(nextPos);
    setCursor(null);
    closeCompletions();
  }, [insertReq]);

  const applySuggestion = (optionIndex: number) => {
    if (!match) return;
    const option = match.options[optionIndex];
    if (!option) return;
    const next = text.slice(0, match.from) + option.apply + text.slice(match.to);
    const nextPos = match.from + option.apply.length;
    setText(next);
    selectionRef.current = { start: nextPos, end: nextPos };
    pendingSelectionRef.current = nextPos;
    setCaret(nextPos);
    setCursor(null);
    closeCompletions();
  };

  const submitText = () => {
    closeCompletions();
    if (text.trim() === "" || busy || !connected) return;
    void store.run(text, "console");
    setText("");
    selectionRef.current = { start: 0, end: 0 };
    setCaret(0);
    setCursor(null);
  };

  const submit = (event: FormEvent) => {
    event.preventDefault();
    submitText();
  };

  const onKeyDown = (event: KeyboardEvent<HTMLTextAreaElement>) => {
    // Ctrl+Space opens explicit live suggestions.
    if (event.ctrlKey && event.code === "Space") {
      event.preventDefault();
      const pos = input.current?.selectionEnd ?? text.length;
      selectionRef.current = { start: pos, end: pos };
      setCaret(pos);
      setCompletionState({ open: true, explicit: true, listFocused: false, activeIndex: 0 });
      return;
    }

    if (match && match.options.length > 0) {
      if (event.key === "Escape") {
        event.preventDefault();
        closeCompletions();
        return;
      }
      if (event.key === "Tab") {
        event.preventDefault();
        applySuggestion(activeIndex);
        return;
      }
      if (event.altKey && event.key === "ArrowDown") {
        event.preventDefault();
        setCompletionState((prev) => ({
          ...prev,
          listFocused: true,
          activeIndex: prev.listFocused
            ? (activeIndex + 1) % match.options.length
            : 0,
        }));
        return;
      }
      if (completionState.listFocused && (event.key === "ArrowDown" || event.key === "ArrowUp")) {
        event.preventDefault();
        const delta = event.key === "ArrowDown" ? 1 : -1;
        setCompletionState((prev) => ({
          ...prev,
          activeIndex: (activeIndex + delta + match.options.length) % match.options.length,
        }));
        return;
      }
    }

    // Enter always executes Command (Shift+Enter inserts a newline).
    if (event.key === "Enter" && !event.shiftKey) {
      event.preventDefault();
      submitText();
      return;
    }

    if (event.key !== "ArrowUp" && event.key !== "ArrowDown") return;
    // Allow normal caret movement across lines when editing a multi-line pasted snippet.
    if (text.includes("\n")) return;
    const commands = history.filter((item) => !item.code.includes("\n"));
    if (commands.length === 0) return;
    event.preventDefault();
    closeCompletions();
    const at = cursor ?? commands.length;
    const next = event.key === "ArrowUp" ? Math.max(0, at - 1) : Math.min(commands.length, at + 1);
    setCursor(next === commands.length ? null : next);
    const recalled = next === commands.length ? "" : commands[next].code;
    setText(recalled);
    selectionRef.current = { start: recalled.length, end: recalled.length };
    setCaret(recalled.length);
  };

  const lineCount = Math.min(4, Math.max(1, text.split("\n").length));

  return (
    <form
      onSubmit={submit}
      className="relative flex min-h-11 shrink-0 items-center gap-2 border-t border-line bg-panel px-3 py-1.5"
    >
      {match && match.options.length > 0 && (
        <ul
          role="listbox"
          aria-label="Stata suggestions"
          data-testid={TESTIDS.commandCompletions}
          className="rs-popover absolute right-3 bottom-full left-6 z-30 mb-1 m-0 max-h-52 list-none overflow-y-auto py-1"
        >
          {match.options.map((option, idx) => (
            <li key={`${option.type}:${option.label}`}>
              <button
                type="button"
                role="option"
                aria-selected={idx === activeIndex}
                className="rs-menu-item"
                onMouseDown={(event) => {
                  event.preventDefault();
                  applySuggestion(idx);
                }}
              >
                <span className="rs-mono text-ink">{option.label}</span>
                {option.detail && <span className="text-badge text-ink-3">{option.detail}</span>}
              </button>
            </li>
          ))}
        </ul>
      )}
      <span aria-hidden="true" className="rs-mono self-start pt-1 text-ui text-ink-3">
        .
      </span>
      <label htmlFor="rs-command" className="sr-only">
        Command
      </label>
      <textarea
        id="rs-command"
        ref={input}
        rows={lineCount}
        data-testid={TESTIDS.commandInput}
        className="rs-mono min-h-8 max-h-24 min-w-0 flex-1 resize-none border-0 bg-transparent py-1 text-ui leading-snug text-ink outline-none placeholder:text-ink-3"
        placeholder="Type a command and press Enter"
        autoComplete="off"
        autoCapitalize="off"
        spellCheck={false}
        value={text}
        onChange={(event) => {
          const val = event.target.value;
          const pos = event.target.selectionEnd ?? val.length;
          setText(val);
          selectionRef.current = { start: event.target.selectionStart ?? pos, end: pos };
          setCaret(pos);
          setCursor(null);
          setCompletionState({ open: true, explicit: false, listFocused: false, activeIndex: 0 });
        }}
        onSelect={syncSelection}
        onClick={syncSelection}
        onKeyUp={syncSelection}
        onKeyDown={onKeyDown}
        onBlur={() => {
          closeCompletions();
        }}
      />
      <button
        type="submit"
        data-testid={TESTIDS.commandSubmit}
        className="rs-btn rs-btn-sm"
        disabled={busy || !connected || text.trim() === ""}
        title="Run the command (Enter)"
      >
        <EnterIcon size={13} />
        <span>Run</span>
      </button>
    </form>
  );
}

/**
 * The welcome: what the results pane shows before anything has run and while no dataset is in
 * memory. It is the app's launch screen, so it stays plain: a headline, one line, the two ways
 * in, and the two shortcuts worth knowing. Nothing here is oxide (Run is the only oxide
 * control), and there is no mark: the top bar has it.
 */
const WASM_TUTORIALS: ReadonlyArray<{ path: string; label: string; detail: string }> = [
  { path: "01_ols_margins.do", label: "OLS, Margins & Scatter", detail: "regress · margins · twoway" },
  { path: "02_panel_twfe_reghdfe.do", label: "Panel TWFE / DiD", detail: "reghdfe · esttab · coefplot" },
  { path: "03_iv_ivreghdfe.do", label: "High-Dim FE IV (2SLS)", detail: "ivreghdfe · first-stage F" },
];

function Welcome() {
  const store = useStore();
  const connected = useWorkbench((state) => state.connection.state === "connected");
  const isWasm = useWorkbench((state) => state.transportKind === "wasm");
  const openFiles = () => store.setFilesOpen(true);
  return (
    <div
      data-testid={TESTIDS.resultsWelcome}
      className="flex min-h-full items-center justify-center px-6 py-8"
    >
      <div className="w-full max-w-[460px]">
        <h3 className="m-0 font-serif text-headline font-semibold text-ink">
          {isWasm ? "Run your do-files in your browser" : "Open a dataset or a do-file"}
        </h3>
        <p className="mt-2 mb-0 text-ui text-ink-2">
          {isWasm
            ? "Everything executes inside WebAssembly on your device — datasets never leave your browser. Open a tutorial below or drop a .dta, .csv, .xlsx, or .do file."
            : "Rustata runs your Stata code as it is. Results arrive here as tables you can copy and figures you can save."}
        </p>
        {isWasm && (
          <div className="mt-4 flex flex-col gap-1.5">
            {WASM_TUTORIALS.map((tut) => (
              <button
                key={tut.path}
                type="button"
                data-testid={TESTIDS.welcomeTutorialButton}
                data-path={tut.path}
                disabled={!connected}
                onClick={() => void store.openDo(tut.path)}
                className="flex items-center justify-between rounded-card border border-line bg-panel px-3 py-2 text-left transition-colors hover:bg-hover disabled:opacity-50"
              >
                <span className="text-ui font-medium text-ink">{tut.label}</span>
                <span className="rs-mono text-badge text-ink-3">{tut.detail}</span>
              </button>
            ))}
          </div>
        )}
        <div className="mt-5 flex flex-wrap gap-2">
          <button
            type="button"
            data-testid={TESTIDS.welcomeOpenDataset}
            className="rs-btn rs-btn-lg"
            disabled={!connected}
            onClick={openFiles}
          >
            <span>Open Dataset…</span>{" "}
            <kbd className="rs-badge">{shortcutLabel("O")}</kbd>
          </button>
          <button
            type="button"
            data-testid={TESTIDS.welcomeOpenDoFile}
            className="rs-btn rs-btn-lg"
            disabled={!connected}
            onClick={openFiles}
          >
            <span>Open Do-File…</span>{" "}
            <kbd className="rs-badge">{shortcutLabel("O", { shift: true })}</kbd>
          </button>
        </div>
        <p className="mt-6 mb-0 flex flex-wrap items-center gap-x-4 gap-y-1 text-dense text-ink-3">
          <span className="inline-flex items-center gap-1.5">
            <kbd className="rs-badge">{shortcutLabel("Enter")}</kbd> run line or selection
          </span>{" "}
          <span className="inline-flex items-center gap-1.5">
            <kbd className="rs-badge">{shortcutLabel(".")}</kbd> cancel
          </span>
        </p>
        {isWasm && (
          <p className="mt-3 mb-0 text-badge text-ink-3">
            Browser memory guide: works smoothly up to ~100–300 MB datasets. For multi-GB panels or
            local project trees, use the Rustata desktop app or{" "}
            <span className="rs-mono">rustata serve</span>.
          </p>
        )}
      </div>
    </div>
  );
}

/** The cleared stream, when a dataset is in memory and there is nothing left to open. */
function EmptyStream() {
  return (
    <div
      data-testid={TESTIDS.resultsEmpty}
      className="flex h-full flex-col items-center justify-center gap-2 px-8 text-center"
    >
      <p className="font-serif text-headline text-ink">Results appear here</p>
      <p className="max-w-sm text-ui text-ink-2">
        Run a line from the editor with <kbd className="rs-badge">{shortcutLabel("Enter")}</kbd>,
        or type a command below. Estimates arrive as tables you can copy; graphs as figures you
        can download.
      </p>
    </div>
  );
}

/** The results stream: every command with its output, regression cards and plots. */
export function ResultsPane({ onPickFiles }: { onPickFiles?: () => void }) {
  const store = useStore();
  const entries = useWorkbench((state) => state.entries);
  const sessionId = useWorkbench((state) => state.sessionId);
  const docLoadId = useWorkbench((state) => state.doc.loadId);
  const docRevision = useWorkbench((state) => state.docRevision);
  // The welcome gives way to the stream at the first result. Clear brings it back only while
  // there is still something to open: with a dataset in memory the pane is simply empty.
  const hasData = useWorkbench((state) => state.meta !== null && state.meta.n_vars > 0);
  const running = useWorkbench((state) => state.running);
  const highlighting = useWorkbench((state) => state.esampleHighlight);
  const activeGeneration = useWorkbench((state) =>
    state.meta?.has_esample ? state.meta.estimation_generation : null,
  );
  const scroller = useRef<HTMLDivElement>(null);
  const pinned = useRef(true);
  const runningKey = running?.key ?? null;
  const lastRun = useRef<string | null>(null);
  const onHighlight = useRef(() => store.setEsampleHighlight(true, true)).current;
  const onJumpError = useCallback((entryKey: string) => {
    store.jumpToEntryError(entryKey);
  }, [store]);

  const [selectedCardKeys, setSelectedCardKeys] = useState<string[]>([]);
  const [combinedCopyState, setCombinedCopyState] = useState<"copied" | "fallback" | null>(null);
  const [combinedFallbackTex, setCombinedFallbackTex] = useState<string | null>(null);

  // Prune selection when entries are evicted/cleared or the session changes.
  useEffect(() => {
    setSelectedCardKeys((prev) => {
      if (prev.length === 0) return prev;
      const valid = new Set(entries.flatMap(entryModels).map((model) => model.key));
      const next = prev.filter((k) => valid.has(k));
      return next.length === prev.length ? prev : next;
    });
  }, [entries]);

  useEffect(() => {
    setSelectedCardKeys([]);
    setCombinedFallbackTex(null);
    setCombinedCopyState(null);
  }, [sessionId]);

  const selectedSet = useMemo(() => new Set(selectedCardKeys), [selectedCardKeys]);
  const selectedModels = useMemo(
    () =>
      entries.flatMap(entryModels).filter((model) => selectedSet.has(model.key)),
    [entries, selectedSet],
  );

  const onToggleTableSelect = useCallback((entryKey: string) => {
    setSelectedCardKeys((prev) =>
      prev.includes(entryKey) ? prev.filter((k) => k !== entryKey) : [...prev, entryKey],
    );
  }, []);

  const copyCombinedLatex = async () => {
    if (selectedModels.length < 2) return;
    const tex = toCombinedLatex(selectedModels);
    const ok = await copyText(tex);
    if (ok) {
      setCombinedFallbackTex(null);
      setCombinedCopyState("copied");
      window.setTimeout(
        () => setCombinedCopyState((cur) => (cur === "copied" ? null : cur)),
        2400,
      );
    } else {
      setCombinedFallbackTex(tex);
      setCombinedCopyState("fallback");
    }
  };

  // Follow new output while the reader is at the bottom; stay put if they scrolled up, until they
  // run something themselves. The welcome is read from its heading down, and wherever it was left,
  // the first result is followed again.
  useLayoutEffect(() => {
    const element = scroller.current;
    if (!element) return;
    if (runningKey !== null && runningKey !== lastRun.current) {
      lastRun.current = runningKey;
      pinned.current = true;
    }
    if (entries.length === 0) {
      element.scrollTop = 0;
      pinned.current = true;
    } else if (pinned.current) {
      element.scrollTop = element.scrollHeight;
    }
  }, [entries, runningKey]);

  // The same when a pane that opens below, as after `browse`, leaves less room.
  const empty = entries.length === 0;
  const room = useRef(0);
  useEffect(() => {
    const element = scroller.current;
    if (!element || empty) return;
    const observer = new ResizeObserver(() => {
      room.current = element.clientHeight;
      if (pinned.current) element.scrollTop = element.scrollHeight;
    });
    observer.observe(element);
    return () => observer.disconnect();
  }, [empty]);

  const onScroll = () => {
    const element = scroller.current;
    if (!element || entries.length === 0) return;
    // The browser reports the scroll of a new height first. It wasn't the reader who scrolled.
    if (element.clientHeight !== room.current) return;
    pinned.current = element.scrollHeight - element.scrollTop - element.clientHeight < 48;
  };

  // Touch docLoadId / docRevision so `canJumpToEntryError` re-evaluates on edits/loads.
  void docLoadId;
  void docRevision;

  return (
    <section
      data-testid={TESTIDS.resultsPane}
      aria-label="Results"
      className="relative flex h-full min-h-0 flex-col bg-panel"
    >
      {running && (
        <div
          data-testid={TESTIDS.runningIndicator}
          role="progressbar"
          aria-label="A command is running"
          className="absolute inset-x-0 top-0 z-10 h-0.5 overflow-hidden"
        >
          <div className="h-full w-2/5 animate-run bg-brand" />
        </div>
      )}
      <div className="flex h-9 shrink-0 items-center gap-2 overflow-hidden border-b border-line px-3">
        <h2 className="rs-pane-title shrink-0">Results</h2>
        <span className="flex-1" />
        {combinedCopyState === "copied" && (
          <span role="status" className="flex min-w-0 items-center gap-1 truncate text-dense text-ok">
            <CheckIcon size={13} className="shrink-0" />
            <span className="truncate">Combined LaTeX copied</span>
          </span>
        )}
        {selectedModels.length >= 2 && (
          <button
            type="button"
            data-testid={TESTIDS.copyCombinedLatexButton}
            className="rs-btn rs-btn-sm min-w-0 shrink"
            onClick={() => void copyCombinedLatex()}
          >
            <CopyIcon size={13} className="shrink-0" />
            <span className="truncate">Copy combined LaTeX ({selectedModels.length})</span>
          </button>
        )}
        <button
          type="button"
          data-testid={TESTIDS.clearResults}
          className="rs-btn rs-btn-sm rs-btn-ghost shrink-0"
          disabled={entries.length === 0}
          title="Clear the results stream"
          onClick={() => {
            setSelectedCardKeys([]);
            setCombinedFallbackTex(null);
            store.clearResults();
          }}
        >
          <TrashIcon size={13} />
          <span>Clear</span>
        </button>
      </div>

      {combinedFallbackTex && (
        <div className="border-b border-line bg-sunken px-3 py-2">
          <div className="mb-1 flex items-center justify-between text-dense text-warn">
            <span className="flex items-center gap-1">
              <AlertIcon size={13} />
              Clipboard unavailable: select the combined LaTeX below
            </span>
            <button
              type="button"
              className="rs-btn rs-btn-sm rs-btn-ghost"
              onClick={() => {
                setCombinedFallbackTex(null);
                setCombinedCopyState(null);
              }}
            >
              Close
            </button>
          </div>
          <pre
            tabIndex={0}
            className="rs-mono m-0 max-h-48 overflow-auto bg-raised p-2 text-dense text-ink select-all"
          >
            {combinedFallbackTex}
          </pre>
        </div>
      )}

      {/* `contain-paint`: a change elsewhere on the page, such as a key typed in the command line,
          must not make the browser walk every old result. */}
      <div
        ref={scroller}
        onScroll={onScroll}
        className="min-h-0 flex-1 overflow-y-auto contain-paint"
        tabIndex={entries.length === 0 ? undefined : 0}
        aria-label="Results stream"
      >
        {entries.length === 0 ? (
          hasData ? (
            <EmptyStream />
          ) : (
            <Welcome />
          )
        ) : (
          <ol data-testid={TESTIDS.resultsStream} aria-live="polite" className="m-0 list-none p-0">
            {entries.map((entry) => (
              <Entry
                key={entry.key}
                entry={entry}
                activeSessionId={sessionId}
                activeGeneration={activeGeneration}
                highlighting={highlighting}
                onHighlight={onHighlight}
                canJumpError={store.canJumpToEntryError(entry)}
                onJumpError={onJumpError}
                selectedSet={selectedSet}
                showTableCheckbox={selectedCardKeys.length > 0}
                onToggleTableSelect={onToggleTableSelect}
                onPickFiles={onPickFiles}
              />
            ))}
          </ol>
        )}
      </div>

      <CommandLine />
    </section>
  );
}
