import { describe, expect, it } from "vitest";

import { makePageLoader } from "../test/dataset";
import { PageCache } from "./pageCache";

const settle = async () => {
  for (let i = 0; i < 6; i += 1) await Promise.resolve();
};

const VARS = Array.from({ length: 100 }, (_, i) => `v${i}`);
const VIEW = { revision: "1", variables: VARS, valueLabels: true, esample: false };

describe("PageCache", () => {
  it("fetches real slices of a ten-million-row dataset, never more than 500 rows", async () => {
    const loader = makePageLoader(VARS);
    const cache = new PageCache(loader.load, { pageSize: 200, chunkSize: 40 });
    cache.configure(VIEW);

    cache.ensure(9_999_950, 10_000_000, 0, 10);
    await settle();

    expect(loader.calls).toEqual([{ offset: 9_999_800, limit: 200, vars: VARS.slice(0, 40) }]);
    expect(cache.cell(9_999_999, 3)).toEqual({ cell: 9_999_999_003, pending: false });
    expect(cache.cell(9_999_999, 0).cell).toEqual({ value: 0, label: "L0" });
    expect(cache.cell(5, 3)).toEqual({ cell: undefined, pending: true });
  });

  it("clamps the page size to the protocol limit", () => {
    expect(new PageCache(makePageLoader(VARS).load, { pageSize: 5_000 }).pageSize).toBe(500);
    expect(new PageCache(makePageLoader(VARS).load, { pageSize: 0 }).pageSize).toBe(1);
  });

  it("requests column chunks by name and omits vars when everything fits", async () => {
    const loader = makePageLoader(VARS);
    const cache = new PageCache(loader.load, { pageSize: 200, chunkSize: 40 });
    cache.configure(VIEW);
    cache.ensure(0, 30, 35, 45);
    await settle();
    expect(loader.calls.map((call) => call.vars)).toEqual([VARS.slice(0, 40), VARS.slice(40, 80)]);
    expect(cache.cell(2, 44).cell).toBe(2_044);

    const small = makePageLoader(["a", "b"]);
    const narrow = new PageCache(small.load, { pageSize: 200, chunkSize: 40 });
    narrow.configure({ ...VIEW, variables: ["a", "b"] });
    narrow.ensure(0, 10, 0, 2);
    await settle();
    expect(small.calls).toEqual([{ offset: 0, limit: 200 }]);
  });

  it("does not refetch cached or in-flight pages", async () => {
    const loader = makePageLoader(VARS);
    const cache = new PageCache(loader.load);
    cache.configure(VIEW);
    loader.setHold(true);
    cache.ensure(0, 30, 0, 10);
    cache.ensure(0, 30, 0, 10);
    expect(loader.calls).toHaveLength(1);
    expect(cache.pendingCount).toBe(1);
    loader.release();
    await settle();
    cache.ensure(10, 50, 0, 10);
    expect(loader.calls).toHaveLength(1);
    expect(cache.isLoaded(0, 30, 0, 10)).toBe(true);
    expect(cache.pendingCount).toBe(0);
  });

  it("notifies subscribers when a page arrives", async () => {
    const loader = makePageLoader(VARS);
    const cache = new PageCache(loader.load);
    cache.configure(VIEW);
    let notified = 0;
    const unsubscribe = cache.subscribe(() => {
      notified += 1;
    });
    cache.ensure(0, 10, 0, 5);
    await settle();
    expect(notified).toBe(1);
    unsubscribe();
    cache.ensure(400, 410, 0, 5);
    await settle();
    expect(notified).toBe(1);
  });

  it("turning value labels off refetches with value_labels:false and keeps the old page on screen", async () => {
    const loader = makePageLoader(VARS);
    const cache = new PageCache(loader.load);
    cache.configure(VIEW);
    cache.ensure(0, 10, 0, 5);
    await settle();

    loader.setHold(true);
    cache.configure({ ...VIEW, valueLabels: false });
    // Stale-while-revalidate: the labelled cell is still readable, flagged as pending.
    expect(cache.cell(4, 0)).toEqual({ cell: { value: 1, label: "L1" }, pending: true });
    cache.ensure(0, 10, 0, 5);
    expect(loader.calls[1]).toEqual({
      offset: 0,
      limit: 200,
      vars: VARS.slice(0, 40),
      value_labels: false,
    });
    loader.release();
    await settle();
    expect(cache.cell(4, 0)).toEqual({ cell: 1, pending: false });
  });

  it("asks for e(sample) flags only when highlighting is on", async () => {
    const loader = makePageLoader(VARS);
    const cache = new PageCache(loader.load);
    cache.configure(VIEW);
    cache.ensure(0, 10, 0, 5);
    await settle();
    expect(loader.calls[0].esample).toBeUndefined();
    expect(cache.inSample(0)).toBeUndefined();

    cache.configure({ ...VIEW, esample: true });
    cache.ensure(0, 10, 0, 5);
    await settle();
    expect(loader.calls[1].esample).toBe(true);
    expect(cache.inSample(0)).toBe(true);
    expect(cache.inSample(1)).toBe(false);
  });

  it("drops every page when the dataset revision changes", async () => {
    const loader = makePageLoader(VARS);
    const cache = new PageCache(loader.load);
    cache.configure(VIEW);
    cache.ensure(0, 10, 0, 5);
    await settle();
    cache.configure({ ...VIEW, revision: "2" });
    expect(cache.cell(0, 1)).toEqual({ cell: undefined, pending: true });
    cache.ensure(0, 10, 0, 5);
    await settle();
    expect(loader.calls).toHaveLength(2);
  });

  it("drops every page when the session changes, even at the same revision", async () => {
    // Two sessions can hold different data under the same schema and the same revisions.
    let value = 1;
    const calls: unknown[] = [];
    const loader = makePageLoader(VARS);
    const cache = new PageCache(async (params) => {
      calls.push(params);
      const page = await loader.load(params);
      return { ...page, rows: page.rows.map((row) => row.map(() => value)) };
    });
    cache.configure({ ...VIEW, session: "session-1" });
    cache.ensure(0, 10, 0, 5);
    await settle();
    expect(cache.cell(0, 1)).toEqual({ cell: 1, pending: false });

    // The same session again: nothing is refetched.
    cache.configure({ ...VIEW, session: "session-1" });
    expect(cache.cell(0, 1)).toEqual({ cell: 1, pending: false });

    value = 2;
    cache.configure({ ...VIEW, session: "session-2" });
    expect(cache.cell(0, 1)).toEqual({ cell: undefined, pending: true });
    cache.ensure(0, 10, 0, 5);
    await settle();
    expect(cache.cell(0, 1)).toEqual({ cell: 2, pending: false });
    expect(calls).toHaveLength(2);
  });

  it("ignores a response of the session before", async () => {
    const loader = makePageLoader(VARS);
    const cache = new PageCache(loader.load);
    cache.configure({ ...VIEW, session: "session-1" });
    loader.setHold(true);
    cache.ensure(0, 10, 0, 5);
    cache.configure({ ...VIEW, session: "session-2" });
    loader.release();
    await settle();
    expect(cache.cell(0, 1).cell).toBeUndefined();
  });

  it("ignores a response that arrives after the dataset changed", async () => {
    const loader = makePageLoader(VARS);
    const cache = new PageCache(loader.load);
    cache.configure(VIEW);
    loader.setHold(true);
    cache.ensure(0, 10, 0, 5);
    cache.configure({ ...VIEW, revision: "2" });
    loader.release();
    await settle();
    expect(cache.cell(0, 1).cell).toBeUndefined();
  });

  it("evicts least-recently-used pages and drops queued requests for abandoned windows", async () => {
    const loader = makePageLoader(VARS);
    const cache = new PageCache(loader.load, { pageSize: 100, maxPages: 4, concurrency: 1 });
    cache.configure(VIEW);
    for (let page = 0; page < 6; page += 1) {
      cache.ensure(page * 100, page * 100 + 10, 0, 5);
      await settle();
    }
    expect(cache.cell(0, 1).cell).toBeUndefined();
    expect(cache.cell(500, 1).cell).toBe(500_001);

    loader.setHold(true);
    const before = loader.calls.length;
    cache.ensure(10_000, 10_300, 0, 5); // three pages, one request at a time
    cache.ensure(90_000, 90_010, 0, 5); // the user scrolled away
    loader.release();
    await settle();
    loader.release();
    await settle();
    const offsets = loader.calls.slice(before).map((call) => call.offset);
    expect(offsets).toEqual([10_000, 90_000]);
  });

  it("records a failed request and retries on the next ensure", async () => {
    let fail = true;
    const loader = makePageLoader(VARS);
    const cache = new PageCache((params) =>
      fail ? Promise.reject(new Error("offline")) : loader.load(params),
    );
    cache.configure(VIEW);
    cache.ensure(0, 10, 0, 5);
    await settle();
    expect((cache.error as Error).message).toBe("offline");
    fail = false;
    cache.ensure(0, 10, 0, 5);
    await settle();
    expect(cache.error).toBeNull();
    expect(cache.cell(1, 1).cell).toBe(1_001);
  });
});
