// Shared pieces for the economics graphs: textbook axes (no numbers, named ticks), options checking, and the
// small drawing helpers every chart here uses. Kept in the domain folder so kit.ts stays as it is.
import { type Kit, type Pt, type Rect, type TextBox, COLORS, PAPER, arrowLine, clamp01, line, overlap } from "../../../kit";
import { hint } from "../../../nearest";

/** The keys every part takes for its place on the board. */
const PLACE_KEYS = ["id", "slot", "at", "span", "delay", "color", "near", "side"];

/** `o` as an options object, or an Error naming what to pass when it is something else or has unknown keys. */
export function options(o: unknown, call: string, own: readonly string[], example: string): Record<string, unknown> {
  if (o === undefined || o === null) return {};
  if (typeof o !== "object" || Array.isArray(o)) {
    throw new Error(`${call} takes one options object, like ${call}(${example})`);
  }
  const rec = o as Record<string, unknown>;
  const known = [...own, ...PLACE_KEYS];
  for (const key of Object.keys(rec)) {
    if (!known.includes(key)) {
      throw new Error(`${call} has no option "${key}": ${hint(key, own)}it takes ${own.join(", ")} (and slot, at, span for its place)`);
    }
  }
  return rec;
}

/** A finite number in [lo, hi] (clamped), `fallback` when absent. */
export function num(v: unknown, name: string, lo: number, hi: number, fallback: number): number {
  if (v === undefined || v === null) return fallback;
  const n = typeof v === "string" && v.trim() !== "" ? Number(v) : v;
  if (typeof n !== "number" || !Number.isFinite(n)) throw new Error(`${name} must be a number between ${lo} and ${hi}`);
  return Math.min(hi, Math.max(lo, n));
}

/** A short text option, or `fallback`. */
export function str(v: unknown, name: string, fallback: string, max = 32): string {
  if (v === undefined || v === null) return fallback;
  if (typeof v !== "string" || !v.trim()) throw new Error(`${name} must be a short text, like '${fallback}'`);
  if (v.length > max) throw new Error(`${name} "${v}" is too long: keep it under ${max} characters`);
  return v.trim();
}

/** A yes/no option, or `fallback`. */
export function flag(v: unknown, name: string, fallback: boolean): boolean {
  if (v === undefined || v === null) return fallback;
  if (typeof v !== "boolean") throw new Error(`${name} must be true or false`);
  return v;
}

/** Progress of a stage that runs from `a` to `b` of the whole draw-in. */
export const stage = (p: number, a: number, b: number): number => clamp01((p - a) / (b - a));

/** A graph's frame: the plotting box inside `r`, its unit mappings and the text size that suits it. */
export interface Frame {
  box: Rect;
  /** Board x of an economic quantity on the horizontal axis. */
  X(v: number): number;
  /** Board y of a value on the vertical axis. */
  Y(v: number): number;
  /** Text size for ticks and names. */
  fs: number;
  /** The axis names, set. */
  names: TextBox[];
}

/** A textbook frame in `r`: a box `aspect` wide per unit tall, as large as fits with room for the vertical
 *  axis name above, the tick row and horizontal axis name below, tick names to the left and `right` px of
 *  curve names to the right. The vertical axis runs 0..yMax, the horizontal 0..xMax. */
export function frame(kit: Kit, r: Rect, o: { xMax: number; yMax: number; xName: string; yName: string; aspect: number; right: number; left?: number }): Frame {
  const fs = Math.round(Math.min(26, Math.max(18, Math.min(r.w, r.h) / 20)));
  const [left, top, bottom] = [Math.max(fs * 2.6 + 10, o.left ?? 0), fs * 1.9, fs * 3.1];
  const right = Math.max(fs, o.right);
  const aw = Math.max(40, r.w - left - right);
  const ah = Math.max(40, r.h - top - bottom);
  const h = Math.min(ah, aw / o.aspect);
  const w = h * o.aspect;
  const x0 = r.x + (r.w - (left + w + right)) / 2 + left;
  const y0 = r.y + (r.h - (top + h + bottom)) / 2 + top;
  const box: Rect = { x: x0, y: y0, w, h };
  const X = (v: number): number => box.x + (v / o.xMax) * box.w;
  const Y = (v: number): number => box.y + box.h - (v / o.yMax) * box.h;
  const names = [
    kit.text(kit.measure, o.yName, box.x + 14, box.y - fs * 0.95, { size: fs, weight: 700, align: "left", max: w + right - 14 }),
    kit.text(kit.measure, o.xName, box.x + box.w + 10, box.y + box.h + fs * 2.25, { size: fs, weight: 700, align: "right", max: w }),
  ];
  return { box, X, Y, fs, names };
}

/** A frame's two axes as strokes, so the kit can place notes inside the graph but off its lines. */
export function axisStrokes(f: Frame): Pt[][] {
  const { box } = f;
  return [[[box.x, box.y + box.h], [box.x + box.w + 14, box.y + box.h]], [[box.x, box.y + box.h], [box.x, box.y - 14]]];
}

/** Draws a frame's two axes (arrowed) and its names. */
export function drawAxes(c: CanvasRenderingContext2D, f: Frame, p: number): void {
  const { box } = f;
  c.save();
  c.globalAlpha = p;
  arrowLine(c, [[box.x, box.y + box.h], [box.x + box.w + 14, box.y + box.h]], COLORS.ink, 2.5, 12);
  arrowLine(c, [[box.x, box.y + box.h], [box.x, box.y - 14]], COLORS.ink, 2.5, 12);
  c.restore();
}

