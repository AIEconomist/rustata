import { act, renderHook, cleanup } from "@testing-library/react";
import { describe, it, afterEach, expect, vi } from "vitest";
import { supportTarget, useCatalogRequest, EMBED_MSG_SESSION } from "./embedBridge";
import type { BinaryPackageDiagnostic } from "../protocol/types";

afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
  vi.useRealTimers();
  history.replaceState(null, "", "/");
});
describe("catalog embed", () => {
  it("extracts only exact names and never infers a runtime package", () => {
    const entry = {
      status: "error",
      rc: 199,
      message: "not implemented: SaveN",
      diagnostic: null,
    } as const;
    expect(supportTarget(entry)).toEqual({ kind: "command", value: "saven" });
    expect(supportTarget({ ...entry, status: "cancelled" })).toBeNull();
    expect(supportTarget({ ...entry, rc: 111 })).toBeNull();
    for (const message of [
      "not implemented: cmd arg",
      "not implemented: cmd\n",
      "unknown command",
      "not implemented: p.do",
      "not implemented: " + "a".repeat(33),
    ])
      expect(supportTarget({ ...entry, message })?.value).toBe("");
    const diagnostic = {
      kind: "binary_only_package",
      context: "install",
      package: "NewPkg",
    } as BinaryPackageDiagnostic;
    expect(supportTarget({ ...entry, diagnostic })).toEqual({ kind: "package", value: "newpkg" });
    expect(
      supportTarget({
        ...entry,
        diagnostic: { ...diagnostic, context: "runtime_library", package: "lsecret" },
      })?.value,
    ).toBe("");
    expect(
      supportTarget({ ...entry, diagnostic: { ...diagnostic, package: "local/name" } })?.value,
    ).toBe("");
  });
  it("needs the beta parent, accepts only the live result once, clears on timeout and revocation", () => {
    vi.useFakeTimers();
    const frame = document.createElement("iframe");
    document.body.append(frame);
    const parent = frame.contentWindow!;
    const post = vi.spyOn(parent, "postMessage").mockImplementation(() => {});
    vi.stubGlobal("parent", parent);
    history.replaceState(null, "", "/?embed=beta");
    const { result, unmount } = renderHook(() => useCatalogRequest());
    const send = (data: unknown, source: Window = parent, origin = location.origin) =>
      act(() => {
        window.dispatchEvent(new MessageEvent("message", { data, origin, source }));
      });
    const session = { type: EMBED_MSG_SESSION, capabilities: { catalogRequestsV1: true } };
    send(session, window);
    send(session, parent, "https://invalid.example");
    expect(result.current.enabled).toBe(false);
    send(session);
    post.mockClear();
    const ask = () => act(() => result.current.request({ kind: "command", value: "missing" }));
    ask();
    ask();
    expect(post).toHaveBeenCalledTimes(1);
    const id = post.mock.calls[0][0].id;
    expect(id).toMatch(/^[a-f0-9]{32}$/);
    expect(post).toHaveBeenCalledWith(
      { type: "rustata-embed:catalog-request", version: 1, id, kind: "command", value: "missing" },
      location.origin,
    );
    const reply = { type: "rustata-embed:catalog-result", version: 1, id, result: "created" };
    send({ ...reply, id: "wrong" });
    send({ ...reply, extra: true });
    send({ ...reply, version: 2 });
    send(reply, window);
    send(reply, parent, "https://invalid.example");
    expect(result.current.status).toBe("pending");
    act(() => vi.advanceTimersByTime(12000));
    expect(result.current.status).toBe("retry");
    ask();
    send(reply);
    expect(result.current.status).toBe("pending");
    send({ ...reply, id: post.mock.calls[1][0].id });
    expect(result.current.status).toBe("created");
    ask();
    send({ type: EMBED_MSG_SESSION });
    send({ ...reply, id: post.mock.calls[2][0].id });
    expect(result.current.enabled).toBe(false);
    expect(result.current.status).toBe("idle");
    send(session);
    ask();
    unmount();
    expect(vi.getTimerCount()).toBe(0);
    frame.remove();
  });
  it("takes every answer the site sends and leaves an unknown one to the timeout", () => {
    vi.useFakeTimers();
    const frame = document.createElement("iframe");
    document.body.append(frame);
    const parent = frame.contentWindow!;
    const post = vi.spyOn(parent, "postMessage").mockImplementation(() => {});
    vi.stubGlobal("parent", parent);
    history.replaceState(null, "", "/?embed=beta");
    const { result, unmount } = renderHook(() => useCatalogRequest());
    const send = (data: unknown) =>
      act(() => {
        window.dispatchEvent(
          new MessageEvent("message", { data, origin: location.origin, source: parent }),
        );
      });
    send({ type: EMBED_MSG_SESSION, capabilities: { catalogRequestsV1: true } });
    const ask = () => {
      act(() => result.current.request({ kind: "package", value: "newpkg" }));
      expect(result.current.status).toBe("pending");
      const { id } = post.mock.calls.at(-1)![0];
      return (answer: unknown) =>
        send({ type: "rustata-embed:catalog-result", version: 1, id, result: answer });
    };
    for (const answer of ["created", "already_voted", "covered", "denied", "limited", "retry"]) {
      ask()(answer);
      expect(result.current.status).toBe(answer);
    }
    const reply = ask();
    // The site no longer sends "upvoted".
    for (const answer of ["upvoted", "pending", "idle", "toString", undefined, null, ["created"]]) {
      reply(answer);
      expect(result.current.status).toBe("pending");
    }
    act(() => vi.advanceTimersByTime(12000));
    expect(result.current.status).toBe("retry");
    unmount();
    frame.remove();
  });
});
