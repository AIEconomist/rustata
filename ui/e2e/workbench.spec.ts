/**
 * End-to-end: the built workbench (`npm run build`) in headless Chromium against a live
 * `rustata-cli serve --bind 127.0.0.1:0 --assets-dir dist --workspace-root <tmp>`.
 *
 * Prerequisite: `cargo build --locked -p rustata-cli` (the spec runs `../target/debug/rustata-cli`;
 * override with `RUSTATA_CLI_BIN`, and the assets with `RUSTATA_E2E_ASSETS`).
 *
 * The tests share one server, one browser context and one page, and run in order:
 * 1. unauthenticated RPC / WebSocket fail; a `?token=` link is scrubbed and never exchanged; the
 *    login modal exchanges the launch token for the `HttpOnly; SameSite=Strict` session cookie
 *    and the WebSocket connects;
 * 2. a real `.dta` (value labels, extended missings) is opened and browsed, labels toggled;
 * 3. `reghdfe` + `twoway scatter` run from the do-file editor: regression card values, Copy as
 *    LaTeX, and the drawn SVG (markers and title); New then asks before replacing the unsaved
 *    do-file;
 * 4. Cancel interrupts `mata: while (1) { }` (the reply names the interrupted request) and the
 *    next command succeeds;
 * 5. `browse` and `doedit` open their panes, and Ctrl+D runs the do-file as in Stata;
 * 6. browser-level denials: the same cookie from a disallowed same-site origin gets HTTP 403 on
 *    `/api/rpc` and on the `/ws` handshake, an oversized body 413, an oversized WebSocket message
 *    close 1009, and workspace escapes r(603), with no uncaught page errors.
 */

import { spawn, type ChildProcess } from "node:child_process";
import {
  copyFileSync,
  existsSync,
  mkdirSync,
  mkdtempSync,
  readdirSync,
  readFileSync,
  rmSync,
  symlinkSync,
  writeFileSync,
} from "node:fs";
import { createServer, type Server as HttpServer } from "node:http";
import type { AddressInfo } from "node:net";
import { tmpdir } from "node:os";
import { dirname, join, resolve } from "node:path";
import { createInterface } from "node:readline";
import { fileURLToPath } from "node:url";

import {
  expect,
  test,
  type APIRequestContext,
  type BrowserContext,
  type CDPSession,
  type Locator,
  type Page,
  type Request,
} from "@playwright/test";

import { TESTIDS } from "../src/testids";

const UI_DIR = resolve(dirname(fileURLToPath(import.meta.url)), "..");
const REPO_DIR = resolve(UI_DIR, "..");
const CLI_BIN = process.env.RUSTATA_CLI_BIN ?? join(REPO_DIR, "target", "debug", "rustata-cli");
const ASSETS_DIR = process.env.RUSTATA_E2E_ASSETS ?? join(UI_DIR, "dist");
const RICH_DTA = join(REPO_DIR, "tests", "differential", "fixtures", "stata_rich_types.dta");

const LISTENING_PREFIX = "rustata serve listening on ";
const TOKEN_PREFIX = "rustata serve: access token: ";
const MAX_BYTES = 1_048_576;

interface Serve {
  child: ChildProcess;
  origin: string;
  wsUrl: string;
  token: string;
  stderr: string[];
}

interface ConsoleRecord {
  page: string;
  text: string;
}

interface SocketProbe {
  opened: boolean;
  code: number;
  reason: string;
}

let root = "";
let workspace = "";
let outside = "";
let serve: Serve;
let otherServer: HttpServer;
let otherOrigin = "";
let context: BrowserContext;
let page: Page;
let pageCdp: CDPSession;
const pageErrors: string[] = [];
const consoleErrors: ConsoleRecord[] = [];
/** WebSocket handshake HTTP statuses the browser reported, by URL, in order. */
const handshakes: Array<{ page: string; url: string; status: number }> = [];

/**
 * An HTTP exchange as Chromium's network stack performed it. Unlike Playwright's `response`
 * event, this includes responses the browser then hid from the page (a CORS-blocked 403).
 */
interface WireExchange {
  page: string;
  url?: string;
  method?: string;
  status?: number;
  /** Request headers as sent on the wire, lower-cased names. */
  requestHeaders?: Record<string, string>;
  /** Cookies the browser attached (not blocked). */
  cookies?: string[];
}
const exchanges = new Map<string, WireExchange>();

