// Shared helpers for the computing diagrams: reading what the model passed, fitting text, and the geometry
// (hulls, curves, arrowheads) that node-and-line pictures need. Nothing here draws a whole asset.
import { type Kit, type Place, type Pt, type Rect, type TextBox, COLORS, line, poly, wrapLines } from "../../../kit";
import { hint } from "../../../nearest";

export type Obj = Record<string, unknown>;

const PLACE_KEYS = ["id", "slot", "at", "span", "delay", "color", "near", "side"] as const;

/** The options object the model passed (with a second place object merged in), or an Error showing a call. */
export function options(o: unknown, more: unknown, usage: string): Obj {
  if (o === undefined || o === null) return { ...(isObj(more) ? more : {}) };
  if (!isObj(o)) throw new Error(`pass one object of options: ${usage}`);
  return { ...o, ...(isObj(more) ? more : {}) };
}

export const isObj = (v: unknown): v is Obj => typeof v === "object" && v !== null && !Array.isArray(v);

/** Only the place fields of `o`, typed for kit.add. */
export function place(o: Obj): Place {
  const out: Obj = {};
  for (const k of PLACE_KEYS) if (o[k] !== undefined) out[k] = o[k];
  return out as Place;
}

/** Throws when `o` has a key that is neither one of `known` nor a place field, naming the closest valid one. */
export function onlyKeys(o: Obj, known: readonly string[], call: string): void {
  const all = [...known, ...PLACE_KEYS];
  for (const k of Object.keys(o)) {
    if (!all.includes(k)) throw new Error(`${call} has no option "${k}": ${hint(k, all)}options: ${known.join(", ")}`);
  }
}

/** A whole number in [lo, hi] (clamped), or `def` when `v` is not a number. */
export function int(v: unknown, lo: number, hi: number, def: number): number {
  const n = typeof v === "string" && v.trim() !== "" ? Number(v) : v;
  if (typeof n !== "number" || !Number.isFinite(n)) return def;
  return Math.min(hi, Math.max(lo, Math.round(n)));
}

/** `v` as trimmed text (numbers too), or undefined. */
export function text(v: unknown): string | undefined {
  if (typeof v === "number" && Number.isFinite(v)) return String(v);
  if (typeof v === "string" && v.trim()) return v.trim().replace(/\s+/g, " ");
  return undefined;
}

/** One of `allowed` (case-insensitive), `def` when absent, or an Error naming the choices. */
export function choice<T extends string>(v: unknown, allowed: readonly T[], def: T, what: string): T {
  if (v === undefined || v === null || v === "") return def;
  const s = String(v).trim().toLowerCase();
  const hit = allowed.find((a) => a.toLowerCase() === s);
  if (hit) return hit;
  throw new Error(`${what} "${String(v)}" is not one I know: ${hint(s, allowed)}use ${allowed.join(", ")}`);
}

/** A name usable after a dot in "id.anchor": dots and spaces kept readable, nothing that would split the target. */
export function anchorKey(name: string): string {
  return name.replace(/\./g, "_").trim();
}

/** `name` in lower camel case ("Source Port" as "sourcePort"), for field anchors. */
export function camelKey(name: string): string {
  const words = name.replace(/[^A-Za-z0-9]+/g, " ").trim().split(" ").filter(Boolean);
  return words.map((w, i) => (i === 0 ? w.toLowerCase() : w[0].toUpperCase() + w.slice(1).toLowerCase())).join("");
}

// ---- text ----

export interface FitOpts {
  size: number; min?: number; weight?: number; color?: string; on?: string; maxLines?: number; align?: "left" | "center";
  /** Shrink a one-line text down to this size before breaking it into lines. */
  oneLine?: number;
}

/** `s` set in at most `maxLines` lines centred on (cx, cy) within `maxW` x `maxH`, at the largest size from
 *  `size` down to `min` that fits. Too long even at `min`: the last line is flagged so the check reports it. */
export function fitLines(kit: Kit, s: string, cx: number, cy: number, maxW: number, maxH: number, o: FitOpts): TextBox[] {
  const weight = o.weight ?? 600;
  const min = Math.min(o.size, o.min ?? 16);
  const maxLines = o.maxLines ?? 2;
  let size = o.size;
  let lines: string[] = [s];
  if (o.oneLine !== undefined && maxLines > 1) {
    for (let k = o.size; k >= Math.max(min, o.oneLine); k -= 1) {
      if (kit.text(kit.measure, s, 0, 0, { size: k, weight }).rect.w <= maxW && k * 1.18 <= maxH + 0.5) {
        return [kit.text(kit.measure, s, cx, cy, { size: k, weight, color: o.color ?? COLORS.ink, on: o.on, max: maxW, align: o.align ?? "center" })];
      }
    }
  }
  for (;;) {
    lines = wrapLines(kit.measure, s, Math.max(10, maxW), size, weight);
    const tall = lines.length * size * 1.18;
    const wide = lines.some((l) => kit.text(kit.measure, l, 0, 0, { size, weight }).rect.w > maxW);
    if ((lines.length <= maxLines && tall <= maxH + 0.5 && !wide) || size <= min) break;
    size = Math.max(min, size - 1);
  }
  let tooLong = false;
  if (lines.length > maxLines) {
    lines = [...lines.slice(0, maxLines - 1), lines.slice(maxLines - 1).join(" ")];
    tooLong = true;
  }
  const lh = size * 1.18;
  const top = cy - (lines.length * lh) / 2 + lh / 2;
  const out = lines.map((l, i) => kit.text(kit.measure, l, o.align === "left" ? cx : cx, top + i * lh, {
    size, weight, color: o.color ?? COLORS.ink, on: o.on, max: maxW, align: o.align ?? "center",
  }));
  if (tooLong || lines.length * lh > maxH + size) {
    const last = out[out.length - 1];
    if (last) last.tooLong = true;
  }
  return out;
}

