/**
 * Wire types of rustata-protocol 1.0. Field names, enum tags and nullability match the Rust
 * definitions (`crates/rustata-protocol`, `rustata_kernel::plot`) and the fixtures in
 * `tests/protocol_fixtures/` exactly; nothing here is renamed for the UI.
 */

// ---------------------------------------------------------------------------------------------
// JSON-RPC envelopes
// ---------------------------------------------------------------------------------------------

/** A JSON-RPC id: protocol 1.0 has no notifications, so every request carries one. */
export type RpcId = string | number | null;

export interface RpcRequest {
  jsonrpc: "2.0";
  protocol_version?: string;
  id: RpcId;
  method: string;
  params?: Record<string, unknown>;
}

export interface RpcErrorObject {
  code: number;
  message: string;
  data?: unknown;
}

/** Exactly one of `result` / `error` is present. */
export interface RpcResponse<T = unknown> {
  jsonrpc: "2.0";
  protocol_version: string;
  id: RpcId;
  result?: T;
  error?: RpcErrorObject;
}

// ---------------------------------------------------------------------------------------------
// Cells and scalars
// ---------------------------------------------------------------------------------------------

/** Any of Stata's 27 missing values: `.` (system) or `.a`-`.z` (extended). */
export interface MissingValue {
  missing: string;
}

/** A numeric cell that has a value label (only when value labels were requested). */
export interface LabeledValue {
  value: number;
  label: string;
}

/** A binary `strL` cell. */
export interface BinaryValue {
  binary_bytes: number;
}

/** One `dataset.page` cell. */
export type Cell = number | string | null | MissingValue | LabeledValue | BinaryValue;

/** A Stata scalar: number, string, or a missing value. */
export type ScalarValue = number | string | null | MissingValue;

/** One matrix cell. */
export type MatrixCell = number | null | MissingValue;

// ---------------------------------------------------------------------------------------------
// session.*
// ---------------------------------------------------------------------------------------------

export interface SessionInfo {
  protocol_version: string;
  session_id: string;
  /** Name of the workspace root directory (never a host path). */
  workspace: string;
  busy: boolean;
  request_id: RpcId;
  last_event_seq: number;
  event_capacity: number;
  methods: string[];
}

/** Built-in Rustata equivalent for a binary-only community package. */
export interface NativeEquivalentHint {
  commands: string[];
  note: string;
}

/**
 * Structured, privacy-safe diagnostic attached to `r(199)` refusals of binary-only SSC/net
 * packages or compiled `.mlib`/`.mo` Mata libraries. Contains only package names and binary
 * basenames — never host paths or user data.
 */
export interface BinaryPackageDiagnostic {
  kind: "binary_only_package";
  context?: "install" | "runtime_library" | string;
  package: string;
  function?: string | null;
  binary_members: string[];
  binary_kind: "mlib" | "plugin" | "mixed" | string;
  reason: string;
  source_install_hint: string;
  native_equivalent?: NativeEquivalentHint | null;
  request_snippet: string;
}

/** A Stata error: a return code, its diagnostic text, and optional structured guidance. */
export interface StataError {
  rc: number;
  message: string;
  /**
   * The word of the command that failed, as typed (`reg`), also inside a do-file or loop: the
   * line of a program in the code, but an installed program itself. Null if none was reached.
   */
  command?: string | null;
  diagnostic?: BinaryPackageDiagnostic | null;
}

/** Result of `session.eval` and `session.run_file`. Stata errors are results, not RPC errors. */
export interface ExecResult {
  rc: number;
  ok: boolean;
  cancelled: boolean;
  output: string;
  output_truncated: boolean;
  error: StataError | null;
  dataset_revision: number;
  structural_revision: number;
  n_obs: number;
  n_vars: number;
  estimation_changed: boolean;
  /** Visible fits preceding the final active estimation, in execution order. */
  earlier_estimation_cards?: EstimationCard[];
  estimation_card: EstimationCard | null;
  plots_added: string[];
  /** What `browse`, `edit` and `doedit` ask to bring into view: each window at most once. */
  windows: WindowRequest[];
  duration_ms: number;
}

export type WindowRequest =
  | {
      window: "data";
      /** The first variable the command named. */
      variable: string | null;
      /** The first observation (from 1) that its `if` and `in` select. */
      observation: number | null;
      /** False for `browse, nolabel`. */
      value_labels: boolean;
    }
  | {
      window: "editor";
      /** The do-file to open, for `files.read_do`. Null for `doedit` alone. */
      path: string | null;
    };

export interface CancelResult {
  requested: boolean;
  /** Id of the request that was interrupted, or null when the session was idle. */
  request_id: RpcId;
}

