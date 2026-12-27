/**
 * Recognizes the one `r(601)` that needs explaining: `sysuse auto` names a dataset that comes with
 * Stata, and Rustata does not ship StataCorp's datasets. The engine's message stays as it is.
 */

import { StringStream } from "@codemirror/language";

import { stataParser } from "../editor/stata";
import type { StreamEntry } from "../state/store";

/** The datasets installed with Stata (StataNow 19.5): names only, never their contents. */
const STATA_DATASETS = new Set(
  (
    "auto auto16 auto2 autornd bplong bpwide cancer census citytemp citytemp4 educ99gdp gnp96 " +
    "lifeexp network1 network1a nlsw88 nlswide1 pop2000 sandstone sp500 surface tsline1 tsline2 " +
    "uslifeexp uslifeexp2 voter xtline1"
  ).split(" "),
);

/** Whether `file` (`auto.dta`) is one of Stata's own, and not a name the user made up. */
export function comesWithStata(file: string): boolean {
  return STATA_DATASETS.has(file.replace(/\.dta$/, "").toLowerCase());
}

/** What a statement runs, past the prefixes and the `if` / `else` in front of it. */
interface Command {
  word: string;
  /** The tokens after `word`. */
  rest: string[];
  /** Run under `capture`, which swallows the error: this is not what stopped the run. */
  captured: boolean;
}

const CAPTURE = /^cap(?:t(?:u(?:re?)?)?)?$/i;
/** Prefixes that take no arguments. */
const BARE_PREFIX =
  /^(?:qui(?:e(?:t(?:ly?)?)?)?|no?|noi(?:s(?:i(?:ly?)?)?)?|(?:no)?break|(?:no)?varabbrev|else)$/i;
/** Prefixes that end with a colon. */
const COLON_PREFIX = /^(?:ver(?:s(?:i(?:on?)?)?)?|xi|frames?|by|bys(?:o(?:rt?)?)?|eststo)$/i;
const SYSUSE = /^sysu(?:se?)?$/i;
/** The only other command that reports a missing file in the words of `sysuse`. */
const FINDFILE = /^findfile$/i;

const isSpace = (token: string) => token.trim() === "";

/** The position after the colon that ends a prefix; a colon in parentheses does not. */
function afterColon(tokens: string[], start: number): number {
  let depth = 0;
  for (let at = start; at < tokens.length; at += 1) {
    if (tokens[at] === "(") depth += 1;
    else if (tokens[at] === ")") depth -= 1;
    else if (tokens[at] === ":" && depth === 0) return at + 1;
  }
  return tokens.length;
}

