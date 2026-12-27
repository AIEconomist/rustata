/**
 * Replays the shared wire fixtures through a transport: every fixture request goes out through
 * the transport under test, the fake backend answers with the fixture's response, and both the
 * frame put on the wire and the decoded outcome are checked against the fixture.
 */

import { expect } from "vitest";

import { RustataClient } from "../protocol/client";
import { RpcError, type ProtocolTransport } from "../protocol/transport";
import type { DatasetPageParams, ExportFormat, RpcRequest } from "../protocol/types";
import type { Responder, SentFrame } from "./fakeServe";
import {
  isWellFormed,
  mismatch,
  responseFor,
  type FixtureRequest,
  type FixtureStep,
  type RpcFixture,
} from "./fixtures";

export interface ReplayBackend {
  setResponder(responder: Responder): void;
  userFrames(): SentFrame[];
}

/** Assert that `frame` is a protocol 1.0 request envelope. */
export function expectEnvelope(frame: RpcRequest): void {
  expect(frame.jsonrpc).toBe("2.0");
  expect(frame.protocol_version).toBe("1.0");
  expect(typeof frame.id).toBe("string");
  expect((frame.id as string).length).toBeGreaterThan(0);
  expect(typeof frame.method).toBe("string");
  expect(Object.keys(frame).sort()).toEqual(
    "params" in frame
      ? ["id", "jsonrpc", "method", "params", "protocol_version"]
      : ["id", "jsonrpc", "method", "protocol_version"],
  );
}

function expectWire(frame: RpcRequest, request: FixtureRequest): void {
  expect(frame.method).toBe(request.method);
  if (request.params === undefined) expect("params" in frame).toBe(false);
  else expect(frame.params).toEqual(request.params);
}

async function expectOutcome(step: FixtureStep, outcome: Promise<unknown>): Promise<void> {
  if (step.response.error) {
    const error = await outcome.then(
      () => null,
      (reason: unknown) => reason,
    );
    expect(error, `${step.name}: expected an RPC error`).toBeInstanceOf(RpcError);
    const rpc = error as RpcError;
    const actual: Record<string, unknown> = { code: rpc.code, message: rpc.message };
    if (rpc.data !== undefined) actual.data = rpc.data;
    expect(mismatch(step.response.error, actual), step.name).toBeNull();
  } else {
    const value = await outcome;
    expect(mismatch(step.response.result, value), step.name).toBeNull();
  }
}

/**
 * Send every request step of `fixture` through `transport.request` and check the decoded
 * result or error. Steps the transport cannot carry are skipped by `accept`.
 */
export async function replayRaw(
  transport: ProtocolTransport,
  backend: ReplayBackend,
  fixture: RpcFixture,
  accept: (step: FixtureStep) => boolean = () => true,
): Promise<number> {
  let replayed = 0;
  for (const step of fixture.steps) {
    if (!step.request || step.cancel_after_ms !== undefined || !accept(step)) continue;
    backend.setResponder((request) => responseFor(step, request.id));
    const before = backend.userFrames().length;
    const outcome = transport.request(
      step.request.method,
      step.request.params as Record<string, unknown> | undefined,
    );
    await expectOutcome(step, outcome);
    const frames = backend.userFrames().slice(before);
    expect(frames, step.name).toHaveLength(1);
    const frame = frames[0].request;
    expect(frame.jsonrpc).toBe("2.0");
    expect(frame.protocol_version).toBe("1.0");
    expect(typeof frame.id).toBe("string");
    if (isWellFormed(step.request)) {
      expectEnvelope(frame);
      expectWire(frame, step.request);
    }
    replayed += 1;
  }
  return replayed;
}

function only(params: Record<string, unknown>, ...allowed: string[]): boolean {
  return Object.keys(params).every((key) => allowed.includes(key));
}

/**
 * Issue a fixture request through the typed client. Returns null when the request cannot be
 * expressed with the typed API (deliberately invalid parameters, unknown methods).
 */
