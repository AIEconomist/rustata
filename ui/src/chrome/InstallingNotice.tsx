import { useLayoutEffect, useRef } from "react";

import { useWorkbench } from "../state/hooks";
import { TESTIDS } from "../testids";

/**
 * Covers the workbench while an update replaces the app. The rest is `inert` meanwhile
 * (`App.tsx`): whatever was typed or run now would be gone after the restart.
 */
export function InstallingNotice() {
  const version = useWorkbench((state) => state.update?.version ?? null);
  const notice = useRef<HTMLDivElement>(null);

  // When the installation fails the workbench comes back, and so does the focus.
  useLayoutEffect(() => {
    const before = document.activeElement;
    notice.current?.focus();
    return () => {
      if (before instanceof HTMLElement && before.isConnected) before.focus();
    };
  }, []);

  return (
    <div
      className="fixed inset-0 z-50 flex items-center justify-center bg-[color-mix(in_srgb,var(--rs-bg-app)_82%,transparent)] p-6"
      data-testid={TESTIDS.installingNotice}
    >
      <div
        ref={notice}
        role="alertdialog"
        aria-modal="true"
        aria-labelledby="rs-installing-title"
        aria-describedby="rs-installing-help"
        tabIndex={-1}
        className="w-full max-w-[440px] rounded-card border border-line bg-raised p-6 shadow-popover outline-none"
      >
        <h1 id="rs-installing-title" className="font-serif text-headline font-semibold text-ink">
          Installing Rustata {version}
        </h1>
        <p id="rs-installing-help" className="mt-1 text-ui text-ink-2">
          Rustata restarts by itself. Your computer may ask for permission first.
        </p>
      </div>
    </div>
  );
}
