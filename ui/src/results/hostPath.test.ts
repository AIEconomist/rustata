import { describe, expect, it } from "vitest";

import { hostPath } from "./hostPath";

const pathIn = (message: string | null, status: "error" | "ok" = "error") =>
  hostPath({ status, message });

/** The messages are those of `crates/rustata-protocol/tests/file_access.rs`. */
describe("the path on a computer that stopped a script in the browser", () => {
  it.each([
    [
      "workspace root violation: cannot use directory /Users/ann/paper: it resolves outside the workspace root",
      "/Users/ann/paper",
    ],
    [
      "workspace root violation: cannot read /Users/ann/x.do: it resolves outside the workspace root",
      "/Users/ann/x.do",
    ],
    ["unable to change to /workspace/C:/Users/ann/paper", "C:/Users/ann/paper"],
    ["unable to change to /workspace/sub/D:/paper", "D:/paper"],
    ["unable to change to /workspace/~", "~"],
    ["file /workspace/~/x.dta not found", "~/x.dta"],
    ["file /workspace/C:/data/x.dta not found", "C:/data/x.dta"],
    ["file C:\\data\\x.ster not found", "C:\\data\\x.ster"],
    [
      "file /workspace/C:/my data/x.raw not found: file /workspace/C:/my data/x.raw not found",
      "C:/my data/x.raw",
    ],
    [
      "file /workspace/C:/logs/x.log could not be opened: directory /workspace/C:/logs not found",
      "C:/logs/x.log",
    ],
    [
      "failed to write /workspace/C:/out/x.dta: directory /workspace/C:/out not found",
      "C:/out/x.dta",
    ],
    [
      "could not create directory /workspace/C:/out: parent directory /workspace/C: not found",
      "C:/out",
    ],
    [
      "could not write /workspace/C:/out/tab.tex: directory /workspace/C:/out not found",
      "C:/out/tab.tex",
    ],
  ])("%s", (message, path) => {
    expect(pathIn(message)).toBe(path);
  });

  it.each([
    "file /workspace/x.dta not found",
    "file /workspace/data/x.dta not found",
    "file x.dta not found",
    "file /tmp/St0_abcd.000001.dta not found",
    "file /ado/plus/x.ado not found",
    "could not write /workspace/tab.tex: no space left",
    'file "auto.dta" not found',
    "unable to change to /workspace/paper",
    "workspace root violation: cannot use directory /workspace/..: it resolves outside the workspace root",
    "variable C: not found",
    "no graph in memory",
  ])("stays away from: %s", (message) => {
    expect(pathIn(message)).toBeNull();
  });

  it("needs an error", () => {
    expect(pathIn("unable to change to /workspace/C:/paper", "ok")).toBeNull();
    expect(pathIn(null)).toBeNull();
  });
});
