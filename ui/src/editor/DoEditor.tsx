import {
  autocompletion,
  closeBrackets,
  closeBracketsKeymap,
  completionKeymap,
  type CompletionContext,
  type CompletionResult,
} from "@codemirror/autocomplete";
import {
  defaultKeymap,
  history,
  historyKeymap,
  indentWithTab,
  redo,
  undo,
} from "@codemirror/commands";
import {
  HighlightStyle,
  StreamLanguage,
  bracketMatching,
  indentOnInput,
  indentUnit,
  syntaxHighlighting,
} from "@codemirror/language";
import { lintGutter, setDiagnostics, type Diagnostic } from "@codemirror/lint";
import { highlightSelectionMatches, searchKeymap } from "@codemirror/search";
import { Compartment, EditorSelection, EditorState, Prec } from "@codemirror/state";
import {
  EditorView,
  drawSelection,
  highlightActiveLine,
  highlightActiveLineGutter,
  hoverTooltip,
  keymap,
  lineNumbers,
  placeholder,
} from "@codemirror/view";
import { tags } from "@lezer/highlight";
import { forwardRef, useEffect, useImperativeHandle, useRef, useState } from "react";

import { formatCount, formatNumber } from "../data/format";
import { MENU_ACTIONS, type MenuActionSource } from "../menu/actions";
import type { InspectResult, VariableMeta } from "../protocol/types";
import type { EditorDiagnostic } from "../state/store";
import { TESTIDS } from "../testids";
import { computeCompletions } from "./completions";
import {
  commandAt,
  nextStatementPos,
  resolveVariableTokenAt,
  stataParser,
  statementAt,
  statementsIn,
} from "./stata";

/** The code a run would execute, and where it starts in the document. */
export interface RunTarget {
  code: string;
  /** Zero-based document line of the first line of `code`. */
  firstLine: number;
  /** Character offset in the document where `code` begins. */
  selectionOffset: number;
  /** True when the code is the user's selection rather than the statement at the cursor. */
  fromSelection: boolean;
}

export interface DoEditorHandle {
  /** The selection (expanded to whole statements), or the command at or after the cursor. */
  runTarget(): RunTarget | null;
  /** Move the cursor to the statement after the one that was just run. */
  advance(): void;
  /** Select and scroll `[from, to]` into view (for clickable `r(111)` jumps). */
  selectRange(from: number, to: number): void;
  /** Replace `[from, to]` with `text` as a single undoable edit without running. */
  replaceRange(from: number, to: number, text: string): void;
  focus(): void;
  /** True while the keyboard is in the do-file itself (not the search panel or another field). */
  hasFocus(): boolean;
  getText(): string;
  undo(): void;
  redo(): void;
}

/** The menu actions the editor has key bindings for. */
export type EditorAction =
  | typeof MENU_ACTIONS.runSelection
  | typeof MENU_ACTIONS.runFile
  | typeof MENU_ACTIONS.fileSave
  | typeof MENU_ACTIONS.editUndo
  | typeof MENU_ACTIONS.editRedo;

interface DoEditorProps {
  /** Initial text, and the text to load whenever `loadId` changes. */
  text: string;
  loadId: number;
  diagnostics: EditorDiagnostic[];
  /** Variable names offered by completion. */
  variables: string[];
  /** Metadata for variables in memory (drives hover peek without extra RPCs). */
  variablesMeta?: VariableMeta[];
  /** True while dataset metadata is refreshing; hides stale variable summaries. */
  metaLoading?: boolean;
  /** Session inspect snapshot for live `r()`, `e()`, and `$global` completion. */
  inspect?: InspectResult | null;
  onChange: (text: string) => void;
  /**
   * A shortcut the editor claims. The editor never acts on these itself: the native menu has
   * the same accelerators, so the pane routes both through the menu-action dispatcher, which
   * runs each keystroke once.
   *
   * | Keys | Action |
   * |---|---|
   * | Cmd/Ctrl+Enter | `run.selection` |
   * | Cmd/Ctrl+Shift+Enter | `run.file` |
   * | Cmd/Ctrl+S | `file.save` |
   * | Cmd/Ctrl+Z | `edit.undo` |
   * | Cmd/Ctrl+Shift+Z, Cmd/Ctrl+Y | `edit.redo` |
   *
   * `source` is `"menu"` when the platform's own Undo / Redo command (the macOS Edit menu, a
   * context menu) asked, and `"keymap"` for a key binding.
   */
  onAction: (action: EditorAction, source: MenuActionSource) => void;
  /** Stata's own key for a do-file, {@link DO_KEY}. */
  onDo: (hasSelection: boolean) => void;
}

