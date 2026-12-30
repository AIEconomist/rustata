import { useEffect, useRef } from "react";

import { crumbsOf, isAbsolutePath, parentDir, shortCrumbs } from "../lib/paths";
import type { FileEntry } from "../protocol/types";
import { useStore, useWorkbench } from "../state/hooks";
import { TESTIDS } from "../testids";
import {
  AlertIcon,
  ChevronIcon,
  CloseIcon,
  DownloadIcon,
  FileIcon,
  FolderIcon,
  HomeIcon,
  TableIcon,
  UploadIcon,
} from "./icons";

function entryKind(entry: FileEntry): "dir" | "dta" | "data" | "do" | "other" {
  if (entry.kind === "dir") return "dir";
  const extension = (entry.extension ?? "").toLowerCase();
  if (extension === "dta") return "dta";
  if (extension === "csv" || extension === "tsv" || extension === "xlsx" || extension === "xls") {
    return "data";
  }
  if (extension === "do" || extension === "ado" || extension === "doh") return "do";
  return "other";
}

function formatSize(size: number | null): string {
  if (size === null) return "";
  if (size < 1024) return `${size} B`;
  if (size < 1024 * 1024) return `${(size / 1024).toFixed(size < 10_240 ? 1 : 0)} KB`;
  if (size < 1024 ** 3) return `${(size / 1024 ** 2).toFixed(1)} MB`;
  return `${(size / 1024 ** 3).toFixed(1)} GB`;
}

const ACTION: Record<ReturnType<typeof entryKind>, string> = {
  dir: "Open folder",
  dta: "Use dataset",
  data: "Import dataset into memory",
  do: "Open in editor",
  other: "",
};

/**
 * The file browser: a popover under the top bar listing `files.list`. Do-files open in the editor,
 * datasets are loaded with `files.open_dta`, folders are entered. In the desktop app it leads out
 * of the home folder too.
 */
