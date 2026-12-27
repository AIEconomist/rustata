#!/usr/bin/env node
/**
 * Updates an installed copy of the desktop app on Windows, the way a user would, and checks the
 * result. For a machine that is thrown away afterwards (.github/workflows/windows-update-test.yml):
 * it installs Rustata, trusts a certificate made here, and sets environment variables for the user.
 *
 * Usage: node scripts/release/windows_update_test.mjs <folder>
 *   <folder>/older         (optional) installer of a version before `old`: `old` is installed over it
 *                          by hand first
 *   <folder>/old           installer, its signature and the command-line archive to start from
 *   <folder>/new           the same of a later version; without it, the old package is announced as
 *                          a newer version and the app has to refuse it
 *   <folder>/node_modules  playwright-core
 *   <folder>/out           (written) results, pictures and logs
 */

import { execFileSync, spawn } from "node:child_process";
import { createHash } from "node:crypto";
import fs from "node:fs";
import https from "node:https";
import { createRequire } from "node:module";
import os from "node:os";
import path from "node:path";
import { setTimeout as sleep } from "node:timers/promises";

const ROOT = path.resolve(process.argv[2] ?? "trial");
const OUT = path.join(ROOT, "out");
const PORT = 47811;
const DEBUG_PORT = 9222;
const PROGRAM_DIR = "C:\\Program Files\\Rustata";
fs.mkdirSync(OUT, { recursive: true });
const { chromium } = createRequire(path.join(ROOT, "package.json"))("playwright-core");

const results = [];
function check(name, passed, detail = "") {
  const said = String(detail).trim();
  results.push({ name, passed: Boolean(passed), detail: said });
  console.log(`${passed ? "PASS" : "FAIL"}  ${name}${said ? `\n      ${said}` : ""}`);
}

/** Something only a picture shows. Neither passed nor failed: look at the picture. */
function look(name, picture) {
  results.push({ name, passed: null, detail: `${picture}.png` });
  console.log(`LOOK  ${name}\n      ${picture}.png`);
}

function powershell(script) {
  // Without `exit 0`, looking for something that isn't there counts as a failure.
  const whole = `$ErrorActionPreference = "Stop"\n${script}\nexit 0`;
  const args = ["-NoProfile", "-NonInteractive", "-Command", whole];
  return execFileSync("pwsh", args, { encoding: "utf8" }).trim();
}

/** The files of one `workbench-release` run. */
function release(folder) {
  const dir = path.join(ROOT, folder);
  if (!fs.existsSync(dir)) return null;
  const names = fs.readdirSync(dir);
  const msi = names.find((name) => name.endsWith(".msi"));
  return {
    version: /^Rustata_(.+)_x64_en-US\.msi$/.exec(msi)[1],
    msi: path.join(dir, msi),
    signature: fs.readFileSync(path.join(dir, `${msi}.sig`), "utf8").trim(),
    cli: path.join(
      dir,
      names.find((name) => name.endsWith(".zip")),
    ),
  };
}

function msiInstaller(folder) {
  const dir = path.join(ROOT, folder);
  const name = fs.existsSync(dir) && fs.readdirSync(dir).find((file) => file.endsWith(".msi"));
  return name ? path.join(dir, name) : null;
}

/** Install by hand, without questions. Returns what Windows then lists, and the program's file. */
function installByHand(msi, log) {
  execFileSync("msiexec.exe", ["/i", msi, "/qn", "/norestart", "/l*v", path.join(OUT, log)]);
  const rows = installed();
  const file = path.join(rows[0]?.InstallLocation || PROGRAM_DIR, "rustata-app.exe");
  const digest = fs.existsSync(file)
    ? createHash("sha256").update(fs.readFileSync(file)).digest("hex").slice(0, 16)
    : null;
  return { rows, file, digest };
}

/** What Windows lists under "Installed apps". */
function installed() {
  const rows = powershell(`
    $places = "HKLM:\\Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\*",
      "HKCU:\\Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\*"
    Get-ItemProperty $places -ErrorAction SilentlyContinue |
      Where-Object DisplayName -eq "Rustata" |
      Select-Object DisplayVersion, InstallLocation | ConvertTo-Json -Compress -AsArray`);
  return rows ? JSON.parse(rows) : [];
}

function running() {
  const ids = powershell(
    `(Get-Process rustata-app -ErrorAction SilentlyContinue | ForEach-Object Id) -join ","`,
  );
  return ids ? ids.split(",").map(Number) : [];
}

