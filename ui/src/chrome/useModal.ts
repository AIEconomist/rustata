import { useEffect, useRef, type KeyboardEvent, type RefObject } from "react";

/**
 * What every dialog over the workbench does while it is open: it takes the focus (`first`, or the
 * dialog itself), keeps Tab among its controls, answers Escape with `onCancel`, and gives the
 * focus back to where it was once it closes.
 *
 * Put `dialog` on the element with the dialog role and `keepFocus` on the one that covers the
 * window, with `tabIndex={-1}` there so that a click beside the controls does not leave it.
 */
export function useModal(
  open: boolean,
  onCancel: () => void,
  first?: RefObject<HTMLElement | null>,
) {
  const dialog = useRef<HTMLDivElement>(null);
  const opener = useRef<Element | null>(null);

  useEffect(() => {
    if (!open) return;
    const before = document.activeElement;
    if (before && !dialog.current?.contains(before)) opener.current = before;
    (first ?? dialog).current?.focus();
    return () => {
      const active = document.activeElement;
      const lost = active === null || active === document.body;
      const back = opener.current;
      if (lost && back instanceof HTMLElement && back.isConnected) back.focus();
    };
  }, [open, first]);

  // Escape answers "cancel" wherever the focus is, and answers nothing else (the file list
  // behind the dialog stays open).
  useEffect(() => {
    if (!open) return;
    const onKey = (event: globalThis.KeyboardEvent) => {
      if (event.key !== "Escape") return;
      event.preventDefault();
      event.stopPropagation();
      onCancel();
    };
    window.addEventListener("keydown", onKey, true);
    return () => window.removeEventListener("keydown", onKey, true);
  }, [open, onCancel]);

  const keepFocus = (event: KeyboardEvent<HTMLElement>) => {
    if (event.key !== "Tab") return;
    const controls = [
      ...(dialog.current?.querySelectorAll<HTMLElement>(
        "button:not(:disabled), input:not(:disabled), select:not(:disabled)",
      ) ?? []),
    ];
    if (controls.length === 0) return;
    const at = controls.indexOf(document.activeElement as HTMLElement);
    const next = event.shiftKey
      ? at <= 0
        ? controls.length - 1
        : at - 1
      : at < 0 || at === controls.length - 1
        ? 0
        : at + 1;
    event.preventDefault();
    controls[next].focus();
  };

  return { dialog, keepFocus };
}