function launchServe(): Promise<Serve> {
  const child = spawn(
    CLI_BIN,
    ["serve", "--bind", "127.0.0.1:0", "--assets-dir", ASSETS_DIR, "--workspace-root", workspace],
    { env: { ...process.env, HOME: join(root, "home") }, stdio: ["ignore", "pipe", "pipe"] },
  );
  const stderr: string[] = [];
  return new Promise((resolveServe, reject) => {
    let url: string | null = null;
    let token: string | null = null;
    const timer = setTimeout(
      () => reject(new Error(`rustata-cli serve did not start:\n${stderr.join("\n")}`)),
      60_000,
    );
    const ready = () => {
      if (url === null || token === null) return;
      clearTimeout(timer);
      const origin = url.replace(/\/$/, "");
      resolveServe({ child, origin, wsUrl: `${origin.replace(/^http/, "ws")}/ws`, token, stderr });
    };
    createInterface({ input: child.stdout! }).on("line", (line) => {
      if (line.startsWith(LISTENING_PREFIX)) {
        url = line.slice(LISTENING_PREFIX.length).trim();
        ready();
      }
    });
    createInterface({ input: child.stderr! }).on("line", (line) => {
      stderr.push(line);
      if (line.startsWith(TOKEN_PREFIX)) {
        token = line.slice(TOKEN_PREFIX.length).trim();
        ready();
      }
    });
    child.once("exit", (code) => {
      clearTimeout(timer);
      reject(new Error(`rustata-cli serve exited (${code}):\n${stderr.join("\n")}`));
    });
  });
}

/** A second loopback listener: a disallowed origin that is same-site with the server. */
function startOtherOrigin(): Promise<HttpServer> {
  const server = createServer((_request, response) => {
    response.writeHead(200, { "Content-Type": "text/html; charset=utf-8" });
    response.end("<!doctype html><title>Other origin</title><p>same site, other port</p>");
  });
  return new Promise((resolveServer) => server.listen(0, "127.0.0.1", () => resolveServer(server)));
}

function watch(target: Page, label: string): void {
  target.on("pageerror", (error) => pageErrors.push(`${label}: ${error.message}`));
  target.on("console", (message) => {
    if (message.type() === "error") consoleErrors.push({ page: label, text: message.text() });
  });
}

/**
 * Record the HTTP status of every WebSocket handshake the browser makes from `target`, as
 * Chromium's network stack reports it: an accepted upgrade arrives as
 * `webSocketHandshakeResponseReceived` (101); a refused one as `webSocketFrameError` naming the
 * response code ("Unexpected response code: 403"), or, for a 401 carrying a `WWW-Authenticate`
 * challenge the browser cannot answer, "HTTP Authentication failed".
 */
async function recordHandshakes(target: Page, label: string): Promise<CDPSession> {
  const cdp = await context.newCDPSession(target);
  const urls = new Map<string, string>();
  cdp.on("Network.webSocketCreated", (event) => urls.set(event.requestId, event.url));
  cdp.on("Network.webSocketHandshakeResponseReceived", (event) => {
    handshakes.push({
      page: label,
      url: urls.get(event.requestId) ?? "",
      status: event.response.status,
    });
  });
  cdp.on("Network.webSocketFrameError", (event) => {
    const code = /Unexpected response code: (\d{3})/.exec(event.errorMessage);
    const status = code
      ? Number(code[1])
      : /HTTP Authentication failed/.test(event.errorMessage)
        ? 401
        : null;
    if (status !== null) {
      handshakes.push({ page: label, url: urls.get(event.requestId) ?? "", status });
    }
  });
  // Plain HTTP exchanges; the ExtraInfo events carry the raw wire data and may arrive in any order.
  const exchange = (requestId: string): WireExchange => {
    let entry = exchanges.get(requestId);
    if (!entry) {
      entry = { page: label };
      exchanges.set(requestId, entry);
    }
    return entry;
  };
  cdp.on("Network.requestWillBeSent", (event) => {
    Object.assign(exchange(event.requestId), { url: event.request.url, method: event.request.method });
  });
  cdp.on("Network.requestWillBeSentExtraInfo", (event) => {
    Object.assign(exchange(event.requestId), {
      requestHeaders: Object.fromEntries(
        Object.entries(event.headers).map(([name, value]) => [name.toLowerCase(), String(value)]),
      ),
      cookies: event.associatedCookies
        .filter((associated) => associated.blockedReasons.length === 0)
        .map((associated) => `${associated.cookie.name}=${associated.cookie.value}`),
    });
  });
  cdp.on("Network.responseReceivedExtraInfo", (event) => {
    exchange(event.requestId).status = event.statusCode;
  });
  await cdp.send("Network.enable");
  return cdp;
}

/** Wait for the browser to have performed `method url` from `label`, and return the exchange. */
async function wireExchange(label: string, method: string, url: string): Promise<WireExchange> {
  const find = () =>
    [...exchanges.values()].find(
      (e) =>
        e.page === label &&
        e.method === method &&
        e.url === url &&
        e.status !== undefined &&
        e.requestHeaders !== undefined,
    );
  await expect.poll(() => find() !== undefined).toBe(true);
  return find()!;
}

/** Open a WebSocket from `target`, optionally send `bytes` bytes, and report how it ended. */
function probeSocket(target: Page, url: string, bytes = 0): Promise<SocketProbe> {
  return target.evaluate(
    ({ url, bytes }) =>
      new Promise<SocketProbe>((resolveProbe) => {
        const socket = new WebSocket(url);
        let opened = false;
        socket.onopen = () => {
          opened = true;
          if (bytes > 0) socket.send("x".repeat(bytes));
          else socket.close(1000, "probe done");
        };
        socket.onclose = (event) =>
          resolveProbe({ opened, code: event.code, reason: event.reason });
      }),
    { url, bytes },
  );
}

