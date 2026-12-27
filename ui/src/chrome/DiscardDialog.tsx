import { useRef } from "react";

import { useStore, useWorkbench } from "../state/hooks";
import { TESTIDS } from "../testids";
import { useModal } from "./useModal";

/**
 * Asks what to do with the do-file's unsaved changes before New, Open, a restart or Quit loses
 * them, before a restart to update clears the data and results in memory, and before Quit loses
 * unsaved changes to the dataset or stops a running command. Nothing is lost until a button says
 * so: Cancel (and Escape) keep everything exactly as it is.
 */
export function DiscardDialog() {
  const store = useStore();
  const prompt = useWorkbench((state) => state.discardPrompt);
  const path = useWorkbench((state) => state.doc.path);
  const unsaved = useWorkbench((state) => state.doc.text !== state.doc.savedText);
  const version = useWorkbench((state) => state.update?.version ?? null);
  const dataChanged = useWorkbench((state) => state.meta?.changed ?? false);
  const running = useWorkbench((state) => state.running !== null);
  // Cancel is the answer that loses nothing: it takes the focus.
  const cancel = useRef<HTMLButtonElement>(null);
  const modal = useModal(prompt !== null, () => store.cancelDiscard(), cancel);

  if (!prompt) return null;

  const { next, saving } = prompt;
  const restart = next.kind === "restart";
  /** What the buttons say happens next, when the app goes and the data in memory with it. */
  const leave = restart ? "Restart" : next.kind === "quit" ? "Quit" : null;
  // Leaving is also asked about when the do-file is saved: the memory or a running command goes.
  const changes = unsaved || saving || leave === null;
  const memory = "clears the data and results in memory";
  return (
    <div
      className="fixed inset-0 z-50 flex items-center justify-center bg-[color-mix(in_srgb,var(--rs-bg-app)_82%,transparent)] p-6 outline-none"
      data-testid={TESTIDS.discardDialog}
      // A click beside the buttons focuses this instead of the page, so Tab stays in here.
      tabIndex={-1}
      onKeyDown={modal.keepFocus}
    >
      <div
        ref={modal.dialog}
        role="alertdialog"
        aria-modal="true"
        aria-labelledby="rs-discard-title"
        aria-describedby="rs-discard-help"
        className="w-full max-w-[440px] rounded-card border border-line bg-raised p-6 shadow-popover"
      >
        <h1 id="rs-discard-title" className="font-serif text-headline font-semibold text-ink">
          {changes ? "Unsaved changes" : restart ? "Restart to update?" : "Quit Rustata?"}
        </h1>
        <p id="rs-discard-help" className="mt-1 text-ui text-ink-2">
          {changes ? (
            <>
              {path === null ? (
                "This do-file has"
              ) : (
                <>
                  <code className="rs-mono text-ink">{path}</code> has
                </>
              )}{" "}
              changes that are not saved.{" "}
              {next.kind === "open" ? (
                <>
                  Opening <code className="rs-mono text-ink">{next.path}</code> discards them.
                </>
              ) : next.kind === "new" ? (
                "Starting a new do-file discards them."
              ) : (
                <>
                  {path === null && "To keep them, cancel and save it first. "}
                  {restart ? `Restarting to update also ${memory}.` : "Quitting discards them."}
                  {running && " A command is still running, and quitting stops it."}
                  {dataChanged && " The dataset has unsaved changes too."}
                </>
              )}
            </>
          ) : !restart ? (
            <>
              {running
                ? "A command is still running, and quitting stops it."
                : !dataChanged && "No command is running any more, and everything is saved."}
              {running && dataChanged && " "}
              {dataChanged &&
                "The dataset in memory has changes that are not saved. To keep them, cancel and save it first."}
            </>
          ) : (
            <>
              {dataChanged && "The dataset in memory has changes that are not saved. "}
              Installing Rustata {version} restarts the app and {memory}.
            </>
          )}
        </p>

        <div className="mt-5 flex flex-wrap items-center justify-end gap-2">
          <button
            ref={cancel}
            type="button"
            data-testid={TESTIDS.discardCancel}
            className="rs-btn rs-btn-ghost mr-auto"
            onClick={() => store.cancelDiscard()}
          >
            Cancel
          </button>
          <button
            type="button"
            data-testid={TESTIDS.discardConfirm}
            className={changes || running || dataChanged ? "rs-btn text-danger" : "rs-btn"}
            disabled={saving}
            onClick={() => void store.confirmDiscard()}
          >
            {changes ? `Discard & ${leave ?? "Continue"}` : leave}
          </button>
          {changes && path !== null && (
            <button
              type="button"
              data-testid={TESTIDS.discardSave}
              className="rs-btn"
              disabled={saving}
              onClick={() => void store.saveAndContinue()}
            >
              {saving ? "Saving…" : leave ? `Save Do-file & ${leave}` : "Save & Continue"}
            </button>
          )}
        </div>
      </div>
    </div>
  );
}
