#!/usr/bin/env node
/**
 * Tier-2 Node.js WebAssembly (+simd128) Mata bit-identity & stack-depth probe.
 *
 * Loads the built `crates/rustata-wasm` bundle (`ui/public/wasm`), executes a deterministic
 * Mata numerical/missing/SIMD-boundary/linalg/struct/RNG suite inside `WasmWorkbench`, extracts
 * raw IEEE 754 64-bit words from the saved DTA 118 `<data>...</data>` section, cross-checks
 * every single cell `to_bits()` against native `rustata-cli` (both `opt` and `ref` kernels),
 * compares `exp()`, `ln()` and `ln1p()` of long vectors with those of single numbers, checks
 * recoverable `r(3900)` OOM behavior on wasm32 (`panic = "abort"`), and probes the maximum Mata
 * recursion depth achievable on stacker-free `wasm32-unknown-unknown`.
 *
 * Usage:
 *   node scripts/test-wasm-mata.mjs [--wasm-dir <dir>] [--native-cli <path>] [--require-depth-200] [--json]
 */

import crypto from "node:crypto";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { spawnSync } from "node:child_process";
import { fileURLToPath, pathToFileURL } from "node:url";

const __dirname = path.dirname(fileURLToPath(import.meta.url));
const REPO_ROOT = path.resolve(__dirname, "..");

function parseArgs(argv) {
  const opts = {
    wasmDir: path.join(REPO_ROOT, "ui", "public", "wasm"),
    nativeCli: path.join(REPO_ROOT, "target", "release", "rustata-cli"),
    requireDepth200: false,
    json: false,
  };
  for (let i = 0; i < argv.length; i++) {
    const arg = argv[i];
    if (arg === "--wasm-dir") {
      opts.wasmDir = path.resolve(argv[++i]);
    } else if (arg === "--native-cli") {
      opts.nativeCli = path.resolve(argv[++i]);
    } else if (arg === "--require-depth-200") {
      opts.requireDepth200 = true;
    } else if (arg === "--json") {
      opts.json = true;
    } else if (arg === "-h" || arg === "--help") {
      console.log(
        "Usage: node scripts/test-wasm-mata.mjs [--wasm-dir <dir>] [--native-cli <path>] [--require-depth-200] [--json]"
      );
      process.exit(0);
    } else {
      throw new Error(`Unknown argument: ${arg}`);
    }
  }
  return opts;
}

/** The end of a probe: saves the bits of the column `RES` for `extractDtaDoubleBits`. */
const SAVE_BITS = `NZ = (RES :== 0) :* (atan2(J(rows(RES), 1, -1), RES) :< 0)
st_addobs(rows(RES))
idx = st_addvar("double", ("v", "nz"))
st_store(., idx, (RES, NZ))
end
save "mata_probe_bits.dta", replace
`;

/**
 * Deterministic Mata bit-identity suite. Writes every scalar/matrix output cell into a single
 * Stata `double` column `v` and saves `mata_probe_bits.dta` so every IEEE 754 bit pattern
 * (`+0.0`, `-0.0`, `.`, `.a`..`.z`, exact ulps) is preserved verbatim.
 */
const MATA_BIT_PROBE_DO = `
clear all
set seed 20261212
mata:
struct WInner {
    real scalar a
    real rowvector v
}
struct WOuter {
    struct WInner scalar inner
    real scalar b
}

real colvector push_vec(real colvector acc, real matrix M)
{
    if (rows(M) == 0 | cols(M) == 0) return(acc \\ rows(M) \\ cols(M))
    return(acc \\ rows(M) \\ cols(M) \\ vec(M))
}

real colvector run_wasm_probe()
{
    real colvector acc
    real matrix A, B, C, M17, N17, X, Z, W, S2, S3, T1, T2, Q, R
    real rowvector r17, cs, mn
    real colvector c17, rs, x1, y1
    complex rowvector p1, p2, p3, p4, p5, p6
    struct WOuter scalar o
    real scalar i, j

    acc = J(0, 1, .)

    // 1. All 27 missing codes (. and .a..z), signed zeros, overflow band, 1/0, special arithmetic.
    acc = acc \\ (0.0 \\ -0.0 \\ 1.0 \\ -1.0 \\ 1e-300 \\ 1e-16 \\ 1e16 \\ 6e307 \\ -6e307)
    acc = acc \\ (. \\ .a \\ .b \\ .c \\ .d \\ .e \\ .f \\ .g \\ .h \\ .i \\ .j \\ .k \\ .l \\ .m \\ .n \\ .o \\ .p \\ .q \\ .r \\ .s \\ .t \\ .u \\ .v \\ .w \\ .x \\ .y \\ .z)
    acc = acc \\ ((6e307 + 6e307) :* 0 \\ (6e307 + 6e307) :/ 2 \\ (6e307 + 6e307) :== .)
    acc = acc \\ (1 / 0 \\ -1 / 0 \\ 0 / 0 \\ (-0.0 + 0.0) \\ (-0.0 + (-0.0)))
    acc = acc \\ ((.a < .b) \\ (. < .a) \\ (.z > 1e300) \\ (1 + .a) \\ (-.c))

    // 1b. Missing-free multi-element (9-cell, > 1 SIMD vector) SIMD arithmetic overflow / div0 /
    // negative-sqrt / signed-zero canonicalization (forces pulp SIMD path, never scalar fallback).
    A = (6e307, -6e307, 1.0 \\ -1.0, 0.0, -0.0 \\ -4.0, 2.5, 8.988465674311579e307)
    B = (6e307, -6e307, 0.0 \\ 0.0, 0.0, 0.0 \\ 2.0, -0.5, 1e307)
    acc = push_vec(acc, A :+ B)
    acc = push_vec(acc, (A :+ B) :* 0)
    acc = push_vec(acc, A :/ B)
    acc = push_vec(acc, sqrt(A))
    acc = push_vec(acc, -A)
    acc = push_vec(acc, abs(A))

    // 2. SIMD-boundary dimensions (1,2,3,4,5,7,8,9,15,16,17,31,32,33) elementwise + broadcasts.
    M17 = J(17, 19, 0)
    N17 = J(17, 19, 0)
    for (i = 1; i <= 17; i++) {
        for (j = 1; j <= 19; j++) {
            M17[i, j] = (i * 0.375 - j * 0.25) * ((mod(i + j, 2) == 0) ? 1 : -1)
            N17[i, j] = (i * 0.125 + j * 0.5) - 3.25
        }
    }
    r17 = (1..19) :* 0.125 :- 1.0
    c17 = (1::17) :* 0.25 :- 2.0
    C = (((M17 :+ N17) :- r17) :* c17) :/ (abs(N17) :+ 1.0)
    acc = push_vec(acc, C)
    acc = push_vec(acc, sqrt(abs(C)))
    acc = push_vec(acc, -C)
    acc = push_vec(acc, (C :== 0) + 2 * (C :!= 0) + 4 * (C :< 0) + 8 * (C :<= 0) + 16 * (C :> 0) + 32 * (C :>= 0))

    // Overflow & missing propagation through elementwise ops.
    A = (6e307, -6e307, 0, .a \\ 1, -0.0, 6e307, .z \\ -1, 2, -6e307, .)
    B = (6e307, -6e307, -1, 5 \\ -1, 0.0, 6e307, 1 \\ 3, 4, -6e307, 2)
    acc = push_vec(acc, (A :+ B) :* 0)
    acc = push_vec(acc, A :* B)
    acc = push_vec(acc, A :/ B)
    acc = push_vec(acc, A :== B)
    acc = push_vec(acc, A :< B)

    // 3. matmul across tiny (2x2, 3x3, 4x4), boundary, and 17x19 * 19x15 + bitwise identities.
    acc = push_vec(acc, M17[1..2, 1..2] * N17[1..2, 1..2])
    acc = push_vec(acc, M17[1..3, 1..3] * N17[1..3, 1..3])
    acc = push_vec(acc, M17[1..4, 1..4] * N17[1..4, 1..4])
    acc = push_vec(acc, M17 * N17')
    acc = push_vec(acc, M17 * r17')
    acc = push_vec(acc, c17' * M17)
    // Bitwise identity 1: (X*b)[i] == X[i,.]*b
    x1 = M17 * r17'
    for (i = 1; i <= 17; i++) {
        acc = acc \\ (x1[i] - M17[i, .] * r17')
    }

    // 4. Transpose (1D O(1) + 2D blocked 17x19 + 33x9) and lazy-transpose expressions.
    T1 = M17'
    T2 = transposeonly(N17)
    acc = push_vec(acc, T1)
    acc = push_vec(acc, T2)
    acc = push_vec(acc, r17')
    acc = push_vec(acc, c17')
    acc = push_vec(acc, M17' * N17)
    acc = push_vec(acc, M17' * c17)
    acc = push_vec(acc, M17' * T1')
    acc = push_vec(acc, M17' :+ T1)
    acc = push_vec(acc, T1 :- M17')
    acc = push_vec(acc, mean(M17'))
    acc = push_vec(acc, colsum(M17'))
    acc = push_vec(acc, rowsum(M17'))
    acc = push_vec(acc, colsum(M17 :* N17))
    acc = push_vec(acc, J(17, 1, r17) :<= M17)
    acc = push_vec(acc, mean(J(17, 1, r17) :<= M17))
    acc = push_vec(acc, mean(M17 :< J(17, 19, 0.25)))
    acc = push_vec(acc, select(M17, M17[., 1] :> 0))
    acc = push_vec(acc, select(M17, r17 :<= 0))
    acc = push_vec(acc, (M17 :+ N17) :* (M17 :- N17))
    acc = push_vec(acc, (M17 :+ N17) :<= N17)

    // 5. Reductions, cross, crossdev (weighted + scalar X + missing rows), quad*.
    cs = colsum(C)
    rs = rowsum(C)
    mn = mean(C)
    acc = push_vec(acc, cs)
    acc = push_vec(acc, rs)
    acc = push_vec(acc, mn)
    acc = acc \\ sum(C) \\ mean(c17) \\ colsum(c17) \\ min(C) \\ max(C)
    acc = push_vec(acc, colmin(C))
    acc = push_vec(acc, colmax(C))
    acc = push_vec(acc, rowmin(C))
    acc = push_vec(acc, rowmax(C))
    acc = acc \\ quadsum(C)
    acc = push_vec(acc, quadcolsum(C))
    acc = push_vec(acc, quadrowsum(C))
    acc = push_vec(acc, quadmeanvariance(C))
    // Bitwise identities 2, 3, 4: x'y == cross(x,y), sum(x) == colsum(x), mean(X)[j] == mean(X[.,j])
    y1 = (1::17) :* (-0.375) :+ 1.5
    acc = acc \\ (c17' * y1) \\ cross(c17, y1)
    acc = acc \\ sum(c17) \\ colsum(c17)
    acc = acc \\ mn[7] \\ mean(C[., 7])

    // cross / crossdev weighted, unweighted, missing rows, scalar X
    X = M17[1..17, 1..5]
    Z = N17[1..17, 1..4]
    W = abs(c17) :+ 0.5
    acc = push_vec(acc, cross(X, X))
    acc = push_vec(acc, cross(X, Z))
    acc = push_vec(acc, cross(X, W, Z))
    acc = push_vec(acc, cross(X, 1, Z, 1))
    acc = push_vec(acc, crossdev(X, mean(X), W, Z, mean(Z)))
    acc = push_vec(acc, cross(2.5, 3.0, 4.0))
    X[5, 2] = .a
    acc = push_vec(acc, cross(X, W, Z))
    acc = push_vec(acc, quadcross(X, W, Z))

    // 6. polyroots, invsym (asymmetric upper + boundaries), cholinv, qrd/qrsolve.
    p1 = polyroots((1, 0, 1))
    p2 = polyroots((1e-280, -1e20, 1))
    p3 = polyroots((1, 2, 1))
    p4 = polyroots((1, 2, 0))
    p5 = polyroots((5))
    p6 = polyroots((1, ., 0))
    acc = push_vec(acc, Re(p1))
    acc = push_vec(acc, Im(p1))
    acc = push_vec(acc, Re(p2))
    acc = push_vec(acc, Im(p2))
    acc = push_vec(acc, Re(p3))
    acc = push_vec(acc, Im(p3))
    acc = push_vec(acc, Re(p4))
    acc = push_vec(acc, Im(p4))
    acc = push_vec(acc, Re(p5))
    acc = push_vec(acc, Re(p6))

    S2 = (4, 99 \\ 1, 3)
    S3 = (5, 77, -88 \\ 1, 4, 123 \\ 0.5, 0.25, 3)
    acc = push_vec(acc, invsym(S2))
    acc = push_vec(acc, invsym(S3))
    acc = push_vec(acc, invsym((1, 1 \\ 1, 1 + 1e-9)))
    acc = push_vec(acc, invsym((1, 1 \\ 1, 1 + 7e-10)))
    acc = push_vec(acc, cholinv(S2))
    acc = push_vec(acc, cholinv(S3))
    acc = push_vec(acc, cholinv(S2, -0.5))
    Q = .; R = .
    qrd(S3, Q, R)
    acc = push_vec(acc, R)
    acc = push_vec(acc, qrsolve(S3, (1 \\ 2 \\ 3)))

    // 7. Struct borrow-walk, tile compare, RNG mt64.
    o.inner.a = 13.5
    o.inner.v = (1.25, -2.5, 3.75)
    o.b = 4.25
    acc = acc \\ (o.inner.a + o.b + sum(o.inner.v))
    acc = push_vec(acc, mean(J(17, 19, 0.5) :<= M17))
    rseed(20261212)
    acc = push_vec(acc, runiform(4, 3))
    acc = push_vec(acc, rnormal(4, 3, 0, 1))

    return(acc)
}

RES = run_wasm_probe()
${SAVE_BITS}`;

