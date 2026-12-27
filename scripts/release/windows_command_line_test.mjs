#!/usr/bin/env node
/**
 * Uses the `rustata` command that the installed Windows app brought, as someone at a console would.
 * For a machine that is thrown away afterwards (.github/workflows/windows-update-test.yml).
 *
 * The app itself has no console. `rustata.exe` beside it starts it, and what a console shows, Ctrl+C
 * and exit codes all have to pass through both.
 *
 * Usage: node scripts/release/windows_command_line_test.mjs <folder>
 *   <folder>/node_modules  node-pty
 *   <folder>/out           (written) what the console showed
 */

import { execFileSync, spawnSync } from "node:child_process";
import fs from "node:fs";
import { createRequire } from "node:module";
import path from "node:path";
import { setTimeout as sleep } from "node:timers/promises";

const ROOT = path.resolve(process.argv[2] ?? "trial");
const OUT = path.join(ROOT, "out");
const PROJECT = path.join(ROOT, "my papers");
fs.mkdirSync(OUT, { recursive: true });
fs.mkdirSync(PROJECT, { recursive: true });
const pty = createRequire(path.join(ROOT, "package.json"))("node-pty");

let failed = 0;
function check(name, passed, detail = "") {
  if (!passed) failed += 1;
  const said = String(detail).trim();
  console.log(`${passed ? "PASS" : "FAIL"}  ${name}${said ? `\n      ${said}` : ""}`);
}

fs.writeFileSync(
  path.join(PROJECT, "my analysis.do"),
  'set obs 3\ngenerate x = _n\nsave "my data.dta", replace\ndisplay 6*7\n',
);
fs.writeFileSync(path.join(PROJECT, "wrong.do"), "display nothing\n");
fs.writeFileSync(
  path.join(PROJECT, "endless.do"),
  'log using "my run.log", text replace\ndisplay "under way"\n' +
    "forvalues i = 1/2000000000 {\n  local a = `i'\n}\n",
);
// Logs and long output are written by threads of their own while the do-file runs.
fs.writeFileSync(
  path.join(PROJECT, "again.do"),
  'log using "my run.log", text append\ndisplay "once more"\nlog close\n',
);
fs.writeFileSync(
  path.join(PROJECT, "wrong log.do"),
  'log using "wrong.log", text replace\ndisplay "before it"\ndisplay nothing\n',
);
const LINES = 20_000;
fs.writeFileSync(
  path.join(PROJECT, "long.do"),
  `log using "long.log", text replace\nforvalues i = 1/${LINES} {\n  display "line " \`i'\n}\nlog close\n`,
);
const read = (name) => fs.readFileSync(path.join(PROJECT, name), "utf8");
/** Whether `text` has every line of long.do, once and in order. */
const isWhole = (text) => {
  const numbers = [...text.matchAll(/^line (\d+)\s*$/gm)].map((line) => Number(line[1]));
  return numbers.length === LINES && numbers.every((number, i) => number === i + 1);
};

// The PATH that a console opened now gets. Ours is from before the installer ran.
const stored = (scope) =>
  execFileSync(
    "pwsh",
    ["-NoProfile", "-Command", `[Environment]::GetEnvironmentVariable("Path", "${scope}")`],
    { encoding: "utf8" },
  ).trim();
const env = Object.fromEntries(
  Object.entries(process.env).filter(([name]) => !/^(path|home)$/i.test(name)),
);
env.Path = [stored("Machine"), stored("User")].filter(Boolean).join(";");
const where = spawnSync("where.exe", ["rustata"], { env, encoding: "utf8" });
check("A new console finds rustata", where.status === 0, where.stdout + where.stderr);

// --- output that goes to a file or another program --------------------------------------------

const cmd = (line) => {
  const ran = spawnSync("cmd.exe", ["/d", "/s", "/c", `"${line}"`], {
    cwd: PROJECT,
    env,
    encoding: "utf8",
    timeout: 60_000,
    windowsVerbatimArguments: true,
  });
  return { code: ran.status, text: `${ran.stdout}${ran.stderr}` };
};
const toFile = cmd('rustata run "my analysis.do" > said.txt');
const said = fs.readFileSync(path.join(PROJECT, "said.txt"), "utf8");
check("Its output goes into a file", toFile.code === 0 && /^\s*42\s*$/m.test(said), said);
check("It works in the console's folder", fs.existsSync(path.join(PROJECT, "my data.dta")));
const wrong = cmd("rustata run wrong.do");
check(
  "A failing do-file ends with 1",
  wrong.code === 1 && wrong.text.includes("r(111)"),
  `${wrong.code}: ${wrong.text}`,
);
// Not `findstr /x`: it finds only lines that end in CR LF, and ours end in LF.
const found = cmd('rustata run "my analysis.do" | findstr 42');
check(
  "Its output goes to another program",
  found.code === 0 && found.text.trim() === "42",
  `${found.code}: ${found.text}`,
);

