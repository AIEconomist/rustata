/**
 * Stata for the do-file editor: a stream tokenizer for syntax highlighting, the rules for what
 * "run the current statement" means, and a heuristic that pins an error to a line.
 *
 * Stata has no reserved words: whatever starts a statement is the command, so commands are
 * recognized by position (which also covers community-contributed commands such as `reghdfe`).
 */

import type { StreamParser, StringStream } from "@codemirror/language";

export interface StataState {
  /** Depth of nested block comments. */
  comment: number;
  /** The next word starts a statement, so it is a command. */
  expectCommand: boolean;
  /** The previous line ended with `///`, so this line continues its statement. */
  continued: boolean;
  /** `#delimit ;` is in effect: statements end at `;`, not at the end of the line. */
  semicolons: boolean;
  /** The statement started with a prefix command, so the word after `:` is a command too. */
  prefix: boolean;
  /** Depth of open parentheses in the current statement. */
  parens: number;
}

/** Prefixes that take no colon: the word after them is still the command. */
const BARE_PREFIXES = new Set(["quietly", "qui", "quiet", "noisily", "noi", "n", "capture", "cap", "capt"]);

/** Prefix commands of the form `prefix ...: command`. */
const COLON_PREFIXES = new Set([
  "by",
  "bys",
  "bysort",
  "xi",
  "eststo",
  "bootstrap",
  "jackknife",
  "permute",
  "simulate",
  "statsby",
  "rolling",
  "svy",
  "mi",
  "stepwise",
  "nestreg",
  "fp",
  "mfp",
  "version",
  "frame",
  "collect",
  "table",
  "capture",
  "cap",
  "quietly",
  "qui",
  "noisily",
  "noi",
]);

/** Words that structure a statement after its command. */
const QUALIFIERS = new Set(["if", "in", "using", "else"]);

const FUNCTIONS = new Set(
  (
    "abs ceil floor int round sign sqrt exp ln log log10 mod min max sum cond inlist inrange " +
    "missing mi real string strofreal strlen ustrlen substr usubstr strpos ustrpos subinstr " +
    "usubinstr strtrim strltrim strrtrim trim ltrim rtrim strlower strupper lower upper proper " +
    "strproper word wordcount regexm regexr regexs ustrregexm ustrregexra strmatch " +
    "runiform rnormal runiformint rbinomial rpoisson rexponential rgamma rbeta rchi2 rt " +
    "normal normalden invnormal ttail invttail t tden chi2 chi2tail invchi2 invchi2tail " +
    "F Ftail invF invFtail binomial logit invlogit cloglog invcloglog " +
    "date mdy ym yq yw yh year month day quarter week dow doy halfyear " +
    "dofm mofd dofq qofd dofy yofd dofc cofd clock hours minutes seconds " +
    "float autocode recode group irecode clip comb lngamma lnfactorial digamma " +
    "colsof rowsof el det trace diag inv invsym cholesky matmissing " +
    "e r c _b _se"
  ).split(" "),
);

