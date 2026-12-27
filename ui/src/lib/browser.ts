/** Small browser helpers: clipboard, persisted preferences, theme. */

import { createContext, useCallback, useEffect, useState, useSyncExternalStore } from "react";

/**
 * Copy text to the clipboard. Uses the async Clipboard API when the page is a secure context and
 * falls back to a hidden textarea + `execCommand("copy")` otherwise (plain-HTTP LAN addresses).
 */
export async function copyText(text: string): Promise<boolean> {
  try {
    if (typeof navigator !== "undefined" && navigator.clipboard?.writeText) {
      await navigator.clipboard.writeText(text);
      return true;
    }
  } catch {
    // Fall through to the legacy path.
  }
  if (typeof document === "undefined") return false;
  const area = document.createElement("textarea");
  area.value = text;
  area.setAttribute("readonly", "");
  area.style.position = "fixed";
  area.style.top = "0";
  area.style.left = "-9999px";
  document.body.appendChild(area);
  area.select();
  let copied = false;
  try {
    copied = typeof document.execCommand === "function" && document.execCommand("copy");
  } catch {
    copied = false;
  }
  area.remove();
  return copied;
}

export function readPreference<T>(key: string, fallback: T): T {
  try {
    const raw = window.localStorage.getItem(`rustata:${key}`);
    return raw === null ? fallback : (JSON.parse(raw) as T);
  } catch {
    return fallback;
  }
}

export function writePreference(key: string, value: unknown): void {
  try {
    window.localStorage.setItem(`rustata:${key}`, JSON.stringify(value));
  } catch {
    // Private windows and blocked storage: preferences simply do not persist.
  }
}

/** A `useState` whose value is remembered in localStorage. */
export function usePreference<T>(key: string, fallback: T): [T, (value: T) => void] {
  const [value, setValue] = useState<T>(() => readPreference(key, fallback));
  const update = useCallback(
    (next: T) => {
      setValue(next);
      writePreference(key, next);
    },
    [key],
  );
  return [value, update];
}

export type ThemeChoice = "system" | "light" | "dark";
export type ResolvedTheme = "light" | "dark";

const DARK_QUERY = "(prefers-color-scheme: dark)";

function systemPrefersDark(): boolean {
  return typeof window !== "undefined" && window.matchMedia?.(DARK_QUERY).matches === true;
}

function subscribeSystemTheme(listener: () => void): () => void {
  const query = window.matchMedia?.(DARK_QUERY);
  query?.addEventListener?.("change", listener);
  return () => query?.removeEventListener?.("change", listener);
}

export function applyTheme(choice: ThemeChoice): void {
  const root = document.documentElement;
  if (choice === "system") root.removeAttribute("data-theme");
  else root.setAttribute("data-theme", choice);
}

/** The theme choice (persisted) and the theme it resolves to right now. */
export function useTheme(): {
  choice: ThemeChoice;
  resolved: ResolvedTheme;
  setChoice: (choice: ThemeChoice) => void;
} {
  const [choice, setChoice] = usePreference<ThemeChoice>("theme", "system");
  const systemDark = useSyncExternalStore(subscribeSystemTheme, systemPrefersDark, () => false);
  useEffect(() => {
    applyTheme(choice);
  }, [choice]);
  const resolved: ResolvedTheme = choice === "system" ? (systemDark ? "dark" : "light") : choice;
  return { choice, resolved, setChoice };
}

/** The theme in effect, for components that draw with theme tokens in JavaScript (plots). */
export const ResolvedThemeContext = createContext<ResolvedTheme>("light");

/** True on Apple platforms, where the primary modifier is Cmd. */
export function isApplePlatform(): boolean {
  if (typeof navigator === "undefined") return false;
  return /Mac|iPhone|iPad/.test(navigator.platform || navigator.userAgent || "");
}

export function modKeyLabel(): string {
  return isApplePlatform() ? "⌘" : "Ctrl";
}

/**
 * A shortcut as the platform writes it: `Ctrl+Shift+O` on Windows and Linux, `⇧⌘O` on Apple
 * platforms.
 */
export function shortcutLabel(key: string, options: { shift?: boolean } = {}): string {
  const mod = modKeyLabel();
  if (isApplePlatform()) return `${options.shift ? "⇧" : ""}${mod}${key}`;
  return `${mod}+${options.shift ? "Shift+" : ""}${key}`;
}

/** Trigger a local browser download for raw bytes without leaving the browser. */
export function downloadBytes(
  filename: string,
  bytes: Uint8Array,
  mimeType = "application/octet-stream",
): void {
  if (typeof document === "undefined" || typeof URL === "undefined") return;
  const copy = new Uint8Array(bytes);
  const blob = new Blob([copy.buffer], { type: mimeType });
  const url = URL.createObjectURL(blob);
  const anchor = document.createElement("a");
  anchor.href = url;
  anchor.download = filename;
  anchor.style.display = "none";
  document.body.appendChild(anchor);
  anchor.click();
  anchor.remove();
  setTimeout(() => URL.revokeObjectURL(url), 1000);
}
