import { describe, expect, it } from "vitest";

import type { RunOrigin, StreamEntry } from "../state/store";
import { comesWithStata, missingSysuseFile } from "./missingSysuse";

const AUTO = 'file "auto.dta" not found';

function failed(code: string, patch: Partial<StreamEntry> = {}) {
  return { code, status: "error" as const, rc: 601, message: AUTO, origin: null, ...patch };
}

/** The entry of Run file: its own code names the do-file, the origin has the do-file's text. */
function failedFile(text: string, patch: Partial<StreamEntry> = {}) {
  return failed('do "analysis.do"', { origin: { code: text } as RunOrigin, ...patch });
}

describe("missingSysuseFile", () => {
  it.each([
    ["sysuse auto, clear"],
    ["sysuse auto"],
    ["sysuse auto,clear"],
    ["  sysuse   auto  ,  clear "],
    ["\tsysuse auto"],
    ["sysuse auto.dta, clear"],
    ['sysuse "auto", clear'],
    ['sysuse "auto.dta", clear'],
    ["sysuse `\"auto\"', clear"],
    ["SYSUSE auto"],
    ["Sysuse auto, clear"],
    ["sysu auto"],
    ["sysus auto, clear"],
    ["/* note */ sysuse auto, clear // the example"],
    ["sysuse /* note */ auto, clear"],
    ["* note\nsysuse auto, clear"],
    ["// note\n\nsysuse auto, clear\n"],
    ["sysuse ///\n  auto, clear"],
    ["sysuse auto, /// the example\n  clear"],
    ["/* two\nlines */ sysuse auto"],
    ["#delimit ;\nsysuse auto,\n  clear;"],
    ["display 1\r\nsysuse auto, clear\r\n"],
    ["quietly sysuse auto"],
    ["quietly: sysuse auto"],
    ["qui: noisily sysuse auto, clear"],
    ["quie sysuse auto"],
    ["n sysuse auto"],
    ["version 14: sysuse auto"],
    ["version 14, missing: sysuse auto"],
    ["frame zz: sysuse auto"],
    ["xi: sysuse auto"],
    ["if 1 sysuse auto"],
    ['if "`x\'" == "" sysuse auto, clear'],
    ["if 1 {\n  sysuse auto\n}"],
    ["if 0 {\n}\nelse sysuse auto"],
    ["foreach d in auto census {\n  sysuse `d', clear\n}"],
    ["global d auto\nsysuse ${d}, clear"],
    ["program zz\n  sysuse auto, clear\nend\nzz"],
    ["display 1\nsysuse auto, clear\nregress price mpg"],
    ["capture findfile auto.dta\nif _rc sysuse auto"],
    // Quotes need no space in front of them.
    ['sysuse"auto"'],
    ["sysuse`\"auto\"', clear"],
    // Other prefixes, and macros that hold one.
    ["vers 14: sysuse auto"],
    ["no sysuse auto"],
    ["nobreak sysuse auto"],
    ["break sysuse auto"],
    ["novarabbrev sysuse auto"],
    ["varabbrev sysuse auto"],
    ["eststo: sysuse auto"],
    ["bysort x (y): sysuse auto"],
    ["local q quietly\n`q' sysuse auto"],
    ["`none'sysuse auto"],
    // `capture` as a name, not as a command.
    ["if cap == 1 sysuse auto"],
    ["frame cap: sysuse auto"],
    ["foreach x in capture {\n  sysuse auto\n}"],
    ['if "capture" != "" sysuse auto'],
    // Conditions of every shape.
    ["if (1) sysuse auto"],
    ["if x[1] == 2 & !missing(y, z) sysuse auto"],
    ["if -1 sysuse auto"],
    ["if . == . sysuse auto"],
    ["if `c' sysuse auto"],
    ["if 1 quietly sysuse auto"],
    ["if 0 display 1\nelse if 1 sysuse auto"],
    // The end of a captured block, and the `else` of one.
    ["capture {\n  findfile auto.dta\n}\nif _rc sysuse auto"],
    ["capture noisily {\n  sysuse auto\n}\nsysuse auto"],
    ["capture {\n  capture display 1\n}\nsysuse auto"],
    ["capture if 0 {\n}\nelse {\n  sysuse auto\n}"],
    // Names put together from macros.
    ["local n au\nsysuse `n'to.dta, clear"],
    ["local n1 auto\nsysuse \"`n`i''\""],
    ['sysuse `=cond(1, "auto", "census")\', clear'],
    // Another file that `findfile` looks for.
    ["findfile `pkg'.ado\nsysuse auto"],
    ["findfile auto\nsysuse auto"],
    // Comments that end before the command.
    ["* a // b /* c\nsysuse auto"],
    ['* "/*"\nsysuse auto'],
    ["* a {\nsysuse auto"],
    ["* a /* b\n*/\nsysuse auto"],
    ["#delimit ;\n* a\n b; sysuse auto;"],
    ["#delimit ;\ndisplay 1;\n#delimit cr\nsysuse auto"],
  ])("finds the dataset that %j asked for", (code) => {
    expect(missingSysuseFile(failed(code))).toBe("auto.dta");
    expect(missingSysuseFile(failedFile(code))).toBe("auto.dta");
  });

  it("names the dataset the engine did not find", () => {
    const message = 'file "my data.dta" not found';
    expect(missingSysuseFile(failed("sysuse my data", { message }))).toBe("my data.dta");
    expect(missingSysuseFile(failed('sysuse "my data", clear', { message }))).toBe("my data.dta");
    expect(
      missingSysuseFile(
        failed("sysuse auto, clear\nsysuse nlsw88, clear", {
          message: 'file "nlsw88.dta" not found',
        }),
      ),
    ).toBe("nlsw88.dta");
  });

  it("is silent when sysuse did not fail for want of the file", () => {
    const code = "sysuse auto, clear";
    expect(missingSysuseFile(failed(code, { status: "ok", rc: 0, message: null }))).toBeNull();
    expect(missingSysuseFile(failed(code, { status: "running", rc: null, message: null }))).toBeNull();
    expect(missingSysuseFile(failed(code, { status: "cancelled", rc: 1, message: "Break" }))).toBeNull();
    for (const [rc, message] of [
      [4, "no; dataset in memory has changed since last saved"],
      [198, "option replace not allowed"],
      [199, "not implemented: sysuse dir"],
      [610, 'file "auto.dta" not Stata format'],
      [null, "The connection closed before a reply arrived."],
    ] as const) {
      expect(missingSysuseFile(failed(code, { rc, message }))).toBeNull();
    }
    expect(missingSysuseFile(failed(code, { message: null }))).toBeNull();
  });

  it.each([
    // The message of every other command names the path without quotes.
    ["use auto", "file /workspace/auto.dta not found"],
    ['use "auto.dta", clear', "file auto.dta not found"],
    ["capture sysuse auto\nuse auto", "file /workspace/auto.dta not found"],
    ["use auto // not sysuse auto", "file /workspace/auto.dta not found"],
    ["do nofile.do", "file /workspace/nofile.do not found"],
    ["append using auto", "file auto.dta not found"],
    // `findfile` words it like `sysuse`.
    ["findfile auto.dta", AUTO],
    ["quietly findfile auto.dta", AUTO],
    ["findfile sysuse", 'file "sysuse" not found'],
    ["capture sysuse auto\nfindfile auto.dta", AUTO],
    ["capture {\n  sysuse auto\n}\nfindfile auto.dta", AUTO],
    ["findfile auto.dta\nsysuse auto", AUTO],
    // `sysuse` that is not run, or that asks for something else.
    ["* sysuse auto\nzz", AUTO],
    ["/* sysuse auto */ zz", AUTO],
    ["zz // sysuse auto", AUTO],
    ['display "sysuse auto"\nzz', AUTO],
    ["local cmd sysuse auto\nzz", AUTO],
    ["mysysuse auto", AUTO],
    ["sysuse_all auto", AUTO],
    ["sysuse census\nzz", AUTO],
    ["quietly capture sysuse auto\nzz", AUTO],
    ['findfile"auto.dta"\nsysuse auto', AUTO],
    ["findfile `none'auto.dta\nsysuse auto", AUTO],
    // The words of `sysuse` in the argument of another command.
    ["qui local cmd sysuse auto\nzz", AUTO],
    ['if 1 display "x sysuse auto, clear"\nzz', AUTO],
    ['version 18: display "x sysuse auto, clear"\nzz', AUTO],
    ["qui notes: sysuse auto\nzz", AUTO],
    ['quietly display "; sysuse auto"\nzz', AUTO],
    ["version 14 sysuse auto\nzz", AUTO],
    // `capture` swallows the error wherever it stands, and in the whole of its block.
    ["capture: sysuse auto\nzz", AUTO],
    ["version 14: capture sysuse auto\nzz", AUTO],
    ["if 1 capture sysuse auto\nzz", AUTO],
    ["capture if cap == 1 sysuse auto\nzz", AUTO],
    ["capture {\n  sysuse auto, clear\n}\nzz", AUTO],
    ["capture quietly {\n  if 1 {\n    sysuse auto\n  }\n}\nzz", AUTO],
    ["cap noi foreach d in auto {\n  sysuse `d'\n}\nzz", AUTO],
    // Comments that go on past the end of the line.
    ["* a ///\nsysuse auto\nzz", AUTO],
    ["* a /// b\n  more ///\n  sysuse auto\nzz", AUTO],
    ["* a /* b\nsysuse auto\n*/\nzz", AUTO],
    ["#delimit ;\n* a\n sysuse auto;\nzz;", AUTO],
    // A do-file the editor does not hold.
    ['do "analysis.do"', AUTO],
    ["(started from another client)", AUTO],
  ])("is silent about %j", (code, message) => {
    expect(missingSysuseFile(failed(code, { message }))).toBeNull();
  });

  it.each([
    ["a long do-file", `${"if x == 1 replace y = `z' // sysuse\n".repeat(20_000)}zz`],
    ["spaces before a quote", `sysuse${" ".repeat(50_000)}"`],
    ["spaces before a name", `quietly sysuse${" ".repeat(50_000)}auto x`],
    ["continuation lines before a quote", `sysuse ${"///\n".repeat(20_000)} "`],
    ["prefixes with no command", `${"quietly if ".repeat(20_000)}sysuse`],
    ["colons that are never reached", `${"by (".repeat(20_000)}sysuse`],
    ["quotes and macros", `sysuse ${"`\"`x' $y ".repeat(20_000)}z`],
    ["open blocks", `${"capture {\n".repeat(20_000)}sysuse auto`],
  ])("stays quick on %s", (_, text) => {
    // Processor time: on a busy machine the clock also counts the wait for a free core.
    const before = process.cpuUsage();
    expect(missingSysuseFile(failedFile(text))).toBeNull();
    expect(process.cpuUsage(before).user).toBeLessThan(2_000_000);
  });
});

describe("comesWithStata", () => {
  it("knows Stata's datasets from a name the user made up", () => {
    for (const file of ["auto.dta", "nlsw88.dta", "census.dta", "sp500.dta", "Auto.dta"]) {
      expect(comesWithStata(file)).toBe(true);
    }
    for (const file of ["mydata.dta", "auto_clean.dta", "my data.dta", "auto.dta.dta"]) {
      expect(comesWithStata(file)).toBe(false);
    }
  });
});