/**
 * The browser engine computes `exp()`, `ln()` and `ln1p()` of a vector two numbers at a time, with the
 * steps of the `libm` crate, which computes a number alone. An update of that crate could part the
 * two. For each function: random numbers of ordinary and of all sizes, and the numbers where its
 * steps change, given by the upper half of their bits.
 */
const RANDOM_VALUES = 40000;
const VECTOR_FUNCTIONS = {
  exp: {
    random: [
      "(runiform(n, 1) :- 0.5) :* 3",
      "(runiform(n, 1) :- 0.5) :* 2 :^ floor(runiform(n, 1) :* 52 :- 40)",
    ],
    // 2^-28, ln(2) / 2, 3 ln(2) / 2, and where results become too large or too small
    edges: [
      0x3e300000, 0x3e300001, 0x3fd62e42, 0x3fd62e43, 0x3ff0a2b1, 0x3ff0a2b2, 0x4086232b, 0x40862e42,
      0x40874910,
    ],
  },
  ln: {
    random: [
      "runiform(n, 1) :* 2 :+ 0.5",
      "runiform(n, 1) :* 2 :^ floor(runiform(n, 1) :* 2098 :- 1074)",
    ],
    // The smallest numbers, 1, 2, and sqrt(1/2) and sqrt(2) times powers of 2
    edges: [
      0x00000001, 0x00100000, 0x0016a09e, 0x3fe6a09e, 0x3ff00000, 0x3ff6a09e, 0x40000000, 0x7fd6a09e,
      0x7fdfffff,
    ],
  },
  ln1p: {
    random: [
      "runiform(n, 1) :* 2 :- 0.9",
      "runiform(n, 1) :* 2 :^ floor(runiform(n, 1) :* 130 :- 60)",
      "-runiform(n, 1) :* 2 :^ floor(runiform(n, 1) :* 61 :- 60)",
    ],
    // 2^-53, 1 - sqrt(1/2), sqrt(2) - 1, 1, 3, and where adding 1 changes little or nothing
    edges: [
      0x3ca00000, 0x3fd2bec4, 0x3fda8279, 0x3fda827a, 0x3fefffff, 0x3ff00000, 0x40080000, 0x43400000,
      0x43500000, 0x7fdfffff,
    ],
  },
};

/** The numbers next to `edges`, with both signs, each paired with an ordinary number on either side. */
function edgeNumbers(edges) {
  const word = new DataView(new ArrayBuffer(8));
  const near = edges.flatMap((upper) =>
    [-1n, 0n, 1n, 0xffffffffn].map((step) => {
      word.setBigUint64(0, (BigInt(upper) << 32n) + step);
      return word.getFloat64(0);
    })
  );
  const numbers = [0, ...near].filter((x) => x < 8.98e307);
  return numbers.flatMap((x) => [x, 1.25, 0.75, x, -x, 0.375, 2.5, -x]);
}

/** Saves for each function the numbers, its results for the vector, and those for one at a time. */
function vectorProbe(edgesOf) {
  const parts = Object.entries(VECTOR_FUNCTIONS).map(([name, { random }]) => {
    const edges = edgesOf[name].map((x) => (Object.is(x, -0) ? "-0.0" : String(x)));
    return `
real colvector ${name}_alone(real colvector x)
{
    real colvector y
    real scalar i

    y = J(rows(x), 1, .)
    for (i = 1; i <= rows(x); i++) y[i] = ${name}(x[i])
    return(y)
}
X = ${[`(${edges.join(" \\ ")})`, ...random].join(" \\ ")}
RES = RES \\ X \\ ${name}(X) \\ ${name}_alone(X)`;
  });
  return `
clear all
set seed 20261230
mata:
n = ${RANDOM_VALUES}
RES = J(0, 1, .)${parts.join("\n")}
${SAVE_BITS}`;
}

/**
 * Extract the exact raw IEEE 754 64-bit little-endian words from a DTA 118 file's
 * `<data>...</data>` section containing two `double` variables (`v`, `nz`), where
 * `nz = (v :== 0) :* (atan2(-1, v) :< 0)` recovers the exact IEEE 754 `-0.0` sign bit
 * before Stata dataset storage (`st_store`) canonicalizes `-0.0` to `+0.0`.
 */
