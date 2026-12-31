import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import commandNames from "../data/commandNames.generated.json";
import { STATA_COMMANDS } from "../editor/stata";
import {
  bucketCount,
  emitWorkbenchTelemetry,
  extractCommandVerb,
  reportedCommands,
  sanitizeTelemetryProps,
  scrubErrorText,
} from "./telemetry";

describe("the playground's random ID", () => {
  const KEY = "rustata.telemetry.anon_id";
  const EARLIER = "anon_from-an-earlier-visit";
  const clockIn = (timeZone: string | undefined) =>
    vi.spyOn(Intl.DateTimeFormat.prototype, "resolvedOptions").mockReturnValue({
      timeZone,
    } as Intl.ResolvedDateTimeFormatOptions);
  let page: typeof import("./telemetry");
  /** The ID that a report from the open page carries. */
  const sentId = (
    surface: "wasm" | "desktop" | "serve" = "wasm",
    key: string | undefined = "phc_testkey12345678",
  ): unknown => {
    const send = vi.fn(async (_url: string, _init: RequestInit) => new Response());
    page.emitWorkbenchTelemetry("workbench_loaded", surface, {}, {
      wasmKeyOverride: key,
      fetchImpl: send as unknown as typeof fetch,
    });
    const init = send.mock.calls[0]?.[1];
    return init && JSON.parse(String(init.body)).distinct_id;
  };
  const openPage = async () => {
    vi.resetModules();
    page = await import("./telemetry");
  };

  beforeEach(openPage);
  afterEach(() => {
    vi.restoreAllMocks();
    vi.unstubAllGlobals();
    localStorage.clear();
  });

  it("stays in the browser outside Europe", async () => {
    clockIn("America/New_York");
    const id = sentId();
    expect(id).toMatch(/^anon_/);
    expect(localStorage.getItem(KEY)).toBe(id);
    expect(sentId()).toBe(id);
    await openPage();
    expect(sentId()).toBe(id);
  });

  it.each(["Europe/Berlin", "Indian/Reunion", undefined, "blocked"])(
    "isn't kept with the clock in %s, and one from an earlier visit is removed",
    async (zone) => {
      localStorage.setItem(KEY, EARLIER);
      const clock = clockIn(zone);
      if (zone === "blocked") {
        clock.mockImplementation(() => {
          throw new Error("Intl is blocked");
        });
      }
      const store = vi.spyOn(Storage.prototype, "setItem");
      const id = sentId();
      expect(id).toMatch(/^anon_/);
      expect(id).not.toBe(EARLIER);
      expect(sentId()).toBe(id);
      expect(localStorage.getItem(KEY)).toBeNull();
      expect(store).not.toHaveBeenCalled();
      await openPage();
      expect(sentId()).not.toBe(id);
    },
  );

  it.each([
    ["Europe/Berlin", "removeItem"],
    ["America/New_York", "getItem"],
    ["America/New_York", "setItem"],
  ] as const)("lasts as long as the page if, in %s, %s is refused", (zone, method) => {
    clockIn(zone);
    vi.spyOn(Storage.prototype, method).mockImplementation(() => {
      throw new DOMException("denied", "SecurityError");
    });
    const id = sentId();
    expect(id).toMatch(/^anon_/);
    expect(sentId()).toBe(id);
  });

  it("is removed in Europe, and only there, by a page that has no key and sends no report", () => {
    localStorage.setItem(KEY, EARLIER);
    const clock = clockIn("America/New_York");
    expect(sentId("wasm", "")).toBeUndefined();
    expect(localStorage.getItem(KEY)).toBe(EARLIER);
    clock.mockRestore();
    clockIn("Europe/Berlin");
    expect(sentId("wasm", "")).toBeUndefined();
    expect(localStorage.getItem(KEY)).toBeNull();
  });

  it("is left alone by rustata-cli serve and the desktop app", async () => {
    localStorage.setItem(KEY, EARLIER);
    clockIn("Europe/Berlin");
    expect(sentId("serve")).toBeUndefined();
    // The desktop app reports through its own process, which has its own ID.
    const invoke = vi.fn(async () => undefined);
    vi.stubGlobal("__TAURI_INTERNALS__", { invoke });
    expect(sentId("desktop")).toBeUndefined();
    await vi.waitFor(() => expect(invoke).toHaveBeenCalledTimes(1));
    expect(JSON.stringify(invoke.mock.calls)).toContain("rustata_telemetry_emit");
    expect(JSON.stringify(invoke.mock.calls)).not.toContain("anon_");
    expect(localStorage.getItem(KEY)).toBe(EARLIER);
  });
});

