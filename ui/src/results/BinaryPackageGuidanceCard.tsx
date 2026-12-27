import { memo, useEffect, useId, useRef, useState } from "react";

import { AlertIcon, CheckIcon, ChevronIcon, CopyIcon } from "../chrome/icons";
import { copyText } from "../lib/browser";
import type { BinaryPackageDiagnostic } from "../protocol/types";
import { TESTIDS } from "../testids";

interface BinaryPackageGuidanceCardProps {
  diagnostic: BinaryPackageDiagnostic;
  rc: number | null;
}

type CopyTarget = "source" | "request";

interface CopyState {
  target: CopyTarget;
  ok: boolean;
}

const COPY_RESET_MS = 2200;
const VISIBLE_MEMBER_CAP = 4;

/**
 * Structured, privacy-safe guidance rendered in the results stream when a package cannot be
 * installed because it ships compiled Stata binaries (`.mlib`/`.mo`/`.plugin`/shared libraries)
 * with no usable Mata source, or when a runtime lookup/command encounters a compiled `.mlib`/`.mo`.
 */
export const BinaryPackageGuidanceCard = memo(function BinaryPackageGuidanceCard({
  diagnostic,
  rc,
}: BinaryPackageGuidanceCardProps) {
  const headingId = useId();
  const membersListId = useId();
  const snippetId = useId();
  const [copied, setCopied] = useState<CopyState | null>(null);
  const [showSnippet, setShowSnippet] = useState(false);
  const [showAllMembers, setShowAllMembers] = useState(false);
  const mountedRef = useRef(true);
  const timer = useRef<ReturnType<typeof setTimeout> | null>(null);
  const sourceInputRef = useRef<HTMLInputElement>(null);
  const snippetRef = useRef<HTMLTextAreaElement>(null);

  useEffect(() => {
    mountedRef.current = true;
    return () => {
      mountedRef.current = false;
      if (timer.current) clearTimeout(timer.current);
    };
  }, []);

  const handleCopy = async (target: CopyTarget, text: string) => {
    const ok = await copyText(text);
    if (!mountedRef.current) return;
    setCopied({ target, ok });
    if (!ok) {
      if (target === "source") {
        sourceInputRef.current?.focus();
        sourceInputRef.current?.select();
      } else {
        setShowSnippet(true);
        requestAnimationFrame(() => {
          if (!mountedRef.current) return;
          snippetRef.current?.focus();
          snippetRef.current?.select();
        });
      }
    }
    if (timer.current) clearTimeout(timer.current);
    timer.current = setTimeout(() => {
      if (mountedRef.current) setCopied(null);
    }, COPY_RESET_MS);
  };

  const effectiveRc = rc ?? 199;
  const isRuntime = diagnostic.context === "runtime_library";
  const libLabel = diagnostic.binary_members[0] ?? diagnostic.package;
  const fnName = diagnostic.function?.trim() || null;

  const alertSummary = isRuntime
    ? fnName
      ? `${fnName}() requires compiled Mata library ${libLabel}, which Rustata cannot load (r(${effectiveRc})).`
      : `Compiled Mata library ${libLabel} cannot be loaded by Rustata (r(${effectiveRc})).`
    : `${diagnostic.package} cannot be installed as a compiled binary (r(${effectiveRc})). Nothing was installed.`;

  const sourceLead = isRuntime
    ? "If the package author publishes pure .mata source, replace <package> and <source_url> and reinstall from source:"
    : diagnostic.binary_kind === "mlib"
      ? "If the author publishes .mata source, replace <source_url> and install from a source URL:"
      : "If the author publishes a pure-source .ado/.mata version without compiled binaries, replace <source_url> and install from a source URL:";

  const reasonText =
    isRuntime || diagnostic.reason.toLowerCase().includes("nothing was installed")
      ? diagnostic.reason
      : `${diagnostic.reason} Nothing was installed.`;

  const hiddenMemberCount = Math.max(0, diagnostic.binary_members.length - VISIBLE_MEMBER_CAP);
  const visibleMembers =
    showAllMembers || hiddenMemberCount === 0
      ? diagnostic.binary_members
      : diagnostic.binary_members.slice(0, VISIBLE_MEMBER_CAP);

  const sourceCopied = copied?.target === "source";
  const requestCopied = copied?.target === "request";

  const liveAnnouncement = !copied
    ? ""
    : copied.ok
      ? copied.target === "source"
        ? "Source install command copied."
        : "Privacy-safe package request copied."
      : copied.target === "source"
        ? "Clipboard unavailable: the command above is selected to copy."
        : "Clipboard unavailable: the request text below is selected to copy.";

  return (
    <div
      data-testid={TESTIDS.streamError}
      data-rc={rc ?? ""}
      className="@container mt-3 min-w-0 max-w-3xl"
    >
      {/* Concise non-interactive assertive announcement so screen readers do not flatten the card. */}
      <p role="alert" className="sr-only">
        {alertSummary}
      </p>

      <article
        aria-labelledby={headingId}
        data-testid={TESTIDS.binaryGuidanceCard}
        data-package={diagnostic.package}
        data-binary-kind={diagnostic.binary_kind}
        data-context={diagnostic.context ?? "install"}
        className="min-w-0 overflow-hidden rounded-card border border-line bg-raised p-3 text-ink @[360px]:p-4"
      >
        <header className="flex flex-col gap-1 @[260px]:flex-row @[260px]:items-start @[260px]:justify-between @[260px]:gap-x-3">
          <div className="flex min-w-0 flex-1 items-start gap-2">
            <AlertIcon className="mt-0.5 shrink-0 text-danger" />
            <h3
              id={headingId}
              className="m-0 min-w-0 flex-1 font-serif text-caption font-semibold text-ink wrap-anywhere"
            >
              {isRuntime ? (
                fnName ? (
                  <>
                    <span className="rs-mono text-ui font-semibold">{fnName}()</span> requires
                    compiled library{" "}
                    <span className="rs-mono text-ui font-semibold">{libLabel}</span>
                  </>
                ) : (
                  <>
                    Compiled library{" "}
                    <span className="rs-mono text-ui font-semibold">{libLabel}</span> cannot be
                    loaded
                  </>
                )
              ) : (
                <>
                  <span className="rs-mono text-ui font-semibold">{diagnostic.package}</span> cannot
                  be installed as a compiled binary
                </>
              )}
            </h3>
          </div>
          <span className="rs-mono shrink-0 self-start pt-0.5 text-dense font-semibold text-danger">
            r({effectiveRc})
          </span>
        </header>

        <div className="mt-2 space-y-2">
          <p className="m-0 max-w-prose text-ui leading-relaxed text-ink-2 text-pretty wrap-anywhere">
            {reasonText}
          </p>
          {diagnostic.binary_members.length > 0 && (
            <div className="flex flex-wrap items-center gap-1.5">
              <span className="text-dense text-ink-3">
                {isRuntime ? "Compiled library:" : "Refused files:"}
              </span>
              <ul
                id={membersListId}
                role="list"
                aria-label={isRuntime ? "Compiled Mata library files" : "Refused compiled files"}
                className="m-0 inline-flex min-w-0 max-w-full list-none flex-wrap items-center gap-1.5 p-0"
              >
                {visibleMembers.map((member) => (
                  <li key={member} className="min-w-0 max-w-full">
                    <code
                      title={member}
                      className="rs-badge block max-w-full truncate leading-4 text-ink"
                    >
                      {member}
                    </code>
                  </li>
                ))}
                {hiddenMemberCount > 0 && (
                  <li>
                    <button
                      type="button"
                      className="rs-btn rs-btn-sm rs-btn-ghost max-w-full whitespace-normal text-ink-2"
                      aria-expanded={showAllMembers}
                      aria-controls={membersListId}
                      onClick={() => setShowAllMembers((open) => !open)}
                    >
                      {showAllMembers ? "Show fewer" : `+${hiddenMemberCount} more`}
                    </button>
                  </li>
                )}
              </ul>
            </div>
          )}
        </div>

        {diagnostic.native_equivalent && (
          <div
            data-testid={TESTIDS.binaryGuidanceNative}
            className="mt-3 rounded-control bg-esample px-3 py-2.5"
          >
            <div className="flex flex-wrap items-center gap-1.5">
              <span className="text-dense font-medium text-ink">Native Rustata equivalent:</span>
              <ul
                role="list"
                aria-label="Native Rustata commands"
                className="m-0 inline-flex min-w-0 max-w-full list-none flex-wrap items-center gap-1.5 p-0"
              >
                {diagnostic.native_equivalent.commands.map((cmd) => (
                  <li key={cmd} className="min-w-0 max-w-full">
                    <code
                      title={cmd}
                      className="rs-badge block max-w-full truncate bg-raised leading-4 font-medium text-accent"
                    >
                      {cmd}
                    </code>
                  </li>
                ))}
              </ul>
            </div>
            <p className="mt-1 mb-0 max-w-prose text-dense leading-relaxed text-ink-2 text-pretty wrap-anywhere">
              {diagnostic.native_equivalent.note}
            </p>
          </div>
        )}

        <div className="mt-3 border-t border-line pt-3">
          <p className="m-0 max-w-prose text-dense text-ink-2 text-pretty wrap-anywhere">
            {sourceLead}
          </p>
          <div className="mt-1.5 flex flex-col items-stretch gap-2 rounded-control bg-sunken px-2.5 py-2 @[340px]:flex-row @[340px]:items-center">
            <input
              ref={sourceInputRef}
              type="text"
              readOnly
              aria-label="Source install command"
              data-testid={TESTIDS.binaryGuidanceSourceCmd}
              value={diagnostic.source_install_hint}
              onFocus={(event) => event.currentTarget.select()}
              className="rs-mono min-w-0 flex-1 border-0 bg-transparent p-0 text-dense text-ink"
            />
            <button
              type="button"
              data-testid={TESTIDS.binaryGuidanceCopySource}
              className="rs-btn rs-btn-sm h-auto min-h-6 max-w-full shrink-0 py-0.5 whitespace-normal @[340px]:min-w-32"
              onClick={() => void handleCopy("source", diagnostic.source_install_hint)}
            >
              {sourceCopied && copied.ok ? (
                <CheckIcon size={13} className="shrink-0 text-ok" />
              ) : (
                <CopyIcon size={13} className="shrink-0" />
              )}
              <span>{sourceCopied && copied.ok ? "Copied" : "Copy command"}</span>
            </button>
          </div>
          {sourceCopied && !copied.ok && (
            <p className="mt-1.5 mb-0 flex items-center gap-1 text-dense text-warn">
              <AlertIcon size={13} className="shrink-0" />
              <span>Clipboard unavailable: the command above is selected to copy.</span>
            </p>
          )}
        </div>

        <footer className="mt-3 space-y-2 border-t border-line pt-3">
          <div className="flex flex-wrap items-center gap-2">
            <button
              type="button"
              data-testid={TESTIDS.binaryGuidanceCopyRequest}
              className="rs-btn rs-btn-sm h-auto min-h-6 max-w-full py-0.5 whitespace-normal @[340px]:min-w-44"
              onClick={() => void handleCopy("request", diagnostic.request_snippet)}
            >
              {requestCopied && copied.ok ? (
                <CheckIcon size={13} className="shrink-0 text-ok" />
              ) : (
                <CopyIcon size={13} className="shrink-0" />
              )}
              <span>{requestCopied && copied.ok ? "Copied" : "Copy package request"}</span>
            </button>
            <button
              type="button"
              data-testid={TESTIDS.binaryGuidanceToggleSnippet}
              aria-expanded={showSnippet}
              aria-controls={snippetId}
              className="rs-btn rs-btn-sm rs-btn-ghost h-auto min-h-6 max-w-full py-0.5 whitespace-normal"
              onClick={() => setShowSnippet((open) => !open)}
            >
              <ChevronIcon
                direction={showSnippet ? "down" : "right"}
                size={13}
                className="shrink-0"
              />
              <span>{showSnippet ? "Hide request" : "View request"}</span>
            </button>
            {requestCopied && !copied.ok && (
              <span className="inline-flex items-center gap-1 text-dense text-warn">
                <AlertIcon size={13} className="shrink-0" />
                Clipboard unavailable: select below
              </span>
            )}
          </div>
          <p className="m-0 max-w-prose text-dense text-ink-2 text-pretty wrap-anywhere">
            Include this snippet in a Rustata package request or GitHub issue — copies package name
            and binary filenames only, never local paths or data.
          </p>
        </footer>

        {/* Single polite live region for screen readers (zero layout shift). */}
        <p
          role="status"
          aria-live="polite"
          data-testid={TESTIDS.binaryGuidanceCopyStatus}
          className="sr-only"
        >
          {liveAnnouncement}
        </p>

        {/* Kept mounted with `hidden` so `aria-controls` always targets a live node, and read-only
            textarea scopes Ctrl+A strictly to the request text rather than the entire workbench. */}
        <div id={snippetId} hidden={!showSnippet} className="mt-2">
          <textarea
            ref={snippetRef}
            readOnly
            rows={4}
            aria-label="Privacy-safe package request text"
            data-testid={TESTIDS.binaryGuidanceSnippet}
            value={diagnostic.request_snippet}
            onFocus={(event) => event.currentTarget.select()}
            className="rs-mono block w-full resize-none rounded-control border-0 bg-sunken p-3 text-dense text-ink wrap-anywhere"
          />
        </div>
      </article>
    </div>
  );
});
