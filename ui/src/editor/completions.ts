/**
 * Shared live Stata completion engine for both the do-file editor (`DoEditor`) and the Command
 * bar (`ResultsPane::CommandLine`).
 *
 * Completes:
 * - `r(` / `e(` keys by kind (scalars, macros, matrices) from `session.inspect`
 * - `$global` / `${global}` names from `session.inspect.globals`
 * - `` `local' `` names: live interactive-frame `inspect.local_names` in Command, or simple
 *   earlier `local`/`foreach`/`forvalues` declarations marked `in file` in the do-file editor
 *   (never expanding macro values)
 * - In-memory variable names (including after factor/time-series prefixes such as `i.` and `L.`)
 * - Stata commands and functions (in the do-file editor, or on explicit Ctrl+Space in Command)
 */

import type { InspectResult } from "../protocol/types";
import { STATA_COMMANDS, STATA_FUNCTIONS, extractFileLocalsBefore } from "./stata";

export interface CompletionSources {
  variables: readonly string[];
  inspect: InspectResult | null;
  /** True while session metadata is refreshing; suppresses live local suggestions until settled. */
  stale?: boolean;
  mode: "editor" | "console";
  /** Full document text when `mode === "editor"` (for earlier in-file local declarations). */
  doc?: string;
}

export interface StataSuggestion {
  label: string;
  apply: string;
  type: string;
  detail?: string;
  boost?: number;
}

export interface StataCompletionMatch {
  from: number;
  to: number;
  options: StataSuggestion[];
}

const MAX_OPTIONS = 24;

/** True when `prefix` on the current line places the cursor inside a comment or string literal. */
function isInCommentOrString(lineBefore: string): boolean {
  if (/^\s*\*/.test(lineBefore)) return true;
  let inDouble = false;
  let compoundDepth = 0;
  let blockDepth = 0;
  for (let i = 0; i < lineBefore.length; i += 1) {
    if (blockDepth > 0) {
      if (lineBefore.startsWith("*/", i)) {
        blockDepth -= 1;
        i += 1;
      } else if (lineBefore.startsWith("/*", i)) {
        blockDepth += 1;
        i += 1;
      }
      continue;
    }
    if (compoundDepth > 0) {
      if (lineBefore.startsWith('`"', i)) {
        compoundDepth += 1;
        i += 1;
      } else if (lineBefore.startsWith("\"'", i)) {
        compoundDepth -= 1;
        i += 1;
      }
      continue;
    }
    if (inDouble) {
      if (lineBefore[i] === '"') inDouble = false;
      continue;
    }
    const spaceBefore = i === 0 || /\s/.test(lineBefore[i - 1]);
    if (lineBefore.startsWith("/*", i)) {
      blockDepth = 1;
      i += 1;
    } else if (spaceBefore && lineBefore.startsWith("//", i)) {
      return true;
    } else if (lineBefore.startsWith('`"', i)) {
      compoundDepth = 1;
      i += 1;
    } else if (lineBefore[i] === '"') {
      inDouble = true;
    }
  }
  return inDouble || compoundDepth > 0 || blockDepth > 0;
}

function rankAndFilter(options: StataSuggestion[], partial: string): StataSuggestion[] {
  const needle = partial.toLowerCase();
  const matched =
    needle === ""
      ? options
      : options.filter((opt) => opt.label.toLowerCase().includes(needle));
  return matched
    .sort((a, b) => {
      const aLower = a.label.toLowerCase();
      const bLower = b.label.toLowerCase();
      const aPrefix = needle !== "" && aLower.startsWith(needle) ? 0 : 1;
      const bPrefix = needle !== "" && bLower.startsWith(needle) ? 0 : 1;
      if (aPrefix !== bPrefix) return aPrefix - bPrefix;
      const boostDiff = (b.boost ?? 0) - (a.boost ?? 0);
      if (boostDiff !== 0) return boostDiff;
      return a.label.localeCompare(b.label);
    })
    .slice(0, MAX_OPTIONS);
}

