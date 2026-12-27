import type { HitTarget } from "./render";
import { CANVAS_W, HIT_RADIUS } from "./tokens";

/** How well `target` matches a pointer at (`x`, `y`): lower is better, infinite is a miss. */
function score(target: HitTarget, x: number, y: number): number {
  if (target.rect) {
    const { rect } = target;
    const inside =
      x >= rect.x && x <= rect.x + rect.width && y >= rect.y && y <= rect.y + rect.height;
    return inside ? 1_000 + rect.width * rect.height * 1e-6 : Number.POSITIVE_INFINITY;
  }
  const dx = x - target.x;
  const dy = y - target.y;
  const distance = Math.hypot(dx, dy);
  if (distance <= HIT_RADIUS) return distance;
  if (
    target.crosshair &&
    Math.abs(dx) <= HIT_RADIUS &&
    y >= target.crosshair.y0 &&
    y <= target.crosshair.y1
  ) {
    return 100 + Math.abs(dx) + Math.abs(dy) * 1e-3;
  }
  return Number.POSITIVE_INFINITY;
}

/** Side of a grid cell in viewBox units. */
const CELL = 4;
/** How many cells away from the pointer's a point within the hit radius can lie. */
const REACH = Math.ceil(HIT_RADIUS / CELL);
const COLUMNS = Math.ceil(CANVAS_W / CELL);

/** The cell of `position`; what lies beyond the canvas counts to the cell at its edge. */
function cell(position: number, cells: number): number {
  return Math.min(cells - 1, Math.max(0, Math.floor(position / CELL)));
}

/** Indices into a list of targets. */
interface Grid {
  rows: number;
  /** Plain points by cell: those of cell c are `points[start[c]]` to `points[start[c + 1] - 1]`. */
  points: Uint32Array;
  start: Uint32Array;
  /** Targets hit from further away: with a crosshair or a rectangle. */
  others: number[];
}

function buildGrid(targets: HitTarget[]): Grid {
  const others: number[] = [];
  const plain: number[] = [];
  let bottom = 0;
  targets.forEach((target, i) => {
    if (target.rect || target.crosshair) {
      others.push(i);
      return;
    }
    plain.push(i);
    if (target.y > bottom) bottom = target.y;
  });
  const rows = cell(bottom, 4096) + 1;
  const cellOf = Uint32Array.from(
    plain,
    (i) => cell(targets[i].x, COLUMNS) * rows + cell(targets[i].y, rows),
  );
  const start = new Uint32Array(COLUMNS * rows + 1);
  for (const c of cellOf) start[c + 1] += 1;
  for (let c = 1; c < start.length; c += 1) start[c] += start[c - 1];
  const next = start.slice();
  const points = new Uint32Array(plain.length);
  plain.forEach((i, k) => {
    points[next[cellOf[k]]++] = i;
  });
  return { rows, points, start, others };
}

const grids = new WeakMap<HitTarget[], Grid>();

/**
 * The hover target under a pointer at (`x`, `y`) in viewBox units, or null.
 *
 * Markers win within the hit radius (nearest first). Line and area points then match by
 * horizontal distance anywhere in their panel, so sliding along a series reads it out. Bars and
 * bins match by containment, smallest first. Of equal matches the first in `targets` wins.
 *
 * The first call for a list sorts its points into a grid, later calls only look near the
 * pointer; `targets` must not change in between.
 */
export function findTarget(targets: HitTarget[], x: number, y: number): HitTarget | null {
  let grid = grids.get(targets);
  if (!grid) grids.set(targets, (grid = buildGrid(targets)));
  const { rows, points, start, others } = grid;

  let best = -1;
  let bestScore = Number.POSITIVE_INFINITY;
  const consider = (i: number) => {
    const value = score(targets[i], x, y);
    if (value < bestScore || (value === bestScore && i < best)) {
      best = i;
      bestScore = value;
    }
  };

  const column = cell(x, COLUMNS);
  const row = cell(y, rows);
  // Outward in square rings of cells. A point in this ring is at least ring - 1 cells away.
  for (let ring = 0; ring <= REACH && bestScore >= (ring - 1) * CELL; ring += 1) {
    for (let c = Math.max(0, column - ring); c <= Math.min(COLUMNS - 1, column + ring); c += 1) {
      // The first and last column of a ring are full, the others only have its two ends.
      const step = Math.abs(c - column) === ring ? 1 : 2 * ring;
      for (let r = row - ring; r <= row + ring; r += step) {
        if (r < 0 || r >= rows) continue;
        const at = c * rows + r;
        for (let k = start[at]; k < start[at + 1]; k += 1) consider(points[k]);
      }
    }
  }
  for (const i of others) consider(i);
  return best < 0 ? null : targets[best];
}