export interface MatrixValue {
  rows: number;
  cols: number;
  row_names: string[];
  col_names: string[];
  /** Row-major values; null when the matrix is too large to inline (`truncated`). */
  values: MatrixCell[][] | null;
  truncated: boolean;
}

/** An `r()` / `e()` namespace. */
export interface ReturnStore {
  scalars: Record<string, ScalarValue>;
  macros: Record<string, string>;
  matrices: Record<string, MatrixValue>;
}

export interface PlotSummary {
  id: string;
  kind: PlotKind;
  title: string | null;
}

export interface InspectResult {
  session_id: string;
  /** Working directory relative to the workspace root (`.` at the root). */
  working_directory: string;
  dataset: {
    n_obs: number;
    n_vars: number;
    dataset_revision: number;
    structural_revision: number;
    changed: boolean;
  };
  r: ReturnStore;
  e: ReturnStore;
  has_esample: boolean;
  estimation_generation: number;
  stored_estimates: string[];
  globals: Record<string, string>;
  /** Names of local macros in the current interactive frame (never values). */
  local_names: string[];
  scalars: Record<string, ScalarValue>;
  matrices: Record<string, MatrixValue>;
  plots: PlotSummary[];
  histogram_build_count: number;
}

// ---------------------------------------------------------------------------------------------
// dataset.*
// ---------------------------------------------------------------------------------------------

/** Fixed-bin histogram of a numeric column's non-missing values over `[min, max]`. */
export interface ColumnHistogram {
  min: number;
  max: number;
  /** Width of each bin (0 for a constant column, which has one bin). */
  bin_width: number;
  counts: number[];
}

export interface ValueCount {
  value: string;
  count: number;
}

export interface MissingTagCount {
  tag: string;
  count: number;
}

/** Statistics of a column summary (as nested in `dataset.meta` variables). */
export interface SummaryStats {
  non_missing_count: number;
  /** System-missing observations, or empty strings for string columns. */
  missing_count: number;
  /** Extended-missing (`.a`-`.z`) observations. */
  extended_missing_count: number;
  /** Observed numeric missing tags in Stata order (`.` then `.a`-`.z`); empty for strings. */
  missing_tags?: MissingTagCount[];
  min: number | null;
  max: number | null;
  mean: number | null;
  sd: number | null;
  histogram: ColumnHistogram | null;
  top_values: ValueCount[];
}

export interface VariableMeta {
  index: number;
  name: string;
  /** `byte`, `int`, `long`, `float`, `double`, `str#` or `strL`. */
  storage_type: string;
  is_numeric: boolean;
  /** Display format (`%9.0g`, ...). */
  format: string;
  label: string | null;
  value_label: string | null;
  /** Cached column summary; null when requested with `summaries: false`. */
  summary: SummaryStats | null;
}

export interface PanelDeclaration {
  panel_var: string | null;
  time_var: string;
  delta: number;
}

export interface DatasetMeta {
  n_obs: number;
  n_vars: number;
  dataset_revision: number;
  structural_revision: number;
  label: string | null;
  changed: boolean;
  sort_keys: string[];
  /** Declared `xtset` / `tsset` layout when valid on the current dataset, else null. */
  panel?: PanelDeclaration | null;
  variables: VariableMeta[];
  value_label_names: string[];
  has_esample: boolean;
  estimation_generation: number;
  cached: boolean;
  histogram_build_count: number;
}

export interface DatasetMetaParams {
  summaries?: boolean;
  /** The `variables_token` of the list the caller holds, or `""` to get one with the list. */
  variables_token?: string;
}

/** `dataset.meta` on the wire: a variable list that the caller already holds is left out. */
export interface DatasetMetaReply extends Omit<DatasetMeta, "variables"> {
  /** `null`: still the list that the token in the request names. */
  variables: VariableMeta[] | null;
  /** Names the content of the list. Absent when the request had no token or the server knows none. */
  variables_token?: string;
}

export interface PageColumn {
  index: number;
  name: string;
  storage_type: string;
  is_numeric: boolean;
  format: string;
  value_label: string | null;
}

export interface DatasetPageParams {
  offset?: number;
  /** 1..=500. */
  limit?: number;
  vars?: string[];
  /** When false, labeled cells come back as plain numbers. Defaults to true. */
  value_labels?: boolean;
  /** When true, `esample` flags the rows of the window that are in `e(sample)`. */
  esample?: boolean;
}

export interface DatasetPage {
  /** First row of the window (clamped to `n_obs`). */
  offset: number;
  limit: number;
  n_obs: number;
  dataset_revision: number;
  structural_revision: number;
  columns: PageColumn[];
  rows: Cell[][];
  esample: boolean[] | null;
}