const RETURN_REF_RE = /(?:^|[^A-Za-z0-9_])([re])\(\s*([A-Za-z0-9_]*)$/;
const GLOBAL_BRACE_RE = /\$\{([A-Za-z0-9_]*)$/;
const GLOBAL_BARE_RE = /\$([A-Za-z0-9_]*)$/;
const LOCAL_REF_RE = /(?:^|[^`])`([A-Za-z0-9_]*)$/;
const FACTOR_VAR_RE =
  /(?:^|[\s(,:#=+-])(?:i|c|o|b\d+|bn|ib\d+|ibn|ib\((?:first|last|freq|#\d+)\)|(?:[LFDSlfds]\d*)+|[LFDSlfds]\(\s*-?\d+(?:\s*\/\s*-?\d+)?\s*\))\.([A-Za-z0-9_]*)$/;
const WORD_RE = /([A-Za-z_][A-Za-z0-9_]*)$/;

/**
 * Compute live Stata completion candidates at character offset `pos` inside `text`.
 * Replaces only the partial reference name and respects any closing `)`, `}`, or `'` already
 * immediately following `pos`.
 */
export function computeCompletions(
  text: string,
  pos: number,
  sources: CompletionSources,
  explicit: boolean,
): StataCompletionMatch | null {
  const clampedPos = Math.min(Math.max(0, pos), text.length);
  const lineStart = text.lastIndexOf("\n", clampedPos - 1) + 1;
  const lineBefore = text.slice(lineStart, clampedPos);
  const afterChar = text[clampedPos] ?? "";

  if (isInCommentOrString(lineBefore)) return null;

  // 1. r(...) and e(...) returned scalars, macros, and matrices
  const returnMatch = RETURN_REF_RE.exec(lineBefore);
  if (returnMatch) {
    const store = returnMatch[1] as "r" | "e";
    const partial = returnMatch[2];
    const bag = sources.inspect?.[store];
    if (!bag) return null;
    const close = afterChar === ")" ? "" : ")";
    const all: StataSuggestion[] = [
      ...Object.keys(bag.scalars).map((name) => ({
        label: name,
        apply: `${name}${close}`,
        type: "property",
        detail: `${store}() scalar`,
        boost: 3,
      })),
      ...Object.keys(bag.macros).map((name) => ({
        label: name,
        apply: `${name}${close}`,
        type: "property",
        detail: `${store}() macro`,
        boost: 2,
      })),
      ...Object.keys(bag.matrices).map((name) => ({
        label: name,
        apply: `${name}${close}`,
        type: "property",
        detail: `${store}() matrix`,
        boost: 1,
      })),
    ];
    const options = rankAndFilter(all, partial);
    if (options.length === 0) return null;
    return { from: clampedPos - partial.length, to: clampedPos, options };
  }

  // 2. Global macros: ${name} or $name
  const globalBrace = GLOBAL_BRACE_RE.exec(lineBefore);
  if (globalBrace) {
    const partial = globalBrace[1];
    const names = Object.keys(sources.inspect?.globals ?? {});
    const close = afterChar === "}" ? "" : "}";
    const options = rankAndFilter(
      names.map((name) => ({
        label: name,
        apply: `${name}${close}`,
        type: "variable",
        detail: "global",
        boost: 2,
      })),
      partial,
    );
    if (options.length === 0) return null;
    return { from: clampedPos - partial.length, to: clampedPos, options };
  }
  const globalBare = GLOBAL_BARE_RE.exec(lineBefore);
  if (globalBare) {
    const partial = globalBare[1];
    const names = Object.keys(sources.inspect?.globals ?? {});
    const options = rankAndFilter(
      names.map((name) => ({
        label: name,
        apply: name,
        type: "variable",
        detail: "global",
        boost: 2,
      })),
      partial,
    );
    if (options.length === 0) return null;
    return { from: clampedPos - partial.length, to: clampedPos, options };
  }

  // 3. Local macros: `name' (skip complex nested backticks like ``a`b`)
  const localMatch = LOCAL_REF_RE.exec(lineBefore);
  if (localMatch) {
    const partial = localMatch[1];
    // Skip nested macro references such as `x`i' where another unclosed backtick precedes it.
    const prefixBeforeTick = lineBefore.slice(0, lineBefore.length - partial.length - 1);
    const openTicks = (prefixBeforeTick.match(/`/g) ?? []).length;
    const closeTicks = (prefixBeforeTick.match(/'/g) ?? []).length;
    if (openTicks > closeTicks) return null;

    const close = afterChar === "'" ? "" : "'";
    const names =
      sources.mode === "console"
        ? sources.stale
          ? []
          : (sources.inspect?.local_names ?? [])
        : extractFileLocalsBefore(sources.doc ?? text, clampedPos);
    const detail = sources.mode === "console" ? "local" : "in file";
    const options = rankAndFilter(
      names.map((name) => ({
        label: name,
        apply: `${name}${close}`,
        type: "variable",
        detail,
        boost: 2,
      })),
      partial,
    );
    if (options.length === 0) return null;
    return { from: clampedPos - partial.length, to: clampedPos, options };
  }

  // 4. Factor / time-series prefixed variable names (i.ind, L.wag, L2.sal)
  const factorMatch = FACTOR_VAR_RE.exec(lineBefore);
  if (factorMatch) {
    const partial = factorMatch[1];
    if (!explicit && sources.mode === "console" && partial.length < 3) return null;
    if (!explicit && sources.mode === "editor" && partial.length === 0) return null;
    const options = rankAndFilter(
      sources.variables.map((name) => ({
        label: name,
        apply: name,
        type: "variable",
        detail: "variable",
        boost: 3,
      })),
      partial,
    );
    if (options.length === 0) return null;
    return { from: clampedPos - partial.length, to: clampedPos, options };
  }

  // 5. Plain word: command position vs. variable/function position
  const wordMatch = WORD_RE.exec(lineBefore);
  const partial = wordMatch ? wordMatch[1] : "";
  const wordFrom = clampedPos - partial.length;
  if (partial === "" && !explicit) return null;

  const beforeWord = lineBefore.slice(0, lineBefore.length - partial.length);
  const commandPosition =
    /^\s*(?:(?:cap(?:ture)?|qui(?:etly)?|noi(?:sily)?)\s+)*$/.test(beforeWord) ||
    /:\s*$/.test(beforeWord);

  if (sources.mode === "console") {
    if (commandPosition) {
      if (!explicit) return null;
      const options = rankAndFilter(
        STATA_COMMANDS.map((label) => ({ label, apply: label, type: "keyword", detail: "command" })),
        partial,
      );
      return options.length > 0 ? { from: wordFrom, to: clampedPos, options } : null;
    }
    if (!explicit && partial.length < 3) return null;
    const options = rankAndFilter(
      sources.variables.map((label) => ({
        label,
        apply: label,
        type: "variable",
        detail: "variable",
        boost: 2,
      })),
      partial,
    );
    return options.length > 0 ? { from: wordFrom, to: clampedPos, options } : null;
  }

  // Editor mode: preserve existing command / variable + function completions.
  const all: StataSuggestion[] = commandPosition
    ? STATA_COMMANDS.map((label) => ({ label, apply: label, type: "keyword" }))
    : [
        ...sources.variables.map((label) => ({
          label,
          apply: label,
          type: "variable",
          boost: 2,
        })),
        ...STATA_FUNCTIONS.map((label) => ({
          label,
          apply: afterChar === "(" ? label : `${label}(`,
          type: "function",
        })),
      ];
  const options = rankAndFilter(all, partial);
  if (options.length === 0) return null;
  return { from: wordFrom, to: clampedPos, options };
}
