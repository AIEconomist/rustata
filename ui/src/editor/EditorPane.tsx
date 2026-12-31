import { useEffect, useMemo, useRef, useState, type FormEvent } from "react";

import { AlertIcon, PlayFileIcon, PlayIcon, PlusIcon, SaveIcon, StopIcon } from "../chrome/icons";
import { isApplePlatform, modKeyLabel, shortcutLabel } from "../lib/browser";
import { MENU_ACTIONS } from "../menu/actions";
import { useStore, useWorkbench } from "../state/hooks";
import { TESTIDS } from "../testids";
import { DoEditor, type DoEditorHandle } from "./DoEditor";

/** True when `element` is a field with an undo history of its own. */
function isTextField(element: Element | null): boolean {
  return (
    element instanceof HTMLInputElement ||
    element instanceof HTMLTextAreaElement ||
    (element instanceof HTMLElement && element.isContentEditable === true)
  );
}

/** The do-file pane: toolbar (Run, Run file, Cancel, save) over the editor. */
export function EditorPane() {
  const store = useStore();
  const doc = useWorkbench((state) => state.doc);
  const diagnostics = useWorkbench((state) => state.diagnostics);
  const running = useWorkbench((state) => state.running);
  const connected = useWorkbench((state) => state.connection.state === "connected");
  const meta = useWorkbench((state) => state.meta);
  const metaLoading = useWorkbench((state) => state.metaLoading);
  const inspect = useWorkbench((state) => state.inspect);
  const editorJump = useWorkbench((state) => state.editorJump);
  const editorFocus = useWorkbench((state) => state.editorFocus);
  const editor = useRef<DoEditorHandle>(null);
  const [naming, setNaming] = useState(false);
  const [name, setName] = useState("");

  const variablesMeta = meta?.variables ?? [];
  const variables = useMemo(() => variablesMeta.map((item) => item.name), [variablesMeta]);
  const dirty = doc.text !== doc.savedText;
  const busy = running !== null;
  const mod = modKeyLabel();
  const doKey = shortcutLabel("D", { shift: isApplePlatform() });

  /** Ctrl+D, as in Stata: the selection if there is one, else the whole do-file. */
  const runDo = (hasSelection: boolean) => {
    if (hasSelection) runSelection();
    else void store.runDocument();
  };

  /** Run: the selection or the command at the cursor, then move on to the next statement. */
  const runSelection = () => {
    const handle = editor.current;
    const target = handle?.runTarget() ?? null;
    if (target) {
      const { running: active, connection } = store.getState();
      // A refused run (busy, or not connected) says why in the banner and stays on its line.
      const accepted = active === null && connection.state === "connected";
      void store.run(target.code, "editor", {
        firstLine: target.firstLine,
        selectionOffset: target.selectionOffset,
      });
      if (accepted && !target.fromSelection) handle?.advance();
    }
    handle?.focus();
  };

  /**
   * Where a new do-file goes. The desktop app works in any folder, and its user expects the file
   * there; a bare name would put it in the home folder.
   */
  const working = inspect?.working_directory ?? ".";
  const folder =
    store.reachesEverything && working !== "." ? `${working.replace(/\/$/, "")}/` : "";

  /** Save: write the file, or ask for a name when the do-file has none. */
  const save = () => {
    if (doc.path === null) {
      setName(folder);
      setNaming(true);
    } else {
      void store.saveDoc();
    }
  };

  /** Undo / Redo belong to the field being typed in; anywhere else they act on the do-file. */
  const editHistory = (direction: "undo" | "redo") => {
    const handle = editor.current;
    if (!handle) return;
    if (!handle.hasFocus() && isTextField(document.activeElement)) {
      if (typeof document.execCommand === "function") document.execCommand(direction);
      return;
    }
    handle[direction]();
  };

  // The native menu and the editor's key bindings both end here, through the dispatcher.
  const actions = useRef({ runSelection, save, editHistory });
  actions.current = { runSelection, save, editHistory };
  useEffect(() => {
    const menu = store.menuActions;
    const off = [
      menu.on(MENU_ACTIONS.runSelection, () => actions.current.runSelection()),
      menu.on(MENU_ACTIONS.fileSave, () => actions.current.save()),
      menu.on(MENU_ACTIONS.editUndo, () => actions.current.editHistory("undo")),
      menu.on(MENU_ACTIONS.editRedo, () => actions.current.editHistory("redo")),
    ];
    return () => {
      for (const stop of off) stop();
    };
  }, [store]);

  // A new do-file is for typing in: the cursor goes to it, also when New had to ask about
  // unsaved changes first.
  const shownLoad = useRef(doc.loadId);
  const isNew = doc.path === null && doc.text === "";
  useEffect(() => {
    if (shownLoad.current === doc.loadId) return;
    shownLoad.current = doc.loadId;
    if (isNew) editor.current?.focus();
  }, [doc.loadId, isNew]);

  // Select the exact misspelled token in the do-file when the user activates a clickable r(111).
  const seenJump = useRef(editorJump?.tick ?? 0);
  useEffect(() => {
    if (!editorJump || seenJump.current === editorJump.tick) return;
    seenJump.current = editorJump.tick;
    editor.current?.selectRange(editorJump.from, editorJump.to);
  }, [editorJump]);

  // `doedit` puts the cursor into the do-file.
  const seenFocus = useRef(editorFocus);
  useEffect(() => {
    if (seenFocus.current === editorFocus) return;
    seenFocus.current = editorFocus;
    editor.current?.focus();
  }, [editorFocus]);

  const submitName = async (event: FormEvent) => {
    event.preventDefault();
    const target = name.trim();
    if (target === "") return;
    if (await store.saveDoc(target)) setNaming(false);
  };

  const error = diagnostics[0];

  return (
    <section
      data-testid={TESTIDS.editorPane}
      aria-label="Do-file editor"
      className="@container flex h-full min-h-0 flex-col bg-panel"
    >
      <div className="flex h-11 shrink-0 items-center gap-2 border-b border-line px-2">
        <button
          type="button"
          data-testid={TESTIDS.runButton}
          className="rs-btn rs-btn-run"
          disabled={!connected || busy}
          title={`Run the selection or the next command (${mod}+Enter)`}
          onClick={runSelection}
        >
          <PlayIcon />
          <span>Run</span>
        </button>
        <button
          type="button"
          data-testid={TESTIDS.runFileButton}
          className="rs-btn"
          disabled={!connected || busy || doc.text.trim() === ""}
          title={`Run the whole do-file (${mod}+Shift+Enter or ${doKey})`}
          aria-label="Run file"
          onClick={() => void store.runDocument()}
        >
          <PlayFileIcon />
          {/* On a phone the pane is narrower than both buttons with their words. */}
          <span className="@max-[200px]:hidden">Run file</span>
        </button>
        <button
          type="button"
          data-testid={TESTIDS.cancelButton}
          className="rs-btn"
          disabled={!busy || running?.cancelRequested === true}
          title="Interrupt the running command"
          aria-label={running?.cancelRequested ? "Cancelling…" : "Cancel"}
          onClick={() => void store.cancel()}
        >
          <StopIcon />
          {/* In a narrow pane, the buttons after it need the room. */}
          <span className="@max-[400px]:hidden">
            {running?.cancelRequested ? "Cancelling…" : "Cancel"}
          </span>
        </button>

        <div className="mx-1 h-5 w-px bg-line" aria-hidden="true" />

        <span
          data-testid={TESTIDS.editorFileName}
          data-path={doc.path ?? ""}
          data-dirty={dirty}
          className="rs-mono min-w-0 flex-1 truncate text-dense text-ink-2"
          title={doc.path ?? "Unsaved do-file"}
        >
          {doc.path ?? "untitled.do"}
          {dirty && (
            <span className="ml-1 text-ink-3" aria-label="unsaved changes">
              ●
            </span>
          )}
        </span>

        <button
          type="button"
          data-testid={TESTIDS.newFileButton}
          className="rs-btn rs-btn-ghost w-8 px-0"
          title="New do-file"
          aria-label="New do-file"
          onClick={() => {
            if (store.newDoc()) editor.current?.focus();
          }}
        >
          <PlusIcon />
        </button>
        <button
          type="button"
          data-testid={TESTIDS.saveButton}
          className="rs-btn rs-btn-ghost w-8 px-0"
          disabled={!connected || (doc.path !== null && !dirty)}
          title={`Save (${mod}+S)`}
          aria-label="Save do-file"
          onClick={save}
        >
          <SaveIcon />
        </button>
      </div>

      {naming && (
        <form
          onSubmit={submitName}
          className="flex shrink-0 items-center gap-2 border-b border-line bg-sunken px-2 py-1.5"
        >
          <label htmlFor="rs-save-path" className="text-dense text-ink-2">
            Save as
          </label>
          <input
            id="rs-save-path"
            data-testid={TESTIDS.savePathInput}
            className="rs-input rs-mono h-7 min-w-0 flex-1"
            placeholder="analysis.do"
            autoFocus
            spellCheck={false}
            value={name}
            onChange={(event) => setName(event.target.value)}
            onFocus={({ target }) => target.setSelectionRange(target.value.length, target.value.length)}
            onKeyDown={(event) => {
              if (event.key === "Escape") setNaming(false);
            }}
          />
          <button
            type="submit"
            data-testid={TESTIDS.savePathSubmit}
            className="rs-btn rs-btn-sm"
            disabled={name.trim() === "" || name.endsWith("/")}
          >
            Save
          </button>
          <button type="button" className="rs-btn rs-btn-sm rs-btn-ghost" onClick={() => setNaming(false)}>
            Cancel
          </button>
        </form>
      )}

      <div className="min-h-0 flex-1">
        <DoEditor
          ref={editor}
          text={doc.text}
          loadId={doc.loadId}
          diagnostics={diagnostics}
          variables={variables}
          variablesMeta={variablesMeta}
          metaLoading={metaLoading}
          inspect={inspect}
          onChange={(text) => {
            store.setDocText(text);
            store.clearDiagnostics();
          }}
          onAction={(action, source) => {
            store.menuActions.dispatch(action, source);
          }}
          onDo={runDo}
        />
      </div>

      {error && (
        <div
          role="status"
          className="flex shrink-0 items-center gap-2 border-t border-line bg-raised px-3 py-1 text-dense"
        >
          <AlertIcon className="shrink-0 text-danger" size={14} />
          <span className="rs-mono min-w-0 flex-1 truncate text-ink">
            line {error.line + 1}: {error.message}
          </span>
          {error.suggestion && error.from !== undefined && error.to !== undefined && (
            <button
              type="button"
              data-testid={TESTIDS.replaceSuggestionButton}
              className="rs-btn rs-btn-sm shrink-0"
              onClick={() => {
                editor.current?.replaceRange(error.from!, error.to!, error.suggestion!);
              }}
            >
              Replace with <span className="rs-mono">{error.suggestion}</span>
            </button>
          )}
          <span className="rs-mono shrink-0 font-semibold text-danger">r({error.rc})</span>
        </div>
      )}
    </section>
  );
}