function photographDesktop(name) {
  try {
    powershell(`
      Add-Type -AssemblyName System.Windows.Forms, System.Drawing
      $b = [System.Windows.Forms.Screen]::PrimaryScreen.Bounds
      $i = New-Object System.Drawing.Bitmap $b.Width, $b.Height
      $g = [System.Drawing.Graphics]::FromImage($i)
      $g.CopyFromScreen($b.Location, [System.Drawing.Point]::Empty, $b.Size)
      $i.Save("${path.join(OUT, `${name}.png`)}")`);
  } catch (err) {
    console.log(`(no picture of the desktop: ${String(err.message).split("\n")[0]})`);
  }
}

async function until(what, seconds, probe) {
  const end = Date.now() + seconds * 1000;
  for (;;) {
    const found = await probe();
    if (found) return found;
    if (Date.now() > end) {
      throw new Error(`Waited ${seconds} s for: ${typeof what === "function" ? what() : what}`);
    }
    await sleep(500);
  }
}

/** What the close button of the window does. */
function closeWindow() {
  powershell("(Get-Process rustata-app | Where-Object MainWindowHandle).CloseMainWindow()");
}

/** A click on a place of the desktop. */
function click(x, y) {
  powershell(`
    Add-Type -Namespace Trial -Name Mouse -MemberDefinition @'
      [DllImport("user32.dll")] public static extern bool SetCursorPos(int x, int y);
      [DllImport("user32.dll")]
      public static extern void mouse_event(uint what, uint x, uint y, uint data, UIntPtr extra);
'@
    [Trial.Mouse]::SetCursorPos(${x}, ${y}) | Out-Null
    Start-Sleep -Milliseconds 100
    [Trial.Mouse]::mouse_event(2, 0, 0, 0, [UIntPtr]::Zero)
    [Trial.Mouse]::mouse_event(4, 0, 0, 0, [UIntPtr]::Zero)`);
}

/** Keys for the window in front, in the notation of SendKeys. */
function press(keys) {
  powershell(`
    Add-Type -AssemblyName System.Windows.Forms
    [System.Windows.Forms.SendKeys]::SendWait("${keys}")`);
}

/** File > Exit, chosen by hand. It has no shortcut on Windows, where Alt+F4 closes the window. */
function chooseExit() {
  click(24, 41);
  photographDesktop("9-menu");
  // Up goes from the top of the open menu to its last item.
  press("{UP}{ENTER}");
}

/** Connect to the window of the running app through its debugging port. */
async function attach() {
  const address = `http://127.0.0.1:${DEBUG_PORT}`;
  let reason = "";
  const browser = await until(
    () => `the app's debugging port (${reason})`,
    45,
    () =>
      chromium.connectOverCDP(address, { timeout: 5000 }).catch((err) => {
        reason = err.message.split("\n")[0];
        return null;
      }),
  );
  const page = await until("the workbench", 60, () =>
    browser
      .contexts()
      .flatMap((context) => context.pages())
      .find((candidate) => !candidate.url().startsWith("about:")),
  );
  await page.getByTestId("command-input").waitFor({ timeout: 60_000 });
  return { browser, page };
}

/** Uses the window through its debugging port, and reads what it shows. */
function attachedDesk({ browser, page }) {
  const button = page.getByTestId("update-button");
  return {
    reads: true,
    async run(command, seconds = 60) {
      const entries = page.getByTestId("stream-entry");
      const before = await entries.count();
      await page.getByTestId("command-input").fill(command);
      // Run is disabled until the session is connected; a click waits for that.
      await page.getByTestId("command-submit").click();
      await until(`an answer to "${command}"`, seconds, async () => {
        const more = (await entries.count()) > before;
        return more && (await entries.last().getAttribute("data-status")) !== "running";
      });
      const last = entries.last();
      return {
        text: (await last.innerText()).trim(),
        failed: (await last.getAttribute("data-status")) !== "ok",
      };
    },
    /** Start something that takes long, without waiting for its end. */
    async begin(command) {
      await page.getByTestId("command-input").fill(command);
      await page.getByTestId("command-submit").click();
      await until(`"${command}" to run`, 30, () => this.isRunning());
    },
    async isRunning() {
      const last = page.getByTestId("stream-entry").last();
      return (await last.getAttribute("data-status")) === "running";
    },
    async updateLabel(seconds) {
      if (seconds) await button.waitFor({ timeout: seconds * 1000 });
      return (await button.count()) === 0 ? null : (await button.innerText()).trim();
    },
    clickUpdate: () => button.click(),
    async refusal() {
      const banner = page.getByTestId("error-banner");
      await banner.waitFor({ timeout: 120_000 });
      return banner.innerText();
    },
    async question() {
      const dialog = page.getByTestId("discard-dialog");
      await dialog.waitFor({ timeout: 10_000 });
      return dialog.innerText();
    },
    confirm: () => page.getByTestId("discard-confirm").click(),
    cancel: () => page.getByTestId("discard-cancel").click(),
    leave: () => browser.close().catch(() => {}),
  };
}