export function invokeTyped(
  client: RustataClient,
  method: string,
  raw: unknown,
): Promise<unknown> | null {
  const params = (raw ?? {}) as Record<string, unknown>;
  const str = (key: string): string | null =>
    typeof params[key] === "string" ? (params[key] as string) : null;
  switch (method) {
    case "session.info":
      return only(params) ? client.info() : null;
    case "session.eval": {
      const code = str("code");
      return code !== null && only(params, "code") ? client.eval(code) : null;
    }
    case "session.run_file": {
      const path = str("path");
      return path !== null && only(params, "path") ? client.runFile(path) : null;
    }
    case "session.cancel":
      return only(params) ? client.cancel() : null;
    case "session.inspect":
      return only(params) ? client.inspect() : null;
    case "dataset.meta":
      return only(params, "summaries") ? client.datasetMeta(params) : null;
    case "dataset.page": {
      const limit = params.limit as number | undefined;
      if (limit !== undefined && (limit < 1 || limit > 500)) return null;
      return only(params, "offset", "limit", "vars", "value_labels", "esample")
        ? client.datasetPage(params as DatasetPageParams)
        : null;
    }
    case "dataset.summary":
      return only(params, "vars") ? client.datasetSummary(params) : null;
    case "dataset.merge_counts": {
      const varName = str("var");
      return varName !== null && only(params, "var") ? client.datasetMergeCounts(varName) : null;
    }
    case "dataset.first_panel_gap":
      return only(params) ? client.datasetFirstPanelGap() : null;
    case "estimation.card":
      return only(params, "level") ? client.estimationCard(params) : null;
    case "estimation.export": {
      const format = str("format");
      if (format !== "latex" && format !== "markdown" && format !== "csv") return null;
      return only(params, "format", "level")
        ? client.estimationExport(format as ExportFormat, { level: params.level as number })
        : null;
    }
    case "events.poll":
      return only(params, "after", "max", "timeout_ms") ? client.eventsPoll(params) : null;
    case "plots.list":
      return only(params) ? client.plotsList() : null;
    case "plots.get":
      return only(params, "id") ? client.plotsGet(params.id as string | undefined) : null;
    case "files.list":
      return only(params, "dir") ? client.filesList(params.dir as string | undefined) : null;
    case "files.read_do": {
      const path = str("path");
      return path !== null && only(params, "path") ? client.filesReadDo(path) : null;
    }
    case "files.write_do": {
      const path = str("path");
      const content = str("content");
      return path !== null && content !== null && only(params, "path", "content")
        ? client.filesWriteDo(path, content)
        : null;
    }
    case "files.open_dta": {
      const path = str("path");
      return path !== null && only(params, "path") ? client.filesOpenDta(path) : null;
    }
    case "files.import_data": {
      const path = str("path");
      return path !== null && only(params, "path") ? client.filesImportData(path) : null;
    }
    case "files.save_dta": {
      const path = str("path");
      return path !== null && only(params, "path", "replace")
        ? client.filesSaveDta(path, params.replace as boolean | undefined)
        : null;
    }
    default:
      return null;
  }
}

/**
 * Issue every expressible fixture request through the typed {@link RustataClient} and check
 * that the method name and parameters on the wire equal the fixture's verbatim. Returns the
 * methods that were exercised.
 */
export async function replayTyped(
  transport: ProtocolTransport,
  backend: ReplayBackend,
  fixture: RpcFixture,
): Promise<Set<string>> {
  const client = new RustataClient(transport);
  const methods = new Set<string>();
  for (const step of fixture.steps) {
    if (!isWellFormed(step.request) || step.cancel_after_ms !== undefined) continue;
    backend.setResponder((request) => responseFor(step, request.id));
    const before = backend.userFrames().length;
    const outcome = invokeTyped(client, step.request.method, step.request.params);
    if (!outcome) continue;
    await expectOutcome(step, outcome);
    const frames = backend.userFrames().slice(before);
    expect(frames, step.name).toHaveLength(1);
    expectEnvelope(frames[0].request);
    expectWire(frames[0].request, step.request);
    methods.add(step.request.method);
  }
  return methods;
}
