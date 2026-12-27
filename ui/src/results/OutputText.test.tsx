import { render } from "@testing-library/react";
import { StrictMode } from "react";
import { describe, expect, it } from "vitest";

import { clipOutput } from "../lib/outputBlocks";
import { OutputText } from "./OutputText";

const lines = (from: number, to: number) => {
  let text = "";
  for (let i = from; i < to; i += 1) text += `line ${i} of a long loop\n`;
  return text;
};

function show(text: string) {
  const view = (value: string) => (
    <StrictMode>
      <pre>
        <OutputText text={value} />
      </pre>
    </StrictMode>
  );
  const { container, rerender } = render(view(text));
  const pre = container.querySelector("pre")!;
  return { pre, update: (value: string) => rerender(view(value)) };
}

describe("OutputText", () => {
  it("shows a short output as plain text and a long one in blocks, with the same characters", () => {
    const { pre, update } = show("2\n");
    expect(pre.children).toHaveLength(0);
    expect(pre.textContent).toBe("2\n");
    for (const text of [lines(0, 3_000), lines(0, 2_999) + "no line end", "short again\r\n"]) {
      update(text);
      expect(pre.textContent).toBe(text);
    }
    expect(pre.children).toHaveLength(0);
  });

  it("touches only the end of a long output when more of it arrives", () => {
    let text = lines(0, 5_000);
    const { pre, update } = show(text);
    const before = [...pre.children];
    expect(before.length).toBeGreaterThan(20);
    const seen = new MutationObserver(() => {});
    seen.observe(pre, { childList: true, characterData: true, subtree: true });
    text += lines(5_000, 5_003);
    update(text);
    expect(pre.textContent).toBe(text);
    expect([...pre.children].slice(0, before.length)).toEqual(before);
    // One text changed. As one text node, all of the output was replaced here.
    expect(seen.takeRecords()).toHaveLength(1);
  });

  it("keeps the elements of the blocks that stay when the front is cut, time after time", () => {
    let text = lines(0, 3_000);
    const { pre, update } = show(text);
    let cuts = 0;
    for (let line = 3_000; line < 9_000; line += 100) {
      const longer = text + lines(line, line + 100);
      const cut = clipOutput(longer, 60_000, 20_000);
      const before = [...pre.children];
      update(cut);
      expect(pre.textContent).toBe(cut);
      if (cut !== longer) {
        cuts += 1;
        // The first element becomes the "[earlier output not shown]" line, the last one may grow.
        const kept = [...pre.children].slice(1, -1).filter((element) => before.includes(element));
        expect(kept.length).toBeGreaterThanOrEqual(pre.children.length - 3);
      }
      text = cut;
    }
    expect(cuts).toBeGreaterThan(2);
  });
});
