/**
 * Loader and matcher for the shared wire fixtures in `tests/protocol_fixtures/` (repo root).
 * The same files drive the Rust protocol tests; the UI tests read them straight from disk so a
 * fixture change that the UI does not follow fails here.
 */

import { readFileSync } from "node:fs";
import { dirname, resolve } from "node:path";
import { fileURLToPath } from "node:url";

import type { RpcErrorObject, RpcId } from "../protocol/types";

export const FIXTURE_DIR = resolve(
  dirname(fileURLToPath(import.meta.url)),
  "../../../tests/protocol_fixtures",
);

export interface FixtureRequest {
  jsonrpc?: string;
  protocol_version?: string;
  id?: RpcId;
  method: string;
  params?: unknown;
}

export interface FixtureResponse {
  jsonrpc: string;
  protocol_version: string;
  id: RpcId;
  result?: unknown;
  error?: RpcErrorObject;
}

export interface FixtureStep {
  name: string;
  request?: FixtureRequest;
  /** Raw request text (malformed JSON, batches). */
  raw?: string;
  response: FixtureResponse;
  cancel_after_ms?: number;
  cancel_response?: FixtureResponse;
}

export interface RpcFixture {
  fixture_version: number;
  protocol_version: string;
  name: string;
  description: string;
  setup?: Record<string, unknown>;
  steps: FixtureStep[];
  round_trip?: unknown[];
}

export interface Manifest {
  fixture_version: number;
  protocol_version: string;
  fixtures: Array<{ file: string; kind: "rpc" | "auth_contract"; covers: string[] }>;
}

export function loadFixture<T = RpcFixture>(file: string): T {
  return JSON.parse(readFileSync(resolve(FIXTURE_DIR, file), "utf8")) as T;
}

export function loadManifest(): Manifest {
  return loadFixture<Manifest>("manifest.json");
}

/** Every `kind: "rpc"` fixture named by the manifest. */
export function rpcFixtures(): Array<{ file: string; fixture: RpcFixture }> {
  return loadManifest()
    .fixtures.filter((entry) => entry.kind === "rpc")
    .map((entry) => ({ file: entry.file, fixture: loadFixture<RpcFixture>(entry.file) }));
}

const CONTAINS = "$contains:";

/**
 * Replace the manifest's sentinels with concrete values a real server could have sent, so a
 * fixture response can be served back through a transport.
 */
export function materialize(value: unknown): unknown {
  if (typeof value === "string") {
    if (value.startsWith(CONTAINS)) return `[ ${value.slice(CONTAINS.length)} ]`;
    switch (value) {
      case "$any":
      case "$null":
        return null;
      case "$number":
        return 7;
      case "$string":
      case "$nonempty_string":
        return "text";
      case "$bool":
        return true;
      case "$array":
        return [];
      case "$object":
        return {};
      default:
        return value;
    }
  }
  if (Array.isArray(value)) return value.map(materialize);
  if (value && typeof value === "object") {
    return Object.fromEntries(
      Object.entries(value as Record<string, unknown>).map(([key, item]) => [
        key,
        materialize(item),
      ]),
    );
  }
  return value;
}

function numbersMatch(expected: number, actual: number): boolean {
  if (expected === actual) return true;
  const scale = Math.max(Math.abs(expected), Math.abs(actual));
  return Math.abs(expected - actual) <= Math.max(1e-12, 1e-9 * scale);
}

/**
 * Compare `actual` with a fixture value under the manifest's rules (exact key sets, same-length
 * arrays, numeric tolerance, sentinels). Returns null on a match, otherwise where it differs.
 */
export function mismatch(expected: unknown, actual: unknown, path = "$"): string | null {
  if (typeof expected === "string") {
    if (expected.startsWith(CONTAINS)) {
      const needle = expected.slice(CONTAINS.length);
      return typeof actual === "string" && actual.includes(needle)
        ? null
        : `${path}: expected a string containing ${JSON.stringify(needle)}`;
    }
    switch (expected) {
      case "$any":
        return null;
      case "$number":
        return typeof actual === "number" ? null : `${path}: expected a number`;
      case "$string":
        return typeof actual === "string" ? null : `${path}: expected a string`;
      case "$nonempty_string":
        return typeof actual === "string" && actual.length > 0
          ? null
          : `${path}: expected a non-empty string`;
      case "$bool":
        return typeof actual === "boolean" ? null : `${path}: expected a boolean`;
      case "$array":
        return Array.isArray(actual) ? null : `${path}: expected an array`;
      case "$object":
        return actual && typeof actual === "object" && !Array.isArray(actual)
          ? null
          : `${path}: expected an object`;
      case "$null":
        return actual === null ? null : `${path}: expected null`;
      default:
        return expected === actual ? null : `${path}: expected ${JSON.stringify(expected)}`;
    }
  }
  if (typeof expected === "number") {
    return typeof actual === "number" && numbersMatch(expected, actual)
      ? null
      : `${path}: expected ${expected}, got ${JSON.stringify(actual)}`;
  }
  if (expected === null || typeof expected === "boolean") {
    return expected === actual ? null : `${path}: expected ${JSON.stringify(expected)}`;
  }
  if (Array.isArray(expected)) {
    if (!Array.isArray(actual)) return `${path}: expected an array`;
    if (actual.length !== expected.length) {
      return `${path}: expected ${expected.length} items, got ${actual.length}`;
    }
    for (let i = 0; i < expected.length; i += 1) {
      const inner = mismatch(expected[i], actual[i], `${path}[${i}]`);
      if (inner) return inner;
    }
    return null;
  }
  if (!actual || typeof actual !== "object" || Array.isArray(actual)) {
    return `${path}: expected an object`;
  }
  const want = expected as Record<string, unknown>;
  const got = actual as Record<string, unknown>;
  const wantKeys = Object.keys(want).sort();
  const gotKeys = Object.keys(got).sort();
  if (wantKeys.join("\u0000") !== gotKeys.join("\u0000")) {
    return `${path}: expected keys [${wantKeys.join(", ")}], got [${gotKeys.join(", ")}]`;
  }
  for (const key of wantKeys) {
    const inner = mismatch(want[key], got[key], `${path}.${key}`);
    if (inner) return inner;
  }
  return null;
}

/**
 * True when a fixture request is a well-formed protocol 1.0 envelope, i.e. one a conforming
 * client can put on the wire. The `errors` fixture also carries deliberately malformed
 * requests (wrong `jsonrpc`, no `id`, array `params`, another `protocol_version`).
 */
export function isWellFormed(request: FixtureRequest | undefined): request is FixtureRequest {
  if (!request) return false;
  if (request.jsonrpc !== "2.0") return false;
  if (!("id" in request)) return false;
  if (request.protocol_version !== undefined && request.protocol_version !== "1.0") return false;
  const params = request.params;
  return params === undefined || (typeof params === "object" && !Array.isArray(params));
}

/** The fixture response as a server would send it for a request with `id`. */
export function responseFor(step: FixtureStep, id: RpcId): FixtureResponse {
  const response = materialize(step.response) as FixtureResponse;
  // A null id means the server could not read the request's id (parse errors, missing id).
  return step.response.id === null ? response : { ...response, id };
}