/** "Do" in Stata's Do-file Editor. On a Mac, Ctrl+D deletes a character in every text field. */
const DO_KEY = { key: "Ctrl-d", mac: "Shift-Cmd-d" };

/** The key bindings shared with the native menu's accelerators. */
const MENU_KEYS: ReadonlyArray<{ key: string; action: EditorAction }> = [
  { key: "Mod-Enter", action: MENU_ACTIONS.runSelection },
  { key: "Mod-Shift-Enter", action: MENU_ACTIONS.runFile },
  { key: "Mod-s", action: MENU_ACTIONS.fileSave },
  { key: "Mod-z", action: MENU_ACTIONS.editUndo },
  { key: "Mod-Shift-z", action: MENU_ACTIONS.editRedo },
  { key: "Mod-y", action: MENU_ACTIONS.editRedo },
];

const stataLanguage = StreamLanguage.define(stataParser);

const highlight = HighlightStyle.define([
  { tag: tags.keyword, color: "var(--rs-syn-command)", fontWeight: "600" },
  { tag: tags.operatorKeyword, color: "var(--rs-syn-command)" },
  { tag: tags.modifier, color: "var(--rs-syn-operator)", fontWeight: "600" },
  { tag: [tags.lineComment, tags.blockComment], color: "var(--rs-syn-comment)", fontStyle: "italic" },
  { tag: tags.string, color: "var(--rs-syn-string)" },
  { tag: tags.macroName, color: "var(--rs-syn-macro)" },
  { tag: [tags.number, tags.atom], color: "var(--rs-syn-number)" },
  { tag: tags.operator, color: "var(--rs-syn-operator)" },
  { tag: tags.function(tags.variableName), color: "var(--rs-ink)", fontStyle: "italic" },
  { tag: tags.meta, color: "var(--rs-syn-macro)" },
  { tag: [tags.punctuation, tags.brace, tags.paren], color: "var(--rs-ink-2)" },
]);