/** The position of the command after `if exp`: the first word that a space parts from an operand. */
function afterCondition(tokens: string[], start: number): number {
  let depth = 0;
  let operand = false;
  for (let at = start; at < tokens.length; at += 1) {
    const token = tokens[at];
    if (isSpace(token)) continue;
    if (operand && depth === 0 && isSpace(tokens[at - 1]) && /^[a-z_]/i.test(token)) return at;
    if (token === "(" || token === "[") depth += 1;
    else if (token === ")" || token === "]") depth -= 1;
    operand = /^[\w."`$)\]]/.test(token);
  }
  return tokens.length;
}

function commandOf(tokens: string[], inCapture: boolean): Command {
  let captured = inCapture;
  let at = 0;
  while (at < tokens.length) {
    const word = tokens[at];
    if (COLON_PREFIX.test(word)) {
      at = afterColon(tokens, at);
    } else if (/^if$/i.test(word)) {
      at = afterCondition(tokens, at + 1);
    } else if (CAPTURE.test(word)) {
      captured = true;
      at += 1;
    } else if (BARE_PREFIX.test(word) || /^[\s:`$]/.test(word)) {
      // A macro in front of the command can hold a prefix, or nothing.
      at += 1;
    } else {
      return { word, rest: tokens.slice(at + 1), captured };
    }
  }
  return { word: "", rest: [], captured };
}

/**
 * The commands of `code`, read with the editor's tokenizer: one pass, in which text in strings and
 * comments is never taken for code.
 */
function commandsOf(code: string): Command[] {
  const state = stataParser.startState!(2);
  const commands: Command[] = [];
  /** For each open `{`, whether what is in it runs under `capture`. */
  const blocks: boolean[] = [];
  let tokens: string[] = [];
  let starComment = false;
  const endStatement = () => {
    const command = commandOf(tokens, blocks.at(-1) ?? false);
    commands.push(command);
    tokens = [];
    starComment = false;
    return command;
  };
  for (const line of code.split(/\r\n?|\n/)) {
    if (state.comment === 0 && !state.continued && !state.semicolons) endStatement();
    else tokens.push(" ");
    if (line === "") stataParser.blankLine!(state, 2);
    const stream = new StringStream(line, 4, 2);
    while (!stream.eol()) {
      stream.start = stream.pos;
      const style = stataParser.token(stream, state);
      const token = stream.current();
      if (style === "lineComment" && token.startsWith("*")) {
        // To Stata this is a statement: strings, `///`, `/*` and `;` keep their meaning in it. The
        // tokenizer skips to the end of the line, so have it read on from the `*` instead.
        stream.pos = stream.start + 1;
        state.expectCommand = false;
        state.continued = false;
        starComment = true;
        tokens.push("*");
      } else if (style?.endsWith("Comment")) {
        tokens.push(" ");
      } else if (style === "meta" || (style === "punctuation" && token === ";")) {
        endStatement();
      } else if (style === "brace" && !starComment) {
        const { captured } = endStatement();
        if (token === "{") blocks.push(captured);
        else blocks.pop();
      } else {
        tokens.push(token);
      }
    }
  }
  endStatement();
  return commands;
}

/** Whether `name` can be `file` once its macros, which can hold any text, are filled in. */
function canBe(name: string, file: string): boolean {
  const macro = name.search(/[`$]/);
  if (macro < 0) return name === file;
  const end = Math.max(name.lastIndexOf("'"), name.lastIndexOf("$"));
  const before = name.slice(0, macro);
  const after = end < macro ? "" : name.slice(end).replace(/^(?:'|\$\{[^}]*\}|\$\w*)/, "");
  return (
    file.length >= before.length + after.length && file.startsWith(before) && file.endsWith(after)
  );
}

/** Whether `command` asks for one of `files`: its text up to the options, without the quotes. */
function asksFor({ rest }: Command, files: string[]): boolean {
  const comma = rest.indexOf(",");
  const name = (comma < 0 ? rest : rest.slice(0, comma))
    .join("")
    .trim()
    .replace(/^`"([^]*)"'$|^"([^]*)"$/, "$1$2");
  return files.some((file) => canBe(name, file));
}

/**
 * The dataset (`auto.dta`) that `sysuse` did not find, or null when `entry` is anything else: a
 * success, another return code, or an `r(601)` of another command. A do-file is read from the
 * editor's copy of it; without one, what failed is unknown and nothing is claimed.
 */
export function missingSysuseFile(
  entry: Pick<StreamEntry, "status" | "rc" | "message" | "code" | "origin">,
): string | null {
  if (entry.status !== "error" || entry.rc !== 601) return null;
  const file = /^file "(.+\.dta)" not found$/.exec(entry.message ?? "")?.[1];
  if (!file) return null;
  const code = entry.origin?.code ?? entry.code;
  if (!/sysu/i.test(code)) return null;
  const commands = commandsOf(code).filter((command) => !command.captured);
  // `sysuse auto` looks for `auto.dta`; `findfile` takes the name as it is.
  const wanted = [file, file.slice(0, -".dta".length)];
  return commands.some((command) => SYSUSE.test(command.word) && asksFor(command, wanted)) &&
    !commands.some((command) => FINDFILE.test(command.word) && asksFor(command, [file]))
    ? file
    : null;
}
