import type { MouseEvent } from "react";

import type { AppUpdate, ConnectionStatus as Status } from "../protocol/transport";
import { useTheme, type ResolvedTheme, type ThemeChoice } from "../lib/browser";
import { useBetaEmbedHost, type EmbedNavigatePath } from "../lib/embedBridge";
import { isAbsolutePath } from "../lib/paths";
import { useStore, useWorkbench } from "../state/hooks";
import { TESTIDS } from "../testids";
import { FolderIcon, GearIcon, MoonIcon, SunIcon, UpdateIcon, UploadIcon } from "./icons";

/**
 * The r of the mark on a 64-unit grid: one closed outline. The stem turns into the arm through
 * two quarter arcs that share a centre, so the stroke is 8 units wide through the join and
 * there is no second shape to leave a notch. The same drawing, times 16, is the app icon
 * (`crates/rustata-app/icons/icon.svg`); `public/favicon.svg` repeats it for the browser tab.
 */
export const BRAND_R_PATH = "M22 52V40A12 12 0 0 1 34 28H42V36H34A4 4 0 0 0 30 40V52Z";
/** The hat: a mitred chevron with its leg ends cut square. */
export const BRAND_HAT_PATH = "M21 20.428L32 12L43 20.428L40.263 24L32 17.669L23.737 24Z";

/** The r-hat mark: a lowercase r under an oxide hat (a hat marks an estimate). */
export function BrandMark({ size = 22 }: { size?: number }) {
  return (
    <svg width={size} height={size} viewBox="0 0 64 64" role="img" aria-label="Rustata">
      <rect width="64" height="64" rx="14" fill="var(--rs-ink)" />
      <path data-part="r" d={BRAND_R_PATH} fill="var(--rs-bg-panel)" />
      <path data-part="hat" d={BRAND_HAT_PATH} fill="var(--rs-brand)" />
    </svg>
  );
}

const STATUS_TEXT: Record<Status["state"], string> = {
  idle: "Not connected",
  connecting: "Connecting",
  connected: "Connected",
  reconnecting: "Reconnecting",
  unauthenticated: "Sign-in required",
  error: "Connection error",
  closed: "Disconnected",
};

function statusTone(state: Status["state"]): string {
  switch (state) {
    case "connected":
      return "var(--rs-ok)";
    case "connecting":
    case "reconnecting":
      return "var(--rs-warn)";
    case "error":
    case "unauthenticated":
      return "var(--rs-danger)";
    default:
      return "var(--rs-ink-3)";
  }
}

/**
 * The connection to the engine, in words as well as colour, for as long as there is something to
 * say about it. That it works goes without saying; only a screen reader hears it, so that it also
 * learns when a lost connection is back.
 */
export function ConnectionStatus() {
  const status = useWorkbench((state) => state.connection);
  const transportKind = useWorkbench((state) => state.transportKind);
  const isWasm = transportKind === "wasm" || status.channel === "worker";
  const connected = status.state === "connected";
  if (isWasm && connected) return null;
  const busy = status.state === "connecting" || status.state === "reconnecting";
  const label = isWasm && status.state === "connecting" ? "Starting…" : STATUS_TEXT[status.state];
  const attempt =
    status.state === "reconnecting" && status.attempt ? ` (attempt ${status.attempt})` : "";
  return (
    <div
      data-testid={TESTIDS.connectionStatus}
      data-state={status.state}
      data-channel={status.channel ?? ""}
      role="status"
      aria-live="polite"
      title={status.detail}
      className={
        connected
          ? "sr-only"
          : "flex shrink-0 items-center gap-2 text-dense whitespace-nowrap text-ink-2"
      }
    >
      <span
        aria-hidden="true"
        className={`h-2 w-2 rounded-full ${busy ? "animate-pulse-soft" : ""}`}
        style={{ background: statusTone(status.state) }}
      />
      <span>
        {label}
        {attempt}
      </span>
    </div>
  );
}