const theme = EditorView.theme({
  "&": {
    height: "100%",
    color: "var(--rs-ink)",
    backgroundColor: "var(--rs-bg-panel)",
    fontSize: "13px",
  },
  "&.cm-focused": { outline: "none" },
  ".cm-scroller": {
    fontFamily: "var(--rs-font-mono)",
    fontVariantLigatures: "none",
    lineHeight: "20px",
    overflow: "auto",
  },
  ".cm-content": { padding: "8px 0", caretColor: "var(--rs-ink)" },
  ".cm-line": { padding: "0 12px 0 8px" },
  ".cm-gutters": {
    backgroundColor: "var(--rs-bg-sunken)",
    color: "var(--rs-ink-3)",
    border: "none",
    borderRight: "1px solid var(--rs-border)",
  },
  ".cm-lineNumbers .cm-gutterElement": { padding: "0 8px 0 10px", minWidth: "28px" },
  ".cm-activeLine": { backgroundColor: "color-mix(in srgb, var(--rs-bg-hover) 60%, transparent)" },
  ".cm-activeLineGutter": { backgroundColor: "var(--rs-bg-hover)", color: "var(--rs-ink)" },
  "&.cm-focused > .cm-scroller > .cm-selectionLayer .cm-selectionBackground, .cm-selectionBackground":
    { backgroundColor: "var(--rs-bg-selected)" },
  ".cm-cursor": { borderLeftColor: "var(--rs-ink)", borderLeftWidth: "1.5px" },
  ".cm-matchingBracket": {
    backgroundColor: "var(--rs-bg-selected)",
    outline: "1px solid var(--rs-border-strong)",
  },
  ".cm-selectionMatch": { backgroundColor: "color-mix(in srgb, var(--rs-accent) 14%, transparent)" },
  ".cm-placeholder": { color: "var(--rs-ink-3)", fontStyle: "italic" },
  ".cm-lintRange-error": {
    backgroundImage: "none",
    textDecoration: "underline wavy var(--rs-danger)",
    textUnderlineOffset: "3px",
  },
  ".cm-lint-marker-error": {
    content: "normal",
    width: "7px",
    height: "7px",
    margin: "6.5px 3px",
    borderRadius: "50%",
    backgroundColor: "var(--rs-danger)",
  },
  ".cm-tooltip": {
    backgroundColor: "var(--rs-bg-raised)",
    color: "var(--rs-ink)",
    border: "1px solid var(--rs-border)",
    borderRadius: "var(--rs-radius-control)",
    boxShadow: "var(--rs-shadow-popover)",
    fontFamily: "var(--rs-font-ui)",
    fontSize: "12px",
  },
  ".cm-tooltip-lint .cm-diagnostic": {
    borderLeft: "2px solid var(--rs-danger)",
    padding: "4px 8px",
    fontFamily: "var(--rs-font-mono)",
  },
  ".cm-tooltip-lint .cm-diagnosticAction": {
    marginLeft: "8px",
    padding: "1px 6px",
    border: "1px solid var(--rs-border-strong)",
    borderRadius: "var(--rs-radius-control)",
    backgroundColor: "var(--rs-bg-sunken)",
    color: "var(--rs-accent)",
    fontFamily: "var(--rs-font-ui)",
    fontSize: "11px",
    fontWeight: "600",
    cursor: "pointer",
  },
  ".cm-tooltip-autocomplete > ul > li": { padding: "2px 8px", fontFamily: "var(--rs-font-mono)" },
  ".cm-tooltip-autocomplete .cm-completionDetail": {
    marginLeft: "8px",
    color: "var(--rs-ink-3)",
    fontFamily: "var(--rs-font-ui)",
    fontSize: "11px",
    fontStyle: "normal",
  },
  ".cm-tooltip-autocomplete > ul > li[aria-selected]": {
    backgroundColor: "var(--rs-bg-selected)",
    color: "var(--rs-ink)",
  },
  ".cm-panels": {
    backgroundColor: "var(--rs-bg-sunken)",
    color: "var(--rs-ink)",
    borderTop: "1px solid var(--rs-border)",
  },
  ".cm-textfield": {
    backgroundColor: "var(--rs-bg-raised)",
    border: "1px solid var(--rs-border-strong)",
    borderRadius: "var(--rs-radius-badge)",
  },
  ".cm-button": {
    backgroundImage: "none",
    backgroundColor: "var(--rs-bg-raised)",
    border: "1px solid var(--rs-border-strong)",
    borderRadius: "var(--rs-radius-badge)",
  },
});

function createSparklineSvg(variable: VariableMeta): SVGSVGElement | null {
  const summary = variable.summary;
  if (!summary) return null;
  const counts = summary.histogram
    ? summary.histogram.counts
    : summary.top_values.slice(0, 8).map((item) => item.count);
  if (counts.length === 0) return null;
  const width = 96;
  const height = 22;
  const peak = Math.max(1, ...counts);
  const step = width / counts.length;
  const ns = "http://www.w3.org/2000/svg";
  const svg = document.createElementNS(ns, "svg");
  svg.setAttribute("width", String(width));
  svg.setAttribute("height", String(height));
  svg.setAttribute("viewBox", `0 0 ${width} ${height}`);
  svg.setAttribute("role", "img");
  svg.setAttribute("data-testid", TESTIDS.sparkline);
  svg.setAttribute("data-bins", String(counts.length));
  svg.setAttribute(
    "aria-label",
    summary.histogram
      ? `Distribution from ${formatNumber(summary.histogram.min, "%9.0g")} to ${formatNumber(summary.histogram.max, "%9.0g")}`
      : "Most frequent values",
  );
  for (let i = 0; i < counts.length; i += 1) {
    const count = counts[i];
    const barH = count === 0 ? 0 : Math.max(1, Math.round((count / peak) * height));
    const rect = document.createElementNS(ns, "rect");
    rect.setAttribute("x", String(i * step));
    rect.setAttribute("y", String(height - barH));
    rect.setAttribute("width", String(Math.max(1, step - 0.6)));
    rect.setAttribute("height", String(barH));
    rect.setAttribute("fill", summary.histogram ? "var(--rs-tint-0)" : "var(--rs-border-strong)");
    svg.appendChild(rect);
  }
  return svg;
}

