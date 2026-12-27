import { afterEach, describe, expect, it, vi } from "vitest";

import { QUERY_CREDENTIAL_PARAMS, takeTokenFromUrl } from "./auth";

/** A window whose URL is `href`, recording what `replaceState` was asked to show. */
function page(href: string, state: unknown = null) {
  const replaceState = vi.fn();
  return {
    win: { location: { href }, history: { state, replaceState } },
    replaceState,
    /** The URL left in the address bar (the last `replaceState`), or null when untouched. */
    shown: (): string | null => (replaceState.mock.calls.at(-1)?.[2] as string | undefined) ?? null,
  };
}

afterEach(() => {
  window.history.replaceState(null, "", "/");
});

describe("a credential in the query string", () => {
  it("is scrubbed from the address bar and never returned", () => {
    const { win, replaceState, shown } = page("http://127.0.0.1:8787/?token=secret");

    expect(takeTokenFromUrl(win)).toBeNull();

    expect(replaceState).toHaveBeenCalledTimes(1);
    expect(shown()).toBe("/");
  });

  it("is refused under every name the server refuses, whatever the case", () => {
    expect(QUERY_CREDENTIAL_PARAMS).toEqual(["token", "access_token", "auth_token", "session"]);
    for (const name of ["token", "Token", "TOKEN", "access_token", "Access_Token", "auth_token", "session", "SESSION"]) {
      const { win, shown } = page(`http://127.0.0.1:8787/?tab=data&${name}=secret&row=7#results`);
      expect(takeTokenFromUrl(win), name).toBeNull();
      expect(shown(), name).toBe("/?tab=data&row=7#results");
    }
  });

  it("is scrubbed when it is repeated, empty, or percent-encoded", () => {
    for (const query of ["token=a&token=b", "token=", "token", "token=a%20b%26c", "%74oken=secret"]) {
      const { win, shown } = page(`http://127.0.0.1:8787/app/?${query}`);
      expect(takeTokenFromUrl(win), query).toBeNull();
      expect(shown(), query).toBe("/app/");
    }
  });

  it("does not stand in for the fragment's token, and does not spoil it", () => {
    const { win, shown } = page("http://127.0.0.1:8787/?token=from-the-logs#token=from-the-fragment");

    expect(takeTokenFromUrl(win)).toBe("from-the-fragment");

    expect(shown()).toBe("/");
  });

  it("leaves parameters that only look similar alone", () => {
    const { win, replaceState } = page("http://127.0.0.1:8787/?tokens=3&csrf=1&sessions=2");
    expect(takeTokenFromUrl(win)).toBeNull();
    expect(replaceState).not.toHaveBeenCalled();
  });
});

describe("the #token= fragment", () => {
  it("is returned once and removed, keeping the rest of the URL and the history state", () => {
    const state = { keep: 1 };
    const { win, replaceState } = page("http://127.0.0.1:8787/app/?tab=data#token=abc123", state);

    expect(takeTokenFromUrl(win)).toBe("abc123");

    expect(replaceState).toHaveBeenCalledTimes(1);
    expect(replaceState).toHaveBeenCalledWith(state, "", "/app/?tab=data");
  });

  it("keeps the other fragment parameters", () => {
    const { win, shown } = page("http://127.0.0.1:8787/#view=results&token=abc123");
    expect(takeTokenFromUrl(win)).toBe("abc123");
    expect(shown()).toBe("/#view=results");
  });

  it("is absent when empty or blank, and still removed", () => {
    for (const fragment of ["token=", "token=%20%20"]) {
      const { win, shown } = page(`http://127.0.0.1:8787/#${fragment}`);
      expect(takeTokenFromUrl(win), fragment).toBeNull();
      expect(shown(), fragment).toBe("/");
    }
  });

  it("leaves a fragment without a token untouched", () => {
    const { win, replaceState } = page("http://127.0.0.1:8787/?tab=data#results");
    expect(takeTokenFromUrl(win)).toBeNull();
    expect(replaceState).not.toHaveBeenCalled();
  });
});

describe("the real window", () => {
  it("ends with no credential in the URL, whichever way one arrived", () => {
    window.history.replaceState({ keep: 1 }, "", "/?token=secret&access_token=other&tab=data#token=frag");

    expect(takeTokenFromUrl()).toBe("frag");

    expect(window.location.search).toBe("?tab=data");
    expect(window.location.hash).toBe("");
    expect(window.location.href).not.toMatch(/secret|other|frag|token/);
    expect(window.history.state).toEqual({ keep: 1 });
  });
});