function extractDtaDoubleBits(dtaBytes) {
  const buf = Buffer.from(dtaBytes);
  const startTag = Buffer.from("<data>");
  const endTag = Buffer.from("</data>");
  const startIdx = buf.indexOf(startTag);
  if (startIdx < 0) {
    throw new Error("DTA missing <data> tag");
  }
  const dataStart = startIdx + startTag.length;
  const endIdx = buf.indexOf(endTag, dataStart);
  if (endIdx < 0) {
    throw new Error("DTA missing </data> tag");
  }
  const byteLen = endIdx - dataStart;
  if (byteLen === 0 || byteLen % 16 !== 0) {
    throw new Error(`Unexpected <data> payload length: ${byteLen} bytes`);
  }
  const count = byteLen / 16;
  const bits = new BigUint64Array(count);
  const ONE_BITS = 0x3ff0000000000000n;
  const NEG_ZERO_BITS = 0x8000000000000000n;
  for (let i = 0; i < count; i++) {
    const vBits = buf.readBigUInt64LE(dataStart + i * 16);
    const nzBits = buf.readBigUInt64LE(dataStart + i * 16 + 8);
    bits[i] = vBits === 0x0n && nzBits === ONE_BITS ? NEG_ZERO_BITS : vBits;
  }
  return bits;
}

function rpcEval(wb, id, code) {
  const raw = wb.handle_request(
    JSON.stringify({
      jsonrpc: "2.0",
      id,
      method: "session.eval",
      params: { code },
    })
  );
  return JSON.parse(raw);
}

/**
 * Independently enumerate the exact source inventory fingerprinted by
 * `crates/rustata-cli/build.rs`, require 1:1 path equality with `fp.files`, verify every file's
 * live SHA-256, and recompute the canonical aggregate `source_sha256`.
 */
function verifyNativeCliFreshness(nativeCli, repoRoot) {
  const res = spawnSync(nativeCli, ["__build-fingerprint"], {
    cwd: repoRoot,
    encoding: "utf8",
    maxBuffer: 4 * 1024 * 1024,
  });
  if (res.status !== 0) {
    throw new Error(
      `Native CLI ${nativeCli} failed __build-fingerprint (exit ${res.status}): ${res.stderr}`
    );
  }
  const fp = JSON.parse(res.stdout);
  if (
    fp.schema !== "rustata.build_fingerprint" ||
    typeof fp.source_sha256 !== "string" ||
    !/^[0-9a-f]{64}$/.test(fp.source_sha256) ||
    !Array.isArray(fp.files) ||
    fp.files.length === 0
  ) {
    throw new Error(
      `Malformed __build-fingerprint from ${nativeCli}: ${res.stdout.slice(0, 200)}`
    );
  }
  const expectedFiles = [
    "Cargo.toml",
    "Cargo.lock",
    "rust-toolchain.toml",
    "crates/rustata-cli/Cargo.toml",
    "crates/rustata-cli/build.rs",
    "crates/rustata-kernel/Cargo.toml",
    "crates/rustata-mata/Cargo.toml",
    "crates/rustata-protocol/Cargo.toml",
    "crates/rustata-wasm/vendor/fixreg-core/Cargo.toml",
    "crates/rustata-wasm/vendor/private-gemm-x86/Cargo.toml",
    "crates/rustata-wasm/vendor/private-gemm-x86/build.rs",
  ];
  const sourceDirs = [
    "crates/rustata-cli/src",
    "crates/rustata-kernel/src",
    "crates/rustata-mata/src",
    "crates/rustata-protocol/src",
    "crates/rustata-wasm/vendor/fixreg-core/src",
    "crates/rustata-wasm/vendor/private-gemm-x86/src",
  ];
  const collectFiles = (dir) => {
    const entries = fs.readdirSync(dir).sort((a, b) => (a < b ? -1 : a > b ? 1 : 0));
    for (const name of entries) {
      const full = path.join(dir, name);
      const stat = fs.lstatSync(full);
      if (stat.isDirectory()) {
        collectFiles(full);
      } else {
        const rel = path.relative(repoRoot, full).split(path.sep).join("/");
        expectedFiles.push(rel);
      }
    }
  };
  for (const dir of sourceDirs) {
    collectFiles(path.join(repoRoot, dir));
  }
  expectedFiles.sort((a, b) => (a < b ? -1 : a > b ? 1 : 0));
  const uniqueExpected = expectedFiles.filter((p, i) => i === 0 || p !== expectedFiles[i - 1]);

  const reportedByPath = new Map();
  for (const entry of fp.files) {
    if (typeof entry.path !== "string" || typeof entry.sha256 !== "string") {
      throw new Error(`Malformed file entry in __build-fingerprint: ${JSON.stringify(entry)}`);
    }
    if (reportedByPath.has(entry.path)) {
      throw new Error(`Duplicate path in __build-fingerprint: ${entry.path}`);
    }
    reportedByPath.set(entry.path, entry.sha256);
  }
  const expectedSet = new Set(uniqueExpected);
  for (const rel of uniqueExpected) {
    if (!reportedByPath.has(rel)) {
      throw new Error(
        `Stale native CLI ${nativeCli}: new/unfingerprinted source file on disk: ${rel}. Rebuild with cargo build --release --locked -p rustata-cli.`
      );
    }
  }
  for (const rel of reportedByPath.keys()) {
    if (!expectedSet.has(rel)) {
      throw new Error(
        `Stale native CLI ${nativeCli}: removed/extra fingerprinted file: ${rel}. Rebuild with cargo build --release --locked -p rustata-cli.`
      );
    }
  }
  let manifest = "";
  for (const rel of uniqueExpected) {
    const full = path.join(repoRoot, rel);
    const liveSha = crypto.createHash("sha256").update(fs.readFileSync(full)).digest("hex");
    const builtSha = reportedByPath.get(rel);
    if (liveSha !== builtSha) {
      throw new Error(
        `Stale native CLI ${nativeCli}: ${rel} differs (built=${builtSha.slice(0, 12)}, live=${liveSha.slice(0, 12)}). Rebuild with cargo build --release --locked -p rustata-cli.`
      );
    }
    manifest += `${liveSha}  ${rel}\n`;
  }
  const recomputedDigest = crypto.createHash("sha256").update(manifest, "utf8").digest("hex");
  if (recomputedDigest !== fp.source_sha256) {
    throw new Error(
      `Stale/corrupt native CLI ${nativeCli}: aggregate source_sha256 mismatch (built=${fp.source_sha256}, recomputed=${recomputedDigest}).`
    );
  }
  return { ...fp, recomputed_source_sha256: recomputedDigest };
}

function parseMataCountersFromStderr(stderr, engineMode) {
  const prefix = "__RUSTATA_MATA_COUNTERS__=";
  const line = stderr
    .split(/\r?\n/)
    .find((l) => l.startsWith(prefix));
  if (!line) {
    throw new Error(
      `Native CLI (${engineMode}) did not emit ${prefix} when RUSTATA_MATA_COUNTERS=1 (an old binary, or the variable was ignored)`
    );
  }
  const counters = JSON.parse(line.slice(prefix.length));
  if (engineMode === "bytecode") {
    if (
      !(counters.bytecode_calls > 0) ||
      !(counters.simd_ops > 0) ||
      !(counters.fused_ops > 0) ||
      !(counters.lazy_transpose_ops > 0) ||
      counters.ast_calls !== 0
    ) {
      throw new Error(
        `Native CLI (bytecode) counter contract violated: ${JSON.stringify(counters)}`
      );
    }
  } else if (engineMode === "ast") {
    if (
      !(counters.ast_calls > 0) ||
      !(counters.simd_ops > 0) ||
      counters.bytecode_calls !== 0 ||
      counters.fused_ops !== 0 ||
      counters.lazy_transpose_ops !== 0
    ) {
      throw new Error(
        `Native CLI (ast) counter contract violated: ${JSON.stringify(counters)}`
      );
    }
  }
  return counters;
}

function runNativeProbe(nativeCli, engineMode) {
  const tmpDir = fs.mkdtempSync(path.join(os.tmpdir(), "rustata-wasm-native-"));
  try {
    const doPath = path.join(tmpDir, "probe.do");
    fs.writeFileSync(doPath, MATA_BIT_PROBE_DO, "utf8");
    const res = spawnSync(nativeCli, ["run", doPath], {
      cwd: tmpDir,
      encoding: "utf8",
      env: {
        ...process.env,
        RUSTATA_MATA_ENGINE: engineMode,
        RUSTATA_MATA_COUNTERS: "1",
      },
      maxBuffer: 16 * 1024 * 1024,
    });
    if (res.status !== 0) {
      throw new Error(
        `Native rustata-cli (${engineMode}) exited ${res.status}:\nstdout: ${res.stdout}\nstderr: ${res.stderr}`
      );
    }
    const counters = parseMataCountersFromStderr(res.stderr ?? "", engineMode);
    const dtaPath = path.join(tmpDir, "mata_probe_bits.dta");
    return {
      bits: extractDtaDoubleBits(fs.readFileSync(dtaPath)),
      counters,
    };
  } finally {
    fs.rmSync(tmpDir, { recursive: true, force: true });
  }
}

