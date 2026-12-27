import { useEffect, useRef, useState, type FormEvent } from "react";

import { useStore, useWorkbench } from "../state/hooks";
import { TESTIDS } from "../testids";
import { BrandMark } from "./TopBar";
import { AlertIcon } from "./icons";

/**
 * Asks for the session token when there is no session cookie. The token is exchanged at
 * `POST /api/auth/session` for an HttpOnly cookie; it is never stored and never put in a URL.
 */
export function LoginModal() {
  const store = useStore();
  const auth = useWorkbench((state) => state.auth);
  const [token, setToken] = useState("");
  const input = useRef<HTMLInputElement>(null);

  useEffect(() => {
    if (auth.required) input.current?.focus();
  }, [auth.required]);

  if (!auth.required) return null;

  const submit = async (event: FormEvent) => {
    event.preventDefault();
    if (await store.login(token)) setToken("");
    else input.current?.select();
  };

  return (
    <div
      className="fixed inset-0 z-50 flex items-center justify-center bg-[color-mix(in_srgb,var(--rs-bg-app)_82%,transparent)] p-6"
      data-testid={TESTIDS.loginModal}
    >
      <form
        role="dialog"
        aria-modal="true"
        aria-labelledby="rs-login-title"
        aria-describedby="rs-login-help"
        onSubmit={submit}
        className="w-full max-w-[420px] rounded-card border border-line bg-raised p-6 shadow-popover"
      >
        <div className="mb-4 flex items-center gap-2">
          <BrandMark size={26} />
          <span className="font-serif text-[18px] leading-none font-semibold text-ink">rustata</span>
        </div>
        <h1 id="rs-login-title" className="font-serif text-headline font-semibold text-ink">
          Connect to your session
        </h1>
        <p id="rs-login-help" className="mt-1 mb-4 text-ui text-ink-2">
          Paste the token printed by <code className="rs-mono text-ink">rustata serve</code>. It is
          exchanged for a session cookie and is not kept by this page.
        </p>

        <label htmlFor="rs-token" className="mb-1 block text-dense font-medium text-ink-2">
          Session token
        </label>
        <input
          id="rs-token"
          ref={input}
          data-testid={TESTIDS.tokenInput}
          className="rs-input rs-mono w-full"
          type="password"
          name="token"
          autoComplete="off"
          autoCapitalize="off"
          spellCheck={false}
          value={token}
          aria-invalid={auth.error ? true : undefined}
          aria-describedby={auth.error ? "rs-login-error" : undefined}
          onChange={(event) => setToken(event.target.value)}
        />

        {auth.error && (
          <p
            id="rs-login-error"
            role="alert"
            data-testid={TESTIDS.loginError}
            className="mt-2 flex items-start gap-2 text-dense text-danger"
          >
            <AlertIcon className="mt-px shrink-0" />
            <span>{auth.error}</span>
          </p>
        )}

        <button
          type="submit"
          data-testid={TESTIDS.loginSubmit}
          className="rs-btn mt-4 w-full border-accent bg-accent text-white hover:bg-accent"
          disabled={auth.pending || token.trim() === ""}
        >
          {auth.pending ? "Connecting…" : "Connect"}
        </button>
      </form>
    </div>
  );
}