/**
 * Uses the window with the mouse and the keyboard, for when its debugging port stays closed. It
 * can't read what the window shows: the pictures of the desktop do that. The places are those of a
 * 1024 by 768 desktop, which is what GitHub's machines have.
 */
function handsOnDesk() {
  return {
    reads: false,
    async run(command, seconds = 2) {
      click(607, 508);
      press(`${command.replace(/[+^%~(){}[\]]/g, "{$&}")}{ENTER}`);
      await sleep(seconds * 1000);
      return {};
    },
    async begin(command) {
      await this.run(command);
    },
    clickUpdate: () => click(866, 73),
    // Cancel has the focus when the question opens; the next button goes on.
    confirm: () => press("{TAB}{ENTER}"),
    cancel: () => press("{ENTER}"),
    leave() {},
  };
}

async function openDesk() {
  try {
    const desk = attachedDesk(await attach());
    console.log("      (using the window through its debugging port)");
    return desk;
  } catch (err) {
    console.log(`      (using the mouse and the keyboard: ${err.message.split("\n")[0]})`);
    console.log(
      powershell(`
        Get-CimInstance Win32_Process -Filter "Name = 'msedgewebview2.exe'" |
          Where-Object CommandLine -notmatch "--type=" | ForEach-Object CommandLine
        Get-NetTCPConnection -State Listen -LocalPort ${DEBUG_PORT} -ErrorAction SilentlyContinue |
          Out-String`),
    );
    if (running().length === 0) throw new Error("The app is not running", { cause: err });
    return handsOnDesk();
  }
}

/** Make a small dataset and tabulate it with the package from SSC. */
async function tabulate(desk) {
  for (const command of ["clear", "set obs 10", "generate group = mod(_n, 2)"]) {
    await desk.run(command);
  }
  return desk.run("fre group");
}

/** Check what the window shows, or leave it to whoever looks at the picture. */
function checkShown(desk, name, probe, picture) {
  if (desk.reads) check(name, probe(), "");
  else look(name, picture);
}

const old = release("old");
const next = release("new");
const rehearsal = next === null;
const announced = old.version.replace(/\d+$/, (number) => String(Number(number) + 1));
const offered = next ?? { ...old, version: announced };
console.log(`${old.version} -> ${offered.version}${rehearsal ? " (must be refused)" : ""}\n`);

// --- a server that answers as rustata.org would -------------------------------------------------

const pfx = path.join(ROOT, "localhost.pfx");
powershell(`
  $c = New-SelfSignedCertificate -DnsName localhost -CertStoreLocation Cert:\\LocalMachine\\My
  $p = ConvertTo-SecureString "trial" -AsPlainText -Force
  Export-PfxCertificate -Cert $c -FilePath "${pfx}" -Password $p -CryptoAlgorithmOption AES256_SHA256
  Export-Certificate -Cert $c -FilePath "${pfx}.cer"
  Import-Certificate -FilePath "${pfx}.cer" -CertStoreLocation Cert:\\LocalMachine\\Root`);
const questions = [];
const question = (version) => `/api/updates/windows/x86_64/${version}`;
https
  .createServer({ pfx: fs.readFileSync(pfx), passphrase: "trial" }, (req, res) => {
    questions.push(req.url);
    console.log(`      [server] ${req.url}`);
    if (req.url === "/package") {
      const body = fs.readFileSync(offered.msi);
      res.writeHead(200, { "Content-Length": body.length });
      return res.end(body);
    }
    if (req.url !== question(old.version)) {
      res.writeHead(204);
      return res.end();
    }
    const answer = {
      version: offered.version,
      pub_date: new Date().toISOString(),
      url: `https://localhost:${PORT}/package`,
      signature: offered.signature,
    };
    res.writeHead(200, { "Content-Type": "application/json" });
    return res.end(JSON.stringify(answer));
  })
  .listen(PORT);

