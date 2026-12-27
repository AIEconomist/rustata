import tailwindcss from "@tailwindcss/vite";
import react from "@vitejs/plugin-react";
import { defineConfig } from "vitest/config";

// `npm run dev` proxies the protocol endpoints to a running `rustata-cli serve`
// (start it with `--allowed-origin http://localhost:5173`).
const serveTarget = process.env.RUSTATA_SERVE_URL ?? "http://127.0.0.1:8787";

export default defineConfig({
  // Relative asset URLs: the same `dist/` is served at `/` by `rustata-cli serve`, embedded by
  // the Tauri shell, and stays valid behind a path-prefixing reverse proxy.
  base: "./",
  plugins: [react(), tailwindcss()],
  build: {
    outDir: "dist",
    emptyOutDir: true,
    target: "es2022",
    // One stylesheet: `index.html` references exactly one entry script and one CSS file.
    cssCodeSplit: false,
    chunkSizeWarningLimit: 1200,
  },
  server: {
    port: 5173,
    strictPort: true,
    proxy: {
      "/api": { target: serveTarget, changeOrigin: false },
      "/ws": { target: serveTarget, ws: true, changeOrigin: false },
    },
  },
  test: {
    environment: "jsdom",
    setupFiles: ["./src/test/setup.ts"],
    include: ["src/**/*.test.{ts,tsx}"],
    css: false,
    restoreMocks: true,
    // The default of 5 s is wall-clock time, and healthy tests pass it on a busy machine.
    testTimeout: 30_000,
  },
});