async function handshakeStatus(label: string, before: number): Promise<number> {
  await expect
    .poll(() => handshakes.slice(before).filter((h) => h.page === label).length)
    .toBeGreaterThan(0);
  return handshakes.slice(before).filter((h) => h.page === label)[0].status;
}

async function bearerRpc(
  request: APIRequestContext,
  method: string,
  params?: Record<string, unknown>,
): Promise<{ result?: Record<string, unknown>; error?: unknown }> {
  const response = await request.post(`${serve.origin}/api/rpc`, {
    headers: { Authorization: `Bearer ${serve.token}` },
    data: { jsonrpc: "2.0", id: `e2e-${method}`, method, ...(params ? { params } : {}) },
  });
  expect(response.status()).toBe(200);
  return response.json();
}

/** Replace the editor buffer with `code`, select it all and press Run. */
async function runInEditor(code: string): Promise<Locator> {
  const entries = page.getByTestId(TESTIDS.streamEntry);
  const before = await entries.count();
  const editor = page.getByTestId(TESTIDS.doEditorContent);
  await editor.click();
  await page.keyboard.press("ControlOrMeta+A");
  await page.keyboard.insertText(code);
  await page.keyboard.press("ControlOrMeta+A");
  await page.getByTestId(TESTIDS.runButton).click();
  await expect(entries).toHaveCount(before + 1);
  return entries.nth(before);
}

/** Run one command from the results console; the finished stream entry. */
async function runCommand(code: string, withEnter = false): Promise<Locator> {
  const entries = page.getByTestId(TESTIDS.streamEntry);
  const before = await entries.count();
  const input = page.getByTestId(TESTIDS.commandInput);
  await input.fill(code);
  if (withEnter) await input.press("Enter");
  else await page.getByTestId(TESTIDS.commandSubmit).click();
  await expect(entries).toHaveCount(before + 1);
  const entry = entries.nth(before);
  await expect(entry).not.toHaveAttribute("data-status", "running", { timeout: 60_000 });
  return entry;
}

test.describe.configure({ mode: "serial" });

test.beforeAll(async ({ browser }) => {
  root = mkdtempSync(join(tmpdir(), "rustata-e2e-"));
  workspace = join(root, "workspace");
  outside = join(root, "outside");
  for (const dir of [workspace, join(workspace, "sub"), outside, join(root, "home")]) {
    mkdirSync(dir, { recursive: true });
  }
  copyFileSync(RICH_DTA, join(workspace, "rich_types.dta"));
  symlinkSync(outside, join(workspace, "link_out"));

  serve = await launchServe();
  otherServer = await startOtherOrigin();
  otherOrigin = `http://127.0.0.1:${(otherServer.address() as AddressInfo).port}`;

  context = await browser.newContext({
    permissions: ["clipboard-read", "clipboard-write"],
    viewport: { width: 1440, height: 900 },
  });
  page = await context.newPage();
  watch(page, "workbench");
  pageCdp = await recordHandshakes(page, "workbench");
});

test.afterAll(async () => {
  await pageCdp?.detach().catch(() => undefined);
  await context?.close();
  await new Promise<void>((done) => (otherServer ? otherServer.close(() => done()) : done()));
  serve?.child.kill();
  if (root) rmSync(root, { recursive: true, force: true });
});

test("unauthenticated RPC and WebSocket fail; login exchanges the token for an HttpOnly cookie", async ({
  request,
}) => {
  // Outside the browser: no credentials, allowed origin -> 401.
  const anonymous = await request.post(`${serve.origin}/api/rpc`, {
    headers: { Origin: serve.origin },
    data: { jsonrpc: "2.0", id: 1, method: "session.info" },
  });
  expect(anonymous.status()).toBe(401);

  // A link with the token in its query string: the request for the page has already shown it
  // to the server, so the workbench scrubs it from the address bar and never uses it. Nothing
  // goes to the exchange endpoint, no cookie is set, and the login modal asks for the token.
  const exchanges: string[] = [];
  const recordExchange = (sent: Request) => {
    if (new URL(sent.url()).pathname === "/api/auth/session") exchanges.push(sent.url());
  };
  page.on("request", recordExchange);
  await page.goto(`${serve.origin}/?token=${serve.token}&tab=data#results`);
  await expect(page.getByTestId(TESTIDS.loginModal)).toBeVisible();
  expect(page.url()).toBe(`${serve.origin}/?tab=data#results`);
  expect(exchanges).toEqual([]);
  expect((await context.cookies(serve.origin)).some((c) => c.name === "rustata_session")).toBe(
    false,
  );
  await expect(page.getByTestId(TESTIDS.connectionStatus)).toHaveAttribute(
    "data-state",
    "unauthenticated",
  );
  page.off("request", recordExchange);

  // In the browser: the workbench's own probe is refused and the login modal opens.
  const probe = page.waitForResponse(
    (response) => response.url() === `${serve.origin}/api/rpc` && response.request().method() === "POST",
  );
  await page.goto(`${serve.origin}/`);
  expect((await probe).status()).toBe(401);
  await expect(page.getByTestId(TESTIDS.loginModal)).toBeVisible();

  const before = handshakes.length;
  const refused = await probeSocket(page, serve.wsUrl);
  expect(refused.opened).toBe(false);
  expect(await handshakeStatus("workbench", before)).toBe(401);

  // Log in through the modal.
  const exchange = page.waitForResponse(`${serve.origin}/api/auth/session`);
  const socket = page.waitForEvent("websocket", (ws) => ws.url() === serve.wsUrl);
  await page.getByTestId(TESTIDS.tokenInput).fill(serve.token);
  await page.getByTestId(TESTIDS.loginSubmit).click();
  const response = await exchange;
  expect(response.status()).toBe(200);
  expect(await response.headerValue("set-cookie")).toMatch(
    /^rustata_session=[0-9a-f]{64}; HttpOnly; SameSite=Strict; Path=\/; Max-Age=43200$/,
  );
  await socket;
  await expect(page.getByTestId(TESTIDS.loginModal)).toBeHidden();
  const status = page.getByTestId(TESTIDS.connectionStatus);
  await expect(status).toHaveAttribute("data-state", "connected");
  await expect(status).toHaveAttribute("data-channel", "ws");

  const cookie = (await context.cookies(serve.origin)).find((c) => c.name === "rustata_session");
  expect(cookie?.httpOnly).toBe(true);
  expect(cookie?.sameSite).toBe("Strict");
  expect(await page.evaluate(() => document.cookie)).not.toContain("rustata_session");
  expect(page.url()).not.toContain(serve.token);
  // The workbench's own socket upgrade was accepted with the cookie.
  expect(handshakes.some((h) => h.page === "workbench" && h.status === 101)).toBe(true);
});

