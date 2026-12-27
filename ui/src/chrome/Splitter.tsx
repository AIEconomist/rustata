import { useCallback, useRef, type KeyboardEvent, type PointerEvent } from "react";

interface SplitterProps {
  /** `vertical` separates columns (drag left/right); `horizontal` separates rows. */
  orientation: "vertical" | "horizontal";
  /** Current size of the pane being resized, as a fraction of the container (0..1). */
  value: number;
  min: number;
  max: number;
  /** Set when dragging towards the start should grow the pane (it sits after the splitter). */
  invert?: boolean;
  label: string;
  onChange: (value: number) => void;
}

/**
 * A hairline splitter: 1 px rule, 7 px hit area. Draggable with the pointer and adjustable with
 * the arrow keys (it is a focusable ARIA separator).
 */
export function Splitter({ orientation, value, min, max, invert, label, onChange }: SplitterProps) {
  const ref = useRef<HTMLDivElement>(null);
  const vertical = orientation === "vertical";

  const clamp = useCallback(
    (next: number) => Math.min(max, Math.max(min, next)),
    [min, max],
  );

  const onPointerDown = (event: PointerEvent<HTMLDivElement>) => {
    const parent = ref.current?.parentElement;
    if (!parent) return;
    event.preventDefault();
    const rect = parent.getBoundingClientRect();
    const total = vertical ? rect.width : rect.height;
    if (total <= 0) return;
    const start = vertical ? event.clientX : event.clientY;
    const initial = value;
    const move = (moveEvent: globalThis.PointerEvent) => {
      const delta = ((vertical ? moveEvent.clientX : moveEvent.clientY) - start) / total;
      onChange(clamp(initial + (invert ? -delta : delta)));
    };
    const up = () => {
      window.removeEventListener("pointermove", move);
      window.removeEventListener("pointerup", up);
      document.body.style.removeProperty("cursor");
      document.body.style.removeProperty("user-select");
    };
    window.addEventListener("pointermove", move);
    window.addEventListener("pointerup", up);
    document.body.style.cursor = vertical ? "col-resize" : "row-resize";
    document.body.style.userSelect = "none";
  };

  const onKeyDown = (event: KeyboardEvent<HTMLDivElement>) => {
    const step = event.shiftKey ? 0.05 : 0.01;
    const grow = vertical ? "ArrowRight" : "ArrowDown";
    const shrink = vertical ? "ArrowLeft" : "ArrowUp";
    if (event.key === grow) onChange(clamp(value + (invert ? -step : step)));
    else if (event.key === shrink) onChange(clamp(value + (invert ? step : -step)));
    else return;
    event.preventDefault();
  };

  return (
    <div
      ref={ref}
      role="separator"
      tabIndex={0}
      aria-label={label}
      aria-orientation={vertical ? "vertical" : "horizontal"}
      aria-valuemin={Math.round(min * 100)}
      aria-valuemax={Math.round(max * 100)}
      aria-valuenow={Math.round(value * 100)}
      onPointerDown={onPointerDown}
      onKeyDown={onKeyDown}
      className={`group relative z-10 shrink-0 bg-line ${
        vertical ? "w-px cursor-col-resize" : "h-px cursor-row-resize"
      }`}
    >
      <span
        aria-hidden="true"
        className={`absolute transition-colors group-hover:bg-line-strong group-focus-visible:bg-accent ${
          vertical ? "inset-y-0 -left-[3px] w-[7px]" : "inset-x-0 -top-[3px] h-[7px]"
        }`}
        style={{ opacity: 0.55 }}
      />
    </div>
  );
}
