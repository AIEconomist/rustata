#!/usr/bin/env node
/**
 * Clean 3-way in-session compute & VFS benchmark:
 *   Browser WASM (wasm32-unknown-unknown +simd128)
 *   vs. Native Rustata (target/release/rustata-cli --threads 1)
 *   vs. Desktop StataNow/SE 19.5 (stata-se, isolated temp dir)
 *
 * Enforces clean HEAD provenance by cross-checking `ui/public/wasm/wasm-build-meta.json`
 * (`git_sha`, `dirty_engine_files`, `wasm_sha256`) and computing fresh SHA-256 digests of both
 * `rustata_wasm_bg.wasm` and `target/release/rustata-cli`.
 *
 * Usage:
 *   node scripts/bench-wasm-3way.mjs [--wasm-dir ui/public/wasm] [--cli target/release/rustata-cli] [--out-dir target] [--allow-dirty]
 */

import { execFileSync } from "node:child_process";
import { createHash } from "node:crypto";
import {
  existsSync,
  mkdirSync,
  mkdtempSync,
  readFileSync,
  rmSync,
  writeFileSync,
} from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { pathToFileURL } from "node:url";

const REPO_ROOT = resolve(new URL("..", import.meta.url).pathname);

function parseArgs(argv) {
  const opts = {
    wasmDir: join(REPO_ROOT, "ui/public/wasm"),
    cliPath: join(REPO_ROOT, "target/release/rustata-cli"),
    outDir: join(REPO_ROOT, "target"),
    allowDirty: false,
    reps: 3,
  };
  for (let i = 2; i < argv.length; i += 1) {
    const a = argv[i];
    if (a === "--wasm-dir") opts.wasmDir = resolve(argv[++i]);
    else if (a === "--cli") opts.cliPath = resolve(argv[++i]);
    else if (a === "--out-dir") opts.outDir = resolve(argv[++i]);
    else if (a === "--reps") opts.reps = Number(argv[++i]);
    else if (a === "--allow-dirty") opts.allowDirty = true;
    else if (a === "-h" || a === "--help") {
      console.log(
        "Usage: node scripts/bench-wasm-3way.mjs [--wasm-dir DIR] [--cli PATH] [--out-dir DIR] [--reps N] [--allow-dirty]",
      );
      process.exit(0);
    } else {
      throw new Error(`Unknown option: ${a}`);
    }
  }
  return opts;
}

function sha256File(path) {
  const h = createHash("sha256");
  h.update(readFileSync(path));
  return h.digest("hex");
}

function median(values) {
  const sorted = [...values].sort((a, b) => a - b);
  const mid = Math.floor(sorted.length / 2);
  return sorted.length % 2 === 1
    ? sorted[mid]
    : (sorted[mid - 1] + sorted[mid]) / 2;
}