/** The rectangle around some text boxes. */
export function textRect(ts: TextBox[]): Rect {
  const x0 = Math.min(...ts.map((t) => t.rect.x));
  const y0 = Math.min(...ts.map((t) => t.rect.y));
  const x1 = Math.max(...ts.map((t) => t.rect.x + t.rect.w));
  const y1 = Math.max(...ts.map((t) => t.rect.y + t.rect.h));
  return { x: x0, y: y0, w: x1 - x0, h: y1 - y0 };
}

/** Moves text boxes by (dx, dy). */
export function shift(ts: TextBox[], dx: number, dy: number): void {
  for (const t of ts) { t.rect.x += dx; t.rect.y += dy; }
}

// ---- geometry ----

/** A solid shape as strokes the kit keeps notes off: its outline and both diagonals, so no note sits inside it. */
export function solid(r: Rect): Pt[][] {
  const [a, b, c, d] = [[r.x, r.y], [r.x + r.w, r.y], [r.x + r.w, r.y + r.h], [r.x, r.y + r.h]] as Pt[];
  return [[a, b, c, d, a], [a, c], [b, d]];
}

export const rectPts = (r: Rect): Pt[] => [[r.x, r.y], [r.x + r.w, r.y], [r.x + r.w, r.y + r.h], [r.x, r.y + r.h]];
export const grow = (r: Rect, d: number): Rect => ({ x: r.x - d, y: r.y - d, w: r.w + 2 * d, h: r.h + 2 * d });
export const inside = (r: Rect, p: Pt): boolean => p[0] >= r.x && p[0] <= r.x + r.w && p[1] >= r.y && p[1] <= r.y + r.h;
export function rectsMeet(a: Rect, b: Rect, gap = 0): boolean {
  return a.x - gap < b.x + b.w && b.x - gap < a.x + a.w && a.y - gap < b.y + b.h && b.y - gap < a.y + a.h;
}

/** The convex hull of `pts`, anticlockwise (monotone chain). */
export function convexHull(pts: Pt[]): Pt[] {
  const ps = [...pts].sort((a, b) => a[0] - b[0] || a[1] - b[1]);
  if (ps.length < 3) return ps;
  const cross = (o: Pt, a: Pt, b: Pt): number => (a[0] - o[0]) * (b[1] - o[1]) - (a[1] - o[1]) * (b[0] - o[0]);
  const half = (list: Pt[]): Pt[] => {
    const h: Pt[] = [];
    for (const p of list) {
      while (h.length >= 2 && cross(h[h.length - 2], h[h.length - 1], p) <= 0) h.pop();
      h.push(p);
    }
    h.pop();
    return h;
  };
  return [...half(ps), ...half([...ps].reverse())];
}

/** Points along the quadratic curve a → b bent through `ctrl`. */
export function quad(a: Pt, ctrl: Pt, b: Pt, n = 32): Pt[] {
  return Array.from({ length: n + 1 }, (_, i) => {
    const t = i / n;
    const u = 1 - t;
    return [u * u * a[0] + 2 * u * t * ctrl[0] + t * t * b[0], u * u * a[1] + 2 * u * t * ctrl[1] + t * t * b[1]];
  });
}

/** The point `f` (0-1) of the way along the polyline by length, and the direction there. */
export function along(pts: Pt[], f: number): { at: Pt; dir: Pt } {
  const seg = pts.slice(1).map((b, i) => Math.hypot(b[0] - pts[i][0], b[1] - pts[i][1]));
  const total = seg.reduce((s, v) => s + v, 0);
  let left = total * Math.min(1, Math.max(0, f));
  for (let i = 0; i < seg.length; i++) {
    const [a, b] = [pts[i], pts[i + 1]];
    if (left <= seg[i] || i === seg.length - 1) {
      const k = seg[i] === 0 ? 0 : Math.min(1, left / seg[i]);
      const len = seg[i] || 1;
      return { at: [a[0] + (b[0] - a[0]) * k, a[1] + (b[1] - a[1]) * k], dir: [(b[0] - a[0]) / len, (b[1] - a[1]) / len] };
    }
    left -= seg[i];
  }
  return { at: pts[0], dir: [1, 0] };
}