export function ThemeToggle({
  choice,
  resolved,
  onChange,
}: {
  choice: ThemeChoice;
  resolved: ResolvedTheme;
  onChange: (choice: ThemeChoice) => void;
}) {
  const next: ResolvedTheme = resolved === "dark" ? "light" : "dark";
  const Glyph = resolved === "dark" ? SunIcon : MoonIcon;
  const label = next === "dark" ? "Switch to dark theme" : "Switch to light theme";
  return (
    <button
      type="button"
      data-testid={TESTIDS.themeToggle}
      data-theme-choice={choice}
      data-theme-resolved={resolved}
      className="rs-btn rs-btn-ghost w-8 shrink-0 px-0"
      title={label}
      aria-label={label}
      onClick={() => onChange(next)}
    >
      <Glyph />
    </button>
  );
}

/** What the update button says, why, and what a screen reader hears once per phase. */
function updateWords(update: AppUpdate): { label: string; title: string; news: string } {
  const next = `Rustata ${update.version ?? ""}`.trim();
  switch (update.phase) {
    case "downloading": {
      const title = `Downloading ${next}. You can keep working.`;
      return { label: "Downloading", title, news: title };
    }
    case "ready":
      return {
        label: "Restart to Update",
        title: `${next} is downloaded. Restart to install it.`,
        news: `${next} is ready. Restart to install it.`,
      };
    case "installing":
      return { label: "Restarting…", title: `Installing ${next}`, news: `Installing ${next}` };
    default:
      return {
        label: update.installs ? "Download Update" : "Open Downloads Page",
        title: `${next} is available. You have ${update.current}.`,
        // A failure is announced by its own notice.
        news: update.error === null ? `${next} is available.` : "",
      };
  }
}

/**
 * A newer version of the desktop app: one button that downloads it, shows how far the download
 * is, and then restarts into it. Absent when there is nothing newer, and in the browser.
 */
export function UpdateButton() {
  const store = useStore();
  const update = useWorkbench((state) => state.update);
  const busy = update?.phase === "downloading" || update?.phase === "installing";
  const words = update && updateWords(update);
  return (
    <>
      <span role="status" className="sr-only">
        {words?.news}
      </span>
      {update && words && (
        <button
          type="button"
          data-testid={TESTIDS.updateButton}
          data-phase={update.phase}
          className="rs-btn shrink-0 tabular-nums"
          title={words.title}
          // Not `disabled`: the button keeps the focus while the download it started runs.
          aria-disabled={busy || undefined}
          onClick={() => {
            if (busy) return;
            void (update.phase === "ready" ? store.restartToUpdate() : store.startUpdate());
          }}
        >
          <UpdateIcon className={busy ? "text-ink-3" : "text-accent"} />
          <span>
            {words.label}
            {/* Not part of the button's name, or a screen reader would read out every percent. */}
            {update.phase === "downloading" && (
              <span aria-hidden="true">{update.percent === null ? "…" : ` ${update.percent}%`}</span>
            )}
          </span>
        </button>
      )}
    </>
  );
}

