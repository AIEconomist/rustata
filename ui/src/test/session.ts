/**
 * A scripted `rustata` session for store and component tests. Its replies come from the shared
 * wire fixtures in `tests/protocol_fixtures/`, so what the UI is tested against is what the
 * protocol tests pin; a test overrides single methods to stage a scenario.
 */

import type {
  DatasetMeta,
  EstimationCard,
  ExecResult,
  InspectResult,
  PlotSpec,
  RpcRequest,
} from "../protocol/types";
import { fail, ok, type Responder, type WireResponse } from "./fakeServe";
import { loadFixture, materialize, type RpcFixture } from "./fixtures";

/** The materialized `result` of one named step of a fixture file. */
export function fixtureResult<T>(file: string, stepName: string): T {
  const step = loadFixture<RpcFixture>(file).steps.find((item) => item.name === stepName);
  if (!step || step.response.result === undefined) {
    throw new Error(`${file} has no result step named ${stepName}`);
  }
  return materialize(step.response.result) as T;
}

/** Throw from a handler to answer with a JSON-RPC error. */
export class RpcFailure extends Error {
  constructor(
    readonly code: number,
    message: string,
    readonly data?: unknown,
  ) {
    super(message);
  }
}

export type Handler = (params: Record<string, unknown>, request: RpcRequest) => unknown;

/** A promise a test resolves by hand, to hold a request open. */
export interface Deferred<T> {
  promise: Promise<T>;
  resolve(value: T): void;
}

export function deferred<T>(): Deferred<T> {
  let resolve!: (value: T) => void;
  const promise = new Promise<T>((done) => {
    resolve = done;
  });
  return { promise, resolve };
}

export class SessionScript {
  /** Every request the client sent, in order. */
  readonly requests: RpcRequest[] = [];
  private readonly handlers = new Map<string, Handler>();

  /** Answer `method` with `handler` (or with a fixed result). */
  on(method: string, handler: Handler | object | null): this {
    this.handlers.set(method, typeof handler === "function" ? (handler as Handler) : () => handler);
    return this;
  }

  /** The requests sent for one method. */
  calls(method: string): RpcRequest[] {
    return this.requests.filter((request) => request.method === method);
  }

  readonly respond: Responder = async (request): Promise<WireResponse> => {
    this.requests.push(request);
    const handler = this.handlers.get(request.method);
    if (!handler) return fail(request.id, -32601, `method not found: ${request.method}`);
    try {
      const params = (request.params ?? {}) as Record<string, unknown>;
      return ok(request.id, await handler(params, request));
    } catch (error) {
      if (error instanceof RpcFailure) return fail(request.id, error.code, error.message, error.data);
      throw error;
    }
  };
}

/**
 * `session.cancel` as the session answers it while the last `session.eval` sent to `script` is
 * executing: the reply names the request that was interrupted (`session_cancel.json`).
 */
export function interrupted(script: SessionScript): Handler {
  return () => ({ requested: true, request_id: script.calls("session.eval").at(-1)?.id ?? null });
}

/** An `ExecResult` like the fixture's `display 1+1`, with overrides. */
export function execResult(overrides: Partial<ExecResult> = {}): ExecResult {
  return { ...fixtureResult<ExecResult>("session_eval.json", "display"), ...overrides };
}

/** The estimation card of the `estimation_card` fixture, as generation `generation`. */
export function fixtureCard(generation = 1): EstimationCard {
  return {
    ...fixtureResult<EstimationCard>("estimation_card.json", "card"),
    estimation_generation: generation,
  };
}

interface PlotFixture extends RpcFixture {
  round_trip: PlotSpec[];
  setup: { plots: PlotSpec[] };
}

/** The histogram the `plot_spec` fixture session holds (`plot-1`). */
export function fixturePlot(): PlotSpec {
  return structuredClone(loadFixture<PlotFixture>("plot_spec.json").setup.plots[0]);
}

/** The `plot_spec` fixture's round-trip spec: every layer type, two `by()` panels. */
export function kitchenSinkPlot(): PlotSpec {
  return structuredClone(loadFixture<PlotFixture>("plot_spec.json").round_trip[0]);
}

/**
 * A session in the state the fixtures describe: the `dataset_meta` dataset in memory, the
 * `session_inspect` results, the `files` workspace, and `session.eval` answering each fixture's
 * code with that fixture's result (anything else echoes like `display`).
 */
export function fixtureSession(): SessionScript {
  const script = new SessionScript();
  const evals = new Map<string, ExecResult>();
  const files = ["session_eval.json", "events.json", "session_cancel.json"];
  for (const file of files) {
    for (const step of loadFixture<RpcFixture>(file).steps) {
      const code = (step.request?.params as { code?: unknown } | undefined)?.code;
      if (step.request?.method !== "session.eval" || typeof code !== "string") continue;
      if (step.response.result === undefined || evals.has(code)) continue;
      evals.set(code, materialize(step.response.result) as ExecResult);
    }
  }

  const page = fixtureResult<Record<string, unknown>>(
    "dataset_page.json",
    "full_window_with_labels_and_esample",
  );
  const workspace = loadFixture<RpcFixture>("files.json");
  const fileStep = (name: string) => fixtureResult<Record<string, unknown>>("files.json", name);

  script
    .on("session.inspect", () => fixtureResult<InspectResult>("session_inspect.json", "inspect"))
    .on("dataset.meta", () => fixtureResult<DatasetMeta>("dataset_meta.json", "meta"))
    .on("dataset.page", (params) => ({
      ...page,
      offset: params.offset ?? 0,
      limit: params.limit ?? 100,
      esample: params.esample ? page.esample : null,
    }))
    .on("session.eval", (params) => evals.get(String(params.code)) ?? execResult())
    .on("session.run_file", (params) =>
      String(params.path).includes("fail")
        ? fixtureResult<ExecResult>("session_run_file.json", "run_stops_at_error")
        : fixtureResult<ExecResult>("session_run_file.json", "run_inferred_extension"),
    )
    .on("session.cancel", () => ({ requested: false, request_id: null }))
    .on("plots.get", () => ({ plot: fixturePlot() }))
    .on("plots.list", () => ({ plots: [] }))
    .on("files.list", (params) => {
      if (params.dir === undefined) return fileStep("list_root_hides_escapes");
      if (params.dir === "sub") return fileStep("list_subdirectory");
      const denied = workspace.steps.find((step) => step.name === "list_parent_denied");
      throw new RpcFailure(-32001, denied?.response.error?.message ?? "workspace denied");
    })
    .on("files.read_do", (params) => {
      if (String(params.path).startsWith("analysis")) return fileStep("read_do_inferred_extension");
      throw new RpcFailure(-32002, `file ${String(params.path)} not found`, { rc: 601 });
    })
    .on("files.write_do", (params) => ({
      path: String(params.path).endsWith(".do") ? params.path : `${String(params.path)}.do`,
      bytes: new TextEncoder().encode(String(params.content)).length,
    }))
    .on("files.open_dta", () => fileStep("open_dta"));
  return script;
}