function buildVariableTooltipDom(variable: VariableMeta): HTMLElement {
  const root = document.createElement("div");
  root.dataset.testid = TESTIDS.variableHoverTooltip;
  root.dataset.var = variable.name;
  root.className = "min-w-[230px] max-w-[300px] px-2.5 py-2 text-dense text-ink";

  const head = document.createElement("div");
  head.className = "flex items-center gap-1.5";
  const nameEl = document.createElement("span");
  nameEl.className = "rs-mono font-semibold text-ink";
  nameEl.textContent = variable.name;
  const typeEl = document.createElement("span");
  typeEl.className = "rs-badge";
  typeEl.textContent = variable.storage_type;
  const fmtEl = document.createElement("span");
  fmtEl.className = "rs-mono text-badge text-ink-3";
  fmtEl.textContent = variable.format;
  head.append(nameEl, typeEl, fmtEl);
  root.appendChild(head);

  if (variable.label) {
    const labelEl = document.createElement("div");
    labelEl.className = "mt-0.5 text-dense text-ink-2";
    labelEl.textContent = variable.label;
    root.appendChild(labelEl);
  }

  const scopeEl = document.createElement("div");
  scopeEl.className = "mt-1 text-badge text-ink-3";
  scopeEl.textContent = "All observations in memory";
  root.appendChild(scopeEl);

  const summary = variable.summary;
  if (summary) {
    const spark = createSparklineSvg(variable);
    if (spark) {
      const sparkWrap = document.createElement("div");
      sparkWrap.className = "mt-1.5 flex items-center justify-between gap-2";
      sparkWrap.appendChild(spark);
      if (variable.value_label) {
        const vl = document.createElement("span");
        vl.className = "rs-mono truncate text-badge text-accent";
        vl.textContent = variable.value_label;
        sparkWrap.appendChild(vl);
      }
      root.appendChild(sparkWrap);
    }

    const stats = document.createElement("dl");
    stats.className = "mt-1.5 grid grid-cols-[auto_1fr] gap-x-3 gap-y-0.5 text-badge";
    const addRow = (k: string, v: string) => {
      const dt = document.createElement("dt");
      dt.className = "text-ink-3";
      dt.textContent = k;
      const dd = document.createElement("dd");
      dd.className = "rs-mono m-0 text-right text-ink";
      dd.textContent = v;
      stats.append(dt, dd);
    };

    if (variable.is_numeric) {
      addRow("Non-missing", formatCount(summary.non_missing_count));
      addRow("Missing (.)", formatCount(summary.missing_count));
      if (summary.extended_missing_count > 0) {
        const extTags = (summary.missing_tags ?? []).filter((t) => t.tag !== ".");
        const extText =
          extTags.length > 0
            ? extTags.map((t) => `${t.tag} ${formatCount(t.count)}`).join(" · ")
            : formatCount(summary.extended_missing_count);
        addRow("Extended (.a–.z)", extText);
      }
      if (summary.min !== null && summary.mean !== null && summary.max !== null) {
        addRow("Min", formatNumber(summary.min, "%9.0g"));
        addRow("Mean", formatNumber(summary.mean, "%9.0g"));
        addRow("Max", formatNumber(summary.max, "%9.0g"));
      }
    } else {
      addRow("Non-empty", formatCount(summary.non_missing_count));
      addRow("Empty (\"\")", formatCount(summary.missing_count));
      if (summary.top_values.length > 0) {
        const top = summary.top_values
          .slice(0, 3)
          .map((item) => `${item.value} (${formatCount(item.count)})`)
          .join(", ");
        addRow("Frequent", top);
      }
    }
    root.appendChild(stats);
  }
  return root;
}

function completions(getProps: () => DoEditorProps) {
  return (context: CompletionContext): CompletionResult | null => {
    const props = getProps();
    const doc = context.state.doc.toString();
    const match = computeCompletions(
      doc,
      context.pos,
      {
        variables: props.variables,
        inspect: props.inspect ?? null,
        stale: props.metaLoading,
        mode: "editor",
        doc,
      },
      context.explicit,
    );
    if (!match) return null;
    return {
      from: match.from,
      to: match.to,
      options: match.options.map((item) => ({
        label: item.label,
        apply: item.apply,
        type: item.type,
        detail: item.detail,
        boost: item.boost,
      })),
    };
  };
}

