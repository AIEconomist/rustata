import type { ReactNode } from "react";

import type { ThemeChoice, useTheme } from "../lib/browser";
import type { DesktopTelemetryState } from "../lib/telemetry";
import { useStore, useWorkbench } from "../state/hooks";
import { TESTIDS } from "../testids";
import { CloseIcon } from "./icons";
import { useModal } from "./useModal";

/** The themes, named as in the native View menu. */
const THEMES: ReadonlyArray<[ThemeChoice, string]> = [
  ["system", "Match System"],
  ["light", "Paper"],
  ["dark", "Dark"],
];

function Setting({
  id,
  label,
  help,
  children,
}: {
  id: string;
  label: string;
  help?: ReactNode;
  children: ReactNode;
}) {
  return (
    <div className="flex items-center justify-between gap-6 border-t border-line px-6 py-4">
      <div className="min-w-0">
        <label htmlFor={id} className="block text-ui font-medium text-ink">
          {label}
        </label>
        {help && (
          <p id={`${id}-help`} className="mt-0.5 text-dense text-ink-2">
            {help}
          </p>
        )}
      </div>
      {children}
    </div>
  );
}

function Switch({
  id,
  testId,
  on,
  disabled,
  onChange,
}: {
  id: string;
  testId: string;
  on: boolean;
  disabled: boolean;
  onChange: (on: boolean) => void;
}) {
  return (
    <input
      id={id}
      type="checkbox"
      role="switch"
      className="rs-switch"
      data-testid={testId}
      aria-describedby={`${id}-help`}
      checked={on}
      disabled={disabled}
      onChange={(event) => onChange(event.target.checked)}
    />
  );
}

function reportsHelp({ configured, env_disabled }: DesktopTelemetryState): string {
  if (!configured) return "This copy of Rustata was built from source, so it sends no reports.";
  if (env_disabled) return "Turned off on this computer: RUSTATA_TELEMETRY is set.";
  return "Crash reports and the names of the commands you run. Never your code, file paths or data.";
}

/** The settings of the desktop app. Every change counts at once, so there is nothing to save. */
export function SettingsDialog({
  theme,
  telemetry,
  onReportsChange,
}: {
  theme: ReturnType<typeof useTheme>;
  telemetry: DesktopTelemetryState | null;
  onReportsChange: (enabled: boolean) => void;
}) {
  const store = useStore();
  const open = useWorkbench((state) => state.settingsOpen);
  const checks = useWorkbench((state) => state.updateChecks);
  const close = () => store.closeSettings();
  const modal = useModal(open, close);

  if (!open) return null;

  return (
    <div
      className="fixed inset-0 z-50 flex items-center justify-center bg-[color-mix(in_srgb,var(--rs-bg-app)_82%,transparent)] p-6 outline-none"
      data-testid={TESTIDS.settingsDialog}
      tabIndex={-1}
      onKeyDown={modal.keepFocus}
      onMouseDown={(event) => {
        if (event.target === event.currentTarget) close();
      }}
    >
      <div
        ref={modal.dialog}
        role="dialog"
        aria-modal="true"
        aria-labelledby="rs-settings-title"
        tabIndex={-1}
        className="w-full max-w-[520px] rounded-card border border-line bg-raised shadow-popover outline-none"
      >
        <div className="flex items-center justify-between py-4 pr-4 pl-6">
          <h1 id="rs-settings-title" className="font-serif text-headline font-semibold text-ink">
            Settings
          </h1>
          <button
            type="button"
            data-testid={TESTIDS.settingsClose}
            className="rs-btn rs-btn-ghost w-8 px-0"
            aria-label="Close"
            title="Close"
            onClick={close}
          >
            <CloseIcon />
          </button>
        </div>

        <Setting id="rs-settings-theme" label="Theme">
          <select
            id="rs-settings-theme"
            data-testid={TESTIDS.settingsTheme}
            className="rs-input shrink-0"
            value={theme.choice}
            onChange={(event) => theme.setChoice(event.target.value as ThemeChoice)}
          >
            {THEMES.map(([choice, name]) => (
              <option key={choice} value={choice}>
                {name}
              </option>
            ))}
          </select>
        </Setting>

        {checks && (
          <Setting
            id="rs-settings-updates"
            label="Check for updates automatically"
            help={
              checks.off ?? (
                <>
                  Rustata asks rustata.org every few hours. You have version{" "}
                  <span className="whitespace-nowrap">{checks.current}</span>.
                </>
              )
            }
          >
            <Switch
              id="rs-settings-updates"
              testId={TESTIDS.settingsUpdates}
              on={checks.automatic}
              disabled={checks.off !== null}
              onChange={(automatic) => void store.setAutomaticUpdates(automatic)}
            />
          </Setting>
        )}

        {telemetry && (
          <Setting
            id="rs-settings-reports"
            label="Send anonymous usage reports"
            help={reportsHelp(telemetry)}
          >
            <Switch
              id="rs-settings-reports"
              testId={TESTIDS.settingsReports}
              on={telemetry.configured && telemetry.enabled}
              disabled={!telemetry.configured || telemetry.env_disabled}
              onChange={onReportsChange}
            />
          </Setting>
        )}
      </div>
    </div>
  );
}