export interface ColumnSummary extends SummaryStats {
  index: number;
  name: string;
  storage_type: string;
  is_numeric: boolean;
  format: string;
  label: string | null;
  value_label: string | null;
  n_obs: number;
}

export interface DatasetSummary {
  dataset_revision: number;
  cached: boolean;
  histogram_build_count: number;
  columns: ColumnSummary[];
}

export type MergeCountKind = "code" | "other" | "missing";

export interface MergeCountEntry {
  kind: MergeCountKind;
  code: number | null;
  label: string | null;
  count: number;
  first_obs: number;
}

export interface MergeCountsResult {
  dataset_revision: number;
  var: string;
  label: string | null;
  value_label: string | null;
  total_obs: number;
  counts: MergeCountEntry[];
}

export interface FirstPanelGapResult {
  dataset_revision: number;
  panel_var: string | null;
  time_var: string;
  delta: number;
  found: boolean;
  row_1based: number | null;
  panel_value: number | null;
  panel_label: string | null;
  prev_time: number | null;
  next_time: number | null;
}

// ---------------------------------------------------------------------------------------------
// estimation.*
// ---------------------------------------------------------------------------------------------

export interface CardCoefficient {
  equation: string | null;
  term: string;
  estimate: number;
  std_error: number | null;
  statistic: number | null;
  p_value: number | null;
  ci_low: number | null;
  ci_high: number | null;
  /** Omitted or base-level term (zero coefficient with zero variance). */
  omitted: boolean;
}

export interface CardStat {
  name: string;
  label: string;
  value: number;
}

export interface WireCardExtras {
  absorbed?: string | null;
  clustvar?: string | null;
  num_singletons?: number | null;
  rkf?: number | null;
  widstat?: number | null;
}

export interface EstimationCard {
  cmd: string;
  cmdline: string | null;
  title: string | null;
  depvar: string | null;
  vce: string | null;
  n_obs: number | null;
  /** `"t"` when `e(df_r)` is present, otherwise `"z"`. */
  statistic: string;
  df_r: number | null;
  level: number;
  coefficients: CardCoefficient[];
  stats: CardStat[];
  estimation_generation: number;
  /** Estimator details captured while `e()` was active (FE, cluster var, singletons, IV F). */
  extras?: WireCardExtras | null;
}

export type ExportFormat = "latex" | "markdown" | "csv";

export interface EstimationExport {
  format: ExportFormat;
  content: string;
}

// ---------------------------------------------------------------------------------------------
// files.*
// ---------------------------------------------------------------------------------------------

export interface FileEntry {
  name: string;
  /** Workspace-relative, `/`-separated. */
  path: string;
  kind: "dir" | "file" | "other";
  size: number | null;
  /** Lower-cased extension without the dot. */
  extension: string | null;
  symlink: boolean;
}

export interface FileList {
  dir: string;
  entries: FileEntry[];
  truncated: boolean;
}

export interface DoFile {
  path: string;
  content: string;
  bytes: number;
  /** True when the file was not valid UTF-8 and was decoded lossily. */
  lossy: boolean;
}

export interface WriteResult {
  path: string;
  bytes: number;
}

export interface OpenDtaResult {
  path: string;
  n_obs: number;
  n_vars: number;
  dataset_revision: number;
  structural_revision: number;
}

// ---------------------------------------------------------------------------------------------
// plots.* (rustata_kernel::plot)
// ---------------------------------------------------------------------------------------------

export type PlotKind = "twoway" | "histogram" | "binscatter" | "coefplot" | "graph";
export type Orientation = "vertical" | "horizontal";
export type LegendPosition = "bottom" | "top" | "left" | "right" | "inside";
export type HistogramScale = "density" | "fraction" | "frequency" | "percent";

export interface AxisTick {
  value: number;
  label: string;
}

/** A kernel-resolved axis: the drawn data domain and its ticks with formatted labels. */
export interface AxisSpec {
  domain: [number, number];
  ticks: AxisTick[];
}

export interface LegendSpec {
  show: boolean;
  labels: string[];
  position: LegendPosition;
  rows: number | null;
  cols: number | null;
}

export interface PlotPanel {
  id: string;
  label: string;
  by_values: string[];
}

export interface LayerStyle {
  color: string | null;
  marker: string | null;
  line_pattern: string | null;
  line_width: number | null;
  fill_opacity: number | null;
}

export interface HistogramBin {
  start: number;
  end: number;
  count: number;
  density: number;
  fraction: number;
}

export interface CoefEntry {
  equation: string | null;
  term: string;
  estimate: number;
  /**
   * Standard error; null when it is unavailable (no `e(V)`, or a missing, negative or
   * non-finite diagonal entry). A zero posted in `e(V)` stays 0.
   */
  se: number | null;
  /** Lower confidence bound; null when no interval is drawn (no standard error, or `noci`). */
  ci_low: number | null;
  /** Upper confidence bound (null exactly when `ci_low` is null). */
  ci_high: number | null;
}