function toCmDiagnostics(state: EditorState, diagnostics: EditorDiagnostic[]): Diagnostic[] {
  return diagnostics
    .filter((item) => item.line >= 0 && item.line < state.doc.lines)
    .map((item) => {
      const line = state.doc.line(item.line + 1);
      const hasSpan =
        item.from !== undefined &&
        item.to !== undefined &&
        item.from >= 0 &&
        item.to >= item.from &&
        item.to <= state.doc.length;
      const indent = line.text.length - line.text.trimStart().length;
      const from = hasSpan ? item.from! : line.from + Math.min(indent, line.length);
      const to = hasSpan ? item.to! : Math.max(from, line.to);
      const suggestion = item.suggestion;
      return {
        from,
        to,
        severity: "error" as const,
        source: `r(${item.rc})`,
        message: `${item.message}  r(${item.rc})`,
        ...(suggestion && hasSpan
          ? {
              actions: [
                {
                  name: `Replace with ${suggestion}`,
                  apply(view, actionFrom, actionTo) {
                    view.dispatch({
                      changes: { from: actionFrom, to: actionTo, insert: suggestion },
                      selection: EditorSelection.cursor(actionFrom + suggestion.length),
                    });
                    view.focus();
                  },
                },
              ],
            }
          : {}),
      };
    });
}

/**
 * The do-file editor: CodeMirror 6 with Stata highlighting, statement-aware run shortcuts,
 * completion, search, and inline error markers.
 */