describe("workbench telemetry sanitizers", () => {
  it("extracts only the bare Stata command verb without arguments or variable names", () => {
    expect(extractCommandVerb('regress log_wage treated educ_yrs if state == "CA", cluster(id)')).toBe(
      "regress",
    );
    expect(extractCommandVerb("qui cap reghdfe y x, absorb(id year) vce(cluster id)")).toBe(
      "reghdfe",
    );
    expect(extractCommandVerb("bysort firm_id (year): egen mean_y = mean(salary)")).toBe("egen");
    expect(extractCommandVerb("* comment\n// another\nsummarize secret_var")).toBe("script");
    expect(extractCommandVerb("clear all\nset obs 100\ngen x = _n")).toBe("script");
    expect(extractCommandVerb("\nsummarize secret_var\n\n")).toBe("summarize");
    expect(extractCommandVerb("* comment only\n\n// another")).toBe("empty");
    expect(extractCommandVerb(" \n")).toBe("empty");
  });

  it.each([
    ["xi smith_income", "xi"],
    ["xi: regress y i.x", "regress"],
    ["cap noi xi, noomit: regress y i.x", "regress"],
    ["quietly by firm_id: regress y x", "regress"],
    ["by firm_id, sort: qui: regress y x", "regress"],
    ["bysort firm_id (year): regress y x", "regress"],
    ["xi, prefix(_S) noomit: regress y i.x", "regress"],
    ["regress y x /* note: smith */", "regress"],
    ["bysort firm_id // note: smith_income", "bysort"],
    ['bysort firm_id "a: smith_income"', "bysort"],
    ["bysort firm_id (a: smith_income b)", "bysort"],
    ["bysort firm_id[a: smith_income b]", "bysort"],
    ["bysort firm_id {a: smith_income b}", "bysort"],
    ["bysort firm_id `: smith_income b'", "bysort"],
    ['bysort firm_id "\u2028 a: smith_income b"', "bysort"],
    ["bysort firm_id `\"note \"a: smith_income b\" end\"'", "bysort"],
    ['bysort firm_id "data/*" /* note */ "a: smith_income b"', "bysort"],
    ["xi, opt(`\"note \"a: smith_income b\" end\"')", "xi"],
    // `summarize` stands for hidden text here, because an unlisted word would be "other" anyway.
    ["/* regress wage /* baseline */ summarize */", "other"],
    ["/* outer /* inner */ summarize */ regress y x", "other"],
    ["bysort firm_id: /* outer /* inner */ summarize */ regress y x", "other"],
    ["summarize /* note */ = 5", "other"],
    ["bysort firm_id: , summarize", "other"],
    ["summarize = 5", "other"],
    ["summarize=5", "other"],
    ["cap summarize = 5", "other"],
    ["* Notes about patient ///\nsmith_income and age", "script"],
    ["* Notes /* about patient\nsmith_income */", "script"],
    ["* Notes about patient\nsmith_income and age;", "script"],
    ["/* note\n*/ display 1", "script"],
    ["bysort firm_id\r: smith_income", "script"],
    ["cap, smith_opt: display 42", "capture"],
    ["capture: noisily : regress y x", "regress"],
    ["xi smith: income", "xi"],
    ["svy: regress y x", "svy"],
    ["QUI REGRESS y x", "regress"],
    ["quietly", "other"],
    ["/* note: summarize", "other"],
    ["`summarize' y", "other"],
    ["use/smith.dta", "other"],
    ['use "http://smith.org/x: y.dta", clear', "use"],
  ])("takes the word in command position from %j", (code, verb) => {
    expect(extractCommandVerb(code)).toBe(verb);
  });

  it.each([
    // Short forms are reported under the full name.
    ["reg y x", "regress"],
    ["su wage, d", "summarize"],
    ["qui g lwage = ln(wage)", "generate"],
    ["bys firm_id: te x", "test"],
    ["br", "browse"],
    ["sw, pr(.2): regress y x", "stepwise"],
    ["svydes", "svydescribe"],
    ["m: st_nobs()", "mata"],
    // Stata's windows, and the commands that start with a sign. What follows is never sent.
    ["varmanager", "varmanager"],
    ["doed smith.do", "doedit"],
    ["!ls smith_income", "shell"],
    ["qui !! ls /data/smith", "shell"],
    ["#delimit ;", "delimit"],
    ["#d cr", "delimit"],
    ["#delimiter", "other"],
    ["#smith", "other"],
    ["regress y x;", "regress"],
    ["clear;", "clear"],
    ["smith;", "other"],
    // Public commands that Rustata lacks, and add-ons from outside SSC.
    ["arch y x", "arch"],
    ["tabdisp id year, cell(wage)", "tabdisp"],
    ["csdid y x, ivar(id)", "csdid"],
    ["labmask id, values(name)", "labmask"],
    ["binsreg y x", "binsreg"],
    // Variables, the user's own programs, and names every JavaScript object has.
    ["smith_income", "other"],
    ["boots", "other"],
    ["qui clean_smith_cohort wage", "other"],
    ["smith family.dta", "other"],
    ["constructor", "other"],
    ["__proto__", "other"],
  ])("reports %j only if it is a public command", (code, verb) => {
    expect(extractCommandVerb(code)).toBe(verb);
  });

  it("names the command that stopped a do-file, by the same rules", () => {
    const script = "use wages.dta\nreg smith_income age";
    expect(reportedCommands(script)).toEqual({ command_verb: "script" });
    expect(reportedCommands(script, null)).toEqual({ command_verb: "script" });
    for (const [command, name] of [
      ["reg", "regress"],
      ["!!", "shell"],
      ["clean_smith_cohort", "other"],
      ["smith_income", "other"],
      ["`cmd'", "other"],
      ["", "other"],
      [null, "other"],
      [undefined, "other"],
    ] as const) {
      const expected = { command_verb: "script", failed_command: name };
      expect(reportedCommands(script, { command }), String(command)).toEqual(expected);
    }
    for (const code of ['do "smith.do"', "run smith", "include smith.doh"]) {
      expect(reportedCommands(code, { command: "merge" })).toMatchObject({ failed_command: "merge" });
    }
    // A single command is named already, and what a program of the user's runs is not reported.
    for (const code of ["regress y x", "clean_smith_cohort wage"]) {
      expect(reportedCommands(code, { command: "summarize" })).not.toHaveProperty("failed_command");
    }
    const sent = sanitizeTelemetryProps({ failed_command: "regress" });
    expect(sent).toEqual({ failed_command: "regress" });
  });

  it("has a clean list of command names that covers the editor's own", () => {
    const { names, fullNames } = commandNames;
    expect(names).toEqual([...new Set(names)].sort());
    expect(names.filter((name) => !/^[a-z_][a-z0-9_]{0,31}$/.test(name))).toEqual([]);
    expect(Object.values(fullNames).filter((name) => !names.includes(name))).toEqual([]);
    expect(Object.keys(fullNames).filter((name) => names.includes(name))).toEqual([]);
    expect(STATA_COMMANDS.filter((name) => !names.includes(name))).toEqual([]);
  });

  it("finds the command of a long line in linear time", () => {
    // Quadratic matching of any of these exceeds the test's time limit.
    for (const run of ["a ", " ", "(a) ", "(", "()", "/*", "a, "]) {
      expect(extractCommandVerb(`bysort ${run.repeat(200_000)}`)).toMatch(/^(?:bysort|other)$/);
    }
    for (const run of ["quietly ", "by a: ", "xi, a: "]) {
      expect(extractCommandVerb(`${run.repeat(50_000)}regress y x`)).toBe("regress");
    }
  });

  it("buckets observation and variable counts", () => {
    expect(bucketCount(0)).toBe("0");
    expect(bucketCount(50)).toBe("1-100");
    expect(bucketCount(750)).toBe("101-1k");
    expect(bucketCount(5000)).toBe("1k-10k");
    expect(bucketCount(50_000)).toBe("10k-100k");
    expect(bucketCount(500_000)).toBe("100k-1m");
    expect(bucketCount(2_000_000)).toBe("1m+");
  });

  it("scrubs paths, emails, and quoted strings from error diagnostics", () => {
    expect(
      scrubErrorText(
        'failed to read /Users/alice/projects/secret.dta for alice@mit.edu near "private_var"',
      ),
    ).toBe('failed to read <redacted> for <redacted> near <redacted>');
    expect(scrubErrorText("C:\\Users\\bob\\panel.csv failed")).toBe("<redacted> failed");
  });

  // Same table as `SCRUBBED` in `crates/rustata-app/src/telemetry.rs`.
  it.each([
    ["data/smith.dta", "<redacted>"],
    ["/data/irb/smith.dta", "<redacted>"],
    ["~/irb/smith.dta", "<redacted>"],
    ["file data/smith.dta not found", "file <redacted> not found"],
    ["file /data/irb/smith.dta not found", "file <redacted> not found"],
    ["file ~/irb/smith.dta not found", "file <redacted> not found"],
    ["file smith not found", "file <redacted> not found"],
    ["file Smith Family (2019).dta not found", "file <redacted> not found"],
    ["file /IRB 4471/Smith Family/wave 1.dta already exists", "file <redacted> already exists"],
    ["cannot read C:\\Users\\bob\\Smith Study\\panel.csv", "cannot read <redacted>"],
    ["cannot open D:smith", "cannot open <redacted>"],
    ["cannot open \\\\server\\irb\\smith", "cannot open <redacted>"],
    ["cannot open étude_smith.données", "cannot open <redacted>"],
    ["cannot open path=smith", "cannot open <redacted>"],
    ["cannot open ._smith", "cannot open <redacted>"],
    ["ENOENT: no such entry, stat 'Smith Family'", "<redacted> no such <redacted>"],
    [
      "cannot list dir Smith Family: Permission denied (os error 13)",
      "cannot list <redacted> Permission denied (os error <redacted>",
    ],
    [
      "cannot write smith/x: it resolves outside the workspace root",
      "cannot write <redacted> it resolves outside the workspace root",
    ],
    [
      "SyntaxError: Unexpected token '\"' in file \"Smith Family\"",
      "SyntaxError: Unexpected token <redacted> in file <redacted>",
    ],
    ["cannot open `\"Smith Family\"' or \"irb_study\"", "cannot open <redacted> or <redacted>"],
    ["file\u0085Smith Family\ufeffnot found", "file <redacted> not found"],
    ["failed to load Bob Smith <bob@uni.edu>", "failed to load <redacted>"],
    ["variable smith_income not found", "<redacted> not found"],
    ["file React error #4471 not found", "file React error <redacted> not found"],
    [
      "Cannot read properties of undefined (reading 'income')",
      "Cannot read properties of undefined (reading <redacted>",
    ],
    [
      "RangeError: WebAssembly.Instance(): Out of memory: Cannot allocate Wasm memory",
      "RangeError: <redacted> Out of memory: Cannot allocate Wasm memory",
    ],
    [
      "Uncaught Error: Minified React error #185; visit https://react.dev/errors/185?args[]=smith",
      "Uncaught Error: Minified React error #185; <redacted>",
    ],
    [
      "ResizeObserver loop completed with undelivered notifications.",
      "ResizeObserver loop completed with undelivered notifications.",
    ],
  ])("reduces %j to known words", (message, scrubbed) => {
    expect(scrubErrorText(message)).toBe(scrubbed);
    // The desktop shell scrubs what the workbench already scrubbed.
    expect(scrubErrorText(scrubbed)).toBe(scrubbed);
  });

  it("cuts long messages between words, in linear time", () => {
    const long = scrubErrorText(`cannot open smith.dta while ${"evaluating ".repeat(30)}`);
    expect(long).toMatch(/^cannot open <redacted> while( evaluating)+$/);
    expect(long.length).toBeLessThanOrEqual(160);
    expect(scrubErrorText(long)).toBe(long);
    // Quadratic matching of any of these exceeds the test's time limit.
    for (const run of ["'", ".", "@", "a", '"', "' "]) {
      expect(scrubErrorText(`a${run.repeat(400_000)}/`)).toMatch(/<redacted>$/);
    }
  });

  it("keeps codes under their own keys, and no other text of one word", () => {
    const codes = {
      command_verb: "reghdfe",
      error_category: "workspace_denied",
      error_type: "rpc_error",
      format: "coefplot_tsv",
      kind: "plot",
      n_obs_bucket: "101-1k",
      n_vars_bucket: "1m+",
      source: "file",
      surface: "desktop",
      theme: "dark",
    };
    expect(sanitizeTelemetryProps(codes)).toEqual(codes);
    expect(
      sanitizeTelemetryProps({
        " error_message": "smith",
        format: "data/smith",
        path: "smith",
        " filename": "smith",
        raw_stdout: 1,
        userEmail: "smith",
      }),
    ).toEqual({ error_message: "<redacted>", format: "<redacted>", path: "<redacted>" });
  });

  it("strips forbidden keys and stays completely silent on serve transport", async () => {
    const clean = sanitizeTelemetryProps({
      command_verb: "reghdfe",
      rc: 0,
      do_source: "regress wage educ",
      file_path: "/home/alice/data.dta",
      email: "user@edu.org",
    });
    expect(clean).toEqual({ command_verb: "reghdfe", rc: 0 });

    const fakeFetch = vi.fn(async () => new Response("{}", { status: 200 }));
    emitWorkbenchTelemetry("command_executed", "serve", { command_verb: "regress", rc: 0 }, {
      wasmKeyOverride: "phc_testkey12345678",
      fetchImpl: fakeFetch as unknown as typeof fetch,
    });
    expect(fakeFetch).not.toHaveBeenCalled();

    emitWorkbenchTelemetry(
      "command_executed",
      "wasm",
      { command_verb: "reghdfe", rc: 0, duration_ms: 14, file_path: "/secret" },
      { wasmKeyOverride: "phc_testkey12345678", fetchImpl: fakeFetch as unknown as typeof fetch },
    );
    await vi.waitFor(() => expect(fakeFetch).toHaveBeenCalledTimes(1));
    const [url, init] = fakeFetch.mock.calls[0] as unknown as [string, RequestInit];
    expect(url).toBe("/ingest/capture/");
    const body = String(init.body);
    expect(body).toContain('"event":"command_executed"');
    expect(body).toContain('"command_verb":"reghdfe"');
    expect(body).not.toContain("/secret");
  });
});