test("opens a real .dta, browses rows with extended missings and toggles value labels", async () => {
  await page.getByTestId(TESTIDS.fileBrowserToggle).click();
  const entry = page.locator(
    `[data-testid="${TESTIDS.fileEntry}"][data-path="rich_types.dta"]`,
  );
  await expect(entry).toHaveAttribute("data-kind", "dta");
  await entry.click();

  const shape = page.getByTestId(TESTIDS.datasetShape);
  await expect(shape).toHaveAttribute("data-obs", "6");
  await expect(shape).toHaveAttribute("data-vars", "9");
  await expect(page.getByTestId(TESTIDS.dataRow)).toHaveCount(6);

  const cell = (row: number, variable: string) =>
    page.locator(
      `[data-testid="${TESTIDS.dataRow}"][data-row="${row}"] [data-testid="${TESTIDS.dataCell}"][data-var="${variable}"]`,
    );
  await expect(cell(1, "panel_id")).toHaveAttribute("data-kind", "label");
  await expect(cell(1, "panel_id")).toHaveText("Region A");
  await expect(cell(4, "panel_id")).toHaveText("Region B");
  await expect(cell(1, "s_fixed")).toHaveText("first");

  for (const [row, code, extended] of [
    [3, ".", "false"],
    [4, ".a", "true"],
    [5, ".m", "true"],
    [6, ".z", "true"],
  ] as const) {
    const pill = cell(row, "b_miss").getByTestId(TESTIDS.missingPill);
    await expect(pill).toHaveAttribute("data-missing", code);
    await expect(pill).toHaveAttribute("data-extended", extended);
  }

  const toggle = page.getByTestId(TESTIDS.valueLabelToggle);
  await expect(toggle).toHaveAttribute("aria-pressed", "true");
  await toggle.click();
  await expect(toggle).toHaveAttribute("aria-pressed", "false");
  await expect(cell(1, "panel_id")).toHaveText("1");
  await expect(cell(4, "panel_id")).toHaveText("2");
  await expect(cell(1, "panel_id")).not.toHaveAttribute("data-kind", "label");
  await toggle.click();
  await expect(cell(1, "panel_id")).toHaveText("Region A");
});