export function TopBar({
  theme,
  onPickFiles,
}: {
  theme: ReturnType<typeof useTheme>;
  onPickFiles?: () => void;
}) {
  const store = useStore();
  const embed = useBetaEmbedHost();
  const session = useWorkbench((state) => state.session);
  const transportKind = useWorkbench((state) => state.transportKind);
  const filesOpen = useWorkbench((state) => state.files.open);
  const workingDirectory = useWorkbench((state) => state.inspect?.working_directory ?? ".");
  const connected = useWorkbench((state) => state.connection.state === "connected");
  const isWasm = transportKind === "wasm";

  const onEmbedLinkClick = (path: EmbedNavigatePath) => (event: MouseEvent<HTMLAnchorElement>) => {
    if (event.metaKey || event.ctrlKey || event.shiftKey || event.altKey || event.button !== 0) {
      return;
    }
    event.preventDefault();
    embed.navigate(path);
  };

  return (
    <header className="flex h-11 shrink-0 items-center gap-3 border-b border-line-strong bg-panel px-3">
      {embed.embedded ? (
        <a
          href="/"
          target="_top"
          data-testid={TESTIDS.betaHomeLink}
          aria-label="Rustata home"
          title="Rustata home"
          onClick={onEmbedLinkClick("/")}
          className="flex items-center gap-2 rounded-control text-ink no-underline transition-opacity hover:opacity-80"
        >
          <BrandMark />
          <span className="font-serif text-[19px] leading-none font-bold tracking-[-0.03em] text-ink">
            rustata
          </span>
        </a>
      ) : (
        <div className="flex items-center gap-2">
          <BrandMark />
          <span className="font-serif text-[19px] leading-none font-bold tracking-[-0.03em] text-ink">
            rustata
          </span>
        </div>
      )}

      <div className="mx-1 h-5 w-px bg-line" aria-hidden="true" />

      <button
        type="button"
        data-testid={TESTIDS.fileBrowserToggle}
        className="rs-btn"
        aria-pressed={filesOpen}
        aria-expanded={filesOpen}
        aria-controls="rs-file-browser"
        disabled={!connected}
        onClick={() => store.setFilesOpen(!filesOpen)}
      >
        <FolderIcon />
        <span>Files</span>
      </button>

      {isWasm && onPickFiles && (
        <button
          type="button"
          data-testid={TESTIDS.wasmImportButton}
          className="rs-btn"
          disabled={!connected}
          title="Import local .dta, .csv, .xlsx, .do, or .ado files into your private browser workspace"
          onClick={onPickFiles}
        >
          <UploadIcon size={14} />
          <span>Import</span>
        </button>
      )}

      {session && (
        <div
          className="flex min-w-0 items-center gap-1 text-dense text-ink-2"
          title={
            isAbsolutePath(workingDirectory)
              ? `Working directory: ${workingDirectory}`
              : "Workspace root and working directory"
          }
        >
          <span data-testid={TESTIDS.workspaceName} className="rs-mono truncate text-ink">
            {isAbsolutePath(workingDirectory) ? workingDirectory : session.workspace}
          </span>
          {workingDirectory !== "." && !isAbsolutePath(workingDirectory) && (
            <span className="rs-mono truncate text-ink-3">/{workingDirectory}</span>
          )}
        </div>
      )}

      <div className="flex-1" />
      <UpdateButton />
      <ConnectionStatus />
      {embed.embedded && (
        <div className="flex items-center gap-1.5">
          {embed.email && (
            <span
              data-testid={TESTIDS.betaAccountEmail}
              title={embed.email}
              className="rs-mono mr-1 hidden max-w-[220px] truncate text-dense text-ink-3 lg:inline"
            >
              {embed.email}
            </span>
          )}
          <a
            href="/downloads"
            target="_top"
            data-testid={TESTIDS.betaDownloadsLink}
            onClick={onEmbedLinkClick("/downloads")}
            className="rs-btn rs-btn-ghost text-dense text-ink-2 no-underline hover:text-ink"
          >
            Downloads
          </a>
          <button
            type="button"
            data-testid={TESTIDS.betaSignOutButton}
            className="rs-btn rs-btn-ghost text-dense text-ink-2 hover:text-ink"
            onClick={embed.signOut}
          >
            Sign out
          </button>
          <div className="mx-0.5 h-4 w-px bg-line" aria-hidden="true" />
        </div>
      )}
      <ThemeToggle choice={theme.choice} resolved={theme.resolved} onChange={theme.setChoice} />
      {transportKind === "tauri" && (
        <button
          type="button"
          data-testid={TESTIDS.settingsButton}
          className="rs-btn rs-btn-ghost -ml-2 w-8 shrink-0 px-0"
          title="Settings"
          aria-label="Settings"
          aria-haspopup="dialog"
          onClick={() => store.openSettings()}
        >
          <GearIcon />
        </button>
      )}
    </header>
  );
}