export const pathLength = (pts: Pt[]): number => pts.slice(1).reduce((s, b, i) => s + Math.hypot(b[0] - pts[i][0], b[1] - pts[i][1]), 0);

/** Whether the polyline comes within `pad` of the inside of `r`. */
export function lineHits(pts: Pt[], r: Rect, pad = 0): boolean {
  const g = grow(r, pad);
  for (let i = 1; i < pts.length; i++) {
    const [a, b] = [pts[i - 1], pts[i]];
    const n = Math.max(1, Math.ceil(Math.hypot(b[0] - a[0], b[1] - a[1]) / 3));
    for (let k = 0; k <= n; k++) {
      const p: Pt = [a[0] + ((b[0] - a[0]) * k) / n, a[1] + ((b[1] - a[1]) * k) / n];
      if (inside(g, p)) return true;
    }
  }
  return false;
}

/** A dashed polyline. */
export function dashed(c: CanvasRenderingContext2D, pts: Pt[], color: string, width: number, dash: number[] = [10, 8]): void {
  c.save();
  c.setLineDash(dash);
  line(c, pts, color, width);
  c.restore();
}

/** An arrowhead with its tip at `tip`, pointing along `dir`; open (two strokes) or filled. */
export function head(c: CanvasRenderingContext2D, tip: Pt, dir: Pt, color: string, size = 14, open = false): void {
  const len = Math.hypot(dir[0], dir[1]) || 1;
  const [ux, uy] = [dir[0] / len, dir[1] / len];
  const wing = (s: number): Pt => [tip[0] - size * (ux * Math.cos(s) - uy * Math.sin(s)), tip[1] - size * (uy * Math.cos(s) + ux * Math.sin(s))];
  if (open) line(c, [wing(0.45), tip, wing(-0.45)], color, 2.5);
  else poly(c, [tip, wing(0.42), wing(-0.42)], color);
}

/** A polyline drawn in up to `p` of its length with a head at its end once it has one. */
export function arrowPath(c: CanvasRenderingContext2D, pts: Pt[], p: number, color: string, width: number, o: { dash?: boolean; open?: boolean; size?: number } = {}): void {
  if (p <= 0 || pts.length < 2) return;
  const total = pathLength(pts);
  const size = o.size ?? 14;
  const shown = Math.min(1, p);
  const end = along(pts, shown);
  // The line stops short of the tip so a filled head keeps its point.
  const back = o.open ? 0 : Math.min(size * 0.7, total * shown);
  const body = cut(pts, Math.max(0, total * shown - back));
  if (o.dash) dashed(c, body, color, width); else line(c, body, color, width);
  if (total * shown > size * 0.8) head(c, end.at, end.dir, color, size, o.open);
}

/** The first `len` pixels of a polyline. */
export function cut(pts: Pt[], len: number): Pt[] {
  const out: Pt[] = [pts[0]];
  let left = len;
  for (let i = 1; i < pts.length; i++) {
    const [a, b] = [pts[i - 1], pts[i]];
    const d = Math.hypot(b[0] - a[0], b[1] - a[1]);
    if (left >= d) { out.push(b); left -= d; continue; }
    const k = d === 0 ? 0 : left / d;
    out.push([a[0] + (b[0] - a[0]) * k, a[1] + (b[1] - a[1]) * k]);
    break;
  }
  return out;
}

/** A rounded rectangle path, filled and stroked. */
export function roundBox(c: CanvasRenderingContext2D, r: Rect, rad: number, fill: string, stroke?: string, width = 2.5): void {
  c.beginPath();
  c.roundRect(r.x, r.y, r.w, r.h, Math.min(rad, r.w / 2, r.h / 2));
  c.fillStyle = fill;
  c.fill();
  if (stroke) {
    c.strokeStyle = stroke;
    c.lineWidth = width;
    c.stroke();
  }
}

/** Reads a list of names: strings or numbers, or objects with a name, label, key or id. */
export function names(v: unknown, what: string): string[] {
  if (!Array.isArray(v)) throw new Error(`${what} must be a list, like ['A', 'B', 'C']`);
  return v.map((x) => {
    const s = text(x) ?? (isObj(x) ? text(x.name ?? x.label ?? x.key ?? x.id ?? x.value) : undefined);
    if (s === undefined) throw new Error(`each of ${what} is a short name like 'Router' or {name: 'Router'}`);
    return s;
  });
}

/** The name in `list` that `s` means (exact, else ignoring case and spaces), or an Error with the closest names. */
export function lookup(s: string, list: readonly string[], what: string): string {
  if (list.includes(s)) return s;
  const flat = (x: string): string => x.toLowerCase().replace(/[\s_-]+/g, "");
  const hit = list.find((n) => flat(n) === flat(s));
  if (hit !== undefined) return hit;
  throw new Error(`no ${what} "${s}": ${hint(s, list)}${what}s are ${list.join(", ")}`);
}