test("runs reghdfe and twoway scatter from the editor: card values, LaTeX copy and SVG plot", async ({
  request,
}) => {
  const entry = await runInEditor(
    [
      "clear",
      "set obs 200",
      "generate id = ceil(_n / 10)",
      "generate x = mod(_n * 7, 13) / 3",
      "generate y = 1 + 2 * x + mod(id, 5) + mod(_n * 3, 7) / 10",
      "reghdfe y x, absorb(id)",
      'twoway scatter y x, title("E2E scatter")',
    ].join("\n"),
  );
  await expect(entry).toHaveAttribute("data-status", "ok", { timeout: 60_000 });

  // The rendered card matches the server's estimation card.
  const card = entry.getByTestId(TESTIDS.regressionCard);
  await expect(card).toBeVisible();
  const server = await bearerRpc(request, "estimation.card");
  const result = server.result as {
    cmd: string;
    coefficients: Array<{ term: string; estimate: number }>;
    stats: Array<{ name: string; value: number }>;
  };
  expect(result.cmd).toBe("reghdfe");
  const x = result.coefficients.find((c) => c.term === "x");
  expect(x).toBeDefined();
  const row = card.locator(`[data-testid="${TESTIDS.coefficientRow}"][data-term="x"]`);
  await expect(row).toHaveAttribute("data-estimate", String(x!.estimate));
  await expect(row.locator('[data-field="estimate"]')).toHaveText(x!.estimate.toFixed(3));
  expect(x!.estimate).toBeGreaterThan(1.9);
  expect(x!.estimate).toBeLessThan(2.1);
  await expect(card.getByTestId(TESTIDS.fitStats)).toContainText("200");

  // One-click Copy as LaTeX: the clipboard holds the table, identical to the preview.
  await card.getByTestId(TESTIDS.copyLatexButton).click();
  await expect(card.getByTestId(TESTIDS.copyStatus)).toHaveText("LaTeX copied");
  const latex = await page.evaluate(() => navigator.clipboard.readText());
  expect(latex).toContain("\\begin{tabular}{lc}");
  expect(latex).toContain(`x & ${x!.estimate.toFixed(3)}`);
  expect(latex).toContain("\\end{tabular}");
  await card.getByTestId(TESTIDS.exportPreviewToggle).click();
  const preview = card.getByTestId(TESTIDS.exportPreview);
  await expect(preview).toHaveAttribute("data-format", "latex");
  expect((await preview.textContent())?.trim()).toBe(latex.trim());

  // The scatter is drawn as SVG: 200 markers and the title.
  const svg = entry.getByTestId(TESTIDS.plotCardSvg);
  await expect(svg).toBeVisible();
  expect(await svg.evaluate((node) => node.tagName.toLowerCase())).toBe("svg");
  expect(await svg.locator("circle").count()).toBeGreaterThanOrEqual(200);
  await expect(svg.locator("text", { hasText: "E2E scatter" })).toHaveCount(1);

  // The editor holds code that was never saved: New asks before replacing it. Escape keeps
  // every character; Discard & Continue starts an empty do-file.
  const editor = page.getByTestId(TESTIDS.doEditorContent);
  const fileName = page.getByTestId(TESTIDS.editorFileName);
  const dialog = page.getByTestId(TESTIDS.discardDialog);
  await expect(fileName).toHaveAttribute("data-dirty", "true");
  await page.getByTestId(TESTIDS.newFileButton).click();
  await expect(dialog.getByRole("alertdialog")).toBeVisible();
  await expect(page.getByTestId(TESTIDS.discardCancel)).toBeFocused();
  await expect(editor).toContainText("reghdfe y x, absorb(id)");
  await page.keyboard.press("Escape");
  await expect(dialog).toBeHidden();
  await expect(editor).toContainText("reghdfe y x, absorb(id)");
  await expect(fileName).toHaveAttribute("data-dirty", "true");

  await page.getByTestId(TESTIDS.newFileButton).click();
  await page.getByTestId(TESTIDS.discardConfirm).click();
  await expect(dialog).toBeHidden();
  await expect(fileName).toHaveAttribute("data-dirty", "false");
  await expect(editor).not.toContainText("reghdfe");
  await expect(editor).toBeFocused();
});

test("the results and the inspector contain their paint, and cut no menu", async () => {
  // Without it every key typed in the command line makes the browser walk all old results.
  const stream = page.getByLabel("Results stream");
  const panel = page.getByTestId(TESTIDS.inspectorPanel);
  await expect(stream).toHaveCSS("contain", "paint");
  await expect(panel).toHaveCSS("contain", "paint");

  // Paint containment clips. The variable menu is opened inside the panel but belongs outside it.
  await page.getByTestId(TESTIDS.variableRow).first().click({ button: "right" });
  const menu = page.getByRole("menu", { name: "Inspector actions" });
  await expect(menu).toBeVisible();
  expect(await menu.evaluate((node) => node.closest('[role="tabpanel"]'))).toBeNull();
  await page.keyboard.press("Escape");
  await expect(menu).toBeHidden();
});

test("a full-width table fits the results at common window sizes, and a cut line shows it", async () => {
  const entry = await runInEditor(
    ["clear", "set obs 40", "generate g = mod(_n, 2)", "generate y = _n", "ttest y, by(g)"].join(
      "\n",
    ),
  );
  await expect(entry).toHaveAttribute("data-status", "ok");
  const output = entry.getByTestId(TESTIDS.streamOutput);
  await expect(output).toContainText("Two-sample t test with equal variances");
  // How much of a line is hidden: "38" degrees of freedom must not look like "3".
  const hidden = () => output.evaluate((node) => node.scrollWidth - node.clientWidth);
  const roomAfterSave = () =>
    page.getByTestId(TESTIDS.saveButton).evaluate((node) => {
      const pane = node.closest("section")!.getBoundingClientRect();
      return pane.right - node.getBoundingClientRect().right;
    });
  try {
    for (const width of [1440, 1366, 1280]) {
      await page.setViewportSize({ width, height: 800 });
      await expect.poll(hidden, { message: `hidden at ${width}` }).toBe(0);
    }
    // The smallest window of the app is too narrow for the table, but not for the toolbar.
    await page.setViewportSize({ width: 1024, height: 640 });
    await expect.poll(hidden, { message: "hidden at 1024" }).toBeGreaterThan(0);
    await expect(output).toHaveCSS("background-attachment", "local, local, scroll, scroll");
    expect(await roomAfterSave()).toBeGreaterThanOrEqual(0);
  } finally {
    await page.setViewportSize({ width: 1440, height: 900 });
  }
});

