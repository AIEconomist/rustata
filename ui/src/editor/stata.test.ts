import { StringStream } from "@codemirror/language";
import { describe, expect, it } from "vitest";

import { computeCompletions } from "./completions";
import {
  commandAt,
  extractFileLocalsBefore,
  findUniqueCloseVariable,
  findUniqueTokenInCode,
  locateErrorLine,
  nextStatementPos,
  parseVariableNotFound,
  resolveVariableTokenAt,
  stataParser,
  statementAt,
  statementsIn,
} from "./stata";

type Token = [text: string, type: string | null];

function tokenize(code: string): Token[] {
  const state = stataParser.startState!(2);
  const tokens: Token[] = [];
  for (const line of code.split("\n")) {
    if (line === "") {
      stataParser.blankLine?.(state, 2);
      continue;
    }
    const stream = new StringStream(line, 4, 2);
    while (!stream.eol()) {
      stream.start = stream.pos;
      const type = stataParser.token(stream, state);
      expect(stream.pos, `the tokenizer must advance on "${line}"`).toBeGreaterThan(stream.start);
      const text = stream.current();
      if (text.trim() !== "") tokens.push([text, type]);
    }
  }
  return tokens;
}

const types = (code: string, kind: string) =>
  tokenize(code)
    .filter(([, type]) => type === kind)
    .map(([text]) => text);

describe("Stata highlighting", () => {
  it("marks the first word of a statement as its command, known or not", () => {
    expect(types("regress y x\nreghdfe y x, absorb(firm)\nmycmd foo", "keyword")).toEqual([
      "regress",
      "reghdfe",
      "mycmd",
    ]);
    expect(types("regress y x", "variableName")).toEqual(["y", "x"]);
  });

  it("follows prefix commands to the real command", () => {
    expect(types("quietly regress y x", "keyword")).toEqual(["quietly", "regress"]);
    expect(types("capture noisily drop z", "keyword")).toEqual(["capture", "noisily", "drop"]);
    expect(types("bysort id (year): generate n = _n", "keyword")).toEqual(["bysort", "generate"]);
    expect(types("xi: regress y i.group", "keyword")).toEqual(["xi", "regress"]);
    // A colon in an extended macro function does not start a command.
    expect(types("local n : word count a b c", "keyword")).toEqual(["local"]);
  });

  it("recognizes every comment form", () => {
    expect(types("* a star comment\nregress y x // trailing", "lineComment")).toEqual([
      "* a star comment",
      "// trailing",
    ]);
    expect(types("gen z = x * y", "lineComment")).toEqual([]);
    expect(types("gen z = 1 /* inline */ + 2", "blockComment")).toEqual(["/* inline */"]);
    expect(types("/* outer /* nested */ still */ gen a = 1", "blockComment")).toEqual([
      "/* outer /* nested */ still */",
    ]);
    expect(types("/* open\nstill comment\nclose */ list", "blockComment")).toEqual([
      "/* open",
      "still comment",
      "close */",
    ]);
    expect(types("/* open\nstill comment\nclose */ list", "keyword")).toEqual(["list"]);
    // A URL is not a comment.
    expect(types('use "http://example.org/a.dta"', "lineComment")).toEqual([]);
  });

  it("continues a statement across ///", () => {
    const code = "regress y x ///\n    z, robust\nsummarize y";
    expect(types(code, "keyword")).toEqual(["regress", "summarize"]);
    expect(types(code, "lineComment")).toEqual(["///"]);
    expect(types(code, "variableName")).toEqual(["y", "x", "z", "robust", "y"]);
  });

  it("highlights strings and compound quotes", () => {
    expect(types('display "hello world"', "string")).toEqual(['"hello world"']);
    expect(types("display `\"she said \"hi\"\"'", "string")).toEqual(["`\"she said \"hi\"\"'"]);
    expect(types("local s `\"outer `\"inner\"' end\"' x", "string")).toEqual([
      "`\"outer `\"inner\"' end\"'",
    ]);
    expect(types('label variable x "a // not a comment"', "lineComment")).toEqual([]);
  });

  it("highlights local and global macros", () => {
    expect(types("display `x' + ``nested'' + $G + ${root}/data", "macroName")).toEqual([
      "`x'",
      "``nested''",
      "$G",
      "${root}",
    ]);
    expect(types("foreach v of local vars {", "macroName")).toEqual([]);
    expect(types("`cmd' y x", "macroName")).toEqual(["`cmd'"]);
  });

  it("highlights factor-variable and time-series operators", () => {
    expect(
      types("regress y i.group c.age#c.age ib3.region L.x L2.x D.x F1.x o.z ibn.cat", "modifier"),
    ).toEqual(["i.", "c.", "c.", "ib3.", "L.", "L2.", "D.", "F1.", "o.", "ibn."]);
    expect(types("regress y L(1/3).x", "modifier")).toEqual(["L(1/3)."]);
    // r(mean) and e(b) are not factor prefixes.
    expect(types("display r(mean)", "modifier")).toEqual([]);
  });

  it("highlights numbers, missing values, operators and functions", () => {
    expect(types("gen z = 1.5e3 + .25 - 10", "number")).toEqual(["1.5e3", ".25", "10"]);
    expect(types("replace x = .a if y == . | z >= .z", "atom")).toEqual([".a", ".", ".z"]);
    expect(types("gen z = x >= 2 & y != 3", "operator")).toEqual(["=", ">=", "&", "!="]);
    expect(types("gen z = ln(x) + max(a, b)", "variableName.function")).toEqual(["ln", "max"]);
    expect(types("summarize x if y > 0 in 1/10", "operatorKeyword")).toEqual(["if", "in"]);
  });

  it("starts a new statement inside braces and after #delimit ;", () => {
    expect(types("foreach v of varlist a b {\n  summarize `v'\n}", "keyword")).toEqual([
      "foreach",
      "summarize",
    ]);
    const code = "#delimit ;\nregress y x\n  z;\nsummarize y;\n#delimit cr\nlist";
    expect(types(code, "keyword")).toEqual(["regress", "summarize", "list"]);
    expect(types(code, "meta")).toEqual(["#delimit ;", "#delimit cr"]);
  });
});