const WORKLOADS = [
  {
    id: "ols_margins",
    name: "OLS + Robust SE + Margins (N = 2,000)",
    setup: `
clear all
set obs 2000
gen double weight = 1.8 + 2.4 * (mod(_n * 37, 997) / 997)
gen byte foreign = mod(_n, 3) == 0
gen double engine = 1.2 + 0.55 * weight + 0.35 * sin(_n * 0.13)
gen double mpg = 41.0 - 5.2 * weight + 2.8 * foreign - 1.1 * engine + 2.2 * cos(_n * 0.17)
`,
    timed: `
quietly regress mpg weight engine i.foreign, vce(robust)
quietly margins foreign, at(weight=(2 3 4))
`,
    probe: `matrix __mt = r(table)\ndisplay "PROBE=" %20.12e (_b[weight] + __mt[1,1])`,
  },
  {
    id: "reghdfe_50k",
    name: "2-Way FE Panel reghdfe + Cluster SE (N = 50,000, 500x100)",
    setup: `
clear all
set obs 50000
gen int id = ceil(_n / 100)
gen int yr = mod(_n - 1, 100) + 1
gen double x1 = sin(_n * 0.017) + 0.3 * cos(_n * 0.071)
gen double x2 = cos(_n * 0.029) + 0.3 * sin(id)
gen double y = 1.5 * x1 - 0.7 * x2 + sin(id) + 0.05 * yr + 0.8 * sin(_n * 0.113)
`,
    timed: `
quietly reghdfe y x1 x2, absorb(id yr) vce(cluster id)
`,
    probe: `display "PROBE=" %20.12e (_b[x1] + _se[x1])`,
  },
  {
    id: "reghdfe_250k",
    name: "Large 2-Way FE Panel reghdfe + Cluster SE (N = 250,000, 2500x100)",
    setup: `
clear all
set obs 250000
gen int id = ceil(_n / 100)
gen int yr = mod(_n - 1, 100) + 1
gen double x1 = sin(_n * 0.013) + 0.4 * cos(_n * 0.053)
gen double x2 = cos(_n * 0.031) + 0.25 * cos(id)
gen double y = 2.0 * x1 - 0.4 * x2 + cos(id) + 0.02 * yr + 0.9 * cos(_n * 0.097)
`,
    timed: `
quietly reghdfe y x1 x2, absorb(id yr) vce(cluster id)
`,
    probe: `display "PROBE=" %20.12e (_b[x1] + _se[x1])`,
  },
  {
    id: "ivreghdfe_20k",
    name: "High-Dim FE 2SLS ivreghdfe + Cluster SE (N = 20,000, 400x50)",
    setup: `
clear all
set obs 20000
gen int firm = ceil(_n / 50)
gen int yr = mod(_n - 1, 50) + 1
gen double u = sin(_n * 0.041)
gen double z = cos(_n * 0.023)
gen double xctrl = sin(_n * 0.067)
gen double xend = 0.85 * z + 0.6 * u + 0.2 * sin(firm) + 0.5 * cos(_n * 0.089)
gen double y = 2.0 * xend - 0.5 * xctrl + sin(firm) + 0.03 * yr + 0.8 * u + 0.7 * sin(_n * 0.131)
`,
    timed: `
quietly ivreghdfe y xctrl (xend = z), absorb(firm yr) cluster(firm)
`,
    probe: `display "PROBE=" %20.12e (_b[xend] + _se[xend])`,
  },
  {
    id: "mata_mc_1000",
    name: "Mata Monte Carlo 1,000x OLS (N = 200, k = 6)",
    setup: `
clear all
`,
    timed: `
mata:
acc = 0
idx = (1::200)
beta_true = (1 \\ 0.5 \\ -0.25 \\ 0.75 \\ -0.1 \\ 0.3)
X0 = J(200, 1, 1), sin(idx * 0.11), cos(idx * 0.17), sin(idx * 0.23), cos(idx * 0.29), sin(idx * 0.37)
for (r = 1; r <= 1000; r++) {
    y = X0 * beta_true + 0.5 * cos(idx * 0.19 :+ r * 0.01)
    b = qrsolve(X0, y)
    acc = acc + b[2]
}
st_numscalar("__mc_mean", acc / 1000)
end
`,
    probe: `display "PROBE=" %20.12e (scalar(__mc_mean))`,
  },
  {
    id: "vfs_excel_2k",
    name: "VFS + Excel Round-Trip (export excel + import excel, N = 2,000)",
    setup: `
clear all
set obs 2000
gen int id = _n
gen double x = sin(_n / 10)
gen double y = 1.5 + 2.25 * x
`,
    timed: `
quietly export excel using "bench_out.xlsx", firstrow(variables) replace
preserve
quietly import excel using "bench_out.xlsx", firstrow clear
quietly summarize y, meanonly
scalar __xls_sum = r(sum)
restore
`,
    probe: `display "PROBE=" %20.12e (scalar(__xls_sum))`,
  },
];

function buildBenchmarkDo(workload, reps, sscPlusDir, metricsFile = null) {
  const lines = ["clear all", "set more off"];
  if (sscPlusDir) {
    lines.push(`adopath ++ "${sscPlusDir}"`);
  }
  lines.push(workload.setup.trim());
  if (metricsFile) {
    lines.push(`file open __bmfh using "${metricsFile}", write replace`);
  }
  // 1 warm-up rep, then capture the numeric parity probe while both e() and r() are fresh
  // (before `timer list 1` overwrites r() returns).
  lines.push(workload.timed.trim());
  if (metricsFile) {
    const probeLine = workload.probe
      .trim()
      .replace(/display\s+"PROBE="\s+/g, `file write __bmfh "PROBE=" `)
      .replace(/$/m, "");
    const parts = probeLine.split("\n");
    const last = parts[parts.length - 1] + " _n";
    parts[parts.length - 1] = last;
    lines.push(parts.join("\n"));
  } else {
    lines.push(workload.probe.trim());
  }
  // `reps` timed reps using Stata's native high-res timer
  for (let r = 1; r <= reps; r += 1) {
    lines.push("timer clear 1");
    lines.push("timer on 1");
    lines.push(workload.timed.trim());
    lines.push("timer off 1");
    lines.push("quietly timer list 1");
    if (metricsFile) {
      lines.push(`file write __bmfh "REP_${r}_MS=" %18.6f (r(t1) * 1000) _n`);
    } else {
      lines.push(`display "REP_${r}_MS=" %18.6f (r(t1) * 1000)`);
    }
  }
  if (metricsFile) {
    lines.push("file close __bmfh");
  }
  return lines.join("\n") + "\n";
}