test("a command shows its output, also after the reader scrolled up", async () => {
  const stream = page.getByLabel("Results stream");
  const fromBottom = () =>
    stream.evaluate((node) => node.scrollHeight - node.scrollTop - node.clientHeight);
  const scrollUp = async () => {
    await stream.hover();
    await page.mouse.wheel(0, -1500);
    await expect.poll(fromBottom).toBeGreaterThan(1000);
  };
  await runInEditor(
    Array.from({ length: 200 }, (_, index) => `display "line ${index + 1}"`).join("\n"),
  );
  await expect.poll(fromBottom).toBeLessThan(2);

  await scrollUp();
  const entry = await runCommand('display "after scrolling up"');
  await expect.poll(fromBottom).toBeLessThan(2);
  await expect(entry).toBeInViewport();

  // Scrolling up during a run is left alone when the run ends.
  const entries = page.getByTestId(TESTIDS.streamEntry);
  const before = await entries.count();
  await page.getByTestId(TESTIDS.commandInput).fill("sleep 3000");
  await page.getByTestId(TESTIDS.commandSubmit).click();
  await expect(entries).toHaveCount(before + 1);
  await scrollUp();
  await expect(entries.nth(before)).toHaveAttribute("data-status", "ok");
  expect(await fromBottom()).toBeGreaterThan(1000);
});

test("draws 5,000 points as one picture that reads out, follows the theme and exports circles", async () => {
  await runCommand("clear");
  await runCommand("set obs 5000");
  await runCommand("generate x = mod(_n * 7, 97)");
  await runCommand("generate y = mod(_n * 31, 89)");
  const entry = await runCommand("twoway scatter y x");
  const card = entry.getByTestId(TESTIDS.plotCard);
  const svg = entry.getByTestId(TESTIDS.plotCardSvg);
  const picture = svg.locator(".rs-marks image:not([visibility])");
  await expect(picture).toHaveCount(1);
  await expect(picture).toBeVisible();
  await expect(svg.locator("circle")).toHaveCount(0);

  /** Size of the picture in pixels, and how much of it the dots cover. */
  const look = () =>
    picture.evaluate(async (node) => {
      const image = new Image();
      image.src = node.getAttribute("href")!;
      await image.decode();
      const canvas = document.createElement("canvas");
      canvas.width = image.naturalWidth;
      canvas.height = image.naturalHeight;
      const drawing = canvas.getContext("2d")!;
      drawing.drawImage(image, 0, 0);
      const { data } = drawing.getImageData(0, 0, canvas.width, canvas.height);
      let covered = 0;
      for (let i = 3; i < data.length; i += 4) if (data[i] > 0) covered += 1;
      return { width: canvas.width, shown: node.getBoundingClientRect().width, share: covered / (data.length / 4) };
    });
  const { width, shown, share } = await look();
  // As many pixels as the screen shows, and dots all over it.
  expect(Math.abs(width - shown)).toBeLessThan(1);
  expect(share).toBeGreaterThan(0.2);

  // The pointer reads out a point.
  await svg.scrollIntoViewIfNeeded();
  const box = (await svg.boundingBox())!;
  await page.mouse.move(box.x + box.width / 2, box.y + box.height / 2);
  await expect(card.getByTestId(TESTIDS.plotTooltip)).toBeVisible();
  await page.mouse.move(0, 0);
  await expect(card.getByTestId(TESTIDS.plotTooltip)).toBeHidden();

  // The other theme gets its own picture.
  const before = await picture.getAttribute("href");
  await page.emulateMedia({ colorScheme: "dark" });
  await expect(svg).toHaveAttribute("data-theme", "dark");
  await expect(picture).not.toHaveAttribute("href", before!);
  await expect(picture).toHaveCount(1);
  await page.emulateMedia({ colorScheme: null });

  // Paper gets every point as a circle, and the screen its picture back.
  await svg.evaluate((node) =>
    window.addEventListener("beforeprint", () => {
      node.setAttribute("data-printed", String(node.querySelectorAll(".rs-marks circle").length));
    }),
  );
  await page.pdf();
  await expect(svg).toHaveAttribute("data-printed", "5000");
  await expect(picture).toHaveCount(1);

  // The file has every point as a circle.
  const [download] = await Promise.all([
    page.waitForEvent("download"),
    card.getByTestId(TESTIDS.downloadSvgButton).click(),
  ]);
  const file = readFileSync(await download.path(), "utf8");
  expect(file.match(/<circle /g)).toHaveLength(5000);
  expect(file).not.toContain("<image");
});