const FACTOR_PREFIX =
  /^(?:i|c|o|b\d+|bn|ib\d+|ibn|ib\((?:first|last|freq|#\d+)\)|(?:[LFDSlfds]\d*)+|[LFDSlfds]\(\s*-?\d+(?:\s*\/\s*-?\d+)?\s*\))\.(?=[A-Za-z_(])/;
const NUMBER = /^(?:\d+\.?\d*|\.\d+)(?:[eE][+-]?\d+)?/;
const HEX_NUMBER = /^[+-]?0[xX][0-9a-fA-F.]+[pP][+-]?\d+/;
const MISSING = /^\.[a-z]?(?![\w.])/;
const IDENTIFIER = /^[A-Za-z_][A-Za-z0-9_]*/;
const DELIMIT = /^#\s*d(?:e(?:l(?:i(?:m(?:i(?:t)?)?)?)?)?)?\b/;
const OPERATOR = /^(?:==|!=|~=|>=|<=|&&|\|\||\+\+|--|[-+*/^=<>!~&|#])/;

function startOfStatement(state: StataState): void {
  state.expectCommand = true;
  state.prefix = false;
  state.parens = 0;
}

/** Consume a compound double quote `` `"..."' `` (they nest); stops at the end of the line. */
function compoundString(stream: StringStream): void {
  let depth = 1;
  while (!stream.eol() && depth > 0) {
    if (stream.match('`"')) depth += 1;
    else if (stream.match("\"'")) depth -= 1;
    else stream.next();
  }
}

/** Consume a local macro reference `` `name' `` (they nest: `` `x`i'' ``). */
function localMacro(stream: StringStream): void {
  let depth = 1;
  while (!stream.eol() && depth > 0) {
    const ch = stream.next();
    if (ch === "`") depth += 1;
    else if (ch === "'") depth -= 1;
    else if (ch === " " || ch === '"') {
      // Not a macro reference after all: stop at the space.
      stream.backUp(1);
      return;
    }
  }
}

/** Consume a block comment (they nest) up to its end or the end of the line. */
function blockComment(stream: StringStream, state: StataState): void {
  while (!stream.eol()) {
    if (stream.match("*/")) {
      state.comment -= 1;
      if (state.comment === 0) return;
    } else if (stream.match("/*")) {
      state.comment += 1;
    } else {
      stream.next();
    }
  }
}

function precededBySpace(stream: StringStream): boolean {
  return stream.pos === 0 || /\s/.test(stream.string.charAt(stream.pos - 1));
}

export const stataParser: StreamParser<StataState> = {
  name: "stata",

  startState: () => ({
    comment: 0,
    expectCommand: true,
    continued: false,
    semicolons: false,
    prefix: false,
    parens: 0,
  }),

  copyState: (state) => ({ ...state }),

  blankLine(state) {
    if (state.comment === 0 && !state.semicolons) {
      startOfStatement(state);
      state.continued = false;
    }
  },

  token(stream, state) {
    if (stream.sol() && state.comment === 0) {
      if (!state.continued && !state.semicolons) startOfStatement(state);
      state.continued = false;
    }

    if (state.comment > 0) {
      blockComment(stream, state);
      return "blockComment";
    }

    if (stream.eatSpace()) return null;

    if (stream.match("/*")) {
      state.comment = 1;
      blockComment(stream, state);
      return "blockComment";
    }
    if (precededBySpace(stream) && stream.match("///")) {
      stream.skipToEnd();
      state.continued = true;
      return "lineComment";
    }
    if (precededBySpace(stream) && stream.match("//")) {
      stream.skipToEnd();
      return "lineComment";
    }
    // `*` in command position comments out the line.
    if (state.expectCommand && stream.peek() === "*") {
      stream.skipToEnd();
      if (/\/\/\/\s*$/.test(stream.string)) state.continued = true;
      return "lineComment";
    }

    if (state.expectCommand && stream.match(DELIMIT)) {
      const rest = stream.string.slice(stream.pos);
      state.semicolons = /^\s*;/.test(rest);
      stream.skipToEnd();
      startOfStatement(state);
      return "meta";
    }

    if (stream.match('`"')) {
      compoundString(stream);
      state.expectCommand = false;
      return "string";
    }
    if (stream.peek() === '"') {
      stream.next();
      while (!stream.eol()) {
        if (stream.next() === '"') break;
      }
      state.expectCommand = false;
      return "string";
    }
    if (stream.peek() === "`") {
      stream.next();
      localMacro(stream);
      state.expectCommand = false;
      return "macroName";
    }
    if (stream.peek() === "$") {
      if (stream.match(/^\$\{[^}\s]*\}?/) || stream.match(/^\$[A-Za-z_][A-Za-z0-9_]*/)) {
        state.expectCommand = false;
        return "macroName";
      }
      stream.next();
      return null;
    }

    if (!state.expectCommand) {
      if (stream.match(FACTOR_PREFIX)) return "modifier";
      if (stream.match(HEX_NUMBER) || stream.match(NUMBER)) return "number";
      if (stream.match(MISSING)) return "atom";
    }

    const word = stream.match(IDENTIFIER) as RegExpMatchArray | null;
    if (word) {
      const text = word[0];
      if (state.expectCommand) {
        if (BARE_PREFIXES.has(text)) {
          state.prefix = true;
          return "keyword";
        }
        state.expectCommand = false;
        if (COLON_PREFIXES.has(text)) state.prefix = true;
        return "keyword";
      }
      if (QUALIFIERS.has(text)) return "operatorKeyword";
      if (stream.peek() === "(" && FUNCTIONS.has(text)) return "variableName.function";
      return "variableName";
    }

    const ch = stream.peek();
    if (ch === ";" && state.semicolons) {
      stream.next();
      startOfStatement(state);
      return "punctuation";
    }
    if (ch === ":" && state.prefix && state.parens === 0) {
      stream.next();
      state.expectCommand = true;
      return "punctuation";
    }
    if (ch === "{") {
      stream.next();
      startOfStatement(state);
      return "brace";
    }
    if (ch === "}") {
      stream.next();
      startOfStatement(state);
      return "brace";
    }
    if (ch === "(") {
      stream.next();
      state.parens += 1;
      state.expectCommand = false;
      return "paren";
    }
    if (ch === ")") {
      stream.next();
      state.parens = Math.max(0, state.parens - 1);
      return "paren";
    }
    if (stream.match(OPERATOR)) {
      state.expectCommand = false;
      return "operator";
    }
    stream.next();
    if (ch !== ",") state.expectCommand = false;
    return ch === "," ? "punctuation" : null;
  },

  languageData: {
    commentTokens: { line: "//", block: { open: "/*", close: "*/" } },
    closeBrackets: { brackets: ["(", "[", "{", '"'] },
  },
};

// ---------------------------------------------------------------------------------------------
// Statements: what Cmd/Ctrl+Enter runs
// ---------------------------------------------------------------------------------------------

export interface Statement {
  /** Document offsets of the statement, whole lines. */
  from: number;
  to: number;
  /** Zero-based first and last line. */
  firstLine: number;
  lastLine: number;
  /**
   * The code to run. Under `#delimit ;` it starts with an added `#d;` line, and `from` and
   * `firstLine` move back by that line, so a place in `text` still maps to the document.
   */
  text: string;
}

interface LineInfo {
  from: number;
  to: number;
  text: string;
}

function splitLines(doc: string): LineInfo[] {
  const lines: LineInfo[] = [];
  let from = 0;
  for (const text of doc.split("\n")) {
    lines.push({ from, to: from + text.length, text });
    from += text.length + 1;
  }
  return lines;
}

/** What a line leaves open for the next one. */
interface ScanState {
  /** Depth of nested block comments. */
  comment: number;
  /** Open string: 0 for none, -1 for `"`, else the depth of compound quotes. */
  quote: number;
  /** `#delimit ;` is in effect. */
  semicolons: boolean;
}

/**
 * A line's code with strings and `/` comments blanked out, plus whether it ends with `///`. A `*`
 * comment stays: Stata reads strings, `/*` and `///` in it as in a command.
 */
function codeOf(text: string, state: ScanState): { code: string; continued: boolean } {
  let code = "";
  let continued = false;
  let i = 0;
  while (i < text.length) {
    if (state.comment > 0) {
      if (text.startsWith("*/", i)) {
        state.comment -= 1;
        i += 2;
      } else if (text.startsWith("/*", i)) {
        state.comment += 1;
        i += 2;
      } else {
        i += 1;
      }
      continue;
    }
    if (state.quote < 0) {
      if (text[i] === '"') state.quote = 0;
      i += 1;
      continue;
    }
    if (state.quote > 0) {
      const step = text.startsWith('`"', i) ? 1 : text.startsWith("\"'", i) ? -1 : 0;
      state.quote += step;
      i += step === 0 ? 1 : 2;
      continue;
    }
    const ch = text[i];
    const spaceBefore = i === 0 || /\s/.test(text[i - 1]);
    if (text.startsWith("/*", i)) {
      state.comment = 1;
      i += 2;
    } else if (spaceBefore && text.startsWith("///", i)) {
      continued = true;
      break;
    } else if (spaceBefore && text.startsWith("//", i)) {
      break;
    } else if (text.startsWith('`"', i)) {
      state.quote = 1;
      code += '""';
      i += 2;
    } else if (ch === '"') {
      state.quote = -1;
      code += '""';
      i += 1;
    } else {
      code += ch;
      i += 1;
    }
  }
  // Only under `#delimit ;` does a string run on to the next line.
  if (!state.semicolons) state.quote = 0;
  return { code, continued };
}

const BLOCK_OPENERS = /^\s*(?:(?:cap(?:t(?:u(?:r(?:e)?)?)?)?|qui(?:e(?:t(?:l(?:y)?)?)?)?|noi(?:s(?:i(?:l(?:y)?)?)?)?)\s+)*(?:pr(?:o(?:g(?:r(?:a(?:m)?)?)?)?)?\s+(?:de(?:f(?:i(?:n(?:e)?)?)?)?\s+)?(?!drop\b|dir\b|list\b)\w+|mata\s*:?\s*$|python\s*:?\s*$|input\b)/;

interface Analysis {
  lines: LineInfo[];
  /** For each line, the index of the first line of the statement it belongs to. */
  start: number[];
  /** For each line, the index of the last line of that statement. */
  end: number[];
  /** For each line, whether its statement starts under `#delimit ;`. */
  semicolons: boolean[];
  /** For each line, whether its statement does anything: it is not blank or only a comment. */
  runs: boolean[];
}

function analyze(doc: string): Analysis {
  const lines = splitLines(doc);
  const start = new Array<number>(lines.length);
  const end = new Array<number>(lines.length);
  const semicolons = new Array<boolean>(lines.length);
  const runs = new Array<boolean>(lines.length);
  const state: ScanState = { comment: 0, quote: 0, semicolons: false };
  let i = 0;
  while (i < lines.length) {
    const first = i;
    const underSemicolons = state.semicolons;
    const directive = lines[first].text.trimStart();
    let last = i;
    let doesSomething = false;
    if (state.comment === 0 && DELIMIT.test(directive)) {
      state.semicolons = /^\s*;/.test(directive.replace(DELIMIT, ""));
      doesSomething = true;
    } else {
      let depth = 0;
      let untilEnd = false;
      // The code of the command that is not at its end yet, over several lines.
      let command = "";
      const endCommand = () => {
        if (/^\s*end\s*$/.test(command)) untilEnd = false;
        else if (underSemicolons && BLOCK_OPENERS.test(command)) untilEnd = true;
        if (/^\s*[^\s*]/.test(command)) {
          doesSomething = true;
          for (const ch of command) {
            if (ch === "{") depth += 1;
            else if (ch === "}") depth -= 1;
          }
        }
        command = "";
      };
      for (;;) {
        const info = codeOf(lines[last].text, state);
        const code = underSemicolons ? info.code.replace(/;\s*$/, "") : info.code;
        if (last === first && BLOCK_OPENERS.test(code)) untilEnd = true;
        const parts = underSemicolons ? info.code.split(";") : [info.code];
        parts.forEach((part, k) => {
          if (k > 0) endCommand();
          command += part;
        });
        if (!underSemicolons && !info.continued && state.comment === 0) endCommand();
        const unfinished = info.continued || command.trim() !== "";
        const open = unfinished || state.comment > 0 || depth > 0 || untilEnd;
        if (!open || last === lines.length - 1) break;
        last += 1;
      }
      endCommand();
    }
    for (let k = first; k <= last; k += 1) {
      start[k] = first;
      end[k] = last;
      semicolons[k] = underSemicolons;
      runs[k] = doesSomething;
    }
    i = last + 1;
  }
  return { lines, start, end, semicolons, runs };
}

function lineAt(lines: LineInfo[], pos: number): number {
  let lo = 0;
  let hi = lines.length - 1;
  while (lo < hi) {
    const mid = (lo + hi + 1) >> 1;
    if (lines[mid].from <= pos) lo = mid;
    else hi = mid - 1;
  }
  return lo;
}

function statementOf(analysis: Analysis, first: number, last: number, doc: string): Statement {
  const from = analysis.lines[first].from;
  const to = analysis.lines[last].to;
  const text = doc.slice(from, to);
  if (!analysis.semicolons[first] || text.trim() === "") {
    return { from, to, firstLine: first, lastLine: last, text };
  }
  const mode = "#d;\n";
  return {
    from: from - mode.length,
    to,
    firstLine: first - 1,
    lastLine: last,
    text: mode + text,
  };
}

/**
 * The statement at `pos`: its line plus any `///` continuation lines (under `#delimit ;`, the
 * lines up to its `;`), and the whole block when the line opens one (`foreach ... {`,
 * `program define ... end`, `mata ... end`).
 */
export function statementAt(doc: string, pos: number): Statement {
  const analysis = analyze(doc);
  const line = lineAt(analysis.lines, Math.min(Math.max(0, pos), doc.length));
  return statementOf(analysis, analysis.start[line], analysis.end[line], doc);
}

/**
 * What Run runs without a selection: the statement at `pos`, or the next one if that is a comment
 * or a blank line. Null when no command follows.
 */
export function commandAt(doc: string, pos: number): Statement | null {
  const analysis = analyze(doc);
  const here = lineAt(analysis.lines, Math.min(Math.max(0, pos), doc.length));
  const line = analysis.runs.indexOf(true, analysis.start[here]);
  return line < 0 ? null : statementOf(analysis, analysis.start[line], analysis.end[line], doc);
}

/** Whole statements covering the selection `[from, to]`. */
export function statementsIn(doc: string, from: number, to: number): Statement {
  const analysis = analyze(doc);
  const a = lineAt(analysis.lines, Math.min(from, to));
  // A selection that ends at the start of a line does not include that line.
  const endPos = Math.max(from, to);
  let b = lineAt(analysis.lines, endPos);
  if (b > a && analysis.lines[b].from === endPos) b -= 1;
  return statementOf(analysis, analysis.start[a], analysis.end[b], doc);
}

/** Offset of the first line after `statement` that has code on it (or the end of the document). */
export function nextStatementPos(doc: string, statement: Statement): number {
  const lines = splitLines(doc);
  for (let i = statement.lastLine + 1; i < lines.length; i += 1) {
    if (lines[i].text.trim() !== "") return lines[i].from;
  }
  return doc.length;
}

// ---------------------------------------------------------------------------------------------
// Diagnostics
// ---------------------------------------------------------------------------------------------

export interface ErrorLocation {
  /** Zero-based line within the code that was run. */
  line: number;
  /** How the line was found. */
  basis: "echo" | "token" | "first";
}

function normalize(text: string): string {
  return text.replace(/\s+/g, " ").trim();
}

/**
 * Pin a Stata error to a line of the code that was run. Results carry a return code and a
 * message but no position, so this reads the transcript: the last echoed command before the
 * error is the one that failed. Failing that, a name quoted in the message is looked up; failing
 * that, the first code line is used.
 */
export function locateErrorLine(code: string, message: string, output = ""): ErrorLocation {
  const lines = code.split("\n");
  const firstCode = Math.max(
    0,
    lines.findIndex((line) => line.trim() !== "" && !/^\s*(\*|\/\/|#)/.test(line)),
  );

  const echoed = output
    .split("\n")
    .filter((line) => /^\. \S/.test(line))
    .map((line) => normalize(line.slice(2)));
  for (let e = echoed.length - 1; e >= 0; e -= 1) {
    const target = echoed[e];
    for (let i = lines.length - 1; i >= 0; i -= 1) {
      const candidate = normalize(lines[i].replace(/\s\/\/\/.*$/, ""));
      if (candidate !== "" && (candidate === target || target.startsWith(candidate))) {
        return { line: i, basis: "echo" };
      }
    }
    break; // only the last echoed command can be the one that failed
  }

  const explicitLine = /\bat\s+(?:line\s+|[^:\s]+:)(\d+)\b/i.exec(message);
  if (explicitLine) {
    const parsed = Number.parseInt(explicitLine[1], 10) - 1;
    if (Number.isFinite(parsed) && parsed >= 0 && parsed < lines.length) {
      return { line: parsed, basis: "echo" };
    }
  }

  const names = [
    ...message.matchAll(/(?:variable|command|file|matrix|scalar|option|estimation result|macro)\s+`?([A-Za-z_][\w.]*)/g),
    ...message.matchAll(/^not implemented:\s*`?([A-Za-z_][\w.]*)/gi),
    ...message.matchAll(/^([A-Za-z_][\w.]*)\s+(?:not found|invalid|ambiguous|already defined)/g),
  ].map((match) => match[1]);
  for (const name of names) {
    const pattern = new RegExp(`(^|[^A-Za-z0-9_])${name.replace(/[.*+?^${}()|[\]\\]/g, "\\$&")}($|[^A-Za-z0-9_])`);
    const index = lines.findIndex(
      (line) => !/^\s*(\*|\/\/)/.test(line) && pattern.test(line),
    );
    if (index >= 0) return { line: index, basis: "token" };
  }
  return { line: firstCode, basis: "first" };
}

// ---------------------------------------------------------------------------------------------
// Completion vocabulary
// ---------------------------------------------------------------------------------------------

export const STATA_COMMANDS: readonly string[] = (
  "append assert binscatter browse bysort capture cd clear codebook coefplot collapse compress " +
  "confirm contract correlate count describe destring display drop duplicates egen encode " +
  "erase estimates eststo esttab estout export foreach forvalues frame generate global graph " +
  "gsort histogram if import infile input insheet isid ivreg2 ivreghdfe ivregress keep label " +
  "levelsof list local logit margins matrix merge mkdir mvdecode mvencode noisily order " +
  "outsheet pctile pca ppmlhdfe predict preserve probit program pwcorr quietly recast recode " +
  "regress reghdfe rename replace reshape restore return save scalar scatter set sort " +
  "summarize sysuse tabstat tabulate tempfile tempname tempvar test testparm tostring tsset " +
  "twoway use while xtreg xtset"
).split(" ");

export const STATA_FUNCTIONS: readonly string[] = [...FUNCTIONS].filter((name) => name.length > 1);

// ---------------------------------------------------------------------------------------------
// Token inspection, r(111) resolution, and in-file local discovery
// ---------------------------------------------------------------------------------------------

export interface TokenSpan {
  name: string;
  from: number;
  to: number;
}

/**
 * Scan `doc` line-by-line with `stataParser` rules and collect every non-command, non-function,
 * non-qualifier identifier span (skipping comments, strings, macros, and factor/TS prefixes).
 */
function scanVariableTokens(doc: string, stopAfterLine?: number): TokenSpan[] {
  const lines = splitLines(doc);
  const state: StataState = {
    comment: 0,
    expectCommand: true,
    continued: false,
    semicolons: false,
    prefix: false,
    parens: 0,
  };
  const limit = stopAfterLine === undefined ? lines.length - 1 : Math.min(stopAfterLine, lines.length - 1);
  const tokens: TokenSpan[] = [];

  for (let lineIdx = 0; lineIdx <= limit; lineIdx += 1) {
    const line = lines[lineIdx];
    const text = line.text;
    if (text.trim() === "") {
      if (state.comment === 0 && !state.semicolons) {
        startOfStatement(state);
        state.continued = false;
      }
      continue;
    }
    if (state.comment === 0) {
      if (!state.continued && !state.semicolons) startOfStatement(state);
      state.continued = false;
    }

    let pos = 0;
    const len = text.length;
    while (pos < len) {
      if (state.comment > 0) {
        if (text.startsWith("*/", pos)) {
          state.comment -= 1;
          pos += 2;
        } else if (text.startsWith("/*", pos)) {
          state.comment += 1;
          pos += 2;
        } else {
          pos += 1;
        }
        continue;
      }

      if (/\s/.test(text[pos])) {
        pos += 1;
        continue;
      }

      const spaceBefore = pos === 0 || /\s/.test(text[pos - 1]);
      if (text.startsWith("/*", pos)) {
        state.comment = 1;
        pos += 2;
        continue;
      }
      if (spaceBefore && text.startsWith("///", pos)) {
        state.continued = true;
        break;
      }
      if (spaceBefore && text.startsWith("//", pos)) {
        break;
      }
      if (state.expectCommand && text[pos] === "*") {
        if (/\/\/\/\s*$/.test(text)) state.continued = true;
        break;
      }
      if (state.expectCommand && DELIMIT.test(text.slice(pos))) {
        const rest = text.slice(pos).replace(DELIMIT, "");
        state.semicolons = /^\s*;/.test(rest);
        startOfStatement(state);
        break;
      }
      if (text.startsWith('`"', pos)) {
        let depth = 1;
        pos += 2;
        while (pos < len && depth > 0) {
          if (text.startsWith('`"', pos)) {
            depth += 1;
            pos += 2;
          } else if (text.startsWith("\"'", pos)) {
            depth -= 1;
            pos += 2;
          } else {
            pos += 1;
          }
        }
        state.expectCommand = false;
        continue;
      }
      if (text[pos] === '"') {
        pos += 1;
        while (pos < len && text[pos] !== '"') pos += 1;
        if (pos < len) pos += 1;
        state.expectCommand = false;
        continue;
      }
      if (text[pos] === "`") {
        pos += 1;
        let depth = 1;
        while (pos < len && depth > 0) {
          const ch = text[pos];
          if (ch === "`") {
            depth += 1;
            pos += 1;
          } else if (ch === "'") {
            depth -= 1;
            pos += 1;
          } else if (ch === " " || ch === '"') {
            break;
          } else {
            pos += 1;
          }
        }
        state.expectCommand = false;
        continue;
      }
      if (text[pos] === "$") {
        const rest = text.slice(pos);
        const macro = /^\$\{[^}\s]*\}?/.exec(rest) ?? /^\$[A-Za-z_][A-Za-z0-9_]*/.exec(rest);
        if (macro) {
          pos += macro[0].length;
          state.expectCommand = false;
          continue;
        }
        pos += 1;
        continue;
      }

      const rest = text.slice(pos);
      if (!state.expectCommand) {
        const factor = FACTOR_PREFIX.exec(rest);
        if (factor) {
          pos += factor[0].length;
          continue;
        }
        const num = HEX_NUMBER.exec(rest) ?? NUMBER.exec(rest);
        if (num) {
          pos += num[0].length;
          continue;
        }
        const miss = MISSING.exec(rest);
        if (miss) {
          pos += miss[0].length;
          continue;
        }
      }

      const word = IDENTIFIER.exec(rest);
      if (word) {
        const name = word[0];
        const start = line.from + pos;
        pos += name.length;
        if (state.expectCommand) {
          if (BARE_PREFIXES.has(name)) {
            state.prefix = true;
          } else {
            state.expectCommand = false;
            if (COLON_PREFIXES.has(name)) state.prefix = true;
          }
          continue;
        }
        if (QUALIFIERS.has(name)) continue;
        // An identifier immediately followed by `(` is a function or option name (`mean(wage)`,
        // `absorb(firm)`), never a dataset variable.
        if (text[pos] === "(") continue;
        tokens.push({ name, from: start, to: start + name.length });
        continue;
      }

      const ch = text[pos];
      if (ch === ";" && state.semicolons) {
        pos += 1;
        startOfStatement(state);
        continue;
      }
      if (ch === ":" && state.prefix && state.parens === 0) {
        pos += 1;
        state.expectCommand = true;
        continue;
      }
      if (ch === "{" || ch === "}") {
        pos += 1;
        startOfStatement(state);
        continue;
      }
      if (ch === "(") {
        pos += 1;
        state.parens += 1;
        state.expectCommand = false;
        continue;
      }
      if (ch === ")") {
        pos += 1;
        state.parens = Math.max(0, state.parens - 1);
        continue;
      }
      const op = OPERATOR.exec(rest);
      if (op) {
        pos += op[0].length;
        state.expectCommand = false;
        continue;
      }
      pos += 1;
      if (ch !== ",") state.expectCommand = false;
    }
  }
  return tokens;
}

/**
 * Resolve the variable identifier under document offset `pos`, skipping comments, strings,
 * macros, command verbs, qualifiers, and function names. Strips factor/time-series prefixes
 * (`L.wage`, `i.industry`, `LD.sales`) so only the base variable span is returned.
 */
export function resolveVariableTokenAt(doc: string, pos: number): TokenSpan | null {
  if (pos < 0 || pos > doc.length) return null;
  const lines = splitLines(doc);
  const targetLine = lineAt(lines, pos);
  const tokens = scanVariableTokens(doc, targetLine);
  // Match tokens strictly covering `pos`, or touching `pos` at the end when invoked at caret.
  for (let i = tokens.length - 1; i >= 0; i -= 1) {
    const tok = tokens[i];
    if (tok.from <= pos && pos <= tok.to) return tok;
    if (tok.to < lines[targetLine].from) break;
  }
  return null;
}

/** Extract the literal missing variable name from a Stata `r(111)` error message, if any. */
export function parseVariableNotFound(rc: number | null, message: string | null): string | null {
  if (rc !== 111 || !message) return null;
  const match = /\bvariable\s+([A-Za-z_][A-Za-z0-9_]*)\s+not found\b/.exec(message);
  return match ? match[1] : null;
}

/**
 * Find the single literal occurrence of `token` in non-comment, non-string, non-macro code.
 * Returns null if absent or ambiguous (more than one occurrence).
 */
export function findUniqueTokenInCode(code: string, token: string): { from: number; to: number } | null {
  if (!/^[A-Za-z_][A-Za-z0-9_]*$/.test(token)) return null;
  const matches = scanVariableTokens(code).filter((item) => item.name === token);
  if (matches.length !== 1) return null;
  return { from: matches[0].from, to: matches[0].to };
}

function damerauLevenshtein(a: string, b: string): number {
  const m = a.length;
  const n = b.length;
  if (m === 0) return n;
  if (n === 0) return m;
  const dp: number[][] = Array.from({ length: m + 1 }, () => new Array<number>(n + 1).fill(0));
  for (let i = 0; i <= m; i += 1) dp[i][0] = i;
  for (let j = 0; j <= n; j += 1) dp[0][j] = j;
  for (let i = 1; i <= m; i += 1) {
    for (let j = 1; j <= n; j += 1) {
      const cost = a[i - 1] === b[j - 1] ? 0 : 1;
      let best = Math.min(dp[i - 1][j] + 1, dp[i][j - 1] + 1, dp[i - 1][j - 1] + cost);
      if (i > 1 && j > 1 && a[i - 1] === b[j - 2] && a[i - 2] === b[j - 1]) {
        best = Math.min(best, dp[i - 2][j - 2] + 1);
      }
      dp[i][j] = best;
    }
  }
  return dp[m][n];
}

/**
 * Return the single closest in-memory variable name to `missing`, or null if no close match exists
 * or multiple candidates tie at the minimum edit distance.
 */
export function findUniqueCloseVariable(
  missing: string,
  variables: readonly string[],
): string | null {
  if (!missing || variables.length === 0) return null;
  const lower = missing.toLowerCase();
  const exactCaseInsensitive = variables.filter(
    (name) => name !== missing && name.toLowerCase() === lower,
  );
  if (exactCaseInsensitive.length === 1) return exactCaseInsensitive[0];
  if (exactCaseInsensitive.length > 1) return null;

  const maxDist = missing.length <= 4 ? 1 : 2;
  let bestDist = maxDist + 1;
  let best: string[] = [];
  for (const name of variables) {
    if (name === missing) continue;
    if (Math.abs(name.length - missing.length) > maxDist) continue;
    const dist = damerauLevenshtein(lower, name.toLowerCase());
    if (dist <= maxDist) {
      if (dist < bestDist) {
        bestDist = dist;
        best = [name];
      } else if (dist === bestDist) {
        best.push(name);
      }
    }
  }
  return best.length === 1 ? best[0] : null;
}

const LOCAL_DEF_RE =
  /^\s*(?:(?:cap(?:t(?:u(?:r(?:e)?)?)?)?|qui(?:e(?:t(?:l(?:y)?)?)?)?|noi(?:s(?:i(?:l(?:y)?)?)?)?)\s+)*loc(?:a(?:l)?)?\s+([A-Za-z_][A-Za-z0-9_]*)\b/;
const FOREACH_DEF_RE = /^\s*foreach\s+([A-Za-z_][A-Za-z0-9_]*)\s+(?:in|of)\b/;
const FORVALUES_DEF_RE = /^\s*forv(?:a(?:l(?:u(?:e(?:s)?)?)?)?)?\s+([A-Za-z_][A-Za-z0-9_]*)\s*=/;

/**
 * Collect simple local macro names declared earlier in the same do-file (`local`, `foreach`,
 * `forvalues`) as spelling aids only — never expands macro values.
 */
export function extractFileLocalsBefore(doc: string, pos: number): string[] {
  const lines = splitLines(doc);
  const currentLine = lineAt(lines, Math.min(Math.max(0, pos), doc.length));
  const seen = new Set<string>();
  const names: string[] = [];
  const state: ScanState = { comment: 0, quote: 0, semicolons: false };
  for (let i = 0; i < currentLine; i += 1) {
    const info = codeOf(lines[i].text, state);
    const match =
      LOCAL_DEF_RE.exec(info.code) ??
      FOREACH_DEF_RE.exec(info.code) ??
      FORVALUES_DEF_RE.exec(info.code);
    if (match) {
      const name = match[1];
      if (!seen.has(name)) {
        seen.add(name);
        names.push(name);
      }
    }
  }
  return names;
}