function probeRecursionDepth(WasmWorkbench) {
  const tryDepth = (depth) => {
    const wb = new WasmWorkbench(null);
    try {
      const def = rpcEval(
        wb,
        1,
        `mata:\nreal scalar wasm_rec(real scalar n) {\n    if (n <= 1) return(1)\n    return(1 + wasm_rec(n - 1))\n}\nend\n`
      );
      if (!def?.result?.ok) {
        return { ok: false, kind: "define_error", detail: JSON.stringify(def) };
      }
      const run = rpcEval(
        wb,
        2,
        `mata:\nscalar_out = wasm_rec(${depth})\nif (scalar_out != ${depth}) _error(9999)\nend\n`
      );
      if (run?.result?.ok) {
        return { ok: true, rc: 0 };
      }
      return {
        ok: false,
        kind: "mata_rc",
        rc: run?.result?.rc ?? -1,
        detail: run?.result?.error?.message ?? JSON.stringify(run),
      };
    } catch (err) {
      return {
        ok: false,
        kind: "wasm_trap",
        detail: err instanceof Error ? err.message : String(err),
      };
    } finally {
      try {
        wb.free();
      } catch {
        // Instance may be poisoned after a wasm trap.
      }
    }
  };

  // Probe milestone depths up to 200 (Mata MAX_CALL_DEPTH = 200).
  const check200 = tryDepth(200);
  if (check200.ok) {
    const check201 = tryDepth(201);
    return {
      max_depth_succeeded: 200,
      depth_200_ok: true,
      depth_201_rc: check201.rc ?? null,
      depth_201_result: check201,
    };
  }

  // Binary search exact max safe recursion depth in [1, 199].
  let lo = 1;
  let hi = 199;
  let best = 0;
  let firstFailure = check200;
  while (lo <= hi) {
    const mid = Math.floor((lo + hi) / 2);
    const r = tryDepth(mid);
    if (r.ok) {
      best = mid;
      lo = mid + 1;
    } else {
      firstFailure = { depth: mid, ...r };
      hi = mid - 1;
    }
  }
  return {
    max_depth_succeeded: best,
    depth_200_ok: false,
    first_failure: firstFailure,
    depth_201_rc: null,
  };
}

/**
 * Recompute `engine_source_digest` using the exact algorithm from `scripts/build-wasm.sh` so the
 * probe fails closed whenever the built WASM artifact is stale relative to the checked-out tree.
 */
function computeEngineSourceDigest(repoRoot) {
  const paths = [];
  for (const top of ["Cargo.toml", "Cargo.lock"]) {
    const p = path.join(repoRoot, top);
    if (fs.existsSync(p) && fs.statSync(p).isFile()) {
      paths.push([top, p]);
    }
  }
  const walk = (baseDir) => {
    const entries = fs.readdirSync(baseDir, { withFileTypes: true });
    const dirs = [];
    const files = [];
    for (const ent of entries) {
      if (ent.isDirectory()) {
        if (ent.name !== "target") dirs.push(ent.name);
      } else if (ent.isFile()) {
        files.push(ent.name);
      }
    }
    dirs.sort();
    files.sort();
    for (const fn of files) {
      const full = path.join(baseDir, fn);
      const rel = path.relative(repoRoot, full).split(path.sep).join("/");
      paths.push([rel, full]);
    }
    for (const d of dirs) {
      walk(path.join(baseDir, d));
    }
  };
  for (const crate of [
    "crates/rustata-mata",
    "crates/rustata-kernel",
    "crates/rustata-protocol",
    "crates/rustata-wasm",
  ]) {
    walk(path.join(repoRoot, crate));
  }
  paths.sort((a, b) => (a[0] < b[0] ? -1 : a[0] > b[0] ? 1 : 0));
  const h = crypto.createHash("sha256");
  for (const [rel, full] of paths) {
    const data = fs.readFileSync(full);
    h.update(Buffer.from(rel, "utf8"));
    h.update(Buffer.from([0]));
    h.update(Buffer.from(String(data.length), "ascii"));
    h.update(Buffer.from([0]));
    h.update(data);
    h.update(Buffer.from([0]));
  }
  return h.digest("hex");
}

