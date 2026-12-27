import { useRef } from "react";

import { outputBlocks } from "../lib/outputBlocks";

/**
 * The text of a command's output, inside its `<pre>`. As one text node, a long transcript is laid
 * out again from its first line with every few lines that arrive; in blocks, only the last one is.
 */
export function OutputText({ text }: { text: string }) {
  const blocks = outputBlocks(text);
  // Blocks cut from the front are counted, so that the ones that stay keep their key and element.
  const last = useRef({ blocks, cut: 0 });
  const cut = last.current.cut + Math.max(0, last.current.blocks.indexOf(blocks[1]) - 1);
  last.current = { blocks, cut };
  if (blocks.length < 2) return text;
  // Not `memo`: a block is a slice, and an old one would keep the whole transcript it came from.
  return blocks.map((block, index) => (
    <span key={index === 0 ? 0 : index + cut} className="block">
      {block}
    </span>
  ));
}