/** A named tick: the value it marks and the text under (x) or left of (y) the axis. Lower rank wins a clash. */
export interface Tick { v: number; text: string; rank: number; color?: string }

/** The tick names set along an axis, highest rank first. One that would touch a name already set is eased a
 *  little along the axis, away from it; if that is not enough it is left out. */
export function ticks(kit: Kit, f: Frame, axis: "x" | "y", list: Tick[]): TextBox[] {
  const out: TextBox[] = [];
  const size = Math.max(16, f.fs - 2);
  for (const t of [...list].sort((a, b) => a.rank - b.rank)) {
    const box = axis === "x"
      ? kit.text(kit.measure, t.text, f.X(t.v), f.box.y + f.box.h + f.fs * 0.85, { size, weight: 600, color: t.color ?? COLORS.ink })
      : kit.text(kit.measure, t.text, f.box.x - 10, f.Y(t.v), { size, weight: 600, color: t.color ?? COLORS.ink, align: "right" });
    const hits = (): TextBox | undefined => out.find((u) => overlap(u.rect, box.rect, -2));
    const other = hits();
    if (other) {
      // Two close values: ease both names apart along the axis, each by at most 0.6 of a text height.
      const k = axis === "x" ? "x" : "y";
      const len = axis === "x" ? "w" : "h";
      const dir = Math.sign(box.rect[k] - other.rect[k]) || 1;
      const need = (dir > 0 ? other.rect[k] + other.rect[len] - box.rect[k] : box.rect[k] + box.rect[len] - other.rect[k]) + 6;
      const each = Math.min(size * 0.6, need / 2);
      box.rect[k] += dir * each;
      other.rect[k] -= dir * each;
      if (hits() || out.some((u) => u !== other && overlap(u.rect, other.rect, -2))) {
        box.rect[k] -= dir * each;
        other.rect[k] += dir * each;
      }
    }
    if (!hits()) out.push(box);
  }
  return out;
}

/** Moves each text (in order) up or down by the least that clears every text before it and `fixed`. */
export function settle(list: TextBox[], fixed: TextBox[] = []): TextBox[] {
  const done: TextBox[] = [];
  for (const t of list) {
    const y = t.rect.y;
    for (let k = 0; k <= 40; k++) {
      const dy = (k % 2 === 0 ? 1 : -1) * Math.ceil(k / 2) * 3;
      t.rect.y = y + dy;
      if (![...done, ...fixed].some((u) => overlap(u.rect, t.rect, -2))) break;
      if (k === 40) t.rect.y = y;
    }
    done.push(t);
  }
  return list;
}

/** A dashed guide line. */
export function dashed(c: CanvasRenderingContext2D, pts: Pt[], color: string, width = 2): void {
  c.save();
  c.setLineDash([7, 6]);
  line(c, pts, color, width);
  c.restore();
}

/** A filled dot with a paper ring, as an equilibrium or a named point. */
export function dot(c: CanvasRenderingContext2D, [x, y]: Pt, color: string, rad = 7, hollow = false): void {
  c.beginPath();
  c.arc(x, y, rad + 2.5, 0, Math.PI * 2);
  c.fillStyle = PAPER;
  c.fill();
  c.beginPath();
  c.arc(x, y, rad, 0, Math.PI * 2);
  if (hollow) {
    c.strokeStyle = color;
    c.lineWidth = 3;
    c.stroke();
  } else {
    c.fillStyle = color;
    c.fill();
  }
}

/** A filled area under its outline at `alpha`. */
export function area(c: CanvasRenderingContext2D, pts: Pt[], fill: string, alpha: number): void {
  if (pts.length < 3 || alpha <= 0) return;
  c.save();
  c.globalAlpha = alpha;
  c.beginPath();
  c.moveTo(...pts[0]);
  for (const q of pts.slice(1)) c.lineTo(...q);
  c.closePath();
  c.fillStyle = fill;
  c.fill();
  c.restore();
}

/** A paper patch behind a text that sits over lines, so it stays readable. */
export function knockout(c: CanvasRenderingContext2D, t: TextBox, alpha: number): void {
  c.save();
  c.globalAlpha = alpha;
  c.fillStyle = PAPER;
  c.beginPath();
  c.roundRect(t.rect.x - 6, t.rect.y - 1, t.rect.w + 12, t.rect.h + 2, 6);
  c.fill();
  c.restore();
}

/** The centroid of a polygon's corners (good enough for the triangles and trapezoids here). */
export function middle(pts: Pt[]): Pt {
  return [pts.reduce((s, q) => s + q[0], 0) / pts.length, pts.reduce((s, q) => s + q[1], 0) / pts.length];
}

/** Whether the text fits inside the polygon's bounding box, with `pad` to spare. */
export function fitsIn(t: TextBox, pts: Pt[], pad = 4): boolean {
  const xs = pts.map((q) => q[0]);
  const ys = pts.map((q) => q[1]);
  return t.rect.w + 2 * pad <= Math.max(...xs) - Math.min(...xs) && t.rect.h + 2 * pad <= Math.max(...ys) - Math.min(...ys);
}
