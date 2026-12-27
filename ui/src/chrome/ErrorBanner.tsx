import { useStore, useWorkbench } from "../state/hooks";
import type { Banner } from "../state/store";
import { TESTIDS } from "../testids";
import { AlertIcon, CloseIcon, InfoIcon } from "./icons";

/** App-level notices: connection, file and request errors. Always an icon and, if any, `r(#)`. */
export function ErrorBanner() {
  const store = useStore();
  const notice = useWorkbench((state) => state.banner);
  // Nothing works without the browser engine: this stays until there is one.
  const lost = useWorkbench(({ transportKind, connection }) =>
    transportKind === "wasm" && connection.state === "error" ? (connection.detail ?? "") : null,
  );
  const banner: Banner | null =
    lost === null ? notice : { tone: "error", message: lost, rc: null };
  if (!banner) return null;
  const tone =
    banner.tone === "error" ? "text-danger" : banner.tone === "warning" ? "text-warn" : "text-ink-2";
  return (
    <div
      role={banner.tone === "error" ? "alert" : "status"}
      data-testid={TESTIDS.errorBanner}
      data-tone={banner.tone}
      data-rc={banner.rc ?? ""}
      className="flex shrink-0 items-center gap-2 border-b border-line bg-raised px-3 py-1.5 text-ui"
    >
      <span className={`shrink-0 ${tone}`}>
        {banner.tone === "info" ? <InfoIcon /> : <AlertIcon />}
      </span>
      <span className="min-w-0 flex-1 text-ink">{banner.message}</span>
      {banner.rc !== null && (
        <span className={`rs-mono shrink-0 text-dense font-semibold ${tone}`}>r({banner.rc})</span>
      )}
      {lost === null ? (
        <button
          type="button"
          data-testid={TESTIDS.errorBannerDismiss}
          className="rs-btn rs-btn-sm rs-btn-ghost w-6 px-0"
          aria-label="Dismiss"
          onClick={() => store.dismissBanner()}
        >
          <CloseIcon size={14} />
        </button>
      ) : (
        <button
          type="button"
          data-testid={TESTIDS.reconnectButton}
          className="rs-btn rs-btn-sm shrink-0"
          onClick={() => void store.reconnect()}
        >
          Try again
        </button>
      )}
    </div>
  );
}