test("browse goes to the rows it names, doedit opens the do-file and Ctrl+D runs it", async () => {
  await runInEditor(
    [
      "clear",
      "set obs 5000",
      "forvalues i = 1/40 {",
      "    generate double wide_name_`i' = _n",
      "}",
    ].join("\n"),
  );
  const pane = page.getByTestId(TESTIDS.dataBrowser);
  await pane.getByRole("button", { name: "Hide the data browser" }).click();
  await expect(pane).toHaveAttribute("data-collapsed", "true");

  const browse = await runCommand("browse wide_name_30 if wide_name_1 > 4000", true);
  await expect(browse).toContainText("observation 4001 (first of 1000 matches)");
  await expect(pane).toHaveAttribute("data-collapsed", "false");
  await expect(page.getByTestId(TESTIDS.dataGrid)).toHaveAttribute("data-first-row", "4001");
  await expect(
    page.locator(`[data-testid="${TESTIDS.columnHeader}"][data-var="wide_name_30"]`),
  ).toBeInViewport();
  const grid = page.getByTestId(TESTIDS.dataGridScroller);
  await expect(grid).toBeFocused();
  await expect(grid).toHaveCSS("outline-style", "solid");
  // The pane that opened took room from the results, and the newest one is still in view.
  await expect(browse).toBeInViewport({ ratio: 0.99 });

  // The next command can be typed at once.
  const typed = page.getByTestId(TESTIDS.streamEntry);
  const shown = await typed.count();
  await page.keyboard.type("display 6 * 9");
  await expect(page.getByTestId(TESTIDS.commandInput)).toHaveValue("display 6 * 9");
  await page.keyboard.press("Enter");
  await expect(typed).toHaveCount(shown + 1);
  await expect(typed.nth(shown)).toContainText("54");

  writeFileSync(join(workspace, "sub", "look.do"), "* a note\n\ndisplay 6 * 7\n");
  await runCommand("doedit sub/look");
  // The do-file above was never saved: the workbench asks before it opens another.
  await page.getByTestId(TESTIDS.discardConfirm).click();
  await expect(page.getByTestId(TESTIDS.editorFileName)).toHaveAttribute(
    "data-path",
    "sub/look.do",
  );
  const entries = page.getByTestId(TESTIDS.streamEntry);
  const before = await entries.count();
  await page.getByTestId(TESTIDS.doEditorContent).click();
  await page.keyboard.press("Control+Home");
  await page.keyboard.press("Control+Enter");
  await expect(entries).toHaveCount(before + 1);
  await expect(entries.nth(before)).toContainText("42");
  await expect(entries.nth(before)).toHaveAttribute("data-status", "ok");
  await page.keyboard.press("Control+d");
  await expect(entries).toHaveCount(before + 2);
  await expect(entries.nth(before + 1)).toContainText('do "sub/look.do"');
  await expect(entries.nth(before + 1)).toHaveAttribute("data-status", "ok");
});

test("Cancel interrupts a running Mata loop and the next command succeeds", async () => {
  const cancelResponse = page.waitForResponse(
    (response) =>
      response.url() === `${serve.origin}/api/rpc` &&
      (response.request().postData() ?? "").includes('"session.cancel"'),
  );
  const entry = await runInEditor("mata: while (1) { }");
  await expect(entry).toHaveAttribute("data-status", "running");
  await expect(page.getByTestId(TESTIDS.runningIndicator)).toBeVisible();
  await page.waitForTimeout(500);
  const cancel = page.getByTestId(TESTIDS.cancelButton);
  await expect(cancel).toBeEnabled();
  await cancel.click();

  // The cancel went out of band over HTTP while the socket waited on the loop.
  const response = await cancelResponse;
  expect(response.status()).toBe(200);
  const reply = (await response.json()).result as { requested: boolean; request_id: unknown };
  expect(reply.requested).toBe(true);
  // The reply names the request it interrupted; the workbench holds its Cancel to that id.
  expect(typeof reply.request_id).toBe("string");
  expect(reply.request_id).not.toBe("");
  await expect(entry).toHaveAttribute("data-status", "cancelled", { timeout: 30_000 });
  await expect(entry).toHaveAttribute("data-rc", "1");
  await expect(entry.getByTestId(TESTIDS.streamError)).toContainText("--Break--");

  const next = await runCommand("display 40 + 2");
  await expect(next).toHaveAttribute("data-status", "ok");
  await expect(next.getByTestId(TESTIDS.streamOutput)).toHaveText("42");
});

