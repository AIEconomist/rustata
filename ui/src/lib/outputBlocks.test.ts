import { describe, expect, it } from "vitest";

import { EARLIER_OUTPUT, clipOutput, outputBlocks } from "./outputBlocks";

/** A repeatable random number below `n`. */
function randomizer(seed: number): (n: number) => number {
  let state = seed;
  return (n) => {
    state = (state * 1_103_515_245 + 12_345) % 2_147_483_648;
    return Math.floor((state / 2_147_483_648) * n);
  };
}

const PIECES = [
  "\n",
  "\n\n\n",
  "\r\n",
  "50%\r",
  "\ttab",
  "x",
  "a line of ordinary output\n",
  "naïve 東京 🙂\n",
  `${"wide ".repeat(300)}\n`,
  "a line that is not ov",
  "er yet\n",
  EARLIER_OUTPUT,
];

/** What a command prints, in the pieces it arrives in: some hold half a line, some many lines. */
function stream(seed: number, length: number): string[] {
  const random = randomizer(seed);
  const out: string[] = [];
  let total = 0;
  while (total < length) {
    let piece = "";
    for (let i = random(400); i >= 0; i -= 1) piece += PIECES[random(PIECES.length)];
    out.push(piece);
    total += piece.length;
  }
  return out;
}

describe("outputBlocks", () => {
  it("cuts between lines and loses nothing", () => {
    expect(outputBlocks("")).toEqual([]);
    expect(outputBlocks("2\n")).toEqual(["2\n"]);
    expect(outputBlocks("x".repeat(50_000))).toHaveLength(1);
    expect(outputBlocks("\n".repeat(20_000)).join("")).toBe("\n".repeat(20_000));
    for (let seed = 1; seed <= 20; seed += 1) {
      const text = stream(seed, 60_000).join("");
      const blocks = outputBlocks(text);
      expect(blocks.length).toBeGreaterThan(5);
      expect(blocks.join("")).toBe(text);
      expect(blocks.slice(0, -1).every((block) => block.endsWith("\n"))).toBe(true);
    }
  });

  it("changes only the last block when text is appended", () => {
    let text = "";
    for (const piece of stream(7, 80_000)) {
      const before = outputBlocks(text);
      text += piece;
      expect(outputBlocks(text).slice(0, Math.max(0, before.length - 1))).toEqual(before.slice(0, -1));
    }
  });
});

describe("clipOutput", () => {
  /** The rule for a finished transcript: its last `max` characters, from the start of a line. */
  const tail = (text: string, max: number) => {
    if (text.length <= max) return text;
    const end = text.slice(text.length - max);
    return EARLIER_OUTPUT + end.slice(end.indexOf("\n") + 1);
  };

  it("ends with the same text however the output arrived and was cut on the way", () => {
    for (let seed = 1; seed <= 40; seed += 1) {
      const pieces = stream(seed, 90_000);
      let shown = "";
      for (const piece of pieces) shown = clipOutput(shown + piece, 40_000, 10_000);
      expect(clipOutput(shown, 40_000)).toBe(tail(pieces.join(""), 40_000));
    }
  });

  it("with slack, cuts seldom and leaves the blocks that stay as they were", () => {
    let shown = "";
    let cuts = 0;
    for (let line = 0; line < 20_000; line += 1) {
      const longer = `${shown}line ${line} of a long loop\n`;
      shown = clipOutput(longer, 40_000, 10_000);
      if (shown === longer) continue;
      cuts += 1;
      const before = outputBlocks(longer);
      const [first, ...kept] = outputBlocks(shown);
      expect(first).toBe(EARLIER_OUTPUT);
      expect(kept).toEqual(before.slice(-kept.length));
      expect(shown.length).toBeGreaterThan(40_000);
    }
    // 500,000 characters: cut once in 5,000 to 10,000 of them, and not at each of 18,000 lines.
    expect(cuts).toBeGreaterThan(0);
    expect(cuts).toBeLessThan(100);
  });

  it("stays bounded without a line end to cut at", () => {
    let shown = "";
    for (let i = 0; i < 300; i += 1) shown = clipOutput(shown + "x".repeat(1_000), 40_000, 10_000);
    expect(shown.length).toBeLessThanOrEqual(50_000 + EARLIER_OUTPUT.length);
    expect(shown.startsWith(EARLIER_OUTPUT)).toBe(true);
  });
});
