#!/usr/bin/env node
/**
 * Cross-Target Numeric Serialization & ULP Policy Verifier.
 *
 * Executes identical Stata/Mata workloads on BOTH:
 *   1. Native x86_64 (`target/release/rustata-cli --threads 1`)
 *   2. Browser WASM (`ui/public/wasm/rustata_wasm_bg.wasm`, `wasm32-unknown-unknown +simd128`)
 *
 * Enforces the tiered policy documented in `docs/adr/2026-12-13-cross-target-numeric-policy.md`:
 *   - Tier 0 (Exact IEEE-754 ops, parsing, .dta & CSV serialization): 0 ULP & byte-identical CSV/DTA
 *   - Tier 1 (Transcendentals & RNG transforms, glibc libm vs wasm32 libm): <= 4 ULP
 *   - Tier 2 (Estimators & linear algebra, FMA vs non-FMA): rtol <= 1e-12, atol <= 1e-12
 *   - Tutorial 1 (`01_ols_margins.do` -> `synthetic_auto.csv`): numeric CSV cells within Tier 1 ULP bound
 */

import { execFileSync } from "node:child_process";
import { createHash } from "node:crypto";
import { existsSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { pathToFileURL } from "node:url";

const REPO_ROOT = resolve(new URL("..", import.meta.url).pathname);
const WASM_DIR = join(REPO_ROOT, "ui/public/wasm");
const CLI_PATH = join(REPO_ROOT, "target/release/rustata-cli");

function sha256(buf) {
  return createHash("sha256").update(buf).digest("hex");
}

const f64Buf = new ArrayBuffer(8);
const f64View = new Float64Array(f64Buf);
const u64View = new BigUint64Array(f64Buf);

function f64ToOrderedUint64(x) {
  f64View[0] = x === 0 ? 0 : x; // canonicalize -0.0 == +0.0
  const bits = u64View[0];
  const signMask = 1n << 63n;
  const magMask = signMask - 1n;
  return (bits & signMask) !== 0n ? signMask - (bits & magMask) : signMask + bits;
}

function ulpDistance(a, b) {
  if (Object.is(a, b) || (a === 0 && b === 0)) return 0n;
  if (!Number.isFinite(a) || !Number.isFinite(b)) return 1n << 62n;
  const oa = f64ToOrderedUint64(a);
  const ob = f64ToOrderedUint64(b);
  return oa >= ob ? oa - ob : ob - oa;
}

function runNative(script, outputFiles) {
  const dir = mkdtempSync(join(tmpdir(), "rustata-numpol-native-"));
  try {
    writeFileSync(join(dir, "test.do"), script, "utf8");
    const stdout = execFileSync(CLI_PATH, ["run", "--threads", "1", "test.do"], {
      cwd: dir,
      env: { ...process.env, RUSTATA_THREADS: "1", HOME: dir, XDG_DATA_HOME: dir },
      encoding: "utf8",
      maxBuffer: 16 * 1024 * 1024,
    });
    const files = {};
    for (const f of outputFiles) {
      files[f] = readFileSync(join(dir, f));
    }
    return { stdout, files };
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
}

function runWasm(WasmWorkbench, script, outputFiles) {
  const wb = new WasmWorkbench(null);
  wb.upload_file("test.do", new TextEncoder().encode(script));
  const resp = JSON.parse(
    wb.handle_request(
      JSON.stringify({
        jsonrpc: "2.0",
        id: 1,
        method: "session.run_file",
        params: { path: "test.do" },
      }),
    ),
  );
  if (!resp.result || resp.result.ok !== true) {
    throw new Error(`WASM execution failed: ${JSON.stringify(resp)}`);
  }
  const files = {};
  for (const f of outputFiles) {
    files[f] = Buffer.from(wb.download_file(f));
  }
  return { stdout: resp.result.output || "", files };
}

function compareCsvNumeric(nativeBuf, wasmBuf, maxUlp, maxRtol, maxAtol) {
  const nLines = nativeBuf.toString("utf8").trim().split(/\r?\n/);
  const wLines = wasmBuf.toString("utf8").trim().split(/\r?\n/);
  if (nLines.length !== wLines.length) {
    throw new Error(`CSV row count mismatch: native=${nLines.length} wasm=${wLines.length}`);
  }
  if (nLines[0] !== wLines[0]) {
    throw new Error(`CSV header mismatch: native=${nLines[0]} wasm=${wLines[0]}`);
  }
  let cells = 0;
  let exactCells = 0;
  let differingCells = 0;
  let observedMaxUlp = 0n;
  let observedMaxRel = 0;
  let sampleDiff = null;

  for (let r = 1; r < nLines.length; r += 1) {
    const nc = nLines[r].split(",");
    const wc = wLines[r].split(",");
    if (nc.length !== wc.length) {
      throw new Error(`CSV col count mismatch at row ${r}`);
    }
    for (let c = 0; c < nc.length; c += 1) {
      cells += 1;
      if (nc[c] === wc[c]) {
        exactCells += 1;
        continue;
      }
      differingCells += 1;
      if (nc[c].trim() === "" || wc[c].trim() === "") {
        throw new Error(
          `Empty/missing vs value mismatch at row ${r} col ${c}: native="${nc[c]}" wasm="${wc[c]}"`,
        );
      }
      const nv = Number(nc[c]);
      const wv = Number(wc[c]);
      if (!Number.isFinite(nv) || !Number.isFinite(wv)) {
        throw new Error(`Non-numeric mismatch at row ${r} col ${c}: native="${nc[c]}" wasm="${wc[c]}"`);
      }
      const ulp = ulpDistance(nv, wv);
      const absDiff = Math.abs(nv - wv);
      const relDiff = absDiff / Math.max(1, Math.abs(nv), Math.abs(wv));
      if (ulp > observedMaxUlp) observedMaxUlp = ulp;
      if (relDiff > observedMaxRel) observedMaxRel = relDiff;
      if (!sampleDiff) {
        sampleDiff = { row: r, col: c, native: nc[c], wasm: wc[c], ulp: ulp.toString(), relDiff };
      }
      const ulpOk = maxUlp !== null && ulp <= BigInt(maxUlp);
      const tolOk =
        maxRtol !== null &&
        absDiff <= Math.max(maxAtol ?? 0, maxRtol * Math.max(Math.abs(nv), Math.abs(wv)));
      if (!ulpOk && !tolOk) {
        throw new Error(
          `CSV cell (${r},${c}) exceeded policy: native=${nc[c]} wasm=${wc[c]} ulp=${ulp} rel=${relDiff}`,
        );
      }
    }
  }
  return {
    byteIdentical: Buffer.compare(nativeBuf, wasmBuf) === 0,
    cells,
    exactCells,
    differingCells,
    observedMaxUlp: observedMaxUlp.toString(),
    observedMaxRel,
    sampleDiff,
  };
}

async function main() {
  const jsPath = join(WASM_DIR, "rustata_wasm.js");
  const wasmPath = join(WASM_DIR, "rustata_wasm_bg.wasm");
  for (const p of [jsPath, wasmPath, CLI_PATH]) {
    if (!existsSync(p)) {
      throw new Error(`Missing required artifact: ${p} (run scripts/build-wasm.sh and cargo build --release -p rustata-cli)`);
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

  // --- Tier 0: Exact IEEE-754 ops, parsing, .dta binary & CSV serialization (MUST be 0 ULP & byte-identical) ---
  const tier0Script = `
clear all
set obs 200
gen long id = _n
gen double a = (_n - 100.5) / 8
gen double b = (_n * 3 - 17) / 16
gen double arith = (a * b + a / (b + 100.25) - sqrt(_n))
gen double negzero = cond(_n == 1, -0.0, arith)
gen double big_exact = 999999999999999
gen double big_sci = 1e15 + _n
gen double small_val = 1e-12 * _n
replace arith = . in 5
replace arith = .a in 6
export delimited using "tier0.csv", replace
save "tier0.dta", replace
import delimited using "tier0.csv", asdouble clear
export delimited using "tier0_roundtrip.csv", replace
local m1 = 1/3
local m2 = -0.0
local m3 = 1e-6
local m4 = 1e20
display "MACROS=" "\`m1'|\`m2'|\`m3'|\`m4'"
`;
  const t0N = runNative(tier0Script, ["tier0.csv", "tier0.dta", "tier0_roundtrip.csv"]);
  const t0W = runWasm(WasmWorkbench, tier0Script, ["tier0.csv", "tier0.dta", "tier0_roundtrip.csv"]);
  const t0Csv = compareCsvNumeric(t0N.files["tier0.csv"], t0W.files["tier0.csv"], 0, 0, 0);
  const t0Rt = compareCsvNumeric(t0N.files["tier0_roundtrip.csv"], t0W.files["tier0_roundtrip.csv"], 0, 0, 0);
  const t0LosslessN = compareCsvNumeric(t0N.files["tier0.csv"], t0N.files["tier0_roundtrip.csv"], 0, 0, 0);
  const t0LosslessW = compareCsvNumeric(t0W.files["tier0.csv"], t0W.files["tier0_roundtrip.csv"], 0, 0, 0);
  if (!t0Csv.byteIdentical || !t0Rt.byteIdentical) {
    throw new Error("Tier 0 CSV failed byte-for-byte cross-target identity!");
  }
  if (!t0LosslessN.byteIdentical || !t0LosslessW.byteIdentical) {
    throw new Error("Tier 0 CSV failed lossless asdouble round-trip identity!");
  }
  // Sanity-check cross-zero ULP distance calculation (two adjacent subnormals around zero => 2 ULP).
  if (ulpDistance(-5e-324, 5e-324) !== 2n) {
    throw new Error(`cross-zero ULP self-check failed: got ${ulpDistance(-5e-324, 5e-324)}`);
  }
  if (Buffer.compare(t0N.files["tier0.dta"], t0W.files["tier0.dta"]) !== 0) {
    throw new Error("Tier 0 .dta failed byte-for-byte identity!");
  }
  const mN = t0N.stdout.match(/MACROS=([^\r\n]+)/);
  const mW = t0W.stdout.match(/MACROS=([^\r\n]+)/);
  if (!mN || !mW || mN[1] !== mW[1]) {
    throw new Error(`Tier 0 macro formatting mismatch: native=${mN?.[1]} wasm=${mW?.[1]}`);
  }
  console.log(
    `[PASS] Tier 0 (exact IEEE-754 + CSV + .dta + roundtrip + macros): byte-identical (${t0Csv.cells} cells, 0 ULP, macros="${mN[1]}", dta sha256=${sha256(t0N.files["tier0.dta"]).slice(0, 12)})`,
  );

  // --- Tier 1: Transcendentals & RNG transforms (<= 4 ULP between glibc libm and wasm32 libm) ---
  const tier1Script = `
clear all
set seed 202601
set obs 240
gen double t = (_n - 120.5) / 17.3
gen double v_sin = sin(t)
gen double v_cos = cos(t)
gen double v_exp = exp(t / 5)
gen double v_ln  = ln(_n * 0.37 + 0.01)
gen double v_pow = (_n * 0.13)^1.73
gen double v_norm = normal(t / 3)
gen double v_invn = invnormal((_n - 0.5) / 240)
gen double v_rnor = rnormal(0, 1)
export delimited using "tier1.csv", replace
`;
  const t1N = runNative(tier1Script, ["tier1.csv"]);
  const t1W = runWasm(WasmWorkbench, tier1Script, ["tier1.csv"]);
  const t1Res = compareCsvNumeric(t1N.files["tier1.csv"], t1W.files["tier1.csv"], 4, null, null);
  console.log(
    `[PASS] Tier 1 (transcendentals + rnormal, ${t1Res.cells} cells): exact=${t1Res.exactCells} diff=${t1Res.differingCells} max_ulp=${t1Res.observedMaxUlp} max_rel=${t1Res.observedMaxRel.toExponential(2)}` +
      (t1Res.sampleDiff ? ` sample=${JSON.stringify(t1Res.sampleDiff)}` : ""),
  );

  // --- Tutorial 1 exact reproduction (`01_ols_margins.do` -> `synthetic_auto.csv`) ---
  const tut1Script = `
clear all
set seed 202601
set obs 240
gen double weight = 1.8 + 2.4 * runiform()
gen byte   foreign = runiform() < 0.35
gen double engine = 1.2 + 0.55 * weight + rnormal(0, 0.35)
gen double mpg = 41.0 - 5.2 * weight + 2.8 * foreign - 1.1 * engine + rnormal(0, 2.2)
export delimited mpg weight engine foreign using "synthetic_auto.csv", replace
`;
  const tutN = runNative(tut1Script, ["synthetic_auto.csv"]);
  const tutW = runWasm(WasmWorkbench, tut1Script, ["synthetic_auto.csv"]);
  const tutRes = compareCsvNumeric(
    tutN.files["synthetic_auto.csv"],
    tutW.files["synthetic_auto.csv"],
    4,
    null,
    null,
  );
  console.log(
    `[PASS] Tutorial 1 synthetic_auto.csv (${tutRes.cells} cells): byte_identical=${tutRes.byteIdentical} diff=${tutRes.differingCells} max_ulp=${tutRes.observedMaxUlp} max_rel=${tutRes.observedMaxRel.toExponential(2)}` +
      (tutRes.sampleDiff ? ` sample=${JSON.stringify(tutRes.sampleDiff)}` : ""),
  );

  // --- Tier 2: Estimators & linear algebra (rtol <= 1e-12, atol <= 1e-12) ---
  const tier2Script = `
clear all
set obs 1000
gen int g = ceil(_n / 20)
gen int t = mod(_n - 1, 20) + 1
gen double z = cos(_n * 0.03)
gen double x1 = 0.7 * z + 0.5 * sin(_n * 0.07)
gen double x2 = cos(_n * 0.11) + 0.2 * sin(g)
gen double y = 2.0 + 1.5 * x1 - 0.8 * x2 + 0.4 * sin(g) + 0.05 * t + 0.6 * cos(_n * 0.17)
gen byte d = (y > 2.2)

quietly regress y x1 x2, vce(robust)
scalar b_ols = _b[x1]
scalar se_ols = _se[x1]

quietly reghdfe y x1 x2, absorb(g t) vce(cluster g)
scalar b_fe = _b[x1]
scalar se_fe = _se[x1]

quietly ivreghdfe y x2 (x1 = z), absorb(g t) cluster(g)
scalar b_iv = _b[x1]
scalar se_iv = _se[x1]

quietly logit d x1 x2
scalar b_logit = _b[x1]
scalar se_logit = _se[x1]

clear
set obs 8
gen str16 metric = ""
gen double val = .
replace metric = "b_ols"    in 1
replace val = scalar(b_ols) in 1
replace metric = "se_ols"   in 2
replace val = scalar(se_ols) in 2
replace metric = "b_fe"     in 3
replace val = scalar(b_fe)  in 3
replace metric = "se_fe"    in 4
replace val = scalar(se_fe) in 4
replace metric = "b_iv"     in 5
replace val = scalar(b_iv)  in 5
replace metric = "se_iv"    in 6
replace val = scalar(se_iv) in 6
replace metric = "b_logit"  in 7
replace val = scalar(b_logit) in 7
replace metric = "se_logit" in 8
replace val = scalar(se_logit) in 8
export delimited using "tier2_est.csv", replace
`;
  const t2N = runNative(tier2Script, ["tier2_est.csv"]);
  const t2W = runWasm(WasmWorkbench, tier2Script, ["tier2_est.csv"]);
  const t2Res = compareCsvNumeric(
    t2N.files["tier2_est.csv"],
    t2W.files["tier2_est.csv"],
    null,
    1e-12,
    1e-12,
  );
  console.log(
    `[PASS] Tier 2 (OLS/reghdfe/ivreghdfe/logit, ${t2Res.cells} cells): exact=${t2Res.exactCells} diff=${t2Res.differingCells} max_ulp=${t2Res.observedMaxUlp} max_rel=${t2Res.observedMaxRel.toExponential(2)}` +
      (t2Res.sampleDiff ? ` sample=${JSON.stringify(t2Res.sampleDiff)}` : ""),
  );

  console.log("\nALL CROSS-TARGET NUMERIC POLICY TIERS PASSED (native x86_64 vs wasm32-unknown-unknown +simd128).");
}

main().catch((err) => {
  console.error("verify-cross-target-numeric-policy FAILED:", err);
  process.exit(1);
});
