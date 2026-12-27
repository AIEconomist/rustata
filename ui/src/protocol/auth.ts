/**
 * Browser authentication against `rustata-cli serve`
 * (`tests/protocol_fixtures/auth_contract.json`).
 *
 * The launch token is exchanged once, same-origin, for an `HttpOnly; SameSite=Strict` session
 * cookie. After that the browser authenticates every HTTP request and the WebSocket upgrade
 * with the cookie; the token itself is never stored and never placed in a URL the app requests.
 */

import { ENDPOINTS } from "./constants";
import { TransportError } from "./transport";

type LocationLike = Pick<Location, "href">;
type HistoryLike = Pick<History, "replaceState" | "state">;

/**
 * Query parameters that would carry a credential (`QUERY_TOKEN_PARAMS` in `rustata-cli serve`,
 * which refuses any API request naming one). Matched without regard to case.
 */
export const QUERY_CREDENTIAL_PARAMS: readonly string[] = [
  "token",
  "access_token",
  "auth_token",
  "session",
];

/**
 * Take the one-time `#token=` bootstrap parameter out of the address bar.
 *
 * Only the fragment is read: a browser never sends it, so a token there has reached no server.
 * A token in the query string (`?token=`) has already been written to the request logs of the
 * server and of every proxy on the way, so it is treated as disclosed: it is removed from the
 * address bar like the fragment's, but it is not read, not returned and never exchanged. The
 * sign-in form asks for the token instead.
 *
 * The URL is rewritten with `history.replaceState` before this returns, so no token survives in
 * the visible URL, the session history, a bookmark, or a `Referer` header.
 */
export function takeTokenFromUrl(
  win: { location: LocationLike; history: HistoryLike } = window,
): string | null {
  let url: URL;
  try {
    url = new URL(win.location.href);
  } catch {
    return null;
  }
  let token: string | null = null;
  let changed = false;

  // Collect the names first: deleting while iterating would skip entries.
  const disclosed = [...new Set(url.searchParams.keys())].filter((name) =>
    QUERY_CREDENTIAL_PARAMS.includes(name.trim().toLowerCase()),
  );
  for (const name of disclosed) {
    url.searchParams.delete(name);
    changed = true;
  }

  const fragment = url.hash.startsWith("#") ? url.hash.slice(1) : url.hash;
  if (fragment.includes("token=")) {
    const params = new URLSearchParams(fragment);
    if (params.has("token")) {
      token = params.get("token");
      params.delete("token");
      const rest = params.toString();
      url.hash = rest ? `#${rest}` : "";
      changed = true;
    }
  }

  if (changed) {
    win.history.replaceState(win.history.state, "", `${url.pathname}${url.search}${url.hash}`);
  }
  const trimmed = token?.trim() ?? "";
  return trimmed.length > 0 ? trimmed : null;
}

/**
 * The directory the workbench is served from, with credentials, query and fragment removed.
 * Endpoints resolve against it, so `/api/rpc` stays `/api/rpc` at the root and follows the page
 * behind a path-prefixing reverse proxy.
 */
export function resolveBase(base?: string | URL): URL {
  const href =
    base !== undefined
      ? String(base)
      : typeof document !== "undefined"
        ? document.baseURI
        : "http://127.0.0.1/";
  const url = new URL(href);
  url.username = "";
  url.password = "";
  url.search = "";
  url.hash = "";
  url.pathname = url.pathname.replace(/[^/]*$/, "");
  return url;
}

/** Absolute URL of a protocol endpoint (`/api/auth/session`, `/api/rpc`). */
export function endpointUrl(path: string, base?: string | URL): string {
  return new URL(path.replace(/^\/+/, ""), resolveBase(base)).toString();
}

/**
 * `ws:` / `wss:` URL of the `/ws` endpoint. It never has a query string: the upgrade is
 * authenticated by the session cookie, and the server rejects tokens in query strings.
 */
export function webSocketUrl(base?: string | URL): string {
  const url = new URL(endpointUrl(ENDPOINTS.ws, base));
  url.protocol = url.protocol === "https:" ? "wss:" : "ws:";
  url.search = "";
  url.hash = "";
  return url.toString();
}

export interface ExchangeOptions {
  fetch?: typeof fetch;
  baseUrl?: string | URL;
  /**
   * How the token is presented: an `Authorization: Bearer` header (default) or a JSON
   * `{"token": ...}` body. The server accepts both.
   */
  via?: "header" | "json";
}

/**
 * `POST /api/auth/session`: exchange the bearer token for the `rustata_session` cookie.
 * Resolves when the cookie is set; rejects with a {@link TransportError} otherwise.
 */
export async function exchangeToken(token: string, options: ExchangeOptions = {}): Promise<void> {
  const value = token.trim();
  if (value.length === 0) {
    throw new TransportError("unauthenticated", "Enter the access token printed by rustata serve.");
  }
  const fetchFn = options.fetch ?? globalThis.fetch.bind(globalThis);
  const init: RequestInit = {
    method: "POST",
    credentials: "same-origin",
    cache: "no-store",
    referrerPolicy: "no-referrer",
  };
  if (options.via === "json") {
    init.headers = { "Content-Type": "application/json" };
    init.body = JSON.stringify({ token: value });
  } else {
    init.headers = { Authorization: `Bearer ${value}` };
  }

  let response: Response;
  try {
    response = await fetchFn(endpointUrl(ENDPOINTS.authSession, options.baseUrl), init);
  } catch {
    throw new TransportError("network", "Could not reach the Rustata server.");
  }
  if (response.status === 401) {
    throw new TransportError("unauthenticated", "That token was not accepted.", 401);
  }
  if (response.status === 403) {
    throw new TransportError(
      "forbidden",
      "The server refused this address. Open the workbench from the URL rustata serve printed.",
      403,
    );
  }
  if (!response.ok) {
    throw new TransportError(
      "network",
      `The token exchange failed (HTTP ${response.status}).`,
      response.status,
    );
  }
}