describe("statement at the cursor", () => {
  const doc = [
    "sysuse auto, clear", // 0
    "regress price mpg ///", // 1
    "    weight, ///", // 2
    "    robust", // 3
    "", // 4
    "foreach v of varlist mpg weight {", // 5
    "    summarize `v'", // 6
    "}", // 7
    "program define hello", // 8
    '    display "hi"', // 9
    "end", // 10
    "display 1", // 11
  ].join("\n");
  const lineStart = (n: number) => doc.split("\n").slice(0, n).join("\n").length + (n > 0 ? 1 : 0);

  it("is the line itself for a simple command", () => {
    expect(statementAt(doc, 3)).toMatchObject({
      firstLine: 0,
      lastLine: 0,
      text: "sysuse auto, clear",
    });
    expect(statementAt(doc, doc.length).text).toBe("display 1");
  });

  it("includes /// continuation lines from anywhere inside the statement", () => {
    for (const line of [1, 2, 3]) {
      const statement = statementAt(doc, lineStart(line) + 2);
      expect(statement).toMatchObject({ firstLine: 1, lastLine: 3 });
      expect(statement.text).toBe("regress price mpg ///\n    weight, ///\n    robust");
    }
  });

  it("takes the whole block when the line opens one", () => {
    expect(statementAt(doc, lineStart(5))).toMatchObject({ firstLine: 5, lastLine: 7 });
    expect(statementAt(doc, lineStart(6) + 4)).toMatchObject({ firstLine: 5, lastLine: 7 });
    expect(statementAt(doc, lineStart(9))).toMatchObject({ firstLine: 8, lastLine: 10 });
  });

  it("ignores braces and continuations inside strings and comments", () => {
    const tricky = 'display "{ /// not real"\ndisplay 2 // {\ndisplay 3';
    expect(statementAt(tricky, 0)).toMatchObject({ firstLine: 0, lastLine: 0 });
    expect(statementAt(tricky, tricky.indexOf("display 2"))).toMatchObject({
      firstLine: 1,
      lastLine: 1,
    });
  });

  it("expands a selection to whole statements", () => {
    const selection = statementsIn(doc, lineStart(0) + 3, lineStart(2) + 1);
    expect(selection).toMatchObject({ firstLine: 0, lastLine: 3 });
    // A selection ending at the start of a line does not pull that line in.
    expect(statementsIn(doc, 0, lineStart(1))).toMatchObject({ firstLine: 0, lastLine: 0 });
  });

  describe("under #delimit ;", () => {
    const code = [
      "clear", // 0
      "#delimit ;", // 1
      "regress y x", // 2
      "", // 3
      "  z; // done;", // 4
      "* note", // 5
      "  more; summarize y;", // 6
      'title "a; b', // 7
      '  c;" d', // 8
      "  ;", // 9
      "foreach v in x z {;", // 10
      "  summarize `v';", // 11
      "};", // 12
      "program define p;", // 13
      "  display 1;", // 14
      "end;", // 15
      "#delimit cr", // 16
      "summarize z", // 17
      "display 2", // 18
    ].join("\n");
    const lines = code.split("\n");
    const at = (n: number) => lines.slice(0, n).join("\n").length + 1;

    it("runs up to the semicolon, in semicolon mode", () => {
      for (const [first, last] of [[2, 4], [5, 6], [7, 9], [10, 12], [13, 15]]) {
        for (let line = first; line <= last; line += 1) {
          const statement = statementAt(code, at(line));
          expect(statement.text).toBe(`#d;\n${lines.slice(first, last + 1).join("\n")}`);
          expect(statement.lastLine).toBe(last);
        }
      }
      expect(statementsIn(code, at(4), at(6)).text).toBe(
        `#d;\n${lines.slice(2, 7).join("\n")}`,
      );
    });

    it("maps places in the text back to the document", () => {
      const statement = statementAt(code, at(4));
      expect(statement.from + statement.text.indexOf("z;")).toBe(code.indexOf("z;"));
      expect(statement.firstLine + 1).toBe(2);
      expect(locateErrorLine(statement.text, "no observations")).toEqual({ line: 1, basis: "first" });
      expect(nextStatementPos(code, statement)).toBe(at(5));
    });

    it("leaves the directives and everything outside them as they are", () => {
      expect(statementAt(code, 0).text).toBe("clear");
      expect(statementAt(code, at(1)).text).toBe("#delimit ;");
      expect(statementAt(code, at(16))).toMatchObject({ lastLine: 16 });
      expect(statementAt(code, at(17))).toMatchObject({ from: at(17), text: "summarize z" });
      expect(statementsIn(code, 0, code.length).text).toBe(code);
    });
  });

  it("goes on to the next command from a comment or a blank line", () => {
    const notes = [
      "* Table 1", // 0
      "", // 1
      "/* two", // 2
      "   lines */", // 3
      "// note", // 4
      "regress y x ///", // 5
      "    z", // 6
      "/* note */ display 2", // 7
      "*! version 1", // 8
      "", // 9
    ].join("\n");
    const at = (n: number) => notes.split("\n").slice(0, n).join("\n").length + (n > 0 ? 1 : 0);
    for (const line of [0, 1, 2, 3, 4, 5, 6]) {
      expect(commandAt(notes, at(line))?.text).toBe("regress y x ///\n    z");
    }
    expect(commandAt(notes, at(7))?.text).toBe("/* note */ display 2");
    expect(commandAt(notes, at(8))).toBeNull();
    expect(commandAt(notes, notes.length)).toBeNull();
    expect(commandAt("", 0)).toBeNull();
    // Under #delimit ; a comment ends at the semicolon, and the directive is a command itself.
    const semicolons = "* setup\n#delimit ;\n* one;\n\nregress y\n  x;\n#delimit cr\n* end";
    expect(commandAt(semicolons, 0)?.text).toBe("#delimit ;");
    expect(commandAt(semicolons, semicolons.indexOf("* one"))?.text).toMatch(/regress y\n  x;$/);
    expect(commandAt(semicolons, semicolons.indexOf("#delimit cr"))?.text).toMatch(/#delimit cr$/);
    expect(commandAt(semicolons, semicolons.length)).toBeNull();
  });

  it("reads a * comment as Stata does: with strings, /* and /// in it", () => {
    // Each comment ends where StataNow/SE 19.5 runs `display 1`.
    for (const comment of [
      "* one ///\n two ///\n three",
      "* foreach x in 1 { ///\n {",
      "* data/*.dta\ndisplay 9\n*/",
      "* a /* b\n*/ display 9",
      "*//////***** title\ndisplay 9\n*/",
      '* say "a',
      "#delimit cr\n* one\n",
    ]) {
      const doc = `${comment}\ndisplay 1\ndisplay 2`;
      const from = comment.lastIndexOf("* one\n") > 0 ? comment.indexOf("*") : 0;
      expect(commandAt(doc, from)?.text, comment).toBe("display 1");
    }
    // Here `display 9` is no part of the comment.
    for (const comment of ['* say "a ///', '* `"a ///', "* one // two ///", "* http:///"]) {
      expect(commandAt(`${comment}\ndisplay 9`, 0)?.text, comment).toBe("display 9");
    }
    for (const comment of [
      "* one\n  two;",
      "********\n  Title\n********;",
      "* foreach x in 1 {\n;",
      "* a /* b ; c\n*/ ;",
    ]) {
      const doc = `#delimit ;\n${comment}\ndisplay 1;\ndisplay 2;`;
      expect(commandAt(doc, "#delimit ;\n".length)?.text, comment).toBe("#d;\ndisplay 1;");
    }
    // An open string takes in the lines up to its end, also in a comment.
    const open = '#delimit ;\n* say "a;\ndisplay 9;\n* b" c;\ndisplay 1;';
    expect(commandAt(open, open.indexOf("*"))?.text).toBe("#d;\ndisplay 1;");
    // `*` in the middle of a command multiplies.
    expect(commandAt("display 3 ///\n * 4\ndisplay 1", 0)?.text).toBe("display 3 ///\n * 4");
    const block = "if 1 {\n * c ///\n } {\n display 1\n}\ndisplay 2";
    expect(commandAt(block, 0)?.text).toBe(block.slice(0, block.indexOf("\ndisplay 2")));
  });

  it("does not end a program at an `end` inside a comment", () => {
    for (const [mode, block] of [
      ["", "program define p\n  * note ///\n    end\n  display 1\nend"],
      ["", "program define p\n  /* note\n  end\n  */\n  display 1\nend /* of\n p */"],
      ["#delimit ;\n", "program define p;\n  * note\n  end;\n  display 1;\nend;"],
      ["#delimit ;\n", "program define p;\n  display 1;\nend\n  ;"],
      ["#delimit ;\n", "program define p; display 1; end;"],
    ]) {
      const doc = `${mode}${block}\ndisplay 2${mode ? ";" : ""}`;
      const text = commandAt(doc, mode.length)?.text;
      expect(text, block).toBe(mode ? `#d;\n${block}` : block);
      expect(statementAt(doc, doc.lastIndexOf("display 1")).text, block).toBe(text);
    }
  });

  it("keeps a program whole that starts behind the `end` of another one", () => {
    const block = "program define p;\n  display 1;\nend; program define q;\n  display 2;\nend;";
    const doc = `#delimit ;\n${block}\ndisplay 3;`;
    for (const at of ["program define p", "display 1", "program define q", "display 2"]) {
      expect(statementAt(doc, doc.indexOf(at)).text, at).toBe(`#d;\n${block}`);
    }
    expect(statementAt(doc, doc.indexOf("display 3")).text).toBe("#d;\ndisplay 3;");
    // `drop` starts no block, and a block that is closed again leaves none open.
    const line = "program drop p; program define p; display 1; end; display 2;";
    expect(statementAt(`#delimit ;\n${line}\ndisplay 3;`, 11).text).toBe(`#d;\n${line}`);
  });

  it("finds where the cursor goes after running", () => {
    expect(nextStatementPos(doc, statementAt(doc, lineStart(1)))).toBe(lineStart(5));
    expect(nextStatementPos(doc, statementAt(doc, lineStart(11)))).toBe(doc.length);
  });
});

describe("error location", () => {
  const code = "sysuse auto, clear\n* comment\nregress price mpg\nsummarize nosuchvar\ndisplay 1";

  it("uses the last echoed command in the transcript", () => {
    const output =
      ". sysuse auto, clear\n. regress price mpg\n(output)\n. summarize nosuchvar\nvariable nosuchvar not found";
    expect(locateErrorLine(code, "variable nosuchvar not found", output)).toEqual({
      line: 3,
      basis: "echo",
    });
  });

  it("falls back to a name quoted in the message", () => {
    expect(locateErrorLine(code, "variable nosuchvar not found")).toEqual({
      line: 3,
      basis: "token",
    });
    expect(locateErrorLine("gen x = 1\nfrobnicate x", "command frobnicate is unrecognized")).toEqual(
      { line: 1, basis: "token" },
    );
    expect(locateErrorLine("clear\nset obs 5\nnotarealcommand x y", "not implemented: notarealcommand")).toEqual(
      { line: 2, basis: "token" },
    );
    expect(locateErrorLine("clear\nset obs 5\nforeach x of numlist 1/2 {\n  display `x'\n", "unclosed block at line 3")).toEqual(
      { line: 2, basis: "echo" },
    );
  });

  it("falls back to the first line of code", () => {
    expect(locateErrorLine("* note\n\nlist in 1/0", "invalid syntax")).toEqual({
      line: 2,
      basis: "first",
    });
  });
});

describe("Stata-native token resolution, r(111) matching, and live completions", () => {
  it("resolves variable tokens under cursor including factor/TS prefixes and skips comments/strings/macros", () => {
    const doc = [
      "* wage in star comment",
      'gen str s = "wage"',
      "bysort firm year: egen mw = mean(wage) // wage in line comment",
      "reghdfe ln_wage L.wage LD.sales i.industry `wage' $wage",
    ].join("\n");

    const meanWage = doc.indexOf("mean(wage)") + 6;
    expect(resolveVariableTokenAt(doc, meanWage)?.name).toBe("wage");

    const lagWage = doc.indexOf("L.wage") + 3;
    expect(resolveVariableTokenAt(doc, lagWage)?.name).toBe("wage");

    const ldSales = doc.indexOf("LD.sales") + 4;
    expect(resolveVariableTokenAt(doc, ldSales)?.name).toBe("sales");

    const facInd = doc.indexOf("i.industry") + 3;
    expect(resolveVariableTokenAt(doc, facInd)?.name).toBe("industry");

    // Comments, strings, macros, commands, and functions are skipped.
    expect(resolveVariableTokenAt(doc, doc.indexOf("wage in star"))).toBeNull();
    expect(resolveVariableTokenAt(doc, doc.indexOf('"wage"') + 2)).toBeNull();
    expect(resolveVariableTokenAt(doc, doc.indexOf("wage in line"))).toBeNull();
    expect(resolveVariableTokenAt(doc, doc.indexOf("`wage'") + 2)).toBeNull();
    expect(resolveVariableTokenAt(doc, doc.indexOf("$wage") + 2)).toBeNull();
    expect(resolveVariableTokenAt(doc, doc.indexOf("mean(wage)") + 1)).toBeNull();
    expect(resolveVariableTokenAt(doc, doc.indexOf("reghdfe") + 2)).toBeNull();
  });

  it("parses r(111) missing variables and conservatively locates unique literal occurrences + close matches", () => {
    expect(parseVariableNotFound(111, "variable ln_wgae not found")).toBe("ln_wgae");
    expect(parseVariableNotFound(198, "variable ln_wgae not found")).toBeNull();
    expect(parseVariableNotFound(111, "time variable not set")).toBeNull();

    const uniqueCode = "reghdfe y ///\n    L.ln_wgae x, absorb(firm)";
    const span = findUniqueTokenInCode(uniqueCode, "ln_wgae");
    expect(span).not.toBeNull();
    expect(uniqueCode.slice(span!.from, span!.to)).toBe("ln_wgae");

    // Ambiguous (two occurrences) or inside comment/macro returns null.
    expect(findUniqueTokenInCode("regress y ln_wgae ln_wgae", "ln_wgae")).toBeNull();
    expect(findUniqueTokenInCode("regress y `ln_wgae'", "ln_wgae")).toBeNull();

    // Transposition matches uniquely; ties return null.
    expect(findUniqueCloseVariable("ln_wgae", ["ln_wage", "firm", "year"])).toBe("ln_wage");
    expect(findUniqueCloseVariable("x1", ["x2", "x3"])).toBeNull();
  });

  it("extracts simple earlier in-file local declarations without expanding values", () => {
    const doc = [
      "local controls x1 x2",
      "foreach v of varlist y z {",
      "    forvalues t = 1/5 {",
      "        display `",
    ].join("\n");
    expect(extractFileLocalsBefore(doc, doc.length)).toEqual(["controls", "v", "t"]);
    expect(extractFileLocalsBefore(doc, 0)).toEqual([]);
  });

  it("computes live r(), e(), $global, local, and factor-prefixed variable completions", () => {
    const inspect = {
      session_id: "s1",
      working_directory: ".",
      dataset: { n_obs: 10, n_vars: 2, dataset_revision: 1, structural_revision: 1, changed: false },
      r: { scalars: { mean: 2.5, N: 10 }, macros: { varlist: "wage" }, matrices: {} },
      e: { scalars: { N_clust: 42 }, macros: { cmd: "reghdfe" }, matrices: {} },
      has_esample: false,
      estimation_generation: 1,
      stored_estimates: [],
      globals: { controls: "age tenure" },
      local_names: ["rhs", "sample"],
      scalars: {},
      matrices: {},
      plots: [],
      histogram_build_count: 0,
    };

    const rMatch = computeCompletions(
      "display r(me",
      "display r(me".length,
      { variables: ["wage", "industry"], inspect, mode: "console" },
      false,
    );
    expect(rMatch?.options[0]).toMatchObject({ label: "mean", apply: "mean)", detail: "r() scalar" });

    // Respects existing closing parenthesis.
    const rClosed = computeCompletions(
      "display r(me)",
      "display r(me".length,
      { variables: ["wage"], inspect, mode: "console" },
      false,
    );
    expect(rClosed?.options[0]?.apply).toBe("mean");

    const eMatch = computeCompletions(
      "display e(N_c",
      "display e(N_c".length,
      { variables: [], inspect, mode: "console" },
      false,
    );
    expect(eMatch?.options[0]).toMatchObject({ label: "N_clust", apply: "N_clust)" });

    const gMatch = computeCompletions(
      "regress wage $con",
      "regress wage $con".length,
      { variables: [], inspect, mode: "console" },
      false,
    );
    expect(gMatch?.options[0]).toMatchObject({ label: "controls", apply: "controls", detail: "global" });

    // Live interactive locals in Command; hidden while stale.
    const locLive = computeCompletions(
      "display `rh",
      "display `rh".length,
      { variables: [], inspect, mode: "console", stale: false },
      false,
    );
    expect(locLive?.options[0]).toMatchObject({ label: "rhs", apply: "rhs'", detail: "local" });
    expect(
      computeCompletions(
        "display `rh",
        "display `rh".length,
        { variables: [], inspect, mode: "console", stale: true },
        false,
      ),
    ).toBeNull();

    // Editor mode uses earlier in-file locals marked `in file`, not live caller locals.
    const fileDoc = "local myvars x\ndisplay `my";
    const locFile = computeCompletions(
      fileDoc,
      fileDoc.length,
      { variables: [], inspect, mode: "editor", doc: fileDoc },
      false,
    );
    expect(locFile?.options[0]).toMatchObject({ label: "myvars", apply: "myvars'", detail: "in file" });

    // Console variable completion triggers at >= 3 typed letters or Ctrl+Space (including after i./L.).
    expect(
      computeCompletions(
        "sum wa",
        "sum wa".length,
        { variables: ["wage", "industry"], inspect, mode: "console" },
        false,
      ),
    ).toBeNull();
    expect(
      computeCompletions(
        "sum wag",
        "sum wag".length,
        { variables: ["wage", "industry"], inspect, mode: "console" },
        false,
      )?.options[0]?.label,
    ).toBe("wage");
    expect(
      computeCompletions(
        "reg wage i.ind",
        "reg wage i.ind".length,
        { variables: ["wage", "industry"], inspect, mode: "console" },
        false,
      )?.options[0]?.label,
    ).toBe("industry");
  });
});