// --- log files and long output ----------------------------------------------------------------

const long = cmd("rustata run long.do > long.txt");
check("Long output arrives whole and in order", long.code === 0 && isWhole(read("long.txt")));
check("So does its log", isWhole(read("long.log")));
const wrongLog = cmd('rustata run "wrong log.do"');
check(
  "A do-file that fails keeps its log",
  wrongLog.code === 1 && /^before it\s*$/m.test(read("wrong.log")),
  `${wrongLog.code}: ${read("wrong.log")}`,
);

// --- a console --------------------------------------------------------------------------------

const terminal = pty.spawn("cmd.exe", ["/d"], { cols: 160, rows: 50, cwd: PROJECT, env });
let shown = "";
terminal.onData((data) => {
  shown += data;
});
/** What the console has shown since `from`, without its colours and cursor movements. */
const plain = (from) =>
  shown
    .slice(from)
    .replace(/\u001b\[[0-9;?]*[ -/]*[@-~]|\u001b\][^\u0007]*\u0007/g, "\n")
    .replace(/\r/g, "\n");
async function type(line, expected, seconds, during) {
  const from = shown.length;
  const start = Date.now();
  terminal.write(`${line}\r`);
  if (during) await during();
  while (Date.now() - start < seconds * 1000) {
    if (expected.test(plain(from))) break;
    await sleep(200);
  }
  const text = plain(from).replace(/\n\s*\n+/g, "\n");
  return { ok: expected.test(text), text, seconds: ((Date.now() - start) / 1000).toFixed(1) };
}
try {
  await sleep(1000);
  const ran = await type('rustata run "my analysis.do"', /^\s*42\s*$/m, 30);
  check("A console shows its output", ran.ok, ran.text);
  const good = await type("echo ended=%ERRORLEVEL%", /ended=0/, 10);
  check("The console waits for its end", good.ok, good.text);
  const bad = await type("rustata run wrong.do", /r\(111\)/, 30);
  check("A console shows an error", bad.ok, bad.text);
  const one = await type("echo ended=%ERRORLEVEL%", /ended=1/, 10);
  check("And its exit code", one.ok, one.text);

  const typed = Date.now();
  const live = await type("rustata run endless.do", /^under way\s*$/m, 30);
  check("Output shows while the do-file runs", live.ok, `${live.seconds} s: ${live.text}`);
  await sleep(1000);
  const during = read("my run.log");
  check("Another program can read its log meanwhile", /^under way\s*$/m.test(during), during);
  terminal.write("\u0003");
  const after = await type("echo still=here%ERRORLEVEL%", /still=here-?\d/, 15);
  check(
    "Ctrl+C stops it and gives the console back",
    after.ok,
    `${after.text}\n${Date.now() - typed} ms`,
  );
  const left = execFileSync(
    "pwsh",
    [
      "-NoProfile",
      "-Command",
      `(Get-CimInstance Win32_Process -Filter "Name = 'rustata-app.exe'" |
        Where-Object CommandLine -match "--cli" | ForEach-Object CommandLine) -join "\n"`,
    ],
    { encoding: "utf8" },
  ).trim();
  check("Nothing goes on in the background", left === "", left);
  check("Ctrl+C keeps the log", read("my run.log").startsWith(during), read("my run.log"));
  const again = cmd("rustata run again.do");
  const both = read("my run.log");
  check(
    "The next run can add to that log",
    again.code === 0 && /^under way\s*$/m.test(both) && /^once more\s*$/m.test(both),
    `${again.code}: ${both}`,
  );
} finally {
  fs.writeFileSync(path.join(OUT, "console.txt"), plain(0));
  terminal.kill();
}
console.log(failed ? `\n${failed} failed` : "\nall passed");
process.exit(failed ? 1 : 0);