function probeWasmOom(WasmWorkbench) {
  const oomCases = [
    ["j_huge", "", "X = J(100000000, 100000000, 0)"],
    // Oversized empty dimensions >= 2^32 must return r(3900) on wasm32, never saturate to u32::MAX.
    ["j_empty_u32_overflow", "", "X = J(0, 4294967296, 0)"],
    [
      "struct_empty_u32_overflow",
      "mata:\nstruct OomS1 {\n    real scalar x\n}\nend\n",
      "X = OomS1(0, 4294967296)",
    ],
    ["cross_huge", "", "Y = cross(J(0, 65536, 0), J(0, 65536, 0))"],
    ["cross_const_wrap", "", "Y = cross(J(0, 4294967295, 0), 1, J(0, 1, 0), 0)"],
    ["matmul_tiny_wrap_fin", "", "Y = J(65536, 1, 1) * J(1, 65536, 1)"],
    ["matmul_tiny_wrap_miss", "", "Y = J(65536, 1, .) * J(1, 65536, 1)"],
    ["quadcolsum_huge", "", "Y = quadcolsum(J(0, 268435456, 0))"],
    ["quadmean_huge", "", "Y = quadmean(J(0, 268435456, 0))"],
    ["polyroots_huge", "", "Y = polyroots(J(1, 16385, 1))"],
    ["polyroots_miss_huge", "mata: A_big = J(1, 134217728, .)\n", "Y = polyroots(A_big)"],
    ["svsolve_miss_huge", "", "Y = svsolve(J(1, 16384, .), J(1, 16384, 1))"],
    [
      "eigensystem_miss_huge",
      "mata: A_big = J(11600, 11600, .); X_e = .; L_e = .\n",
      "eigensystem(A_big, X_e, L_e)",
    ],
    [
      "complex_promote_matmul_huge",
      "mata: A_big = J(16384, 8192, 1)\n",
      "Y = A_big * J(8192, 2, 1i)",
    ],
    ["complex_matmul_huge", "", "Y = J(16384, 0, 1i) * J(0, 16384, 1i)"],
    ["range_row_huge", "", "Y = (1..600000000)"],
    ["range_col_huge", "", "Y = (1::600000000)"],
    // Real wasm32 `memory.grow` exhaustion probes: two 1.5 GiB matrices live (3.0 GiB),
    // then each operation needs another >= 1.5 GiB (> 4 GiB wasm32 ceiling) and MUST return r(3900).
    [
      "real_oom_colon_pow",
      "mata: A_big = J(16384, 12288, 2); B_big = J(16384, 12288, 2)\n",
      "Z_big = A_big :^ 2",
    ],
    [
      "real_oom_incdec_post",
      "mata: A_big = J(16384, 12288, 1); B_big = J(16384, 12288, 1)\n",
      "A_big++",
    ],
    [
      "real_oom_exp",
      "mata: A_big = J(16384, 12288, 1); B_big = J(16384, 12288, 1)\n",
      "Z_big = exp(A_big)",
    ],
    [
      "real_oom_floor",
      "mata: A_big = J(16384, 12288, 1.5); B_big = J(16384, 12288, 1)\n",
      "Z_big = floor(A_big)",
    ],
    [
      "real_oom_runningsum",
      "mata: A_big = J(201326592, 1, 1); B_big = J(16384, 12288, 1)\n",
      "Z_big = runningsum(A_big)",
    ],
    [
      "real_oom_editmissing",
      "mata: A_big = J(16384, 12288, 1); B_big = J(16384, 12288, 1)\n",
      "Z_big = editmissing(A_big, 0)",
    ],
    [
      "real_oom_colon_complex",
      "mata: A_big = J(16384, 12288, 1); B_big = J(16384, 12288, 1)\n",
      "Z_big = A_big :* 1i",
    ],
    [
      "real_oom_string_repeat",
      "mata: A_big = J(16384, 12288, 1); B_big = J(16384, 12288, 1); S_1k = \"a\" * 1024\n",
      "S_big = S_1k * 1572864",
    ],
    [
      "oom_subinstr_4gb",
      null,
      "S_big = subinstr(\"a\" * 65536, \"a\", \"b\" * 65536)",
    ],
    [
      "oom_subinword_4gb",
      null,
      "S_big = subinword((\"a \" * 65536), \"a\", \"b\" * 65536)",
    ],
    [
      "oom_polyinteg_huge",
      null,
      "Z_big = polyinteg((1, 2, 3), 536870912)",
    ],
    [
      "real_oom_qrinv_tall",
      "mata: A_big = J(201326592, 1, 1)\n",
      "Z_big = qrinv(A_big)",
    ],
  ];
  const results = {};
  const wb = new WasmWorkbench(null);
  try {
    let reqId = 1;
    for (const [name, setup, stmt] of oomCases) {
      if (setup) {
        const sres = rpcEval(wb, reqId++, setup);
        if (!sres?.result?.ok) {
          results[name] = { ok: false, phase: "setup", rc: sres?.result?.rc ?? -1 };
          return { ok: false, failed_case: name, results };
        }
      }
      const code = `capture mata: ${stmt}\nscalar _oom_rc = _rc\nmata: A_big = .; B_big = .; Z_big = .; X_e = .; L_e = .; Y = .; X = .; S_1k = ""; S_big = ""\nif (_oom_rc != 3900) exit 9998\n`;
      const res = rpcEval(wb, reqId++, code);
      results[name] = { ok: Boolean(res?.result?.ok), rc: res?.result?.rc ?? -1 };
      if (!res?.result?.ok) {
        return { ok: false, failed_case: name, results };
      }
    }
    // Non-trapping checks under tight wasm32 memory:
    // 1. Single-allocation string repeat (1.5 GiB live + 1.5 GiB string repeat must succeed
    //    without a second full-sized Arc<[u8]> copy aborting wasm32).
    // 2. Nested assignment `(A[., I] = B).x = 3` borrows Place without cloning huge DimSel::List
    //    and returns clean r(3250) instead of aborting.
    // 3. Empty string repeat `"" * 1e18` / `"" * 1e30` and `polyderiv((1,2,3), 5e9)` / `1e300`
    //    finish in O(1) with rc=0.
    const singleAllocStr = rpcEval(
      wb,
      reqId++,
      `mata:\nA_big = J(1, 201326592, 1)\nS_1k = "a" * 1024\nS_big = S_1k * 1572864\nst_numscalar("_str_rep_len", strlen(S_big))\nA_big = .; S_1k = ""; S_big = ""\nend\nif (_str_rep_len != 1610612736) exit 9996\n`
    );
    results["string_repeat_single_alloc_1_5gb"] = {
      ok: Boolean(singleAllocStr?.result?.ok),
      rc: singleAllocStr?.result?.rc ?? -1,
    };
    if (!singleAllocStr?.result?.ok) {
      return { ok: false, failed_case: "string_repeat_single_alloc_1_5gb", results };
    }

    const nestedPlaceBorrow = rpcEval(
      wb,
      reqId++,
      `mata:\nvoid _wasm_nested_place() {\n    real matrix A_e, I_big, B_e\n    A_e = J(0, 1, 1)\n    I_big = J(1, 201326592, 1)\n    B_e = J(0, 201326592, 1)\n    (A_e[., I_big] = B_e).x = 3\n}\nA_big = J(1, 167772160, 1)\nend\ncapture mata: _wasm_nested_place()\nscalar _np_rc = _rc\nmata: A_big = .\nif (_np_rc != 3250) exit 9995\n`
    );
    results["nested_assign_place_no_clone"] = {
      ok: Boolean(nestedPlaceBorrow?.result?.ok),
      rc: nestedPlaceBorrow?.result?.rc ?? -1,
    };
    if (!nestedPlaceBorrow?.result?.ok) {
      return { ok: false, failed_case: "nested_assign_place_no_clone", results };
    }

    const degenCounts = rpcEval(
      wb,
      reqId++,
      `mata:\nst_numscalar("_dc1", strlen("" * 1e18))\nst_numscalar("_dc2", strlen("" * 1e30))\nst_numscalar("_dc3", polyderiv((1, 2, 3), 5e9))\nst_numscalar("_dc4", polyderiv((1, 2, 3), 1e300))\nst_numscalar("_dc5", cols(polyderiv((1, 2, 3), -200000)))\nend\nif (_dc1 != 0 | _dc2 != 0 | _dc3 != 0 | _dc4 != 0 | _dc5 != 200003) exit 9994\n`
    );
    results["degenerate_counts_fast_zero"] = {
      ok: Boolean(degenCounts?.result?.ok),
      rc: degenCounts?.result?.rc ?? -1,
    };
    if (!degenCounts?.result?.ok) {
      return { ok: false, failed_case: "degenerate_counts_fast_zero", results };
    }
    // P1.2: Plain struct and constructor-free class matrices share one prototype via CoW so
    // `Box(1, 100000000)` never aborts on per-instance field allocations.
    const cowStructMatrix = rpcEval(
      wb,
      reqId++,
      `mata:\nstruct _WasmBox4 {\n    real scalar a, b, c, d\n}\nclass _WasmCls4 {\npublic:\n    real scalar a, b, c, d\n}\nend\ncapture mata: _wb4 = _WasmBox4(1, 100000000)\nscalar _wb4_rc = _rc\nmata: _wb4 = .\ncapture mata: _wc4 = _WasmCls4(1, 100000000)\nscalar _wc4_rc = _rc\nmata: _wc4 = .\nif ((_wb4_rc != 0 & _wb4_rc != 3900) | (_wc4_rc != 0 & _wc4_rc != 3900)) exit 9993\n`
    );
    results["cow_struct_and_class_matrix_100m"] = {
      ok: Boolean(cowStructMatrix?.result?.ok),
      rc: cowStructMatrix?.result?.rc ?? -1,
    };
    if (!cowStructMatrix?.result?.ok) {
      return { ok: false, failed_case: "cow_struct_and_class_matrix_100m", results };
    }
    // P1.1: A huge range validated against an empty matrix MUST fail with r(3301) (never trap)
    // when a later selector rebinds the base matrix to a small dataset view.
    const viewRebindRange = rpcEval(
      wb,
      reqId++,
      `clear\nset obs 1\ngenerate double v = 42\nmata:\nreal scalar _wasm_rebind(real matrix X) {\n    st_view(X=., ., "v")\n    return(.)\n}\nstruct _WasmVR {\n    real matrix X\n}\nvoid _wasm_vr_probe(real matrix A) {\n    A = J(536870912, 0, 0)\n    (void) A[1..536870912, _wasm_rebind(A)]\n}\n_wvr = _WasmVR()\nend\ncapture mata: _wasm_vr_probe(_wvr.X)\nscalar _vr_rc = _rc\nif (_vr_rc != 3301) exit 9992\n`
    );
    results["view_rebind_huge_range_r3301"] = {
      ok: Boolean(viewRebindRange?.result?.ok),
      rc: viewRebindRange?.result?.rc ?? -1,
    };
    if (!viewRebindRange?.result?.ok) {
      return { ok: false, failed_case: "view_rebind_huge_range_r3301", results };
    }
    // Empty range-indexed assignment on a huge 0 x 536870912 matrix inside a compiled function
    // MUST succeed with rc=0 without materializing an index vector.
    const emptyRangeRes = rpcEval(
      wb,
      reqId++,
      `mata:\nvoid _wasm_empty_range() {\n    real matrix A\n    A = J(0, 536870912, 1)\n    A[., 1..536870912] = A\n}\n_wasm_empty_range()\nend\n`
    );
    results["empty_range_assign_zero_alloc"] = {
      ok: Boolean(emptyRangeRes?.result?.ok),
      rc: emptyRangeRes?.result?.rc ?? -1,
    };
    if (!emptyRangeRes?.result?.ok) {
      return { ok: false, failed_case: "empty_range_assign_zero_alloc", results };
    }
    // Round 5 P1.2 + P1.3: streaming `substr`/`usubstr` on a 256 MiB string succeeds without
    // allocating a 2 GiB slice vector, and constructor-bearing class matrices with nested/payload
    // allocations return clean r(3900) without aborting wasm32.
    const r5StreamingSubstr = rpcEval(
      wb,
      reqId++,
      `mata:\nS_256m = ("a" * 1024) * 262144\nst_numscalar("_r5_sub1", strlen(substr(S_256m, 1, 1)))\nst_numscalar("_r5_usub1", strlen(usubstr(S_256m, 1, 1)))\nS_256m = ""\nend\nif (_r5_sub1 != 1 | _r5_usub1 != 1) exit 9991\n`
    );
    results["round5_streaming_substr_256mb"] = {
      ok: Boolean(r5StreamingSubstr?.result?.ok),
      rc: r5StreamingSubstr?.result?.rc ?? -1,
    };
    if (!r5StreamingSubstr?.result?.ok) {
      return { ok: false, failed_case: "round5_streaming_substr_256mb", results };
    }
    const r5CtorOom = rpcEval(
      wb,
      reqId++,
      `mata:\nclass _WasmCtorInner {\npublic:\n    real scalar a, b, c, d\n}\nclass _WasmCtorHeavy {\npublic:\n    class _WasmCtorInner scalar inner\n    real rowvector payload\n    void new()\n}\nvoid _WasmCtorHeavy::new() {\n    payload = J(1, 32, 1)\n}\nend\ncapture mata: _wch = _WasmCtorHeavy(1, 50000000)\nscalar _wch_rc = _rc\nmata: _wch = .\nif (_wch_rc != 3900) exit 9990\n`
    );
    results["round5_ctor_class_preflight_r3900"] = {
      ok: Boolean(r5CtorOom?.result?.ok),
      rc: r5CtorOom?.result?.rc ?? -1,
    };
    if (!r5CtorOom?.result?.ok) {
      return { ok: false, failed_case: "round5_ctor_class_preflight_r3900", results };
    }
    // Opposite-sign range parity on wasm32:
    const r6Checks = rpcEval(
      wb,
      reqId++,
      `mata:
struct _WasmR6B {
    real scalar x
}
struct _WasmR6Node {
    struct _WasmR6Node scalar l, r
}
class _WasmR6Holder {
public:
    struct _WasmR6Node scalar root
    real scalar flag
    void new()
}
void _WasmR6Holder::new() {
    flag = 1
}
class _WasmR6GTree {
public:
    class _WasmR6GTree scalar l
    class _WasmR6GTree scalar r
    void new()
}
void _WasmR6GTree::new() {
}
class _WasmR6CycNoCtor {
public:
    class _WasmR6CycNoCtor scalar l
    class _WasmR6CycNoCtor scalar r
}
class _WasmR6C {
public:
    struct _WasmR6B scalar b
    real scalar go()
}
class _WasmR6W {
public:
    class _WasmR6C scalar c
}
real scalar _WasmR6C::go(transmorphic w, real scalar y) {
    w = _WasmR6W()
    w.c.b.x = 5
    b = _WasmR6B()
    b.x = 11
    return(y)
}
real scalar _wasm_r6_k(real rowvector v) {
    v = (9, 10)
    return(1)
}
void _wasm_r6_deref_fast() {
    real rowvector v
    pointer scalar p, q
    v = (3, 4); p = &v
    st_numscalar("_r6_p02_v", (*p)[_wasm_r6_k(v)])
    v = (3, 4); p = &v; q = &((*p)[_wasm_r6_k(v)])
    st_numscalar("_r6_p02_a", *q)
}
void _wasm_r6_run() {
    class _WasmR6W scalar w
    class _WasmR6Holder rowvector hs
    w = _WasmR6W()
    w.c.b.x = 7
    st_numscalar("_r6_p01", w.c[1].go(w, w.c.b.x))
    _wasm_r6_deref_fast()
    hs = _WasmR6Holder(1, 2)
    st_numscalar("_r6_hcols", cols(hs))
    st_numscalar("_r6_rng", cols((-0.7)..0.3))
}
_wasm_r6_run()
end
capture mata: _wgt = _WasmR6GTree(4)
scalar _r6_gt_rc = _rc
capture mata: _wgn = _WasmR6CycNoCtor(1, 2)
scalar _r6_gn_rc = _rc
if (_r6_p01 != 7 | _r6_p02_v != 9 | _r6_p02_a != 9 | _r6_hcols != 2 | _r6_rng != 2 | _r6_gt_rc != 3003 | _r6_gn_rc != 3003) exit 9989
`
    );
    results["round6_indexed_deref_cyclic_range"] = {
      ok: Boolean(r6Checks?.result?.ok),
      rc: r6Checks?.result?.rc ?? -1,
    };
    if (!r6Checks?.result?.ok) {
      return { ok: false, failed_case: "round6_indexed_deref_cyclic_range", results };
    }
    // Round 7 P0-1, P0-2, P1-1, P1-2 (shared-string C(10,10) must succeed on wasm32!), P1-3 (mutual
    // struct cycle r(3304) + 70-class acyclic chain r(3003)), P1-5 (Arc<PointerPath> CoW):
    const chainDefs = [];
    for (let i = 70; i >= 0; i--) {
      if (i < 70) {
        chainDefs.push(`class _WasmCh${i} {\npublic:\n    class _WasmCh${i + 1} scalar nxt\n}`);
      } else {
        chainDefs.push(`class _WasmCh70 {\npublic:\n    real scalar x\n    void new()\n}\nvoid _WasmCh70::new() { x = 1; }`);
      }
    }
    const r7Checks = rpcEval(
      wb,
      reqId++,
      `mata:
class _WasmR7C {
public:
    real scalar x
    real scalar bump()
}
real scalar _wasm_r7_reset(class _WasmR7C rowvector arr) {
    arr[2] = _WasmR7C()
    arr[2].x = 5
    return(100)
}
real scalar _WasmR7C::bump(real scalar k) {
    x = x + k
    return(x)
}
class _WasmR7SharedStr {
public:
    string matrix s
    void new()
}
void _WasmR7SharedStr::new() {
    s = J(10, 10, "x" * 250000)
}
struct _WasmR7MutA {
    struct _WasmR7MutB scalar b
}
struct _WasmR7MutB {
    struct _WasmR7MutA scalar a
}
struct _WasmR7Pair {
    real scalar x, y
}
${chainDefs.join("\n")}
void _wasm_r7_nop() {
}
void _wasm_r7_run() {
    class _WasmR7C rowvector arr
    class _WasmR7SharedStr matrix ss
    struct _WasmR7Pair scalar bp
    pointer matrix P
    arr = _WasmR7C(1, 2); arr[2].x = 7
    st_numscalar("_r7_p01_r", arr[2].bump(_wasm_r7_reset(arr)))
    st_numscalar("_r7_p01_x", arr[2].x)
    st_numscalar("_r7_u1", ustrlower("ΑΣ" + uchar(8217) + "Α") == ("ασ" + uchar(8217) + "α"))
    st_numscalar("_r7_u2", ustrlower("Α" + uchar(183) + "Σ") == ("α" + uchar(183) + "ς"))
    ss = _WasmR7SharedStr(10, 10)
    st_numscalar("_r7_ss_n", rows(ss) * cols(ss))
    ss = .
    bp.x = 11; bp.y = 22
    P = J(2, 2, &(bp.x))
    P[1, 1] = &(bp.y)
    st_numscalar("_r7_p15_1", *(P[1, 1]))
    st_numscalar("_r7_p15_2", *(P[2, 2]))
}
_wasm_r7_run()
end
capture mata: (void)(_wasm_r7_nop() & 1)
scalar _r7_and_rc = _rc
capture mata: (void)(1 | _wasm_r7_nop())
scalar _r7_or_rc = _rc
capture mata: _wma = _WasmR7MutA()
scalar _r7_mut_rc = _rc
capture mata: _wch0 = _WasmCh0(1, 2)
scalar _r7_ch_rc = _rc
if (_r7_p01_r != 105 | _r7_p01_x != 105 | _r7_u1 != 1 | _r7_u2 != 1 | _r7_ss_n != 100 | _r7_p15_1 != 22 | _r7_p15_2 != 11 | _r7_and_rc != 3204 | _r7_or_rc != 3204 | _r7_mut_rc != 3304 | _r7_ch_rc != 3003) exit 9988
`
    );
    results["round7_receiver_unicode_logical_cycle_estimator"] = {
      ok: Boolean(r7Checks?.result?.ok),
      rc: r7Checks?.result?.rc ?? -1,
    };
    if (!r7Checks?.result?.ok) {
      return {
        ok: false,
        failed_case: "round7_receiver_unicode_logical_cycle_estimator",
        results,
      };
    }
    // `rowshape` linear pointer index and (100-level acyclic struct
    // chain + 64 nested `C::new()` calling `S()` on stacker-free wasm32).
    const deepStructDefs = ["struct _WasmR8S1 {\n    real scalar x\n}"];
    for (let i = 2; i <= 100; i++) {
      deepStructDefs.push(`struct _WasmR8S${i} {\n    struct _WasmR8S${i - 1} scalar nxt\n}`);
    }
    const r8Checks = rpcEval(
      wb,
      reqId++,
      `mata:
struct _WasmR8B {
    real scalar x
}
class _WasmR8C64 {
public:
    real scalar n
    void new()
}
void _WasmR8C64::new() {
    external real scalar _wr8_k
    transmorphic child
    struct _WasmR8B scalar s
    _wr8_k = _wr8_k + 1
    if (_wr8_k < 64) {
        child = _WasmR8C64()
        n = child.n + 1
    } else {
        s = _WasmR8B()
        s.x = 1
        n = s.x
    }
}
${deepStructDefs.join("\n")}
void _wasm_r8_run() {
    external real scalar _wr8_k
    struct _WasmR8B matrix a
    pointer(real scalar) scalar pa
    class _WasmR8C64 scalar c64
    struct _WasmR8S100 scalar s100
    a = _WasmR8B(2, 2)
    a[1, 1].x = 11; a[1, 2].x = 22; a[2, 1].x = 31; a[2, 2].x = 42
    pa = &(a[2, 1].x)
    a = rowshape(a, 4)
    st_numscalar("_r8_pre4", *pa)
    *pa = 99
    st_numscalar("_r8_pa", *pa)
    st_numscalar("_r8_a31", a[3, 1].x)
    _wr8_k = 0
    c64 = _WasmR8C64()
    st_numscalar("_r8_c64", c64.n)
    s100 = _WasmR8S100()
    st_numscalar("_r8_s100", eltype(s100) == "struct")
}
_wasm_r8_run()
end
if (_r8_pre4 != 31 | _r8_pa != 99 | _r8_a31 != 31 | _r8_c64 != 64 | _r8_s100 != 1) exit 9987
`
    );
    results["round8_rowshape_deep_struct_ctor64"] = {
      ok: Boolean(r8Checks?.result?.ok),
      rc: r8Checks?.result?.rc ?? -1,
    };
    if (!r8Checks?.result?.ok) {
      return {
        ok: false,
        failed_case: "round8_rowshape_deep_struct_ctor64",
        results,
      };
    }
    // Round 10 P1-1 (variable-sized class constructor where only instance #1 allocates 10 MiB;
    // 300 * 10 MiB > wasm32 isize::MAX must succeed without extrapolating instance #1) +
    // P1-2 (`stritrim` on 520 x 1 MiB space-filled strings must measure exact trimmed output
    // length before allocating so total footprint is ~1.5 KiB, not 520 MiB).
    const r10Checks = rpcEval(
      wb,
      reqId++,
      `mata:
class _WasmR10Vary {
public:
    real matrix big
    real scalar id
    void new()
}
void _WasmR10Vary::new() {
    external real scalar _wr10_k
    _wr10_k = _wr10_k + 1
    id = _wr10_k
    if (_wr10_k == 1) big = J(1000, 1250, 0)
}
void _wasm_r10_run() {
    external real scalar _wr10_k
    class _WasmR10Vary rowvector v
    string scalar s
    string rowvector out
    _wr10_k = 0
    v = _WasmR10Vary(1, 300)
    st_numscalar("_r10_vcols", cols(v))
    st_numscalar("_r10_v1", rows(v[1].big) * cols(v[1].big))
    st_numscalar("_r10_v300", rows(v[300].big) * cols(v[300].big))
    v = .
    s = "a" + " " * 1048576 + "b"
    out = stritrim(J(1, 520, s))
    st_numscalar("_r10_itrim_sum", sum(strlen(out)))
    st_numscalar("_r10_itrim_pad", stritrim("  a" + " " * 65536 + "b   ") == "  a b   ")
}
_wasm_r10_run()
end
if (_r10_vcols != 300 | _r10_v1 != 1250000 | _r10_v300 != 0 | _r10_itrim_sum != 1560 | _r10_itrim_pad != 1) exit 9986
`
    );
    results["round10_var_ctor_and_stritrim"] = {
      ok: Boolean(r10Checks?.result?.ok),
      rc: r10Checks?.result?.rc ?? -1,
    };
    if (!r10Checks?.result?.ok) {
      return {
        ok: false,
        failed_case: "round10_var_ctor_and_stritrim",
        results,
      };
    }
    // Round 11 P0 (escaped member pointers detach on replacement matching live Stata),
    // P1-1 (constructor preflight counts only own shell, not replaceable 52-field nested struct),
    // P1-3 (wide column reductions stack-tile with zero duplicate full-width buffer).
    const r11Fields = [];
    for (let i = 1; i <= 52; i++) r11Fields.push(`    real scalar f${i}`);
    const r11Checks = rpcEval(
      wb,
      reqId++,
      `mata:
struct _WasmR11Box {
    real scalar x
}
struct _WasmR11Outer {
    struct _WasmR11Box scalar b
}
struct _WasmR11Big {
${r11Fields.join("\n")}
}
class _WasmR11Holder {
public:
    struct _WasmR11Big scalar d
    void new()
}
void _WasmR11Holder::new() {
    external struct _WasmR11Big scalar _wr11_shared
    d = _wr11_shared
}
void _wr11_store(real scalar x, pointer scalar p) {
    p = &x
}
void _wr11_fwd(real scalar x, pointer scalar p) {
    _wr11_store(x, p)
}
void _wr11_nested(struct _WasmR11Box scalar b, pointer scalar p) {
    p = &(b.x)
}
void _wasm_r11_run() {
    external struct _WasmR11Big scalar _wr11_shared
    struct _WasmR11Box scalar b
    struct _WasmR11Outer scalar o
    pointer scalar p, q, r
    pointer(struct _WasmR11Box) scalar p1
    class _WasmR11Holder rowvector h
    real rowvector x, a_cs, a_m, a_qcs, a_mn

    b = _WasmR11Box(); b.x = 7
    q = &(b.x)
    _wr11_fwd(b.x, p)
    b = _WasmR11Box(); b.x = 5
    r = &(b.x)
    st_numscalar("_r11_c1_p", *p)
    st_numscalar("_r11_c1_eq", p == q)
    st_numscalar("_r11_c1_neq", p == r)
    *p = 19
    st_numscalar("_r11_c1_bx", b.x)
    st_numscalar("_r11_c1_qw", *q)

    o = _WasmR11Outer(); o.b.x = 7
    p1 = &(o.b)
    _wr11_nested(o.b, p)
    o = _WasmR11Outer(); o.b.x = 5
    *p = 23
    st_numscalar("_r11_c2_p1x", p1->x)
    st_numscalar("_r11_c2_obx", o.b.x)
    st_numscalar("_r11_c2_eq", p == &(p1->x))

    _wr11_shared = _WasmR11Big()
    _wr11_shared.f1 = 9
    h = _WasmR11Holder(1, 3000)
    st_numscalar("_r11_hcols", cols(h))
    st_numscalar("_r11_hf1", h[3000].d.f1)
    h = .

    x = J(1, 200000, 1)
    a_cs = colsum(x)
    a_m = mean(x)
    a_qcs = quadcolsum(x)
    a_mn = colmin(x)
    st_numscalar("_r11_cs", sum(a_cs))
    st_numscalar("_r11_m", sum(a_m))
    st_numscalar("_r11_qcs", sum(a_qcs))
    st_numscalar("_r11_mn", sum(a_mn))
}
_wasm_r11_run()
end
if (_r11_c1_p != 7 | _r11_c1_eq != 1 | _r11_c1_neq != 0 | _r11_c1_bx != 5 | _r11_c1_qw != 19 | _r11_c2_p1x != 23 | _r11_c2_obx != 5 | _r11_c2_eq != 1 | _r11_hcols != 3000 | _r11_hf1 != 9 | _r11_cs != 200000 | _r11_m != 200000 | _r11_qcs != 200000 | _r11_mn != 200000) exit 9985
`
    );
    results["round11_ptr_detach_files_colsum"] = {
      ok: Boolean(r11Checks?.result?.ok),
      rc: r11Checks?.result?.rc ?? -1,
    };
    if (!r11Checks?.result?.ok) {
      return {
        ok: false,
        failed_case: "round11_ptr_detach_files_colsum",
        results,
      };
    }
    // Verify the WASM workbench session recovers cleanly after every OOM.
    const rec = rpcEval(
      wb,
      reqId++,
      `mata: st_numscalar("_oom_rec", 40 + 2)\nif (_oom_rec != 42) exit 9997\n`
    );
    const recovered = Boolean(rec?.result?.ok);
    return { ok: recovered, recovered, results };
  } finally {
    try {
      wb.free();
    } catch {
      // Instance may be poisoned if a trap occurred.
    }
  }
}

