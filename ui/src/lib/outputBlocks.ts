/** The first line of a transcript whose beginning was cut. It is a block of its own. */
export const EARLIER_OUTPUT = "[earlier output not shown]\n";

/** A block ends at the first line end after this many characters: 50 to 200 lines, mostly. */
const BLOCK_CHARS = 4_000;

/**
 * Cut a transcript into blocks of whole lines. Joined, they are `text` again. The cuts are counted
 * from the start of the output, so every block but the last stays the same while text is appended,
 * and also when whole blocks are taken away from the front.
 */
export function outputBlocks(text: string): string[] {
  const blocks: string[] = [];
  let from = 0;
  if (text.startsWith(EARLIER_OUTPUT)) {
    blocks.push(EARLIER_OUTPUT);
    from = EARLIER_OUTPUT.length;
  }
  while (from < text.length) {
    const newline = text.indexOf("\n", from + BLOCK_CHARS);
    const to = newline < 0 ? text.length : newline + 1;
    blocks.push(text.slice(from, to));
    from = to;
  }
  return blocks;
}

/**
 * Keep the last `max` characters of a transcript, from the start of a line, under a line that says
 * so. With `slack`, nothing is cut before the text is that much longer, and then between two
 * blocks, which leaves up to `max + slack / 2` characters.
 */
export function clipOutput(text: string, max: number, slack = 0): string {
  if (text.length <= max + slack) return text;
  const body = text.startsWith(EARLIER_OUTPUT) ? text.slice(EARLIER_OUTPUT.length) : text;
  if (body.length <= max) return text;
  const newline = body.indexOf("\n", body.length - max);
  let from = newline < 0 ? body.length - max : newline + 1;
  if (slack > 0) {
    let end = 0;
    for (const block of outputBlocks(body)) {
      if (body.length - end - block.length < max) break;
      end += block.length;
    }
    if (body.length - end <= max + slack / 2) from = end;
  }
  return EARLIER_OUTPUT + body.slice(from);
}
