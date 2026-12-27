/**
 * A windowed cache of `dataset.page` slices.
 *
 * The grid asks for the cell at (row, variable); the cache answers from the pages it holds and
 * fetches the ones it does not. Rows are fetched in pages of `pageSize` (never more than the
 * protocol's 500-row limit) and variables in chunks of `chunkSize` via the `vars` parameter, so
 * a ten-million-row, thousand-variable dataset costs a handful of small requests per viewport.
 */

import { MAX_PAGE_LIMIT } from "../protocol/constants";
import type { Cell, DatasetPage, DatasetPageParams } from "../protocol/types";

export type PageLoader = (params: DatasetPageParams) => Promise<DatasetPage>;

export interface PageCacheOptions {
  /** Rows per request (1..=500). */
  pageSize?: number;
  /** Variables per request. */
  chunkSize?: number;
  /** Pages kept before the least recently used are evicted. */
  maxPages?: number;
  /** Concurrent requests. */
  concurrency?: number;
}

export interface CacheView {
  /**
   * The session the pages are read from. Revisions are counted per session, so two sessions can
   * hold different data at the same revision: a change discards every page.
   */
  session?: string | null;
  /** Dataset identity within the session: any change discards every page. */
  revision: string;
  /** Variable names in display order. */
  variables: string[];
  valueLabels: boolean;
  esample: boolean;
}

interface Page {
  rows: Cell[][];
  esample: boolean[] | null;
  /** Whether the page was fetched with value labels applied. */
  labels: boolean;
  /** Whether the page was fetched with `e(sample)` flags. */
  withEsample: boolean;
  /** Bumped each time the page is used, for LRU eviction. */
  touched: number;
  stale: boolean;
}

export interface CellLookup {
  cell: Cell | undefined;
  /** True while a fresher copy of the page is on its way (or no copy has arrived yet). */
  pending: boolean;
}

function key(rowPage: number, chunk: number): string {
  return `${rowPage}:${chunk}`;
}

export class PageCache {
  readonly pageSize: number;
  readonly chunkSize: number;
  private readonly maxPages: number;
  private readonly concurrency: number;
  private readonly pages = new Map<string, Page>();
  private readonly inflight = new Map<string, number>();
  private readonly queue: Array<{ key: string; rowPage: number; chunk: number }> = [];
  private readonly listeners = new Set<() => void>();
  private view: CacheView = {
    session: null,
    revision: "",
    variables: [],
    valueLabels: true,
    esample: false,
  };
  private generation = 0;
  private clock = 0;
  private active = 0;
  private lastError: unknown = null;
  private revisionCounter = 0;
  /** Number of `dataset.page` requests issued since construction. */
  requestCount = 0;

  constructor(
    private readonly load: PageLoader,
    options: PageCacheOptions = {},
  ) {
    this.pageSize = Math.min(MAX_PAGE_LIMIT, Math.max(1, Math.floor(options.pageSize ?? 200)));
    this.chunkSize = Math.max(1, Math.floor(options.chunkSize ?? 40));
    this.maxPages = Math.max(4, options.maxPages ?? 96);
    this.concurrency = Math.max(1, options.concurrency ?? 4);
  }

  get error(): unknown {
    return this.lastError;
  }

  get pendingCount(): number {
    return this.inflight.size + this.queue.length;
  }

  subscribe(listener: () => void): () => void {
    this.listeners.add(listener);
    return () => {
      this.listeners.delete(listener);
    };
  }

  /** Bumped whenever cached contents change; lets a view re-read on change. */
  get version(): number {
    return this.revisionCounter;
  }

  private emit(): void {
    this.revisionCounter += 1;
    for (const listener of [...this.listeners]) listener();
  }

  /**
   * Describe what the grid is showing. A new session, revision or variable list drops every
   * page (and the replies still on their way); a new value-label or `e(sample)` setting keeps
   * the pages for display and marks them for refetch.
   */
  configure(view: CacheView): void {
    const previous = this.view;
    const session = view.session ?? null;
    const sameVariables =
      previous.variables.length === view.variables.length &&
      previous.variables.every((name, index) => name === view.variables[index]);
    this.view = {
      ...view,
      session,
      variables: sameVariables ? previous.variables : [...view.variables],
    };
    if (previous.session !== session || previous.revision !== view.revision || !sameVariables) {
      this.clear();
      return;
    }
    if (previous.valueLabels !== view.valueLabels || previous.esample !== view.esample) {
      // Requests already in flight carry the old settings: their results are discarded. The
      // pages already held stay on screen until their replacements arrive.
      this.generation += 1;
      this.inflight.clear();
      this.queue.length = 0;
      for (const page of this.pages.values()) page.stale = this.isStale(page);
    }
  }

  private isStale(page: Page): boolean {
    return page.labels !== this.view.valueLabels || (this.view.esample && !page.withEsample);
  }

