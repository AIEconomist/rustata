/**
 * A synthetic dataset server for grid tests: it answers `dataset.page` for a dataset of any size
 * (ten million rows by default) by computing each requested slice, so tests exercise real paged
 * windows without materializing the dataset.
 *
 * Column 0 is a value-labelled byte (`L0`/`L1`/`L2`), with `.a` on every 7th row and `.` on every
 * 11th; the other columns hold `row * 1000 + column`. Even rows are in `e(sample)`.
 */

import type {
  Cell,
  DatasetMeta,
  DatasetPage,
  DatasetPageParams,
  VariableMeta,
} from "../protocol/types";

export const SYNTHETIC_ROWS = 10_000_000;

export interface PageLoaderHandle {
  load: (params: DatasetPageParams) => Promise<DatasetPage>;
  calls: DatasetPageParams[];
  /** Hold responses until `release()` is called. */
  setHold(value: boolean): void;
  release(): void;
}

export interface SyntheticOptions {
  nObs?: number;
  /** Put `.a` / `.` missing values in column 0. */
  missing?: boolean;
}

export function syntheticCell(
  row: number,
  column: number,
  labels: boolean,
  missing: boolean,
): Cell {
  if (column === 0) {
    if (missing && row % 7 === 3) return { missing: ".a" };
    if (missing && row % 11 === 5) return { missing: "." };
    return labels ? { value: row % 3, label: `L${row % 3}` } : row % 3;
  }
  return row * 1000 + column;
}

export function makePageLoader(
  variables: string[],
  options: SyntheticOptions = {},
): PageLoaderHandle {
  const nObs = options.nObs ?? SYNTHETIC_ROWS;
  const missing = options.missing ?? false;
  const calls: DatasetPageParams[] = [];
  const pending: Array<() => void> = [];
  let hold = false;

  const page = (params: DatasetPageParams): DatasetPage => {
    const offset = Math.min(params.offset ?? 0, nObs);
    const limit = params.limit ?? 100;
    if (limit < 1 || limit > 500) throw new Error("params.limit must be between 1 and 500");
    const names = params.vars ?? variables;
    const count = Math.max(0, Math.min(limit, nObs - offset));
    const labels = params.value_labels !== false;
    const rows: Cell[][] = Array.from({ length: count }, (_, i) =>
      names.map((name) => syntheticCell(offset + i, variables.indexOf(name), labels, missing)),
    );
    return {
      offset,
      limit,
      n_obs: nObs,
      dataset_revision: 1,
      structural_revision: 1,
      columns: names.map((name) => {
        const index = variables.indexOf(name);
        return {
          index,
          name,
          storage_type: index === 0 ? "byte" : "double",
          is_numeric: true,
          format: index === 0 ? "%8.0g" : "%12.0g",
          value_label: index === 0 ? "lbl" : null,
        };
      }),
      rows,
      esample: params.esample ? rows.map((_, i) => (offset + i) % 2 === 0) : null,
    };
  };

  return {
    calls,
    load(params) {
      calls.push(params);
      if (!hold) {
        try {
          return Promise.resolve(page(params));
        } catch (error) {
          return Promise.reject(error);
        }
      }
      return new Promise<DatasetPage>((resolve) => {
        pending.push(() => resolve(page(params)));
      });
    },
    setHold(value) {
      hold = value;
    },
    release() {
      for (const resolve of pending.splice(0)) resolve();
    },
  };
}

const STORAGE_CYCLE = ["byte", "int", "long", "float", "double", "str12", "strL"];

/** `dataset.meta` for the synthetic dataset, with a cached histogram per numeric column. */
export function syntheticMeta(
  variables: string[],
  options: SyntheticOptions & { hasEsample?: boolean; storageTypes?: string[] } = {},
): DatasetMeta {
  const nObs = options.nObs ?? SYNTHETIC_ROWS;
  const metas: VariableMeta[] = variables.map((name, index) => {
    const storage = options.storageTypes?.[index] ?? (index === 0 ? "byte" : "double");
    const isString = storage.startsWith("str");
    return {
      index,
      name,
      storage_type: storage,
      is_numeric: !isString,
      format: isString ? "%12s" : index === 0 ? "%8.0g" : "%12.0g",
      label: index === 1 ? "Second variable" : null,
      value_label: index === 0 ? "lbl" : null,
      summary: {
        non_missing_count: nObs,
        missing_count: 0,
        extended_missing_count: index === 0 && options.missing ? Math.floor(nObs / 7) : 0,
        missing_tags:
          index === 0 && options.missing && Math.floor(nObs / 7) > 0
            ? [{ tag: ".a", count: Math.floor(nObs / 7) }]
            : [],
        min: isString ? null : 0,
        max: isString ? null : 2,
        mean: isString ? null : 1,
        sd: isString ? null : 0.8,
        histogram: isString
          ? null
          : {
              min: 0,
              max: 2,
              bin_width: 0.1,
              counts: Array.from({ length: 20 }, (_, bin) => ((bin * 7 + index) % 9) + 1),
            },
        top_values: isString ? [{ value: "a", count: nObs }] : [],
      },
    };
  });
  return {
    n_obs: nObs,
    n_vars: variables.length,
    dataset_revision: 1,
    structural_revision: 1,
    label: "Synthetic",
    changed: false,
    sort_keys: [],
    panel: null,
    variables: metas,
    value_label_names: ["lbl"],
    has_esample: options.hasEsample ?? false,
    estimation_generation: options.hasEsample ? 1 : 0,
    cached: true,
    histogram_build_count: 1,
  };
}

export { STORAGE_CYCLE };