const settings = {
  RUSTATA_UPDATE_URL: `https://localhost:${PORT}/api/updates/{{target}}/{{arch}}/{{current_version}}`,
  RUSTATA_TELEMETRY: "0",
  WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS: `--remote-debugging-port=${DEBUG_PORT}`,
};
// A normal Windows computer has no HOME; GitHub's machines may.
const surroundings = { ...process.env, ...settings };
delete surroundings.HOME;
// The installer opens the new version itself: it has to find the same settings.
for (const [name, value] of Object.entries(settings)) {
  powershell(`[Environment]::SetEnvironmentVariable("${name}", "${value}", "User")`);
}
// The same as WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS, for an app that runs as administrator.
powershell(`
  $key = "HKLM:\\Software\\Policies\\Microsoft\\Edge\\WebView2\\AdditionalBrowserArguments"
  New-Item -Path $key -Force | Out-Null
  $flag = "${settings.WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS}"
  New-ItemProperty -Path $key -Name "rustata-app.exe" -Value $flag -Force | Out-Null`);

let desk;
try {
  // --- the command line -------------------------------------------------------------------------

  const cliDir = path.join(ROOT, "cli");
  powershell(`Expand-Archive -Path "${old.cli}" -DestinationPath "${cliDir}" -Force`);
  const cli = path.join(cliDir, fs.readdirSync(cliDir)[0], "bin", "rustata.exe");
  const project = path.join(ROOT, "project");
  fs.mkdirSync(project);
  const doFile = path.join(project, "check.do");
  fs.writeFileSync(
    doFile,
    "set obs 74\ngenerate x = _n\ngenerate y = x^2\nregress y x\ndisplay e(N)\n",
  );
  const said = execFileSync(cli, ["run", "check.do"], {
    cwd: project,
    env: surroundings,
    encoding: "utf8",
    timeout: 60_000,
  }).trim();
  check(
    "The command line runs a do-file",
    /\b74$/.test(said),
    said.split("\n").slice(-3).join("\n"),
  );

  const left = fs.readdirSync(project).filter((name) => name !== "check.do");
  check("It leaves nothing behind in the folder it runs in", left.length === 0, left.join(", "));

  // --- the first version ------------------------------------------------------------------------

  const older = msiInstaller("older");
  const under = older && installByHand(older, "install-older.log");
  const now = installByHand(old.msi, "install.log");
  const [first] = now.rows;
  const listed = `${JSON.stringify(now.rows)} ${now.digest}`;
  check("The installer installs", now.rows.length === 1 && now.digest, listed);
  if (under) {
    const before = `${JSON.stringify(under.rows)} ${under.digest}`;
    const replaced =
      under.digest &&
      under.digest !== now.digest &&
      under.rows[0].DisplayVersion !== first.DisplayVersion;
    check("Installing over an older version replaces it", replaced, `${before}\n${listed}`);
  }
  spawn(now.file, [], {
    detached: true,
    stdio: "ignore",
    env: surroundings,
  }).unref();
  desk = await openDesk();
  await until("the app to ask for updates", 60, () => questions.includes(question(old.version)));
  check("The app opens and asks for updates", true);
  photographDesktop("1-opened");

  const sum = await desk.run("display 1+1");
  checkShown(desk, "A command runs", () => !sum.failed && /\b2\b/.test(sum.text), "2-package");
  await desk.run("ssc install fre", desk.reads ? 90 : 2);
  const packageFile = path.join(os.homedir(), ".rustata", "ado", "plus", "f", "fre.ado");
  await until("the package from SSC", 90, () => fs.existsSync(packageFile));
  check("A package installs from SSC", true, packageFile);
  const table = await tabulate(desk);
  photographDesktop("2-package");
  const tabulated = (answer) => !answer.failed && answer.text.includes("Total");
  checkShown(desk, "The installed package runs", () => tabulated(table), "2-package");

  // --- the update -------------------------------------------------------------------------------

  if (desk.reads) {
    const label = await desk.updateLabel(60);
    check("The update is offered", label === "Download Update", label);
  }
  await desk.clickUpdate();
  await until("the download to start", 60, () => questions.includes("/package"));
  check("A click downloads the update", true);

  if (rehearsal) {
    const reason = desk.reads ? await desk.refusal() : await sleep(20_000);
    photographDesktop("3-refused");
    const refused = () => reason.includes("security check");
    checkShown(desk, "A package signed for another version is refused", refused, "3-refused");
    const after = await desk.run("display 2+3");
    photographDesktop("4-still-works");
    checkShown(desk, "The app still works", () => /\b5\b/.test(after.text), "4-still-works");
    const [still] = installed();
    check("The installed version is unchanged", still?.DisplayVersion === first.DisplayVersion);
  } else {
    if (desk.reads) {
      const ready = async () => (await desk.updateLabel()) === "Restart to Update";
      await until("the download", 180, ready);
    } else {
      await sleep(20_000);
    }
    photographDesktop("3-ready");
    look("The update downloads and passes its signature check", "3-ready");
    const before = running();
    await desk.clickUpdate();
    const asked = desk.reads ? await desk.question() : await sleep(2000);
    photographDesktop("4-question");
    const clears = () => asked.includes("Restart to update?");
    checkShown(desk, "It asks before it clears the data in memory", clears, "4-question");
    await desk.confirm();
    await until("the old version to close", 60, () => {
      return running().every((id) => !before.includes(id));
    });
    check("The old version closes", true);
    photographDesktop("5-installing");
    const second = await until("the new version to be installed", 240, () => {
      const rows = installed();
      return rows.length === 1 && rows[0].DisplayVersion !== first.DisplayVersion && rows[0];
    });
    check("The new version is installed, once", true, JSON.stringify(second));
    await until("the new version to open", 120, () => running().length > 0);
    check("The new version opens by itself", true);
    await desk.leave();
    desk = await openDesk();
    await until("the new version to ask for updates", 60, () => {
      return questions.includes(question(offered.version));
    });
    check("The app that opened is the new version", true);
    await sleep(3000);
    photographDesktop("6-updated");
    const more = desk.reads ? await desk.updateLabel() : null;
    checkShown(desk, "It is offered nothing more", () => more === null, "6-updated");
    check("The installed package is still there", fs.existsSync(packageFile));
    const kept = await tabulate(desk);
    photographDesktop("7-package-again");
    checkShown(
      desk,
      "The package runs in the new version",
      () => tabulated(kept),
      "7-package-again",
    );

    // --- quitting while a do-file runs ----------------------------------------------------------

    const loop = [
      'log using "loop.log", text replace',
      'display "under way"',
      "forvalues i = 1/400000000 {",
      "  local x = 1",
      "}",
      "",
    ];
    fs.writeFileSync(path.join(os.homedir(), "loop.do"), loop.join("\n"));
    await desk.begin("do loop.do");
    const asks = async (quit, name, picture) => {
      quit();
      const asked = desk.reads ? await desk.question() : await sleep(2000);
      photographDesktop(picture);
      const says = () => asked.includes("Quit Rustata?") && asked.includes("still running");
      checkShown(desk, name, says, picture);
    };
    await asks(closeWindow, "Closing the window asks before it stops a run", "8-close");
    await desk.cancel();
    await sleep(1000);
    const goesOn = running().length > 0 && (!desk.reads || (await desk.isRunning()));
    check("Cancel lets the run go on", goesOn);
    await asks(chooseExit, "File > Exit asks before it stops a run", "9-exit");
    await desk.confirm();
    await until("the app to close", 30, () => running().length === 0);
    check("Quit ends the app and the run", true);
    const log = path.join(os.homedir(), "loop.log");
    const logged = fs.existsSync(log) ? fs.readFileSync(log, "utf8") : "no log";
    check("The run's log is kept", /^under way\s*$/m.test(logged), logged);
  }
} catch (err) {
  check("The test ran to its end", false, err.stack);
  photographDesktop("failed");
} finally {
  const summary = { from: old.version, to: offered.version, rehearsal, results, questions };
  fs.writeFileSync(path.join(OUT, "results.json"), `${JSON.stringify(summary, null, 2)}\n`);
}
const count = (passed) => results.filter((result) => result.passed === passed).length;
const failed = count(false);
console.log(`\n${count(true)} passed, ${failed} failed, ${count(null)} to look at in the pictures`);
process.exit(failed === 0 ? 0 : 1);
