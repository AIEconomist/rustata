import { defineConfig, devices } from "@playwright/test";

/**
 * Headless Chromium end-to-end configuration.
 *
 * `@playwright/test` is pinned at 1.65.1, whose browser is Chromium revision 1255. Run
 * `npx playwright install chromium` once to download it.
 *
 * The suite under `e2e/` drives the built workbench (`npm run build`) served by a live
 * `rustata-cli serve --assets-dir dist --workspace-root <tmp>`. A spec either launches the
 * server itself (it needs the per-launch token) or targets `RUSTATA_E2E_BASE_URL`.
 */
export default defineConfig({
  testDir: "./e2e",
  outputDir: "./test-results",
  // One serve process owns one stateful kernel session: run specs serially.
  fullyParallel: false,
  workers: 1,
  forbidOnly: Boolean(process.env.CI),
  retries: 0,
  timeout: 90_000,
  expect: { timeout: 15_000 },
  reporter: [["list"], ["html", { outputFolder: "playwright-report", open: "never" }]],
  use: {
    baseURL: process.env.RUSTATA_E2E_BASE_URL ?? "http://127.0.0.1:8787",
    headless: true,
    viewport: { width: 1440, height: 900 },
    trace: "retain-on-failure",
    screenshot: "only-on-failure",
    video: "off",
  },
  projects: [
    {
      name: "chromium",
      use: { ...devices["Desktop Chrome"], viewport: { width: 1440, height: 900 } },
    },
  ],
});