  /** The cached cell at `row` for the variable at display position `column`. */
  cell(row: number, column: number): CellLookup {
    const rowPage = Math.floor(row / this.pageSize);
    const chunk = Math.floor(column / this.chunkSize);
    const id = key(rowPage, chunk);
    const page = this.pages.get(id);
    if (!page) return { cell: undefined, pending: true };
    page.touched = ++this.clock;
    const cells = page.rows[row - rowPage * this.pageSize];
    return {
      cell: cells?.[column - chunk * this.chunkSize],
      pending: page.stale,
    };
  }

  /** Whether `row` is in `e(sample)`; undefined until a page with flags has arrived. */
  inSample(row: number): boolean | undefined {
    const rowPage = Math.floor(row / this.pageSize);
    const index = row - rowPage * this.pageSize;
    for (const [id, page] of this.pages) {
      if (page.esample && id.startsWith(`${rowPage}:`)) return page.esample[index];
    }
    return undefined;
  }

  /** True when every cell of the window is cached and current. */
  isLoaded(firstRow: number, endRow: number, firstColumn: number, endColumn: number): boolean {
    for (const { id } of this.keysFor(firstRow, endRow, firstColumn, endColumn)) {
      const page = this.pages.get(id);
      if (!page || page.stale) return false;
    }
    return true;
  }

  private *keysFor(
    firstRow: number,
    endRow: number,
    firstColumn: number,
    endColumn: number,
  ): Generator<{ id: string; rowPage: number; chunk: number }> {
    if (endRow <= firstRow || endColumn <= firstColumn) return;
    const firstPage = Math.floor(Math.max(0, firstRow) / this.pageSize);
    const lastPage = Math.floor((endRow - 1) / this.pageSize);
    const firstChunk = Math.floor(Math.max(0, firstColumn) / this.chunkSize);
    const lastChunk = Math.floor((endColumn - 1) / this.chunkSize);
    for (let rowPage = firstPage; rowPage <= lastPage; rowPage += 1) {
      for (let chunk = firstChunk; chunk <= lastChunk; chunk += 1) {
        yield { id: key(rowPage, chunk), rowPage, chunk };
      }
    }
  }

  /**
   * Make sure the pages covering the window are cached and current, fetching what is missing.
   * Requests for windows the grid has since scrolled away from are dropped from the queue.
   */
  ensure(firstRow: number, endRow: number, firstColumn: number, endColumn: number): void {
    if (this.view.variables.length === 0) return;
    const wanted = [...this.keysFor(firstRow, endRow, firstColumn, endColumn)];
    const wantedIds = new Set(wanted.map((item) => item.id));
    // Only the newest window matters: forget queued requests outside it.
    for (let i = this.queue.length - 1; i >= 0; i -= 1) {
      if (!wantedIds.has(this.queue[i].key)) this.queue.splice(i, 1);
    }
    for (const item of wanted) {
      const page = this.pages.get(item.id);
      if (page && !page.stale) continue;
      if (this.inflight.has(item.id)) continue;
      if (this.queue.some((queued) => queued.key === item.id)) continue;
      this.queue.push({ key: item.id, rowPage: item.rowPage, chunk: item.chunk });
    }
    this.pump();
  }

  private pump(): void {
    while (this.active < this.concurrency && this.queue.length > 0) {
      const next = this.queue.shift();
      if (!next) break;
      void this.fetch(next.key, next.rowPage, next.chunk);
    }
  }

  private async fetch(id: string, rowPage: number, chunk: number): Promise<void> {
    const generation = this.generation;
    const view = this.view;
    const vars = view.variables.slice(chunk * this.chunkSize, (chunk + 1) * this.chunkSize);
    if (vars.length === 0) return;
    const params: DatasetPageParams = { offset: rowPage * this.pageSize, limit: this.pageSize };
    // When the whole dataset fits in one chunk the server sends every variable in order.
    if (view.variables.length > this.chunkSize) params.vars = vars;
    if (!view.valueLabels) params.value_labels = false;
    if (view.esample) params.esample = true;
    this.inflight.set(id, generation);
    this.active += 1;
    this.requestCount += 1;
    try {
      const page = await this.load(params);
      if (generation !== this.generation) return;
      this.pages.set(id, {
        rows: page.rows,
        esample: page.esample,
        labels: view.valueLabels,
        withEsample: view.esample,
        touched: ++this.clock,
        stale: false,
      });
      this.lastError = null;
      this.evict();
    } catch (error) {
      if (generation === this.generation) this.lastError = error;
    } finally {
      this.active -= 1;
      if (this.inflight.get(id) === generation) this.inflight.delete(id);
      this.emit();
      this.pump();
    }
  }

  private evict(): void {
    if (this.pages.size <= this.maxPages) return;
    const byAge = [...this.pages.entries()].sort((a, b) => a[1].touched - b[1].touched);
    for (const [id] of byAge.slice(0, this.pages.size - this.maxPages)) this.pages.delete(id);
  }

  /** Drop every page, and the result of every request still in flight. */
  clear(): void {
    this.generation += 1;
    this.pages.clear();
    this.inflight.clear();
    this.queue.length = 0;
    this.lastError = null;
  }
}