export const DoEditor = forwardRef<DoEditorHandle, DoEditorProps>(function DoEditor(props, ref) {
  const host = useRef<HTMLDivElement>(null);
  const viewRef = useRef<EditorView | null>(null);
  const latest = useRef(props);
  latest.current = props;
  const editable = useRef(new Compartment());
  const [pinnedVar, setPinnedVar] = useState<{ variable: VariableMeta; x: number; y: number } | null>(
    null,
  );
  const [contextVar, setContextVar] = useState<{ variable: VariableMeta; x: number; y: number } | null>(
    null,
  );

  // Hide any pinned variable details popover while dataset metadata is refreshing or removed.
  useEffect(() => {
    if (props.metaLoading) {
      setPinnedVar(null);
      setContextVar(null);
      return;
    }
    if (pinnedVar) {
      const updated = props.variablesMeta?.find((v) => v.name === pinnedVar.variable.name) ?? null;
      if (!updated) setPinnedVar(null);
      else if (updated !== pinnedVar.variable) setPinnedVar({ ...pinnedVar, variable: updated });
    }
  }, [props.metaLoading, props.variablesMeta]);

  const lookupVariableAt = (doc: string, pos: number): { variable: VariableMeta; from: number; to: number } | null => {
    if (latest.current.metaLoading) return null;
    const metas = latest.current.variablesMeta;
    if (!metas || metas.length === 0) return null;
    const token = resolveVariableTokenAt(doc, pos);
    if (!token) return null;
    const variable = metas.find((item) => item.name === token.name);
    return variable ? { variable, from: token.from, to: token.to } : null;
  };

  /** The command at or after the cursor; behind the last command, the comment at the cursor. */
  const commandHere = (doc: string, pos: number) => commandAt(doc, pos) ?? statementAt(doc, pos);

  const runTarget = (): RunTarget | null => {
    const view = viewRef.current;
    if (!view) return null;
    const doc = view.state.doc.toString();
    const selection = view.state.selection.main;
    const statement = selection.empty
      ? commandHere(doc, selection.head)
      : statementsIn(doc, selection.from, selection.to);
    if (statement.text.trim() === "") return null;
    return {
      code: statement.text,
      firstLine: statement.firstLine,
      selectionOffset: statement.from,
      fromSelection: !selection.empty,
    };
  };

  const advance = () => {
    const view = viewRef.current;
    if (!view || !view.state.selection.main.empty) return;
    const doc = view.state.doc.toString();
    const statement = commandHere(doc, view.state.selection.main.head);
    const next = nextStatementPos(doc, statement);
    view.dispatch({ selection: EditorSelection.cursor(next), scrollIntoView: true });
  };

  const selectRange = (from: number, to: number) => {
    const view = viewRef.current;
    if (!view) return;
    const max = view.state.doc.length;
    const a = Math.min(Math.max(0, from), max);
    const b = Math.min(Math.max(a, to), max);
    view.dispatch({ selection: EditorSelection.range(a, b), scrollIntoView: true });
    view.focus();
  };

  const replaceRange = (from: number, to: number, text: string) => {
    const view = viewRef.current;
    if (!view) return;
    const max = view.state.doc.length;
    const a = Math.min(Math.max(0, from), max);
    const b = Math.min(Math.max(a, to), max);
    view.dispatch({
      changes: { from: a, to: b, insert: text },
      selection: EditorSelection.cursor(a + text.length),
      scrollIntoView: true,
    });
    view.focus();
  };

  useImperativeHandle(ref, () => ({
    runTarget,
    advance,
    selectRange,
    replaceRange,
    focus: () => viewRef.current?.focus(),
    hasFocus: () => {
      const view = viewRef.current;
      return view !== null && view.contentDOM.contains(document.activeElement);
    },
    getText: () => viewRef.current?.state.doc.toString() ?? latest.current.text,
    undo: () => {
      if (viewRef.current) undo(viewRef.current);
    },
    redo: () => {
      if (viewRef.current) redo(viewRef.current);
    },
  }));

  // Create the editor once.
  useEffect(() => {
    if (!host.current) return;
    // Ahead of every other binding (CodeMirror's history keymap included), so a keystroke the
    // native menu may also deliver is only ever acted on through `onAction`.
    const menuKeys = Prec.highest([
      keymap.of(
        MENU_KEYS.map(({ key, action }) => ({
          key,
          run: () => {
            latest.current.onAction(action, "keymap");
            return true;
          },
        })),
      ),
      keymap.of([
        {
          ...DO_KEY,
          run: (view) => {
            latest.current.onDo(!view.state.selection.main.empty);
            return true;
          },
        },
      ]),
      // The platform's own Undo / Redo (the macOS Edit menu, a context menu) arrives as an
      // input event, not as a key.
      EditorView.domEventHandlers({
        beforeinput(event) {
          const action =
            event.inputType === "historyUndo"
              ? MENU_ACTIONS.editUndo
              : event.inputType === "historyRedo"
                ? MENU_ACTIONS.editRedo
                : null;
          if (!action) return false;
          event.preventDefault();
          latest.current.onAction(action, "menu");
          return true;
        },
      }),
    ]);
    const view = new EditorView({
      parent: host.current,
      state: EditorState.create({
        doc: latest.current.text,
        extensions: [
          menuKeys,
          lineNumbers(),
          highlightActiveLineGutter(),
          highlightActiveLine(),
          history(),
          drawSelection(),
          indentOnInput(),
          bracketMatching(),
          closeBrackets(),
          highlightSelectionMatches(),
          indentUnit.of("    "),
          EditorState.tabSize.of(4),
          stataLanguage,
          syntaxHighlighting(highlight),
          autocompletion({
            override: [completions(() => latest.current)],
            icons: false,
          }),
          hoverTooltip(
            (view, pos) => {
              const found = lookupVariableAt(view.state.doc.toString(), pos);
              if (!found) return null;
              return {
                pos: found.from,
                end: found.to,
                above: true,
                create: () => ({ dom: buildVariableTooltipDom(found.variable) }),
              };
            },
            { hoverTime: 240 },
          ),
          EditorView.domEventHandlers({
            keydown(event, view) {
              if (event.key === "Escape") {
                setPinnedVar(null);
                setContextVar(null);
                return false;
              }
              if (event.key === "ContextMenu" || (event.shiftKey && event.key === "F10")) {
                const head = view.state.selection.main.head;
                const found = lookupVariableAt(view.state.doc.toString(), head);
                if (!found) return false;
                event.preventDefault();
                const coords = view.coordsAtPos(head);
                const rect = host.current?.getBoundingClientRect();
                const x = coords && rect ? coords.left - rect.left : 16;
                const y = coords && rect ? coords.bottom - rect.top + 4 : 32;
                setPinnedVar(null);
                setContextVar({ variable: found.variable, x, y });
                return true;
              }
              return false;
            },
            contextmenu(event, view) {
              // Never preventDefault so native Cut/Copy/Paste editing menus stay intact.
              const pos = view.posAtCoords({ x: event.clientX, y: event.clientY });
              if (pos === null) {
                setContextVar(null);
                return false;
              }
              const found = lookupVariableAt(view.state.doc.toString(), pos);
              if (!found) {
                setContextVar(null);
                return false;
              }
              const rect = host.current?.getBoundingClientRect();
              const x = rect ? event.clientX - rect.left : 16;
              const y = rect ? event.clientY - rect.top + 4 : 32;
              setContextVar({ variable: found.variable, x, y });
              return false;
            },
            mousedown() {
              setPinnedVar(null);
              setContextVar(null);
              return false;
            },
          }),
          lintGutter(),
          placeholder("Write Stata here"),
          keymap.of([
            ...closeBracketsKeymap,
            ...defaultKeymap,
            ...searchKeymap,
            ...historyKeymap,
            ...completionKeymap,
            indentWithTab,
          ]),
          EditorView.contentAttributes.of({
            "data-testid": TESTIDS.doEditorContent,
            "aria-label": "Do-file editor",
            spellcheck: "false",
            autocorrect: "off",
            autocapitalize: "off",
          }),
          editable.current.of(EditorView.editable.of(true)),
          theme,
          EditorView.updateListener.of((update) => {
            if (update.docChanged) latest.current.onChange(update.state.doc.toString());
          }),
        ],
      }),
    });
    viewRef.current = view;
    return () => {
      view.destroy();
      viewRef.current = null;
    };
    // The editor instance lives for the lifetime of the component.
  }, []);

  // Replace the document when a file is opened or a new buffer is started.
  const loaded = useRef(props.loadId);
  useEffect(() => {
    const view = viewRef.current;
    if (!view || loaded.current === props.loadId) return;
    loaded.current = props.loadId;
    view.dispatch({
      changes: { from: 0, to: view.state.doc.length, insert: props.text },
      selection: EditorSelection.cursor(0),
      scrollIntoView: true,
    });
    // `text` is read only when `loadId` changes.
  }, [props.loadId]);

  useEffect(() => {
    const view = viewRef.current;
    if (!view) return;
    view.dispatch(setDiagnostics(view.state, toCmDiagnostics(view.state, props.diagnostics)));
  }, [props.diagnostics]);

  return (
    <div
      ref={host}
      data-testid={TESTIDS.doEditor}
      data-error-lines={props.diagnostics.map((item) => item.line + 1).join(",")}
      className="relative h-full min-h-0 overflow-hidden"
    >
      {contextVar && (
        <div
          role="menu"
          aria-label={`Actions for ${contextVar.variable.name}`}
          className="rs-popover absolute z-30 min-w-[164px] py-1"
          style={{
            left: Math.max(8, Math.min(contextVar.x, 220)),
            top: Math.max(8, contextVar.y),
          }}
        >
          <button
            type="button"
            role="menuitem"
            autoFocus
            className="rs-menu-item"
            onClick={() => {
              setPinnedVar(contextVar);
              setContextVar(null);
            }}
            onKeyDown={(event) => {
              if (event.key === "Escape") {
                event.stopPropagation();
                setContextVar(null);
                viewRef.current?.focus();
              }
            }}
          >
            <span>Variable details</span>
            <span className="rs-mono text-badge text-ink-3">{contextVar.variable.name}</span>
          </button>
        </div>
      )}
      {pinnedVar && (
        <div
          role="dialog"
          aria-label={`Variable details for ${pinnedVar.variable.name}`}
          className="rs-popover absolute z-30 max-w-[300px]"
          style={{
            left: Math.max(8, Math.min(pinnedVar.x, 160)),
            top: Math.max(8, pinnedVar.y),
          }}
          onKeyDown={(event) => {
            if (event.key === "Escape") {
              event.stopPropagation();
              setPinnedVar(null);
              viewRef.current?.focus();
            }
          }}
          ref={(node) => {
            if (!node) return;
            node.replaceChildren(buildVariableTooltipDom(pinnedVar.variable));
          }}
          tabIndex={0}
        />
      )}
    </div>
  );
});