function parseRunOutput(text, reps, label) {
  const times = [];
  for (let r = 1; r <= reps; r += 1) {
    const m = text.match(new RegExp(`REP_${r}_MS=\\s*([+-]?[0-9.eE+-]+)`));
    if (!m) {
      throw new Error(`${label}: missing REP_${r}_MS marker in benchmark metrics`);
    }
    times.push(Number(m[1]));
  }
  const pm = text.match(/PROBE=\s*([+-]?[0-9.eE+-]+)/);
  if (!pm) {
    throw new Error(`${label}: missing PROBE marker in benchmark metrics`);
  }
  const probe = Number(pm[1]);
  if (!Number.isFinite(probe)) {
    throw new Error(`${label}: non-finite PROBE (${pm[1]}) in benchmark metrics`);
  }
  return {
    timesMs: times,
    medianMs: median(times),
    probe,
  };
}

function runNative(cliPath, script, reps, label) {
  const dir = mkdtempSync(join(tmpdir(), "rustata-bench-native-"));
  try {
    const doPath = join(dir, "bench.do");
    writeFileSync(doPath, script, "utf8");
    const stdout = execFileSync(cliPath, ["run", "--threads", "1", doPath], {
      cwd: dir,
      env: { ...process.env, RUSTATA_THREADS: "1", HOME: dir, XDG_DATA_HOME: dir },
      encoding: "utf8",
      maxBuffer: 16 * 1024 * 1024,
    });
    return parseRunOutput(stdout, reps, label);
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
}

function runStata(script, reps, label) {
  const dir = mkdtempSync(join(tmpdir(), "rustata-bench-stata-"));
  try {
    const doPath = join(dir, "bench.do");
    const metricsPath = join(dir, "bench_metrics.txt");
    writeFileSync(doPath, script, "utf8");
    execFileSync("stata-se", ["-q", "-b", "do", "bench.do"], {
      cwd: dir,
      env: { ...process.env, STATATMP: dir },
      stdio: "pipe",
      maxBuffer: 16 * 1024 * 1024,
    });
    // Clean-room rule: NEVER read raw Stata `.log` files; read ONLY the structured scalar metrics
    // written explicitly by our benchmark harness to `bench_metrics.txt`.
    if (!existsSync(metricsPath)) {
      throw new Error(`${label}: stata-se did not produce bench_metrics.txt`);
    }
    const metricsText = readFileSync(metricsPath, "utf8");
    return parseRunOutput(metricsText, reps, label);
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
}

function runWasm(WasmWorkbench, script, reps, label) {
  const wb = new WasmWorkbench(null);
  wb.upload_file("bench.do", new TextEncoder().encode(script));
  const req = JSON.stringify({
    jsonrpc: "2.0",
    id: 1,
    method: "session.run_file",
    params: { path: "bench.do" },
  });
  const resp = JSON.parse(wb.handle_request(req));
  if (!resp.result || resp.result.ok !== true) {
    throw new Error(`${label} WASM failed: ${JSON.stringify(resp)}`);
  }
  return parseRunOutput(resp.result.output || "", reps, label);
}

function benchmarkDeltaSnapshot(WasmWorkbench) {
  const wb = new WasmWorkbench(null);
  const bigBytes = new Uint8Array(2 * 1024 * 1024).fill(65);
  wb.upload_file("uploaded_2mb.bin", bigBytes);
  wb.mark_workspace_path_clean("uploaded_2mb.bin");
  wb.upload_file("tiny_out.csv", new TextEncoder().encode("a,b\n1,2\n"));

  const t0 = performance.now();
  const delta = JSON.parse(wb.peek_workspace_delta_meta());
  let deltaBytes = 0;
  for (const item of delta.upserted) {
    deltaBytes += wb.download_file(item.path).length;
  }
  wb.ack_workspace_delta(delta.revision);
  const deltaMs = performance.now() - t0;

  const t1 = performance.now();
  const fullList = JSON.parse(wb.list_workspace_files());
  let fullBytes = 0;
  for (const item of fullList) {
    fullBytes += wb.download_file(item.path).length;
  }
  const fullMs = performance.now() - t1;

  return {
    uploadedBytes: bigBytes.length,
    deltaTransferredBytes: deltaBytes,
    fullTransferredBytes: fullBytes,
    deltaMs: Number(deltaMs.toFixed(3)),
    fullMs: Number(fullMs.toFixed(3)),
  };
}

async function main() {
  const opts = parseArgs(process.argv);
  const metaPath = join(opts.wasmDir, "wasm-build-meta.json");
  const jsPath = join(opts.wasmDir, "rustata_wasm.js");
  const wasmPath = join(opts.wasmDir, "rustata_wasm_bg.wasm");

  for (const p of [metaPath, jsPath, wasmPath, opts.cliPath]) {
    if (!existsSync(p)) {
      throw new Error(`Missing required artifact: ${p}`);
    }
  }

  const meta = JSON.parse(readFileSync(metaPath, "utf8"));
  const headSha = execFileSync("git", ["-C", REPO_ROOT, "rev-parse", "HEAD"], {
    encoding: "utf8",
  }).trim();
  const actualWasmSha = sha256File(wasmPath);
  const actualCliSha = sha256File(opts.cliPath);

  if (actualWasmSha !== meta.wasm_sha256) {
    throw new Error(
      `WASM SHA-256 mismatch: file=${actualWasmSha} != meta=${meta.wasm_sha256}`,
    );
  }
  if (!opts.allowDirty) {
    if (meta.dirty_engine_files !== 0) {
      throw new Error(
        `Refusing benchmark on dirty engine build (dirty_engine_files=${meta.dirty_engine_files}); commit first or pass --allow-dirty`,
      );
    }
    if (meta.git_sha !== headSha) {
      throw new Error(
        `Stale WASM build: meta.git_sha=${meta.git_sha} != HEAD=${headSha}; re-run scripts/build-wasm.sh`,
      );
    }
  }

  const wasmMod = await import(pathToFileURL(jsPath).href);
  const wasmBytes = readFileSync(wasmPath);
  if (typeof wasmMod.initSync === "function") {
    wasmMod.initSync({ module: wasmBytes });
  } else {
    await wasmMod.default({ module_or_path: wasmBytes });
  }
  const { WasmWorkbench } = wasmMod;

  const sscPlus = join(process.env.HOME || "", "ado/plus");
  const sscPlusOpt = existsSync(sscPlus) ? sscPlus : null;

  const results = [];
  for (const w of WORKLOADS) {
    console.log(`Running ${w.id}: ${w.name}...`);
    const scriptWasm = buildBenchmarkDo(w, opts.reps, null, null);
    const scriptNative = buildBenchmarkDo(w, opts.reps, null, null);
    const scriptStata = buildBenchmarkDo(w, opts.reps, sscPlusOpt, "bench_metrics.txt");

    const wasmRes = runWasm(WasmWorkbench, scriptWasm, opts.reps, `${w.id}/wasm`);
    const nativeRes = runNative(opts.cliPath, scriptNative, opts.reps, `${w.id}/native`);
    const stataRes = runStata(scriptStata, opts.reps, `${w.id}/stata`);

    const diffWasmNative = Math.abs(wasmRes.probe - nativeRes.probe);
    const diffWasmStata = Math.abs(wasmRes.probe - stataRes.probe);
    const denom = Math.max(1, Math.abs(stataRes.probe));
    const relWasmNative = diffWasmNative / denom;
    const relWasmStata = diffWasmStata / denom;
    if (relWasmNative > 1e-11 || relWasmStata > 1e-10) {
      throw new Error(
        `${w.id}: parity check failed (wasm=${wasmRes.probe}, native=${nativeRes.probe}, stata=${stataRes.probe})`,
      );
    }

    results.push({
      id: w.id,
      name: w.name,
      wasmMs: wasmRes.medianMs,
      nativeMs: nativeRes.medianMs,
      stataMs: stataRes.medianMs,
      wasmVsStata: stataRes.medianMs / wasmRes.medianMs,
      wasmOverNative: wasmRes.medianMs / nativeRes.medianMs,
      nativeVsStata: stataRes.medianMs / nativeRes.medianMs,
      probeWasm: wasmRes.probe,
      probeNative: nativeRes.probe,
      probeStata: stataRes.probe,
      relDiffWasmNative: relWasmNative,
      relDiffWasmStata: relWasmStata,
      rawReps: {
        wasm: wasmRes.timesMs,
        native: nativeRes.timesMs,
        stata: stataRes.timesMs,
      },
    });
  }

  const deltaSnap = benchmarkDeltaSnapshot(WasmWorkbench);

  const report = {
    schemaVersion: 1,
    generatedAtUtc: new Date().toISOString(),
    gitHead: headSha,
    nodeVersion: process.version,
    reps: opts.reps,
    wasmMeta: meta,
    verifiedDigests: {
      wasmSha256: actualWasmSha,
      cliSha256: actualCliSha,
    },
    deltaSnapshotCheck: deltaSnap,
    workloads: results,
  };

  mkdirSync(opts.outDir, { recursive: true });
  const jsonPath = join(opts.outDir, "wasm-3way-benchmark.json");
  const mdPath = join(opts.outDir, "wasm-3way-benchmark.md");
  writeFileSync(jsonPath, JSON.stringify(report, null, 2) + "\n", "utf8");

  const mb = (b) => `${(b / (1024 * 1024)).toFixed(2)} MiB`;
  const md = [
    "# Rustata 3-Way Benchmark: WASM (+simd128, Node V8) vs Native Rustata (`threads=1`) vs StataNow/SE 19.5",
    "",
    `- **Git HEAD:** \`${headSha}\` (\`dirty_engine_files=${meta.dirty_engine_files}\`)`,
    `- **WASM artifact:** \`rustata_wasm_bg.wasm\` SHA-256 \`${actualWasmSha}\``,
    `- **WASM bundle size:** raw \`${mb(meta.raw_bytes)}\` (\`${meta.raw_bytes.toLocaleString()} B\`) | gzip -9 \`${mb(meta.gzip_bytes)}\` | brotli -q 11 \`${mb(meta.brotli_bytes)}\` | JS glue \`${meta.js_glue_bytes.toLocaleString()} B\``,
    `- **Native CLI:** \`target/release/rustata-cli\` SHA-256 \`${actualCliSha}\``,
    `- **Runtime:** Node \`${process.version}\` (\`wasm32-unknown-unknown +simd128\`), median of ${opts.reps} timed reps after 1 warm-up (\`timer on/off 1\`, excluding startup)`,
    `- **Delta snapshot check (2 MiB untouched upload + 8 B dirty CSV):** delta transferred \`${deltaSnap.deltaTransferredBytes} B\` in \`${deltaSnap.deltaMs} ms\` vs full \`${deltaSnap.fullTransferredBytes.toLocaleString()} B\` in \`${deltaSnap.fullMs} ms\``,
    "",
    "| Workload | WASM (+simd128, ms) | Native Rustata (ms) | StataNow/SE 19.5 (ms) | WASM vs Stata | WASM / Native | Rel Diff (WASM vs Native / Stata) |",
    "|---|---:|---:|---:|---:|---:|---:|",
    ...results.map(
      (r) =>
        `| ${r.name} | ${r.wasmMs.toFixed(1)} | ${r.nativeMs.toFixed(1)} | ${r.stataMs.toFixed(1)} | **${r.wasmVsStata.toFixed(2)}×** | ${r.wasmOverNative.toFixed(2)}× | \`${r.relDiffWasmNative.toExponential(2)}\` / \`${r.relDiffWasmStata.toExponential(2)}\` |`,
    ),
    "",
  ].join("\n");
  writeFileSync(mdPath, md, "utf8");
  console.log("\n" + md);
  console.log(`Wrote ${jsonPath} and ${mdPath}`);
}

main().catch((err) => {
  console.error("bench-wasm-3way error:", err);
  process.exit(1);
});