/** How many numbers `vectorProbe` compared, and the first of those with two different results. */
function probeVectorFunctions(WasmWorkbench) {
  const edgesOf = Object.fromEntries(
    Object.entries(VECTOR_FUNCTIONS).map(([name, { edges }]) => [name, edgeNumbers(edges)])
  );
  const wb = new WasmWorkbench(null);
  let bits;
  try {
    const res = rpcEval(wb, 1, vectorProbe(edgesOf));
    if (!res?.result?.ok) {
      throw new Error(`WASM exp/ln/ln1p probe failed: ${JSON.stringify(res).slice(0, 2000)}`);
    }
    bits = extractDtaDoubleBits(wb.download_file("mata_probe_bits.dta"));
  } finally {
    wb.free();
  }
  const word = new DataView(new ArrayBuffer(8));
  const hex = (bits) => `0x${bits.toString(16).padStart(16, "0")}`;
  let start = 0;
  let differing = 0;
  const differences = [];
  for (const [name, edges] of Object.entries(edgesOf)) {
    const n = edges.length + VECTOR_FUNCTIONS[name].random.length * RANDOM_VALUES;
    for (let i = 0; i < n; i++) {
      const [x, vector, alone] = [0, n, 2 * n].map((column) => bits[start + column + i]);
      if (i < edges.length) {
        word.setFloat64(0, edges[i]);
        if (x !== word.getBigUint64(0)) {
          throw new Error(`WASM ${name} probe read ${edges[i]} as ${hex(x)}`);
        }
      }
      if (vector === alone) continue;
      differing++;
      if (differences.length < 10) {
        differences.push({ name, x: hex(x), vector: hex(vector), alone: hex(alone) });
      }
    }
    start += 3 * n;
  }
  if (start !== bits.length) {
    throw new Error(`WASM exp/ln/ln1p probe saved ${bits.length} numbers, expected ${start}`);
  }
  return { compared: start / 3, differing, differences };
}