export function FileBrowser({ onPickFiles }: { onPickFiles?: () => void }) {
  const store = useStore();
  const files = useWorkbench((state) => state.files);
  const transportKind = useWorkbench((state) => state.transportKind);
  const busy = useWorkbench((state) => state.running !== null);
  const home = useWorkbench((state) => state.session?.workspace);
  const isWasm = transportKind === "wasm";
  const panel = useRef<HTMLDivElement>(null);

  useEffect(() => {
    if (!files.open) return;
    const onKey = (event: KeyboardEvent) => {
      if (event.key === "Escape") store.setFilesOpen(false);
    };
    window.addEventListener("keydown", onKey);
    panel.current?.focus();
    return () => window.removeEventListener("keydown", onKey);
  }, [files.open, store]);

  if (!files.open) return null;

  const { reachesEverything } = store;
  const outside = isAbsolutePath(files.dir);
  const crumbs = shortCrumbs(crumbsOf(files.dir));
  const parent = parentDir(files.dir, reachesEverything);

  return (
    <div
      id="rs-file-browser"
      ref={panel}
      tabIndex={-1}
      role="dialog"
      aria-label={reachesEverything ? "Files" : "Workspace files"}
      data-testid={TESTIDS.fileBrowser}
      className="absolute top-12 left-3 z-40 flex max-h-[70vh] w-[420px] flex-col overflow-hidden rounded-card border border-line bg-raised shadow-popover outline-none"
    >
      <div className="flex items-center gap-1 border-b border-line bg-sunken px-2 py-1.5">
        <button
          type="button"
          data-testid={TESTIDS.fileUp}
          className="rs-btn rs-btn-sm rs-btn-ghost w-6 px-0"
          aria-label="Parent folder"
          disabled={parent === null}
          onClick={() => parent !== null && void store.listFiles(parent)}
        >
          <ChevronIcon direction="left" size={14} />
        </button>
        <nav
          aria-label="Folder"
          data-testid={TESTIDS.fileBreadcrumb}
          data-dir={files.dir}
          className="rs-mono flex min-w-0 flex-1 items-center gap-1 text-dense text-ink-2"
        >
          {outside ? (
            <button
              type="button"
              className="rs-btn rs-btn-sm rs-btn-ghost w-6 shrink-0 px-0"
              aria-label="Home folder"
              title="Home folder"
              onClick={() => void store.listFiles(".")}
            >
              <HomeIcon size={14} />
            </button>
          ) : (
            <button
              type="button"
              className="truncate rounded-badge px-1 hover:bg-hover"
              onClick={() => void store.listFiles(".")}
            >
              {(reachesEverything && home) || "workspace"}
            </button>
          )}
          {crumbs.map(({ name, dir }, index) => (
            <span
              key={dir}
              // The folder that is open keeps its name longest.
              className={`flex min-w-0 items-center gap-1 ${index < crumbs.length - 1 ? "shrink-[4]" : ""}`}
            >
              {(!outside || index > 1 || (index === 1 && crumbs[0].name !== "/")) && (
                <span className="text-ink-3">/</span>
              )}
              <button
                type="button"
                className="truncate rounded-badge px-1 hover:bg-hover"
                title={dir}
                aria-label={name === "…" ? dir : undefined}
                onClick={() => void store.listFiles(dir)}
              >
                {name}
              </button>
            </span>
          ))}
        </nav>
        {isWasm && onPickFiles && (
          <button
            type="button"
            className="rs-btn rs-btn-sm rs-btn-ghost px-1.5 text-dense"
            title="Import files from your computer"
            onClick={onPickFiles}
          >
            <UploadIcon size={13} />
            <span>Import</span>
          </button>
        )}
        <button
          type="button"
          className="rs-btn rs-btn-sm rs-btn-ghost w-6 px-0"
          aria-label="Close files"
          onClick={() => store.setFilesOpen(false)}
        >
          <CloseIcon size={14} />
        </button>
      </div>

      {files.error && (
        <p role="alert" className="flex items-start gap-2 px-3 py-2 text-dense text-danger">
          <AlertIcon className="mt-px shrink-0" />
          <span>{files.error}</span>
        </p>
      )}

      <ul
        data-testid={TESTIDS.fileList}
        aria-busy={files.loading}
        className="min-h-0 flex-1 overflow-y-auto py-1"
      >
        {files.entries.map((entry) => {
          const kind = entryKind(entry);
          const ext = (entry.extension ?? "").toLowerCase();
          const wasmDownloadOnly = isWasm && kind === "other" && entry.kind === "file";
          const disabled =
            (!wasmDownloadOnly && kind === "other") || ((kind === "dta" || kind === "data") && busy);
          const title =
            kind === "data"
              ? ext === "xlsx" || ext === "xls"
                ? "Import Excel into memory"
                : "Import delimited data into memory"
              : ACTION[kind] ||
                (wasmDownloadOnly ? "Download file" : "Not a do-file or dataset");
          return (
            <li key={entry.path} className="flex items-center">
              <button
                type="button"
                data-testid={TESTIDS.fileEntry}
                data-path={entry.path}
                data-kind={kind}
                disabled={disabled}
                title={title}
                onClick={() => void store.openEntry(entry)}
                className="flex h-[26px] min-w-0 flex-1 items-center gap-2 px-3 text-left text-ui hover:bg-hover disabled:text-ink-disabled disabled:hover:bg-transparent"
              >
                <span className={kind === "dta" || kind === "data" ? "text-accent" : "text-ink-3"}>
                  {kind === "dir" ? (
                    <FolderIcon />
                  ) : kind === "dta" || kind === "data" ? (
                    <TableIcon />
                  ) : (
                    <FileIcon />
                  )}
                </span>
                <span className="rs-mono min-w-0 flex-1 truncate">{entry.name}</span>
                {entry.symlink && <span className="rs-badge">link</span>}
                <span className="rs-num shrink-0 text-dense text-ink-3">{formatSize(entry.size)}</span>
              </button>
              {isWasm && entry.kind === "file" && (
                <button
                  type="button"
                  data-testid={TESTIDS.fileDownloadButton}
                  data-path={entry.path}
                  className="rs-btn rs-btn-sm rs-btn-ghost mr-1.5 h-6 w-6 shrink-0 px-0 text-ink-3 hover:text-ink"
                  title={`Download ${entry.name}`}
                  aria-label={`Download ${entry.name}`}
                  onClick={() => void store.downloadWorkspaceFile(entry.path)}
                >
                  <DownloadIcon size={13} />
                </button>
              )}
            </li>
          );
        })}
        {!files.loading && files.entries.length === 0 && !files.error && (
          <li className="px-3 py-3 text-dense text-ink-3">This folder is empty.</li>
        )}
        {files.loading && files.entries.length === 0 && (
          <li className="px-3 py-3 text-dense text-ink-3">Loading…</li>
        )}
      </ul>

      {files.truncated && (
        <p className="border-t border-line px-3 py-1.5 text-dense text-warn">
          This folder has more entries than can be listed.
        </p>
      )}
      {isWasm && (
        <p className="border-t border-line bg-sunken px-3 py-1.5 text-badge text-ink-3">
          Drop .dta, .csv, .xlsx, .do, or .ado files anywhere. Everything stays in your browser.
        </p>
      )}
    </div>
  );
}
