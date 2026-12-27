/**
 * Same-origin postMessage bridge between the website's `/play` page and the
 * embedded workbench iframe (`/play-app/index.html?mode=wasm&embed=beta`).
 *
 * Keeps the HttpOnly cookie-gated `/play-app/*` iframe boundary intact while letting the workbench
 * render a single, theme-synced top bar with Home, Downloads, email, and Sign out controls.
 */

import { useCallback, useEffect, useState, useRef } from "react";

export const EMBED_MSG_READY = "rustata-embed:ready";
export const EMBED_MSG_SESSION = "rustata-embed:session";
export const EMBED_MSG_NAVIGATE = "rustata-embed:navigate";
export const EMBED_MSG_SIGN_OUT = "rustata-embed:sign-out";

export type EmbedNavigatePath = "/" | "/downloads";

export interface EmbedHostState {
  embedded: boolean;
  email: string | null;
  navigate: (path: EmbedNavigatePath) => void;
  signOut: () => void;
}

export function isBetaEmbedMode(): boolean {
  if (typeof window === "undefined") return false;
  try {
    const params = new URLSearchParams(window.location.search);
    return params.get("embed") === "beta" && window.parent !== window;
  } catch {
    return false;
  }
}

export function useBetaEmbedHost(): EmbedHostState {
  const embedded = isBetaEmbedMode();
  const [email, setEmail] = useState<string | null>(null);

  useEffect(() => {
    if (!embedded) return;

    const origin = window.location.origin;
    const onMessage = (event: MessageEvent) => {
      if (event.origin !== origin || event.source !== window.parent) return;
      const data = event.data as { type?: unknown; email?: unknown } | null;
      if (!data || typeof data !== "object") return;
      if (data.type === EMBED_MSG_SESSION) {
        setEmail(typeof data.email === "string" && data.email.trim() !== "" ? data.email : null);
      }
    };

    window.addEventListener("message", onMessage);
    window.parent.postMessage({ type: EMBED_MSG_READY }, origin);
    return () => window.removeEventListener("message", onMessage);
  }, [embedded]);

  const navigate = useCallback(
    (path: EmbedNavigatePath) => {
      if (!embedded) return;
      window.parent.postMessage({ type: EMBED_MSG_NAVIGATE, path }, window.location.origin);
    },
    [embedded],
  );

  const signOut = useCallback(() => {
    if (!embedded) return;
    window.parent.postMessage({ type: EMBED_MSG_SIGN_OUT }, window.location.origin);
  }, [embedded]);

  return { embedded, email, navigate, signOut };
}

type SupportTarget = { kind: "package" | "command"; value: string };
export function supportTarget(
  entry: Pick<import("../state/store").StreamEntry, "status" | "rc" | "message" | "diagnostic">,
): SupportTarget | null {
  if (entry.status !== "error") return null;
  const d = entry.diagnostic;
  if (d) {
    if (d.kind !== "binary_only_package") return null;
    return {
      kind: "package",
      value:
        d.context === "install" && /^[A-Za-z0-9_]{1,64}$/.test(d.package)
          ? d.package.toLowerCase()
          : "",
    };
  }
  if (entry.rc !== 199) return null;
  const match = /^not implemented: ([A-Za-z_][A-Za-z0-9_]{0,31})$/.exec(entry.message ?? "");
  return { kind: "command", value: match?.[1].toLowerCase() ?? "" };
}

/** The names the site sends. "already_voted" is its name for asking twice. */
const results = ["created", "already_voted", "covered", "denied", "limited", "retry"] as const;
type Result = (typeof results)[number];
export function useCatalogRequest() {
  const [enabled, enable] = useState(false);
  const [status, setStatus] = useState<Result | "pending" | "idle">("idle");
  const pending = useRef<{ id: string; timer: number } | null>(null);
  useEffect(() => {
    if (!isBetaEmbedMode()) return;
    const origin = window.location.origin;
    const clear = () => {
      if (pending.current) window.clearTimeout(pending.current.timer);
      pending.current = null;
    };
    const onMessage = (e: MessageEvent) => {
      if (
        e.origin !== origin ||
        e.source !== window.parent ||
        !e.data ||
        typeof e.data !== "object"
      )
        return;
      const data = e.data;
      if (data.type === EMBED_MSG_SESSION) {
        const available = data.capabilities?.catalogRequestsV1 === true;
        enable(available);
        if (!available) {
          clear();
          setStatus("idle");
        }
        return;
      }
      if (
        data.type !== "rustata-embed:catalog-result" ||
        data.version !== 1 ||
        !pending.current ||
        pending.current.id !== data.id ||
        Object.keys(data).sort().join(",") !== "id,result,type,version" ||
        !results.includes(data.result)
      )
        return;
      clear();
      setStatus(data.result);
    };
    window.addEventListener("message", onMessage);
    window.parent.postMessage({ type: EMBED_MSG_READY }, origin);
    return () => {
      clear();
      window.removeEventListener("message", onMessage);
    };
  }, []);
  const request = ({ kind, value }: SupportTarget) => {
    if (
      !enabled ||
      !isBetaEmbedMode() ||
      pending.current ||
      !(kind === "package" ? /^[a-z0-9_]{1,64}$/ : /^[a-z_][a-z0-9_]{0,31}$/).test(value)
    )
      return;
    const id = Array.from(crypto.getRandomValues(new Uint8Array(16)), (b) =>
      b.toString(16).padStart(2, "0"),
    ).join("");
    setStatus("pending");
    pending.current = {
      id,
      timer: window.setTimeout(() => {
        pending.current = null;
        setStatus("retry");
      }, 12000),
    };
    window.parent.postMessage(
      { type: "rustata-embed:catalog-request", version: 1, id, kind, value },
      window.location.origin,
    );
  };
  return { enabled, status, request };
}