async function main() {
  const opts = parseArgs(process.argv.slice(2));
  const jsPath = path.join(opts.wasmDir, "rustata_wasm.js");
  const wasmPath = path.join(opts.wasmDir, "rustata_wasm_bg.wasm");
  const metaPath = path.join(opts.wasmDir, "wasm-build-meta.json");

  if (!fs.existsSync(jsPath) || !fs.existsSync(wasmPath) || !fs.existsSync(metaPath)) {
    throw new Error(
      `Missing WASM build artifacts or wasm-build-meta.json in ${opts.wasmDir}. Run scripts/build-wasm.sh first.`
    );
  }
  if (!fs.existsSync(opts.nativeCli)) {
    throw new Error(
      `Missing native CLI at ${opts.nativeCli}. Run cargo build --release --locked -p rustata-cli first.`
    );
  }

  const meta = JSON.parse(fs.readFileSync(metaPath, "utf8"));
  if (!Array.isArray(meta.target_features) || !meta.target_features.includes("simd128")) {
    throw new Error(`WASM build meta missing simd128 feature: ${JSON.stringify(meta)}`);
  }
  if (meta.dirty_engine_files !== 0) {
    throw new Error(
      `WASM build meta dirty_engine_files=${JSON.stringify(meta.dirty_engine_files)} (expected 0). Commit engine changes and rebuild with scripts/build-wasm.sh.`
    );
  }
  const nativeFingerprint = verifyNativeCliFreshness(opts.nativeCli, REPO_ROOT);

  const mod = await import(pathToFileURL(jsPath).href);
  const wasmBytes = fs.readFileSync(wasmPath);
  const actualWasmSha = crypto.createHash("sha256").update(wasmBytes).digest("hex");
  if (actualWasmSha !== meta.wasm_sha256) {
    throw new Error(
      `WASM SHA-256 mismatch: file=${actualWasmSha} vs meta=${meta.wasm_sha256}. Rebuild with scripts/build-wasm.sh.`
    );
  }
  const actualSourceDigest = computeEngineSourceDigest(REPO_ROOT);
  if (actualSourceDigest !== meta.engine_source_digest) {
    throw new Error(
      `Stale WASM artifact: tree engine_source_digest=${actualSourceDigest} != meta=${meta.engine_source_digest}. Rebuild with scripts/build-wasm.sh.`
    );
  }
  mod.initSync({ module: wasmBytes });
  const { WasmWorkbench } = mod;

  // 1. Run Mata bit-identity probe inside WASM +simd128.
  const wb = new WasmWorkbench(null);
  let wasmBits;
  try {
    const evalRes = rpcEval(wb, 1, MATA_BIT_PROBE_DO);
    if (!evalRes?.result?.ok) {
      throw new Error(`WASM Mata probe failed: ${JSON.stringify(evalRes)}`);
    }
    const dtaBytes = wb.download_file("mata_probe_bits.dta");
    wasmBits = extractDtaDoubleBits(dtaBytes);
  } finally {
    wb.free();
  }

  // Spot-check exact IEEE 754 bit patterns on the 27 missing codes (indices 9..36) and
  // missing-free 9-cell SIMD overflow/div0/negative-sqrt cells (starts after 9+27+3+5+5 = 49).
  const MISSING_DOT_BITS = 0x7fe0000000000000n;
  const NEG_ZERO_BITS = 0x8000000000000000n;
  if (wasmBits[0] !== 0x0n || wasmBits[1] !== NEG_ZERO_BITS) {
    throw new Error(`Signed-zero prefix bits wrong: [0]=${wasmBits[0]}, [1]=${wasmBits[1]}`);
  }
  for (let k = 0; k < 27; k++) {
    const expectedTagBits = MISSING_DOT_BITS + (BigInt(k) << 40n);
    if (wasmBits[9 + k] !== expectedTagBits) {
      throw new Error(
        `Missing tag #${k} bit mismatch: got 0x${wasmBits[9 + k].toString(16)}, expected 0x${expectedTagBits.toString(16)}`
      );
    }
  }
  // Block 1b starts at index 49; each 3x3 push_vec appends 11 cells (rows=3, cols=3, 9 cells in
  // column-major vec() order):
  //   +0..+10:  A :+ B         (vec[0]=6e307+6e307->., vec[3]=-6e307-6e307->., vec[8]=MAX+1e307->.)
  //   +11..+21: (A :+ B) :* 0  (vec[0]=.*0->., vec[3]=.*0->., vec[8]=.*0->.)
  //   +22..+32: A :/ B         (vec[1]=-1/0->., vec[4]=0/0->., vec[6]=1/0->., vec[7]=-0/0->.)
  //   +33..+43: sqrt(A)        (vec[1]=sqrt(-1)->., vec[2]=sqrt(-4)->., vec[3]=sqrt(-6e307)->., vec[7]=sqrt(-0.0)->-0.0)
  const b0 = 49;
  const assertBits = (idx, expected, label) => {
    if (wasmBits[idx] !== expected) {
      throw new Error(
        `WASM SIMD bit check failed (${label} at [${idx}]): got 0x${wasmBits[idx].toString(16)}, expected 0x${expected.toString(16)}`
      );
    }
  };
  assertBits(b0 + 2, MISSING_DOT_BITS, "SIMD A:+B overflow [0,0]");
  assertBits(b0 + 5, MISSING_DOT_BITS, "SIMD A:+B neg overflow [0,1]");
  assertBits(b0 + 10, MISSING_DOT_BITS, "SIMD A:+B MAX+1e307 [2,2]");
  assertBits(b0 + 11 + 2, MISSING_DOT_BITS, "SIMD (A:+B):*0 preserves missing [0,0]");
  assertBits(b0 + 22 + 3, MISSING_DOT_BITS, "SIMD A:/B -1/0 [1,0]");
  assertBits(b0 + 22 + 6, MISSING_DOT_BITS, "SIMD A:/B 0/0 [1,1]");
  assertBits(b0 + 22 + 8, MISSING_DOT_BITS, "SIMD A:/B 1/0 [0,2]");
  assertBits(b0 + 33 + 3, MISSING_DOT_BITS, "SIMD sqrt(-1) [1,0]");
  assertBits(b0 + 33 + 4, MISSING_DOT_BITS, "SIMD sqrt(-4) [2,0]");
  assertBits(b0 + 33 + 9, NEG_ZERO_BITS, "SIMD sqrt(-0.0) preserves -0.0 [1,2]");

  // 2. Cross-check every single 64-bit word against native rustata-cli (bytecode and ast) and prove
  //    both engines actually execute their respective paths via RUSTATA_MATA_COUNTERS=1.
  const nativeBytecode = runNativeProbe(opts.nativeCli, "bytecode");
  const nativeAst = runNativeProbe(opts.nativeCli, "ast");
  const nativeBcBits = nativeBytecode.bits;
  const nativeAstBits = nativeAst.bits;

  if (wasmBits.length !== nativeBcBits.length || wasmBits.length !== nativeAstBits.length) {
    throw new Error(
      `Cell count mismatch: wasm=${wasmBits.length}, native_bytecode=${nativeBcBits.length}, native_ast=${nativeAstBits.length}`
    );
  }

  const mismatches = [];
  for (let i = 0; i < wasmBits.length; i++) {
    if (wasmBits[i] !== nativeBcBits[i] || wasmBits[i] !== nativeAstBits[i]) {
      mismatches.push({
        index: i,
        wasm: `0x${wasmBits[i].toString(16).padStart(16, "0")}`,
        native_bytecode: `0x${nativeBcBits[i].toString(16).padStart(16, "0")}`,
        native_ast: `0x${nativeAstBits[i].toString(16).padStart(16, "0")}`,
      });
      if (mismatches.length >= 10) break;
    }
  }

  // 3. Recoverable OOM probe on wasm32.
  const oom = probeWasmOom(WasmWorkbench);

  // 4. Recursion-depth probe on stacker-free wasm32.
  const recursion = probeRecursionDepth(WasmWorkbench);

  // 5. exp(), ln() and ln1p() of a vector against single numbers, both inside WASM. After the OOM
  // probe: the memory of the engine never shrinks, and that probe needs nearly all of it.
  const vectorFunctions = probeVectorFunctions(WasmWorkbench);

  const summary = {
    node_version: process.version,
    wasm_dir: opts.wasmDir,
    wasm_gzip_bytes: meta?.gzip_bytes ?? null,
    wasm_raw_bytes: meta?.raw_bytes ?? wasmBytes.length,
    wasm_sha256: meta?.wasm_sha256 ?? null,
    dirty_engine_files: meta.dirty_engine_files,
    native_source_sha256: nativeFingerprint.source_sha256,
    native_bytecode_counters: nativeBytecode.counters,
    native_ast_counters: nativeAst.counters,
    simd128: Boolean(meta?.target_features?.includes("simd128")),
    cells_compared: wasmBits.length,
    bit_identical_vs_native_bytecode: mismatches.length === 0,
    bit_identical_vs_native_ast: mismatches.length === 0,
    mismatches,
    vector_functions: vectorFunctions,
    oom_r3900_ok: oom.ok,
    recursion,
  };

  if (opts.json) {
    console.log(JSON.stringify(summary, null, 2));
  } else {
    console.log(
      `WASM +simd128 Mata Probe (Node ${summary.node_version}, gzip=${summary.wasm_gzip_bytes} B):`
    );
    console.log(
      `  to_bits() cross-check: ${summary.cells_compared}/${summary.cells_compared} cells ` +
        `bit-identical across WASM +simd128, native bytecode, and native ast (${mismatches.length} mismatches)`
    );
    console.log(
      `  exp/ln/ln1p of a vector against single numbers: ${vectorFunctions.compared} numbers, ` +
        `${vectorFunctions.differing} with other bits`
    );
    console.log(`  wasm32 recoverable OOM r(3900): ${oom.ok ? "PASS" : "FAIL"}`);
    console.log(
      `  wasm32 stacker-free recursion depth: max_ok=${recursion.max_depth_succeeded}` +
        (recursion.depth_200_ok
          ? ` (depth 200 PASS; depth 201 rc=${recursion.depth_201_rc})`
          : ` (depth 200 FAIL: ${JSON.stringify(recursion.first_failure)})`)
    );
  }

  if (mismatches.length > 0) {
    console.error("Bit-identity mismatches:", mismatches);
    process.exit(1);
  }
  if (vectorFunctions.differing > 0) {
    console.error("exp/ln/ln1p of a vector left the libm crate:", vectorFunctions.differences);
    process.exit(1);
  }
  if (!oom.ok) {
    console.error("wasm32 OOM r(3900) check failed:", oom);
    process.exit(1);
  }
  if (opts.requireDepth200) {
    if (!recursion.depth_200_ok) {
      console.error(
        `wasm32 recursion depth 200 required but max achieved was ${recursion.max_depth_succeeded}`
      );
      process.exit(1);
    }
    if (
      recursion.depth_201_rc !== 3003 ||
      recursion.depth_201_result?.kind !== "mata_rc"
    ) {
      console.error(
        `wasm32 recursion depth 201 must return mata_rc r(3003), got: ${JSON.stringify(recursion.depth_201_result)}`
      );
      process.exit(1);
    }
  }
}

main().catch((err) => {
  console.error(err);
  process.exit(1);
});