test("browser-level denials: foreign origin 403, oversized body 413, oversized frame 1009, workspace escapes r(603)", async () => {
  const sessionCookie = (await context.cookies(serve.origin)).find(
    (c) => c.name === "rustata_session",
  )!.value;

  // (a) The same authenticated cookie from a disallowed SAME-SITE origin (another loopback port):
  // the browser sends the SameSite=Strict cookie, and Origin validation answers HTTP 403.
  const other = await context.newPage();
  watch(other, "other-origin");
  const otherCdp = await recordHandshakes(other, "other-origin");
  await other.goto(`${otherOrigin}/`);
  const pageSaw = await other.evaluate(async (url) => {
    try {
      // A "simple" cross-origin request (no preflight), as a CSRF attempt would send it.
      const response = await fetch(url, {
        method: "POST",
        credentials: "include",
        headers: { "Content-Type": "text/plain" },
        body: JSON.stringify({ jsonrpc: "2.0", id: 1, method: "session.eval", params: { code: "display 1" } }),
      });
      return `status ${response.status}`;
    } catch (error) {
      // CORS hides the refused response from this origin; the network layer saw its status.
      return `threw ${String(error)}`;
    }
  }, `${serve.origin}/api/rpc`);
  expect(pageSaw).toBe("threw TypeError: Failed to fetch");
  const rpc = await wireExchange("other-origin", "POST", `${serve.origin}/api/rpc`);
  expect(rpc.status).toBe(403);
  expect(rpc.requestHeaders?.["origin"]).toBe(otherOrigin);
  expect(rpc.cookies).toContain(`rustata_session=${sessionCookie}`);

  const foreignBefore = handshakes.length;
  const foreign = await probeSocket(other, serve.wsUrl);
  expect(foreign.opened).toBe(false);
  expect(await handshakeStatus("other-origin", foreignBefore)).toBe(403);

  // ...while the very same cookie upgrades from the allowed origin.
  const allowedBefore = handshakes.length;
  const allowed = await probeSocket(page, serve.wsUrl);
  expect(allowed).toEqual({ opened: true, code: 1000, reason: "probe done" });
  expect(await handshakeStatus("workbench", allowedBefore)).toBe(101);
  await otherCdp.detach();
  await other.close();

  // (b) Oversized HTTP RPC body from the browser: 413 (the limit itself is accepted).
  const statuses = await page.evaluate(async (limit) => {
    const post = (body: string) =>
      fetch("api/rpc", {
        method: "POST",
        credentials: "same-origin",
        headers: { "Content-Type": "application/json" },
        body,
      });
    const over = await post("x".repeat(limit + 1));
    const exact = await post("x".repeat(limit));
    return { over: over.status, exact: exact.status, exactBody: await exact.json() };
  }, MAX_BYTES);
  expect(statuses.over).toBe(413);
  expect(statuses.exact).toBe(200);
  expect(statuses.exactBody.error.code).toBe(-32700);

  // (c) Oversized WebSocket message from the browser: the server closes with 1009.
  const tooBig = await probeSocket(page, serve.wsUrl, MAX_BYTES + 1);
  expect(tooBig.opened).toBe(true);
  expect(tooBig.code).toBe(1009);

  // (d) Workspace escapes from the editor and console are denied with r(603), cleanly.
  const errorsBefore = consoleErrors.length;
  for (const code of ['save "../escape.dta"', 'adopath + "/tmp"', 'save "link_out/evil.dta"']) {
    const entry = await runCommand(code);
    await expect(entry).toHaveAttribute("data-status", "error");
    await expect(entry).toHaveAttribute("data-rc", "603");
    const error = entry.getByTestId(TESTIDS.streamError);
    await expect(error).toContainText("workspace root violation");
    await expect(error).toContainText("r(603)");
  }
  const escaped = await runInEditor('graph export "../escape.svg"');
  await expect(escaped).toHaveAttribute("data-status", "error");
  await expect(escaped).toHaveAttribute("data-rc", "603");
  const kept = await runCommand('save "sub/inside.dta"');
  await expect(kept).toHaveAttribute("data-status", "ok");

  expect(existsSync(join(root, "escape.dta"))).toBe(false);
  expect(existsSync(join(root, "escape.svg"))).toBe(false);
  expect(readdirSync(outside)).toEqual([]);
  expect(existsSync(join(workspace, "sub", "inside.dta"))).toBe(true);
  await expect(page.getByTestId(TESTIDS.connectionStatus)).toHaveAttribute("data-state", "connected");
  expect(consoleErrors.slice(errorsBefore)).toEqual([]);
  expect(pageErrors).toEqual([]);
});

test("no uncaught page errors and only the deliberate denials were logged", async () => {
  expect(pageErrors).toEqual([]);
  const deliberate: Array<{ page: string; pattern: RegExp }> = [
    // The workbench's pre-login probe and socket, and the deliberate 413.
    { page: "workbench", pattern: /Failed to load resource: the server responded with a status of (401|413)/ },
    { page: "workbench", pattern: /WebSocket connection to 'ws:\/\/127\.0\.0\.1:\d+\/ws' failed/ },
    // The foreign-origin page's refused (CORS-hidden 403) fetch and refused socket.
    {
      page: "other-origin",
      pattern: /Access to fetch at 'http:\/\/127\.0\.0\.1:\d+\/api\/rpc' from origin 'http:\/\/127\.0\.0\.1:\d+' has been blocked by CORS policy/,
    },
    { page: "other-origin", pattern: /Failed to load resource: net::ERR_FAILED/ },
    {
      page: "other-origin",
      pattern: /WebSocket connection to 'ws:\/\/127\.0\.0\.1:\d+\/ws' failed: Error during WebSocket handshake: Unexpected response code: 403/,
    },
  ];
  const unexpected = consoleErrors.filter(
    (record) =>
      !deliberate.some((allowed) => allowed.page === record.page && allowed.pattern.test(record.text)),
  );
  expect(unexpected).toEqual([]);
  expect(consoleErrors.some((record) => /Content Security Policy/i.test(record.text))).toBe(false);
});