interface LayerBase {
  label: string | null;
  /** Facet the layer is drawn in (null = the single panel). */
  panel: string | null;
  style: LayerStyle;
  /** Series colour as an index 0..8 into the renderer's theme palette; never a hex value. */
  palette_slot: number | null;
}

export type Point = [number, number];
/**
 * `[x, y1, y2]`: the two y values of a range plot at `x`, in drawing order (`[x, low, high]` for
 * an `rcap`).
 */
export type Interval = [number, number, number];

export type PlotLayer =
  | (LayerBase & { type: "scatter"; points: Point[] })
  | (LayerBase & { type: "line"; points: Point[] })
  | (LayerBase & { type: "connected"; points: Point[] })
  | (LayerBase & { type: "bar"; bars: Point[]; bar_width: number | null })
  | (LayerBase & { type: "rcap"; intervals: Interval[] })
  /** `twoway rarea` and the `lfitci` band: the region between the y1 and y2 paths. */
  | (LayerBase & { type: "rarea"; intervals: Interval[] })
  /** `twoway rline` (and `lfitci, ciplot(rline)`): the y1 path and the y2 path. */
  | (LayerBase & { type: "rline"; intervals: Interval[] })
  | (LayerBase & { type: "area"; points: Point[]; baseline: number })
  | (LayerBase & { type: "lfit"; points: Point[]; slope: number; intercept: number })
  | (LayerBase & { type: "histogram"; bins: HistogramBin[]; scale: HistogramScale })
  | (LayerBase & {
      type: "binscatter";
      bins: Point[];
      fit_line: Point[] | null;
      n_quantiles: number;
      controls: string[];
      absorb: string[];
    })
  | (LayerBase & {
      type: "coefplot";
      model: string;
      horizontal: boolean;
      level: number;
      entries: CoefEntry[];
    });

export type PlotLayerType = PlotLayer["type"];

export interface PlotSpec {
  id: string;
  kind: PlotKind;
  name: string | null;
  command: string | null;
  title: string | null;
  subtitle: string | null;
  note: string | null;
  x_title: string | null;
  y_title: string | null;
  x_lines: number[];
  y_lines: number[];
  x_ticks: AxisTick[];
  y_ticks: AxisTick[];
  x_range: [number, number] | null;
  y_range: [number, number] | null;
  x_log: boolean;
  y_log: boolean;
  /** Kernel-resolved x axis; null = the renderer resolves it. */
  x_axis: AxisSpec | null;
  y_axis: AxisSpec | null;
  legend: LegendSpec;
  by_groups: string[];
  panels: PlotPanel[];
  orientation: Orientation;
  layers: PlotLayer[];
  /** Deterministic standalone SVG written by `graph export`, when one has been produced. */
  svg: string | null;
  metadata: Record<string, unknown>;
}

// ---------------------------------------------------------------------------------------------
// events
// ---------------------------------------------------------------------------------------------

export type EventKind = "output" | "state_changed" | "plot_added" | "cancelled" | "error";

export type StateChange = "dataset" | "structure" | "estimation" | "working_directory";

export interface StateChangedData {
  changes: StateChange[];
  dataset_revision: number;
  structural_revision: number;
  n_obs: number;
  n_vars: number;
  estimation_generation: number;
  working_directory: string;
}

interface EventBase {
  /** Strictly increasing, starting at 1. */
  seq: number;
  /** Id of the request whose execution produced the event (null for out-of-band work). */
  request_id: RpcId;
}

export type SessionEvent =
  | (EventBase & { kind: "output"; data: { text: string } })
  | (EventBase & { kind: "state_changed"; data: StateChangedData })
  | (EventBase & { kind: "plot_added"; data: { plot: PlotSpec } })
  | (EventBase & { kind: "cancelled"; data: StataError })
  | (EventBase & { kind: "error"; data: StataError });

/** A window of events returned by `events.poll`. */
export interface EventBatch {
  events: SessionEvent[];
  /** Pass as `after` to continue reading. */
  next_after: number;
  /** Oldest retained `seq` (0 when the ring is empty). */
  oldest_seq: number;
  /** True when events after the requested cursor were already evicted. */
  dropped: boolean;
}

export interface EventsPollParams {
  after?: number;
  /** 1..=1024. */
  max?: number;
  /** At most 30000. */
  timeout_ms?: number;
}

/** The JSON-RPC notification envelope transports push for each event (`Event::to_notification`). */
export interface EventNotification {
  jsonrpc: "2.0";
  method: "event";
  params: { protocol_version: string } & SessionEvent;
}
