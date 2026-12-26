/** Pure geometry for the snip overlay: a pointer stroke → fractions of the
 * overlay, which covers exactly the captured monitor, so Rust can map them
 * onto the full-resolution frame without knowing the display scale. */

export interface Point {
  x: number;
  y: number;
}

export interface Fractions {
  x: number;
  y: number;
  width: number;
  height: number;
}

/** Strokes smaller than this (CSS px) on both edges are clicks, not circles. */
export const MIN_DRAG_PX = 8;
/** Room around the stroke: a tight circle keeps its target whole, and the model sees some context. */
export const STROKE_PAD_PX = 40;

const clamp01 = (value: number): number => Math.min(Math.max(value, 0), 1);

/** The padded bounding box of `points` as fractions of `view`, or null for a click. */
export function strokeToFractions(
  points: readonly Point[],
  view: { width: number; height: number },
): Fractions | null {
  if (points.length === 0 || view.width <= 0 || view.height <= 0) return null;
  const xs = points.map((p) => p.x);
  const ys = points.map((p) => p.y);
  const [minX, maxX, minY, maxY] = [Math.min(...xs), Math.max(...xs), Math.min(...ys), Math.max(...ys)];
  if (maxX - minX < MIN_DRAG_PX && maxY - minY < MIN_DRAG_PX) return null;
  const x0 = clamp01((minX - STROKE_PAD_PX) / view.width);
  const x1 = clamp01((maxX + STROKE_PAD_PX) / view.width);
  const y0 = clamp01((minY - STROKE_PAD_PX) / view.height);
  const y1 = clamp01((maxY + STROKE_PAD_PX) / view.height);
  return { x: x0, y: y0, width: x1 - x0, height: y1 - y0 };
}
