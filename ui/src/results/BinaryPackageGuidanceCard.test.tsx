import { act, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";

import { App } from "../App";
import type { BinaryPackageDiagnostic, ExecResult } from "../protocol/types";
import { fixtureResult, fixtureSession } from "../test/session";
import { createWorkbench, disposeWorkbenches } from "../test/workbench";
import { TESTIDS } from "../testids";
import { BinaryPackageGuidanceCard } from "./BinaryPackageGuidanceCard";

function stubClipboard(writeText: (text: string) => Promise<void>) {
  Object.defineProperty(navigator, "clipboard", { value: { writeText }, configurable: true });
}

const pluginDiagnostic: BinaryPackageDiagnostic = {
  kind: "binary_only_package",
  context: "install",
  package: "ranktest",
  binary_members: ["ranktest.plugin"],
  binary_kind: "plugin",
  reason:
    "Rustata is a clean-room pure-Rust engine and never loads compiled native Stata plugins or shared libraries (.plugin/.so/.dll/.dylib).",
  source_install_hint: 'net install ranktest, from("<source_url>")',
  native_equivalent: {
    commands: ["ivreg2", "ivreghdfe"],
    note: "ivreg2 and ivreghdfe compute Kleibergen-Paap rank and weak-identification tests natively in Rustata.",
  },
  request_snippet:
    "Rustata package request: ranktest\nBlocked binary members: ranktest.plugin (plugin)\nRequested support: pure-source .mata pin or clean-room native equivalent",
};

const mlibDiagnostic: BinaryPackageDiagnostic = {
  kind: "binary_only_package",
  context: "install",
  package: "onlymlib",
  binary_members: ["lonlymlib.mlib"],
  binary_kind: "mlib",
  reason:
    "Rustata is a clean-room pure-Rust engine that executes Mata source (.mata) only. Compiled Stata Mata libraries (.mlib/.mo) cannot be loaded without readable source.",
  source_install_hint: 'net install onlymlib, from("<source_url>")',
  request_snippet:
    "Rustata package request: onlymlib\nBlocked binary members: lonlymlib.mlib (mlib)\nRequested support: pure-source .mata pin or clean-room native equivalent",
};

const runtimeDiagnostic: BinaryPackageDiagnostic = {
  kind: "binary_only_package",
  context: "runtime_library",
  package: "rtfoo",
  function: "rtfoo",
  binary_members: ["rtfoo.mo"],
  binary_kind: "mlib",
  reason:
    "Rustata is a clean-room pure-Rust engine that executes Mata source (.mata) only. Compiled Stata Mata libraries (.mlib/.mo) cannot be loaded without readable source.",
  source_install_hint: 'net install <package>, from("<source_url>")',
  request_snippet:
    "Rustata compiled library request: rtfoo.mo (providing rtfoo())\nBlocked binary members: rtfoo.mo (mlib)\nRequested support: pure-source .mata pin or clean-room native equivalent",
};

afterEach(() => {
  Reflect.deleteProperty(navigator, "clipboard");
  disposeWorkbenches();
  window.localStorage.clear();
  vi.restoreAllMocks();
});

describe("BinaryPackageGuidanceCard", () => {
  it("renders install refusal with clean-room reason, refused files, native equivalent, and source hint", () => {
    render(<BinaryPackageGuidanceCard diagnostic={pluginDiagnostic} rc={199} />);

    const wrapper = screen.getByTestId(TESTIDS.streamError);
    expect(wrapper).toHaveAttribute("data-rc", "199");
    expect(within(wrapper).getByRole("alert")).toHaveTextContent(
      "ranktest cannot be installed as a compiled binary (r(199)). Nothing was installed.",
    );

    const card = screen.getByTestId(TESTIDS.binaryGuidanceCard);
    expect(card).toHaveAttribute("data-package", "ranktest");
    expect(card).toHaveAttribute("data-binary-kind", "plugin");
    expect(card).toHaveAttribute("data-context", "install");
    expect(within(card).getByRole("heading")).toHaveTextContent(
      "ranktest cannot be installed as a compiled binary",
    );
    expect(card).toHaveTextContent("r(199)");
    expect(card).toHaveTextContent("clean-room pure-Rust engine");
    expect(card).toHaveTextContent("Nothing was installed.");
    expect(card).toHaveTextContent("ranktest.plugin");

    const nativeSection = screen.getByTestId(TESTIDS.binaryGuidanceNative);
    expect(nativeSection).toHaveTextContent("ivreg2");
    expect(nativeSection).toHaveTextContent("ivreghdfe");
    expect(nativeSection).toHaveTextContent("Kleibergen-Paap");

    expect(screen.getByTestId(TESTIDS.binaryGuidanceSourceCmd)).toHaveValue(
      'net install ranktest, from("<source_url>")',
    );
    expect(card).toHaveTextContent(
      "copies package name and binary filenames only, never local paths or data.",
    );
    expect(screen.getByTestId(TESTIDS.binaryGuidanceSnippet)).not.toBeVisible();
  });

  it("renders runtime compiled library refusals accurately without claiming a failed install", () => {
    render(<BinaryPackageGuidanceCard diagnostic={runtimeDiagnostic} rc={199} />);

    const wrapper = screen.getByTestId(TESTIDS.streamError);
    expect(within(wrapper).getByRole("alert")).toHaveTextContent(
      "rtfoo() requires compiled Mata library rtfoo.mo, which Rustata cannot load (r(199)).",
    );
    const card = screen.getByTestId(TESTIDS.binaryGuidanceCard);
    expect(card).toHaveAttribute("data-context", "runtime_library");
    expect(within(card).getByRole("heading")).toHaveTextContent(
      "rtfoo() requires compiled library rtfoo.mo",
    );
    expect(card).not.toHaveTextContent("Nothing was installed.");
    expect(card).toHaveTextContent("Compiled library:");
    expect(screen.getByTestId(TESTIDS.binaryGuidanceSourceCmd)).toHaveValue(
      'net install <package>, from("<source_url>")',
    );
  });

  it("omits native equivalent when none exists and keeps aria-controls bound to a live snippet node", () => {
    render(<BinaryPackageGuidanceCard diagnostic={mlibDiagnostic} rc={199} />);

    expect(screen.queryByTestId(TESTIDS.binaryGuidanceNative)).toBeNull();
    expect(screen.getByTestId(TESTIDS.binaryGuidanceCard)).toHaveTextContent("lonlymlib.mlib");

    const toggle = screen.getByTestId(TESTIDS.binaryGuidanceToggleSnippet);
    expect(toggle).toHaveAttribute("aria-expanded", "false");
    const controlledId = toggle.getAttribute("aria-controls");
    expect(controlledId).toBeTruthy();
    expect(document.getElementById(controlledId!)).not.toBeNull();
    expect(screen.getByTestId(TESTIDS.binaryGuidanceSnippet)).not.toBeVisible();

    fireEvent.click(toggle);
    expect(toggle).toHaveAttribute("aria-expanded", "true");

    const snippet = screen.getByTestId(TESTIDS.binaryGuidanceSnippet);
    expect(snippet).toBeVisible();
    expect(snippet).toHaveValue(mlibDiagnostic.request_snippet);
  });

  it("caps long lists of refused binary members behind an aria-controls +N more button", () => {
    render(
      <BinaryPackageGuidanceCard
        diagnostic={{
          ...mlibDiagnostic,
          binary_kind: "mixed",
          binary_members: ["a.mlib", "b.plugin", "c.so", "d.dll", "e.dylib", "f.mo"],
        }}
        rc={199}
      />,
    );
    const card = screen.getByTestId(TESTIDS.binaryGuidanceCard);
    expect(card).toHaveTextContent("without compiled binaries");
    expect(card).toHaveTextContent("a.mlib");
    expect(card).toHaveTextContent("d.dll");
    expect(card).not.toHaveTextContent("e.dylib");
    const moreBtn = within(card).getByRole("button", { name: "+2 more" });
    expect(document.getElementById(moreBtn.getAttribute("aria-controls")!)).not.toBeNull();
    fireEvent.click(moreBtn);
    expect(card).toHaveTextContent("e.dylib");
    expect(card).toHaveTextContent("f.mo");
  });

  it("copies source install command and privacy-safe package request with live status feedback", async () => {
    const writes: string[] = [];
    stubClipboard(async (text) => {
      writes.push(text);
    });
    render(<BinaryPackageGuidanceCard diagnostic={pluginDiagnostic} rc={199} />);

    fireEvent.click(screen.getByTestId(TESTIDS.binaryGuidanceCopySource));
    await waitFor(() =>
      expect(screen.getByTestId(TESTIDS.binaryGuidanceCopyStatus)).toHaveTextContent(
        "Source install command copied.",
      ),
    );
    expect(writes[0]).toBe(pluginDiagnostic.source_install_hint);

    fireEvent.click(screen.getByTestId(TESTIDS.binaryGuidanceCopyRequest));
    await waitFor(() =>
      expect(screen.getByTestId(TESTIDS.binaryGuidanceCopyStatus)).toHaveTextContent(
        "Privacy-safe package request copied.",
      ),
    );
    expect(writes[1]).toBe(pluginDiagnostic.request_snippet);
  });

  it("reveals and selects the read-only snippet textarea when clipboard access is denied", async () => {
    stubClipboard(async () => {
      throw new Error("denied");
    });
    const execSpy = vi.fn().mockReturnValue(false);
    Object.defineProperty(document, "execCommand", { value: execSpy, configurable: true });

    render(<BinaryPackageGuidanceCard diagnostic={mlibDiagnostic} rc={199} />);
    fireEvent.click(screen.getByTestId(TESTIDS.binaryGuidanceCopyRequest));

    await waitFor(() =>
      expect(screen.getByTestId(TESTIDS.binaryGuidanceCopyStatus)).toHaveTextContent(
        "Clipboard unavailable: the request text below is selected to copy.",
      ),
    );
    const snippet = screen.getByTestId(TESTIDS.binaryGuidanceSnippet);
    expect(snippet).toBeVisible();
    expect(snippet.tagName).toBe("TEXTAREA");
    expect(snippet).toHaveAttribute("readonly");
  });

  it("propagates structured binary diagnostics from session.eval into the ResultsPane stream", async () => {
    const script = fixtureSession();
    const baseEval = fixtureResult<ExecResult>("session_eval.json", "stata_error_is_a_result");
    script.on("session.eval", (params) => {
      const code = String(params?.code ?? "");
      if (code.includes("ranktest")) {
        return {
          ...baseEval,
          rc: 199,
          ok: false,
          error: {
            rc: 199,
            message: "ranktest: cannot install binary-only package",
            diagnostic: pluginDiagnostic,
          },
        };
      }
      if (code.includes("rtfoo")) {
        return {
          ...baseEval,
          rc: 199,
          ok: false,
          error: {
            rc: 199,
            message: "compiled Mata library rtfoo.mo (providing rtfoo()) cannot be loaded by Rustata.",
            diagnostic: runtimeDiagnostic,
          },
        };
      }
      return baseEval;
    });

    const workbench = createWorkbench(script);
    render(<App store={workbench.store} />);
    await act(async () => {
      await workbench.store.start(workbench.server.token);
    });
    await waitFor(() =>
      expect(screen.getByTestId(TESTIDS.connectionStatus)).toHaveAttribute(
        "data-state",
        "connected",
      ),
    );

    const input = screen.getByTestId(TESTIDS.commandInput);
    fireEvent.change(input, { target: { value: "ssc install ranktest" } });
    await act(async () => {
      fireEvent.submit(input.closest("form")!);
    });
    await waitFor(() =>
      expect(screen.getByTestId(TESTIDS.binaryGuidanceCard)).toBeVisible(),
    );

    fireEvent.change(input, { target: { value: "mata: rtfoo()" } });
    await act(async () => {
      fireEvent.submit(input.closest("form")!);
    });
    await waitFor(() =>
      expect(screen.getAllByTestId(TESTIDS.binaryGuidanceCard)).toHaveLength(2),
    );
    expect(screen.getAllByTestId(TESTIDS.binaryGuidanceCard)[1]).toHaveAttribute(
      "data-context",
      "runtime_library",
    );

    // Plain r(199) errors without a diagnostic continue to render the compact inline alert.
    fireEvent.change(input, { target: { value: "nosuchcommand" } });
    await act(async () => {
      fireEvent.submit(input.closest("form")!);
    });
    await waitFor(() => expect(screen.getAllByTestId(TESTIDS.streamError)).toHaveLength(3));
    expect(screen.getAllByTestId(TESTIDS.binaryGuidanceCard)).toHaveLength(2);
  });
});
