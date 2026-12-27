/**
 * A minimal SVG element tree. The renderer builds one tree per plot; it is serialized to a
 * deterministic standalone file for downloads and turned into React elements for the plot card.
 */

export interface SvgNode {
  tag: string;
  attrs: Record<string, string | number>;
  children: SvgNode[];
  text?: string;
  /** Set by `renderPlot` above its dot limit: circles as numbers instead of `circle` children. */
  dots?: Dots;
}

/** Equal circles, in drawing order: `xy` holds x and y of the first, then of the second, ... */
export interface Dots {
  xy: Float64Array;
  r: number;
}

export type SvgAttrs = Record<string, string | number | null | undefined | false>;

/** Create a node. Attributes whose value is null, undefined or false are omitted. */
export function el(tag: string, attrs: SvgAttrs = {}, children: SvgNode[] | string = []): SvgNode {
  const clean: Record<string, string | number> = {};
  for (const [key, value] of Object.entries(attrs)) {
    if (value === null || value === undefined || value === false) continue;
    clean[key] = value;
  }
  if (typeof children === "string") return { tag, attrs: clean, children: [], text: children };
  return { tag, attrs: clean, children };
}

/** A coordinate rounded to at most 2 decimals, trailing zeros trimmed, `-0` written as `0`. */
export function num(value: number): string {
  if (!Number.isFinite(value)) return "0";
  const rounded = Math.round(value * 100) / 100;
  if (rounded === 0) return "0";
  return String(rounded);
}

export function escapeXml(text: string): string {
  return text
    .replace(/&/g, "&amp;")
    .replace(/</g, "&lt;")
    .replace(/>/g, "&gt;")
    .replace(/"/g, "&quot;");
}

function attrText(value: string | number): string {
  return typeof value === "number" ? num(value) : escapeXml(value);
}

function serializeNode(node: SvgNode, out: string[]): void {
  let open = `<${node.tag}`;
  for (const [key, value] of Object.entries(node.attrs)) {
    open += ` ${key}="${attrText(value)}"`;
  }
  if (node.text !== undefined) {
    out.push(`${open}>${escapeXml(node.text)}</${node.tag}>`);
    return;
  }
  if (node.children.length === 0) {
    out.push(`${open}/>`);
    return;
  }
  out.push(`${open}>`);
  for (const child of node.children) serializeNode(child, out);
  out.push(`</${node.tag}>`);
}

/** Serialize to a standalone SVG document: UTF-8, `\n` line endings, one element per line. */
export function serializeSvg(root: SvgNode): string {
  const out: string[] = ['<?xml version="1.0" encoding="UTF-8"?>'];
  serializeNode(root, out);
  return `${out.join("\n")}\n`;
}

/** Count the elements with `tag` under `node` (inclusive). */
export function countTags(node: SvgNode, tag: string): number {
  let count = node.tag === tag ? 1 : 0;
  for (const child of node.children) count += countTags(child, tag);
  return count;
}

/** Every descendant (and `node` itself) that carries the class `name`. */
export function findByClass(node: SvgNode, name: string): SvgNode[] {
  const found: SvgNode[] = [];
  const classes = String(node.attrs.class ?? "").split(/\s+/);
  if (classes.includes(name)) found.push(node);
  for (const child of node.children) found.push(...findByClass(child, name));
  return found;
}
