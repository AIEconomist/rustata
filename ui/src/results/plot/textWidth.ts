/**
 * Text measurement without a font engine (visual spec §3.4, Appendix C). Helvetica, Arial,
 * Liberation Sans and Nimbus Sans share these advance widths, so margins are deterministic and
 * identical to the kernel's. Measured widths only reserve space; alignment comes from
 * `text-anchor`.
 */

/** Advance widths (units per 1000 em) for code points 32..=126. */
const ADV_ASCII: readonly number[] = [
  // 32..=47   sp  !   "   #   $   %   &   '   (   )   *   +   ,   -   .   /
  278, 278, 355, 556, 556, 889, 667, 191, 333, 333, 389, 584, 278, 333, 278, 278,
  // 48..=57   0-9
  556, 556, 556, 556, 556, 556, 556, 556, 556, 556,
  // 58..=64   :   ;   <   =   >   ?   @
  278, 278, 584, 584, 584, 556, 1015,
  // 65..=90   A-Z
  667, 667, 722, 722, 667, 611, 778, 722, 278, 500, 667, 556, 833, 722, 778, 667, 778, 722, 667,
  611, 722, 667, 944, 667, 667, 611,
  // 91..=96   [   \   ]   ^   _   `
  278, 278, 278, 469, 556, 333,
  // 97..=122  a-z
  556, 556, 500, 556, 556, 278, 556, 556, 222, 222, 500, 222, 833, 556, 556, 556, 556, 333, 500,
  278, 556, 500, 722, 500, 500, 500,
  // 123..=126 {   |   }   ~
  334, 260, 334, 584,
];

function advance(codePoint: number): number {
  if (codePoint >= 32 && codePoint <= 126) return ADV_ASCII[codePoint - 32];
  switch (codePoint) {
    case 0x2212: // minus
    case 0x00d7: // multiplication sign
    case 0x00b1: // plus-minus
      return 584;
    case 0x2013: // en dash
      return 556;
    case 0x2014: // em dash
    case 0x2026: // ellipsis
      return 1000;
    case 0x00b0: // degree
      return 400;
    default:
      break;
  }
  if (codePoint >= 0x00c0 && codePoint <= 0x00ff) return 611;
  return codePoint >= 0x2e80 ? 1000 : 556;
}

/** `ceil(Σ advance / 1000 × px × (bold ? 1.08 : 1) × 1.04)`. */
export function textWidth(text: string, px: number, bold = false): number {
  let units = 0;
  for (const char of text) units += advance(char.codePointAt(0) ?? 0);
  return Math.ceil((units / 1000) * px * (bold ? 1.08 : 1) * 1.04);
}

/** Shorten `text` with a trailing ellipsis so it fits in `maxWidth` px. */
export function ellipsizeToWidth(text: string, px: number, maxWidth: number, bold = false): string {
  if (textWidth(text, px, bold) <= maxWidth) return text;
  const chars = Array.from(text);
  while (chars.length > 1) {
    chars.pop();
    const candidate = `${chars.join("").trimEnd()}…`;
    if (textWidth(candidate, px, bold) <= maxWidth) return candidate;
  }
  return "…";
}

/** Shorten `text` to at most `maxChars` characters, ending in an ellipsis. */
export function ellipsizeToChars(text: string, maxChars: number): string {
  const chars = Array.from(text);
  if (chars.length <= maxChars) return text;
  return `${chars.slice(0, maxChars - 1).join("").trimEnd()}…`;
}
