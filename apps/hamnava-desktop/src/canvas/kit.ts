// The explainer kit for the 2D canvas: a small vocabulary of diagram parts in one house style (warm paper, flat
// fills, oblique 3D, colour as the legend), placed in named slots and checked after every element, so the model
// says what to show and where, and never computes coordinates itself.
import { hint } from "./nearest";

export type Pt = [number, number];
export interface Rect { x: number; y: number; w: number; h: number }
/** Width of `text` drawn in the CSS `font`. */
export type Measure = (text: string, font: string) => number;

export const BOARD = { width: 1280, height: 720 } as const;
type BoardSize = { readonly width: number; readonly height: number };
export const PAPER = "#f4efe3";
export const FONT = '"Montserrat", "Segoe UI", "Helvetica Neue", Arial, sans-serif';
export const COLORS = {
  ink: "#2b2b2b",
  grey: "#7a7468",
  teal: "#1f7a8c",
  gold: "#a97412",
  copper: "#c25a22",
  red: "#b23a2a",
  blue: "#2f5fa7",
  green: "#3b7a37",
  purple: "#6b4c9a",
  // fills only: too light for text on paper
  rule: "#b9b3a7",
  substrate: "#ddd7ca",
  box: "#ebe5d8",
} as const;
/** Colours text may use on paper; the rest are fills. */
export const TEXT_COLORS = ["ink", "grey", "teal", "gold", "copper", "red", "blue", "green", "purple"] as const;

const MARGIN = 48;
const GAP = 24;
function slots({ width, height }: BoardSize): Record<string, Rect> {
  const BAND = { y: 112, h: height - 204 };
  const INNER = width - 2 * MARGIN;
  const THIRD = (INNER - 2 * GAP) / 3;
  const HALF_W = (INNER - GAP) / 2;
  const HALF_H = (BAND.h - GAP) / 2;
  const col = (i: number, w: number): number => MARGIN + i * (w + GAP);
  return {
    title: { x: MARGIN, y: 24, w: INNER, h: 72 },
    caption: { x: MARGIN, y: height - 76, w: INNER, h: 52 },
    full: { x: MARGIN, y: BAND.y, w: INNER, h: BAND.h },
    free: { x: 0, y: 0, w: width, h: height },
    left: { x: col(0, THIRD), y: BAND.y, w: THIRD, h: BAND.h },
    center: { x: col(1, THIRD), y: BAND.y, w: THIRD, h: BAND.h },
    right: { x: col(2, THIRD), y: BAND.y, w: THIRD, h: BAND.h },
    "left-half": { x: col(0, HALF_W), y: BAND.y, w: HALF_W, h: BAND.h },
    "right-half": { x: col(1, HALF_W), y: BAND.y, w: HALF_W, h: BAND.h },
    "top-left": { x: col(0, HALF_W), y: BAND.y, w: HALF_W, h: HALF_H },
    "top-right": { x: col(1, HALF_W), y: BAND.y, w: HALF_W, h: HALF_H },
    "bottom-left": { x: col(0, HALF_W), y: BAND.y + HALF_H + GAP, w: HALF_W, h: HALF_H },
    "bottom-right": { x: col(1, HALF_W), y: BAND.y + HALF_H + GAP, w: HALF_W, h: HALF_H },
  };
}

/** Named regions of the default wide board. */
export const SLOTS = slots(BOARD);

// ---- colour ----

function rgb(hex: string): [number, number, number] {
  const n = parseInt(hex.slice(1), 16);
  return [(n >> 16) & 255, (n >> 8) & 255, n & 255];
}
const toHex = (c: number[]): string => `#${c.map((v) => Math.round(v).toString(16).padStart(2, "0")).join("")}`;
/** `hex` moved toward white (k > 0) or black (k < 0) by |k|. */
export function tint(hex: string, k: number): string {
  const to = k > 0 ? 255 : 0;
  return toHex(rgb(hex).map((v) => v + (to - v) * Math.abs(k)));
}
function luminance(hex: string): number {
  const [r, g, b] = rgb(hex).map((v) => {
    const s = v / 255;
    return s <= 0.03928 ? s / 12.92 : ((s + 0.055) / 1.055) ** 2.4;
  });
  return 0.2126 * r + 0.7152 * g + 0.0722 * b;
}
/** WCAG contrast ratio of two colours. */
export function contrast(a: string, b: string): number {
  const [x, y] = [luminance(a), luminance(b)].sort((p, q) => q - p);
  return (x + 0.05) / (y + 0.05);
}
export function paint(name: string | undefined, fallback: keyof typeof COLORS): string {
  if (name === undefined) return COLORS[fallback];
  if (name in COLORS) return COLORS[name as keyof typeof COLORS];
  if (/^#[0-9a-f]{6}$/i.test(name)) return name;
  throw new Error(`unknown color "${name}": use one of ${Object.keys(COLORS).join(", ")} or #rrggbb`);
}

// ---- text ----

interface Run { s: string; shift: number; scale: number }
/** Splits `x^{7}` and `ε_{r}` (or one-character `x^2`) into raised and lowered runs. */
export function runs(text: string): Run[] {
  const out: Run[] = [];
  let plain = "";
  for (let i = 0; i < text.length; i++) {
    const ch = text[i];
    if ((ch === "^" || ch === "_") && i + 1 < text.length) {
      let body: string;
      if (text[i + 1] === "{") {
        const end = text.indexOf("}", i + 2);
        if (end < 0) { plain += ch; continue; }
        body = text.slice(i + 2, end);
        i = end;
      } else {
        body = text[i + 1];
        i += 1;
      }
      if (plain) out.push({ s: plain, shift: 0, scale: 1 });
      plain = "";
      out.push({ s: body, shift: ch === "^" ? -0.4 : 0.22, scale: 0.62 });
    } else {
      plain += ch;
    }
  }
  if (plain) out.push({ s: plain, shift: 0, scale: 1 });
  return out;
}
const font = (size: number, weight: number): string => `${weight} ${size}px ${FONT}`;
/** Tracking in ems: display type set tight, as in the reference films. */
export const TRACKING = -0.045;
const tracking = (size: number): number => size * TRACKING;
const widthOf = (m: Measure, text: string, size: number, weight: number): number =>
  runs(text).reduce((w, r) => w + m(r.s, font(size * r.scale, weight)) + [...r.s].length * tracking(size * r.scale), 0);

export interface TextBox {
  text: string; size: number; weight: number; color: string; rect: Rect;
  /** What the text sits on, for the contrast check. */
  on: string;
  /** Shrunk to the smallest size and still too wide. */
  tooLong: boolean;
}
const MIN_TEXT = 16;
export interface TextOpts { size?: number; weight?: number; color?: string; align?: "left" | "center" | "right"; max?: number; on?: string }
function label(m: Measure, text: string, x: number, cy: number, o: TextOpts): TextBox {
  let size = o.size ?? 28;
  const weight = o.weight ?? 600;
  const max = o.max ?? Infinity;
  let w = widthOf(m, text, size, weight);
  while (w > max && size > MIN_TEXT) {
    size = Math.max(MIN_TEXT, size - 2);
    w = widthOf(m, text, size, weight);
  }
  const left = o.align === "left" ? x : o.align === "right" ? x - w : x - w / 2;
  return {
    text, size, weight, color: o.color ?? COLORS.ink, on: o.on ?? PAPER, tooLong: w > max,
    rect: { x: left, y: cy - size * 0.62, w, h: size * 1.24 },
  };
}
export function drawLabel(c: CanvasRenderingContext2D, t: TextBox, alpha: number, dy = 0): void {
  c.save();
  c.globalAlpha = alpha;
  c.fillStyle = t.color;
  c.textBaseline = "alphabetic";
  let x = t.rect.x;
  const base = t.rect.y + t.size * 0.62 + t.size * 0.36 + dy;
  // Canvas letterSpacing where the webview has it, else each letter placed by hand, so spacing matches the measure.
  const native = "letterSpacing" in (c as object);
  for (const r of runs(t.text)) {
    const size = t.size * r.scale;
    c.font = font(size, t.weight);
    if (native) {
      c.letterSpacing = `${tracking(size)}px`;
      c.fillText(r.s, x, base + r.shift * t.size);
      x += c.measureText(r.s).width;
    } else {
      for (const ch of r.s) {
        c.fillText(ch, x, base + r.shift * t.size);
        x += c.measureText(ch).width + tracking(size);
      }
    }
  }
  c.restore();
}

/** `text` broken into lines no wider than `w`, word by word (a word wider than `w` gets a line of its own). */
export function wrapLines(m: Measure, text: string, w: number, size: number, weight: number): string[] {
  const lines: string[] = [];
  let cur = "";
  for (const word of text.split(/\s+/).filter(Boolean)) {
    const next = cur ? `${cur} ${word}` : word;
    if (cur && widthOf(m, next, size, weight) > w) { lines.push(cur); cur = word; } else cur = next;
  }
  if (cur) lines.push(cur);
  return lines;
}

export interface Para { texts: TextBox[]; dots: Pt[]; h: number }
const LEADING = 1.24;
/** Paragraphs set left-aligned from `top` in a column `w` wide and at most `maxH` tall (and `maxLines` each),
 *  all at one size: the largest from `size` down that fits. `bullets` puts a dot before each. Text that will
 *  not fit even at the smallest size is cut and flagged too long. */
export function setParas(m: Measure, paras: string[], x: number, top: number, w: number, maxH: number,
  o: { size: number; weight: number; color: string; on: string; bullets?: boolean; maxLines?: number; min?: number }): Para {
  const indent = o.bullets ? 22 : 0;
  const tooWide = (s: string, size: number): boolean => widthOf(m, s, size, o.weight) > w - indent;
  let size = o.size;
  let wrapped: string[][] = [];
  let fits = false;
  for (;;) {
    wrapped = paras.map((p) => wrapLines(m, p, w - indent, size, o.weight));
    const lines = wrapped.reduce((n, l) => n + l.length, 0);
    const h = lines * size * LEADING + (paras.length - 1) * size * 0.45;
    fits = h <= maxH + 0.5 && wrapped.every((l) => l.length <= (o.maxLines ?? Infinity) && !l.some((s) => tooWide(s, size)));
    if (fits || size <= (o.min ?? MIN_TEXT)) break;
    size = Math.max(o.min ?? MIN_TEXT, size - 2);
  }
  const lh = size * LEADING;
  const texts: TextBox[] = [];
  const dots: Pt[] = [];
  let y = top;
  for (const lines of wrapped) {
    if (o.bullets && y + lh <= top + maxH + 1) dots.push([x + 6, y + lh / 2]);
    for (const [i, s] of lines.entries()) {
      if (y + lh > top + maxH + 1 || i >= (o.maxLines ?? Infinity)) { fits = false; break; }
      texts.push(label(m, s, x + indent, y + lh / 2, { size, weight: o.weight, color: o.color, on: o.on, align: "left" }));
      y += lh;
    }
    y += size * 0.45;
  }
  const last = texts[texts.length - 1];
  if (!fits && last) last.tooLong = true;
  return { texts, dots, h: Math.max(0, y - size * 0.45 - top) };
}

// ---- geometry ----

export const ease = (p: number): number => 1 - (1 - p) ** 3;
export const clamp01 = (v: number): number => Math.min(1, Math.max(0, v));
export const centre = (r: Rect): Pt => [r.x + r.w / 2, r.y + r.h / 2];
export function union(rs: Rect[]): Rect {
  const x0 = Math.min(...rs.map((r) => r.x));
  const y0 = Math.min(...rs.map((r) => r.y));
  const x1 = Math.max(...rs.map((r) => r.x + r.w));
  const y1 = Math.max(...rs.map((r) => r.y + r.h));
  return { x: x0, y: y0, w: x1 - x0, h: y1 - y0 };
}
export const ptsRect = (pts: Pt[]): Rect => union(pts.map(([x, y]) => ({ x, y, w: 0, h: 0 })));
export function overlap(a: Rect, b: Rect, inset = 2): boolean {
  return a.x + inset < b.x + b.w - inset && b.x + inset < a.x + a.w - inset
    && a.y + inset < b.y + b.h - inset && b.y + inset < a.y + a.h - inset;
}
/** Whether a convex polygon and a rectangle (shrunk by `inset`) share any area. Linear in the polygon's points:
 *  a box test first, then a corner of either inside the other, then crossing edges. */
export function hullHits(hull: Pt[], r: Rect, inset = 2): boolean {
  const [x0, y0, x1, y1] = [r.x + inset, r.y + inset, r.x + r.w - inset, r.y + r.h - inset];
  if (x1 <= x0 || y1 <= y0 || hull.length < 3) return false;
  let [hx0, hy0, hx1, hy1] = [Infinity, Infinity, -Infinity, -Infinity];
  for (const [x, y] of hull) { hx0 = Math.min(hx0, x); hy0 = Math.min(hy0, y); hx1 = Math.max(hx1, x); hy1 = Math.max(hy1, y); }
  if (hx1 <= x0 || hx0 >= x1 || hy1 <= y0 || hy0 >= y1) return false;
  if (hull.some(([x, y]) => x > x0 && x < x1 && y > y0 && y < y1)) return true;
  // A point is inside a convex polygon when it is on the same side of every edge.
  const inside = (px: number, py: number): boolean => {
    let sign = 0;
    for (let i = 0; i < hull.length; i++) {
      const [ax, ay] = hull[i];
      const [bx, by] = hull[(i + 1) % hull.length];
      const cross = (bx - ax) * (py - ay) - (by - ay) * (px - ax);
      if (cross === 0) continue;
      if (sign === 0) sign = Math.sign(cross);
      else if (Math.sign(cross) !== sign) return false;
    }
    return true;
  };
  if (inside(x0, y0) || inside(x1, y0) || inside(x1, y1) || inside(x0, y1)) return true;
  const box: Pt[] = [[x0, y0], [x1, y0], [x1, y1], [x0, y1], [x0, y0]];
  return meets([...hull, hull[0]], box, true);
}
/** Whether the polyline passes through the inside of `r` (8 px in from its edges). */
export function crosses(pts: Pt[], r: Rect, inset = 8): boolean {
  if (r.w <= 2 * inset || r.h <= 2 * inset) return false;
  for (let i = 1; i < pts.length; i++) {
    const [a, b] = [pts[i - 1], pts[i]];
    // A segment whose box misses the inside of `r` cannot pass through it.
    if (Math.max(a[0], b[0]) <= r.x + inset || Math.min(a[0], b[0]) >= r.x + r.w - inset
      || Math.max(a[1], b[1]) <= r.y + inset || Math.min(a[1], b[1]) >= r.y + r.h - inset) continue;
    const n = Math.max(1, Math.ceil(Math.hypot(b[0] - a[0], b[1] - a[1]) / 4));
    for (let k = 0; k <= n; k++) {
      const [x, y] = [a[0] + ((b[0] - a[0]) * k) / n, a[1] + ((b[1] - a[1]) * k) / n];
      if (x > r.x + inset && x < r.x + r.w - inset && y > r.y + inset && y < r.y + r.h - inset) return true;
    }
  }
  return false;
}
/** `pts` without its last `d` pixels (the part that meets the anchor), or [] if it is no longer than that. */
export function trimEnd(pts: Pt[], d: number): Pt[] {
  const out: Pt[] = [pts[0]];
  let left = pts.slice(1).reduce((sum, p, i) => sum + Math.hypot(p[0] - pts[i][0], p[1] - pts[i][1]), 0) - d;
  if (left <= 0) return [];
  for (let i = 1; i < pts.length; i++) {
    const [a, b] = [pts[i - 1], pts[i]];
    const len = Math.hypot(b[0] - a[0], b[1] - a[1]);
    if (len >= left) { out.push([a[0] + ((b[0] - a[0]) * left) / len, a[1] + ((b[1] - a[1]) * left) / len]); break; }
    out.push(b);
    left -= len;
  }
  return out;
}
/** Whether two polylines cross or touch (with `strict`, only whether they cross). */
export function meets(a: Pt[], b: Pt[], strict = false): boolean {
  const side = (p: Pt, q: Pt, r: Pt): number => (q[0] - p[0]) * (r[1] - p[1]) - (q[1] - p[1]) * (r[0] - p[0]);
  for (let i = 1; i < a.length; i++) {
    for (let j = 1; j < b.length; j++) {
      const [p, q, r, s] = [a[i - 1], a[i], b[j - 1], b[j]];
      if (Math.max(p[0], q[0]) < Math.min(r[0], s[0]) || Math.max(r[0], s[0]) < Math.min(p[0], q[0])
        || Math.max(p[1], q[1]) < Math.min(r[1], s[1]) || Math.max(r[1], s[1]) < Math.min(p[1], q[1])) continue;
      const across = side(p, q, r) * side(p, q, s);
      const back = side(r, s, p) * side(r, s, q);
      if (strict ? across < 0 && back < 0 : across <= 0 && back <= 0) return true;
    }
  }
  return false;
}
const shift = (r: Rect, dx: number, dy: number): Rect => ({ x: r.x + dx, y: r.y + dy, w: r.w, h: r.h });
export const corners = (r: Rect): Pt[] => [[r.x, r.y], [r.x + r.w, r.y], [r.x + r.w, r.y + r.h], [r.x, r.y + r.h]];

/** Where a ray from `r`'s centre toward `to` leaves `r`, pushed out by `pad`. */
export function edgePoint(r: Rect, to: Pt, pad: number): Pt {
  const [cx, cy] = centre(r);
  const dx = to[0] - cx;
  const dy = to[1] - cy;
  if (dx === 0 && dy === 0) return [cx, cy];
  const sx = dx === 0 ? Infinity : (r.w / 2 + pad) / Math.abs(dx);
  const sy = dy === 0 ? Infinity : (r.h / 2 + pad) / Math.abs(dy);
  const s = Math.min(sx, sy, 1);
  return [cx + dx * s, cy + dy * s];
}
/** The first `p` (0-1) of the polyline by length. */
export function partial(pts: Pt[], p: number): Pt[] {
  const seg = pts.slice(1).map((b, i) => Math.hypot(b[0] - pts[i][0], b[1] - pts[i][1]));
  let left = seg.reduce((s, v) => s + v, 0) * clamp01(p);
  const out: Pt[] = [pts[0]];
  for (let i = 0; i < seg.length; i++) {
    const [a, b] = [pts[i], pts[i + 1]];
    if (left >= seg[i]) { out.push(b); left -= seg[i]; continue; }
    const k = seg[i] === 0 ? 0 : left / seg[i];
    out.push([a[0] + (b[0] - a[0]) * k, a[1] + (b[1] - a[1]) * k]);
    break;
  }
  return out;
}
export function line(c: CanvasRenderingContext2D, pts: Pt[], color: string, width: number): void {
  if (pts.length < 2) return;
  c.strokeStyle = color;
  c.lineWidth = width;
  c.lineCap = c.lineJoin = "round";
  c.beginPath();
  c.moveTo(...pts[0]);
  for (const p of pts.slice(1)) c.lineTo(...p);
  c.stroke();
}
export function poly(c: CanvasRenderingContext2D, pts: Pt[], fill: string, stroke?: string, width = 2.5): void {
  c.beginPath();
  c.moveTo(...pts[0]);
  for (const p of pts.slice(1)) c.lineTo(...p);
  c.closePath();
  c.fillStyle = fill;
  c.fill();
  if (stroke) {
    c.strokeStyle = stroke;
    c.lineWidth = width;
    c.lineJoin = "round";
    c.stroke();
  }
}
/** A line with a filled head at its last point. */
export function arrowLine(c: CanvasRenderingContext2D, pts: Pt[], color: string, width: number, head = 14): void {
  if (pts.length < 2) return;
  const [a, b] = [pts[pts.length - 2], pts[pts.length - 1]];
  const len = Math.hypot(b[0] - a[0], b[1] - a[1]);
  if (len < 0.5) { line(c, pts, color, width); return; }
  const ang = Math.atan2(b[1] - a[1], b[0] - a[0]);
  const back = Math.min(head * 0.7, len);
  line(c, [...pts.slice(0, -1), [b[0] - Math.cos(ang) * back, b[1] - Math.sin(ang) * back]], color, width);
  const at = (s: number): Pt => [b[0] - head * Math.cos(ang + s), b[1] - head * Math.sin(ang + s)];
  poly(c, [b, at(0.42), at(-0.42)], color);
}
export const COS30 = Math.cos(Math.PI / 6);
export const SIN30 = Math.sin(Math.PI / 6);

// ---- the kit ----

/** Where and when a part goes. `at` and `span` are fractions of the slot; `near` and `side` put a label,
 *  box or leader beside another part instead, and the kit finds the free spot. */
export interface Place {
  id?: string; slot?: string; at?: Pt; span?: Pt; delay?: number; color?: string;
  near?: string; side?: Side;
}
type Side = "left" | "right" | "above" | "below";
const SIDES: Side[] = ["right", "left", "above", "below"];
type Target = string | Pt;
type Line = { pts: Pt[]; ends: string[] };

export interface Built {
  bounds: Rect;
  texts: TextBox[];
  /** The convex outline text from other parts must not cover. */
  hull?: Pt[];
  /** A connecting line that must not run through other parts, and the ids it joins. */
  path?: { pts: Pt[]; ends: string[] };
  /** Drawn behind everything (bands), so lines may cross it. */
  backdrop?: boolean;
  /** For an open part with no hull (a graph, a wave): the lines it draws. Notes the kit places then only keep
   *  clear of these lines, so they may sit in the part's empty space, near what they point at, rather than
   *  outside its whole box. Without it, placed notes avoid the whole box. */
  strokes?: Pt[][];
  /** The id of the part that built it, set by the layout. */
  owner?: string;
  /** Named edges a dimension can measure. */
  edges?: Record<string, [Pt, Pt]>;
  /** Named spots on the part that a leader or arrow can point at as "id.anchor". */
  anchors?: Record<string, Pt>;
  /** The model's own text with the most words it may take, checked as Simplified Technical English. */
  words?: { text: string; limit: number }[];
  draw(c: CanvasRenderingContext2D, p: number, t: number): void;
}

/** Type sizes for the parts the model composes itself; set smaller than the templates' so a board with many
 *  parts keeps room around each one. */
const TYPE = { title: 36, caption: 22, label: 22, box: 22, arrow: 17, leader: 20 } as const;
/** Word limits, after Simplified Technical English: names and labels are a few words, a note one short idea. */
export const WORDS = { title: 6, caption: 15, label: 4, box: 4, arrow: 3, leader: 10 } as const;
/** Widest a leader's note runs before it wraps, and the most lines it takes. */
const LEADER_WIDTH = 300;
const LEADER_LINES = 3;

/** Words in `text`, not counting numbering like "1." or marks like "/" and "+". */
export function wordCount(text: string): number {
  return String(text).split(/\s+/).filter((w) => /[\p{L}\p{N}]/u.test(w) && !/^\d+[.)]$/.test(w)).length;
}
interface Item {
  id: string; kind: string; slot: string | null; at?: Pt; span?: Pt; flow: boolean;
  near?: { id: string; side?: Side };
  start: number; dur: number; loops: boolean;
  /** 0: shapes, 1: text the kit may move to a free spot, 2: lines between parts. Laid out in that order. */
  phase: 0 | 1 | 2;
  /** The call that made it, so sending the same part twice adds it once. */
  sig: string;
  build(r: Rect): Built;
  built?: Built;
}
/** One card on a template board: a name, then a note or a few bullet points. A plain string is a name. */
export interface Entry { name: string; note?: string; points?: string[]; color?: string; link?: string }
export type EntryIn = string | Partial<Entry> & Record<string, unknown>;
/** What every template board takes besides its cards. */
export interface Board { title?: string; caption?: string; color?: string }
type CardLayout = "top" | "middle" | "row";
/** How a card sets its text; a template fixes the sizes so all its cards match. */
interface CardOpts { color: string; number?: number; layout: CardLayout; nameSize?: number; bodySize?: number; nameW?: number }
/** A card's text as set, and the height of its content. */
interface CardSet {
  texts: TextBox[]; dots: Pt[]; badge: { x: number; y: number; rad: number } | null; used: number;
  nameSize: number; bodySize: number; nameWidth: number;
}
const CARD_PAD = 16;

/** Reads a card the way models write them: a string, or an object whose name is name, title, label or text. */
export function entry(v: unknown, what: string): Entry {
  if (typeof v === "string" && v.trim()) return { name: v.trim() };
  if (v && typeof v === "object" && !Array.isArray(v)) {
    const o = v as Record<string, unknown>;
    const name = [o.name, o.title, o.label, o.text, o.step].find((s) => typeof s === "string" && s.trim());
    if (typeof name === "string") {
      const note = [o.note, o.detail, o.description, o.desc, o.what].find((s) => typeof s === "string" && s.trim());
      const points = [o.points, o.bullets, o.items].find(Array.isArray) as unknown[] | undefined;
      const link = [o.link, o.via, o.relation].find((s) => typeof s === "string" && s.trim());
      return {
        name: name.trim(),
        note: typeof note === "string" ? note.trim() : undefined,
        points: points?.map(String).filter((s) => s.trim()).slice(0, 6),
        color: typeof o.color === "string" ? o.color : undefined,
        link: typeof link === "string" ? link.trim() : undefined,
      };
    }
  }
  throw new Error(`each ${what} is a name or {name, note}: like 'Heat' or {name: 'Heat', note: 'water warms up'}`);
}
/** The cards in `o[key]` (or `o` itself, when the model passed the list alone), between `min` and `max` of them. */
export function entries(o: unknown, key: string, min: number, max: number): { list: Entry[]; board: Board & Record<string, unknown> } {
  const board = (Array.isArray(o) ? {} : (o ?? {})) as Board & Record<string, unknown>;
  const raw = Array.isArray(o) ? o : board[key];
  if (!Array.isArray(raw) || raw.length < min || raw.length > max) {
    throw new Error(`${key} must be a list of ${min} to ${max} items: {title, ${key}: ['first', {name: 'second', note: 'what happens'}], caption}`);
  }
  return { list: raw.map((v) => entry(v, key.replace(/s$/, ""))), board };
}
/** Accent colours for cards that each stand for a different thing. */
const PALETTE = ["blue", "copper", "green", "purple", "gold", "red", "teal"] as const;

/** A problem with the board and the parts it involves, oldest first. */
export interface Issue { ids: string[]; says: string }
/** A copy of the board to return to. */
export interface Snapshot { items: Item[]; cursor: number }

const STAGGER = 0.5; // the next part starts when this share of the last one has drawn
const MAX_ISSUES = 6;
const MOVABLE = new Set(["label", "box", "leader"]);
const CONNECTORS = new Set(["arrow", "dimension"]);
const GAP_NEAR = 16;
const SEARCH = { step: 10, reach: 320, turns: 24, slack: 80 };
const EDGE = 8; // keep text this far inside the board
const AIR = 8; // and this far from other text, when the kit places it
const TARGET_REACH = 14; // a leader may cross its own target's lines this close to the anchor

/** The explainer kit: holds the parts on the board, lays them out, checks and draws them. */
export class Kit {
  private items: Item[] = [];
  private cursor = 0;
  /** Seconds on the canvas clock; new parts start from here. */
  now = 0;

  private readonly slots: Record<string, Rect>;

  constructor(readonly measure: Measure, readonly dimensions: BoardSize = BOARD) {
    this.slots = slots(dimensions);
  }

  get size(): number { return this.items.length; }
  mark(): Snapshot { return { items: [...this.items], cursor: this.cursor }; }
  /** Puts the board back as it was at `snap`. */
  rollback(snap: Snapshot): void {
    this.items = [...snap.items];
    this.cursor = snap.cursor;
    this.layout();
  }
  /** Whether anything still moves at `t`. */
  animating(t: number): boolean {
    return this.items.some((i) => i.loops || t - i.start < i.dur);
  }

  render(c: CanvasRenderingContext2D, t: number): void {
    c.fillStyle = PAPER;
    c.fillRect(0, 0, this.dimensions.width, this.dimensions.height);
    for (const item of this.items) {
      const e = t - item.start;
      if (e < 0 || !item.built) continue;
      c.save();
      item.built.draw(c, ease(clamp01(e / item.dur)), e);
      c.restore();
    }
  }

  /** What is wrong with the board as laid out now, in words the model can act on. */
  check(): string[] {
    return this.issues().slice(0, MAX_ISSUES).map((i) => i.says);
  }

  /** Every problem on the board, each with the parts it involves. */
  issues(): Issue[] {
    const out: Issue[] = [];
    const say = (ids: string[], says: string): void => { if (!out.some((i) => i.says === says)) out.push({ ids, says }); };
    const parts = this.items.filter((i) => i.built).map((i) => ({ id: i.id, b: i.built as Built }));
    for (const { id, b } of parts) {
      for (const r of [b.bounds, ...b.texts.map((t) => t.rect)]) {
        if (r.x < -1 || r.y < -1 || r.x + r.w > this.dimensions.width + 1 || r.y + r.h > this.dimensions.height + 1) say([id], `${id} runs off the board`);
      }
      for (const w of b.words ?? []) {
        const n = wordCount(w.text);
        if (n > w.limit) say([id], `"${w.text}" in ${id} has ${n} words, more than ${w.limit}: say it in fewer, common words`);
      }
      for (const t of b.texts) {
        if (t.tooLong) say([id], `"${t.text}" in ${id} is too long to fit: shorten it`);
        if (contrast(t.color, t.on) < 3) say([id], `"${t.text}" in ${id} is too faint to read: use ink, grey or a strong colour`);
      }
    }
    for (let i = 0; i < parts.length; i++) {
      for (let j = 0; j < parts.length; j++) {
        if (i === j) continue;
        const [a, b] = [parts[i], parts[j]];
        for (const t of a.b.texts) {
          if (j > i) {
            for (const u of b.b.texts) {
              if (overlap(t.rect, u.rect)) say([a.id, b.id], `"${t.text}" (${a.id}) overlaps "${u.text}" (${b.id}) and there is no free spot near it: put one in another slot`);
            }
          }
          if (b.b.hull && hullHits(b.b.hull, t.rect)) say([a.id, b.id], `"${t.text}" (${a.id}) covers ${b.id}: label it with near: "${b.id}" instead`);
        }
      }
    }
    for (const a of parts) {
      if (!a.b.path) continue;
      for (const b of parts) {
        if (b === a || b.b.backdrop || a.b.path.ends.includes(b.id) || b.b.path) continue;
        if (crosses(a.b.path.pts, b.b.bounds)) say([a.id, b.id], `${a.id} runs through ${b.id}: move one of them or route the line around it`);
      }
    }
    return out;
  }

  /** The problems that involve a part added since `snap`. Every part stays on the board: a layout problem is a
   *  note for the model, never a failure, so it cannot loop on guesses about a board it cannot see. */
  notes(snap: Snapshot): string[] {
    const old = new Set(snap.items);
    const added = new Set(this.items.filter((i) => !old.has(i)).map((i) => i.id));
    return this.issues().filter((i) => i.ids.some((id) => added.has(id))).slice(0, MAX_ISSUES).map((i) => i.says);
  }

  /** Puts a part on the board and returns its id. Asset builders (src/canvas/assets) call this too.
   *  `kind` names the id ("heart" gives heart3); `args` are the call's arguments, so the same call twice adds
   *  one part; `dur` is the draw-in seconds; `build` lays the part out in the rect it is given; `slot` is the
   *  default slot (null for text placed by the kit); `flow` stacks parts sharing a slot; `loops` keeps it moving. */
  add(kind: string, args: Iterable<unknown>, o: Place, dur: number, build: (r: Rect) => Built,
    slot: string | null, flow = true, loops = false): string {
    const sig = kind + JSON.stringify([...args], (_k, v: unknown) => (typeof v === "function" ? String(v) : v));
    const same = this.items.find((i) => i.sig === sig);
    if (same) return same.id;
    const id = String(o.id ?? `${kind}${this.items.length + 1}`).slice(0, 40);
    const name = slot === null ? null : (o.slot ?? slot);
    if (name !== null && !(name in this.slots)) throw new Error(`unknown slot "${name}": use one of ${Object.keys(this.slots).join(", ")}`);
    for (const [key, v] of [["at", o.at], ["span", o.span]] as const) {
      if (v !== undefined && !(Array.isArray(v) && v.length === 2 && v.every((n) => Number.isFinite(n) && n >= 0 && n <= 1))) {
        throw new Error(`${key} must be [u, v] with both between 0 and 1 (fractions of the slot)`);
      }
    }
    if (o.side !== undefined && !SIDES.includes(o.side)) throw new Error(`side must be one of ${SIDES.join(", ")}`);
    if (o.near !== undefined && !this.find(this.split(o.near).id)) throw new Error(`no part "${o.near}" to put this near: ${this.known(o.near)}`);
    const delay = Number.isFinite(o.delay) ? Math.max(0, o.delay as number) : 0;
    const start = Math.max(this.now, this.cursor) + delay;
    const phase = CONNECTORS.has(kind) ? 2 : MOVABLE.has(kind) ? 1 : 0;
    const item: Item = {
      id, kind, slot: name, at: o.at, span: o.span, flow: flow && !o.at && o.near === undefined,
      near: o.near === undefined ? undefined : { id: o.near, side: o.side },
      start, dur, loops, phase, sig, build,
    };
    const before = this.mark();
    // The same id again replaces that part, so a fixed part can be sent under its old id.
    const at = this.items.findIndex((i) => i.id === id);
    if (at >= 0) this.items[at] = item;
    else this.items.push(item);
    const failed = this.layout().find((f) => f.item === item);
    if (failed) {
      this.rollback(before);
      throw new Error(failed.error);
    }
    this.cursor = start + dur * STAGGER;
    return id;
  }

  /** The slot's own width, the most a text in it may take. */
  private room(item: Item): number {
    return item.near ? this.dimensions.width * 0.45 : this.slots[item.slot ?? "full"].w;
  }

  private rect(item: Item): Rect {
    const r = this.slots[item.slot ?? "full"];
    if (item.at) {
      const [sw, sh] = item.span ?? [0.5, 0.5];
      const [w, h] = [sw * r.w, sh * r.h];
      return { x: r.x + item.at[0] * r.w - w / 2, y: r.y + item.at[1] * r.h - h / 2, w, h };
    }
    if (!item.flow) return r;
    const flows = this.items.filter((i) => i.flow && i.slot === item.slot);
    const n = Math.max(1, flows.length);
    const k = flows.indexOf(item);
    return { x: r.x, y: r.y + (k * r.h) / n, w: r.w, h: r.h / n };
  }

  /** Builds every part, shapes first, then text (each moved to the nearest free spot), then lines.
   *  Returns the parts that could not be built, with why. */
  private layout(): { item: Item; error: string }[] {
    const pass = (lines: Line[], marks: TextBox[]): { item: Item; error: string }[] => {
      for (const item of this.items) item.built = undefined;
      const failed: { item: Item; error: string }[] = [];
      const placed: Built[] = [];
      for (const phase of [0, 1, 2]) {
        for (const item of this.items.filter((i) => i.phase === phase)) {
          try {
            item.built = item.phase === 1 ? this.place(item, placed, lines, marks) : item.build(this.rect(item));
            item.built.owner = item.id;
            placed.push(item.built);
          } catch (err) {
            failed.push({ item, error: err instanceof Error ? err.message : String(err) });
          }
        }
      }
      return failed;
    };
    const failed = pass([], []);
    // Lines are drawn after the text they join, so place the text again knowing where the lines run.
    const joins = this.items.filter((i) => i.phase === 2 && i.built).map((i) => i.built as Built);
    if (joins.length === 0) return failed;
    return pass(joins.flatMap((b) => (b.path ? [b.path] : [])), joins.flatMap((b) => b.texts));
  }

  /** Builds a movable part at its asked-for spot, or the nearest free one, scoring spots by `free`: the nearest
   *  fully clear spot; failing that, the nearest whose line may cross its own target; failing that, the nearest
   *  clear of text and solids only; failing that, where it was asked. */
  private place(item: Item, placed: Built[], lines: Line[], marks: TextBox[]): Built {
    const wide = { ...this.rect(item) };
    const room = this.room(item);
    if (wide.w < room) { wide.x -= (room - wide.w) / 2; wide.w = room; }
    const at = (c: Pt): Built => item.build({ x: c[0] - wide.w / 2, y: c[1] - wide.h / 2, w: wide.w, h: wide.h });
    const home = centre(wide);
    const first = at(home);
    const size = union(first.texts.map((t) => t.rect).concat(first.hull ? [first.bounds] : []));
    let starts: Pt[] = [centre(wide)];
    if (item.near) {
      const b = this.target(item.near.id).bounds;
      const [cx, cy] = centre(b);
      const spot: Record<Side, Pt> = {
        right: [b.x + b.w + GAP_NEAR + size.w / 2, cy],
        left: [b.x - GAP_NEAR - size.w / 2, cy],
        above: [cx, b.y - GAP_NEAR - size.h / 2],
        below: [cx, b.y + b.h + GAP_NEAR + size.h / 2],
      };
      const pref = item.near.side ?? (item.kind === "leader" ? "above" : "right");
      starts = [pref, ...SIDES.filter((s) => s !== pref)].map((s) => spot[s]);
    }
    // Start from a spot where the whole part fits on the board.
    const fit = (v: number, half: number, end: number): number => Math.min(Math.max(v, EDGE + half), end - EDGE - half);
    starts = starts.map(([x, y]) => [fit(x, size.w / 2, this.dimensions.width), fit(y, size.h / 2, this.dimensions.height)]);
    // The text's centre is offset from the build's centre (a leader's name and value), so aim the text, not the box.
    const [ox, oy] = [centre(size)[0] - centre(wide)[0], centre(size)[1] - centre(wide)[1]];
    const soft = placed.filter((b) => !b.hull && !b.backdrop && !b.path);
    // A slot part searches around its own spot only. A part placed near another tries every side at each
    // distance before moving further out, so a note beside a busy diagram takes the nearest free side
    // (a short line) rather than running far up its preferred side (a long line across the diagram).
    if (!item.near) starts = starts.slice(0, 1);
    // One sweep, nearest spots first: each spot is scored once by the strictest level it passes, the first
    // strictest one wins at once, and otherwise the first spot found at the best lower level. A clearer spot is
    // only worth SEARCH.slack more distance: past that, the nearer, nearly clear spot wins (and the search stops,
    // which keeps a crowded board fast).
    const best: (Built | undefined)[] = [];
    let found = Infinity;
    for (let r = 0; r <= SEARCH.reach && r <= found + SEARCH.slack; r += SEARCH.step) {
      const turns = r === 0 ? 1 : SEARCH.turns;
      for (const start of starts) {
        for (let k = 0; k < turns; k++) {
          const a = (k / turns) * Math.PI * 2;
          const c: Pt = [start[0] + Math.cos(a) * r - ox, start[1] + Math.sin(a) * r - oy];
          // The part's text is the same shape wherever it goes, so its first build, moved here, rules out most
          // spots (off the board, on text, in a solid) without building the part again.
          if (this.blocked(first.texts.map((t) => shift(t.rect, c[0] - home[0], c[1] - home[1])), placed)) continue;
          const built = at(c);
          const level = this.free(built, placed, soft, item.id, lines, marks);
          if (level === 2) return built;
          if (level >= 0 && !best[level]) {
            best[level] = built;
            if (level === 1 || !best[1]) found = Math.min(found, r);
          }
        }
      }
    }
    return best[1] ?? best[0] ?? at([starts[0][0] - ox, starts[0][1] - oy]);
  }

  /** Whether `b` sits on the board clear of every placed text and solid, the `soft` parts' boxes, and the
   *  lines (and their labels) that do not end at part `id`. */
  /** Whether any of the text boxes `rs` leaves the board or lands on placed text or a placed solid. */
  private blocked(rs: Rect[], placed: Built[]): boolean {
    return rs.some((r) => r.x < EDGE || r.y < EDGE || r.x + r.w > this.dimensions.width - EDGE || r.y + r.h > this.dimensions.height - EDGE
      || placed.some((p) => p.texts.some((t) => overlap(t.rect, r, -AIR)) || (p.hull !== undefined && hullHits(p.hull, r))));
  }

  /** How clear `b` is: -1 if it sits off the board, on placed text or solids, on other parts' lines, or its own
   *  line runs through other parts; 0 if it is clear of those only; 1 if it is also clear of the `soft` parts
   *  (their strokes, or else their boxes); 2 if, besides, its own line misses the labels and strokes of the part
   *  it points at, all but the last few pixels where it meets its anchor. */
  private free(b: Built, placed: Built[], soft: Built[], id: string, lines: Line[], marks: TextBox[]): number {
    const mine = b.texts.map((t) => t.rect).concat(b.hull ? [b.bounds] : []);
    for (const r of mine) {
      if (r.x < EDGE || r.y < EDGE || r.x + r.w > this.dimensions.width - EDGE || r.y + r.h > this.dimensions.height - EDGE) return -1;
      for (const p of placed) {
        if (p.texts.some((t) => overlap(t.rect, r, -AIR))) return -1;
        if (p.hull && hullHits(p.hull, r)) return -1;
        if (b.hull && p.texts.some((t) => hullHits(b.hull as Pt[], t.rect))) return -1;
      }
      for (const l of lines) if (!l.ends.includes(id) && crosses(l.pts, r, 0)) return -1;
      for (const t of marks) if (overlap(t.rect, r)) return -1;
    }
    // A leader's own line must miss other parts too, all but the one it points at.
    const own = b.path;
    if (own) {
      for (const p of placed) {
        if (p.backdrop || (p.owner !== undefined && own.ends.includes(p.owner))) continue;
        if (p.texts.some((t) => crosses(own.pts, t.rect, 0)) || (p.hull && crosses(own.pts, p.bounds))) return -1;
      }
    }
    for (const r of mine) {
      for (const s of soft) {
        if (s.strokes ? s.strokes.some((pts) => crosses(pts, r, -AIR)) : overlap(s.bounds, r, 0)) return 0;
      }
    }
    if (own) {
      const near = trimEnd(own.pts, TARGET_REACH);
      for (const p of placed) {
        if (p.owner === undefined || !own.ends.includes(p.owner)) continue;
        if (p.texts.some((t) => crosses(near, t.rect, 0))) return 1;
        if (p.strokes?.some((pts) => meets(near, pts))) return 1;
      }
    }
    return 2;
  }

  private target(t: Target): Built {
    if (Array.isArray(t)) {
      if (!(t.length === 2 && t.every(Number.isFinite))) throw new Error("a point target must be [x, y] on the board");
      return { bounds: { x: t[0], y: t[1], w: 0, h: 0 }, texts: [], draw: () => {} };
    }
    const { id, anchor } = this.split(t);
    const item = this.find(id);
    const found = item?.built;
    if (!item || !found) throw new Error(`no part "${t}" on the board: ${this.known(t)}`);
    if (anchor === undefined) return found;
    const names = Object.keys(found.anchors ?? {});
    const spot = found.anchors?.[anchor];
    if (!spot) throw new Error(`no anchor "${anchor}" on part "${item.id}": ${hint(anchor, names)}anchors: ${names.join(", ") || "none"}`);
    return { bounds: { x: spot[0], y: spot[1], w: 0, h: 0 }, texts: [], draw: () => {} };
  }

  /** `t` as a part id and an optional anchor: "wave1.crest" is wave1's crest, unless a part is itself called that. */
  private split(t: string): { id: string; anchor?: string } {
    if (this.find(t)) return { id: t };
    const dot = t.lastIndexOf(".");
    if (dot > 0 && this.find(t.slice(0, dot))) return { id: t.slice(0, dot), anchor: t.slice(dot + 1) };
    return { id: t };
  }

  /** The part with id `t`, or else the newest part in the slot named `t` (models point at slots too). */
  private find(t: string): Item | undefined {
    return this.items.find((i) => i.id === t) ?? this.items.filter((i) => i.slot === t && i.built).pop();
  }

  private known(asked?: string): string {
    const ids = this.items.map((i) => i.id);
    if (ids.length === 0) return "the board is empty";
    return `${asked === undefined ? "" : hint(asked, ids)}parts on the board: ${ids.join(", ")}`;
  }

  text(m: Measure, s: string, x: number, cy: number, o: TextOpts): TextBox {
    const t = label(m, String(s).slice(0, 120), x, cy, o);
    // Cut text would read as finished; flag it so the model shortens it.
    if (String(s).length > 120) t.tooLong = true;
    return t;
  }

  // ---- parts ----

  /** The board's heading. */
  title(text: string, o: Place = {}): string {
    const color = paint(o.color, "ink");
    // One title: a new one replaces the old.
    return this.add("title", arguments, { id: "title", ...o }, 0.5, (r) => {
      const t = this.text(this.measure, text, r.x + r.w / 2, r.y + r.h / 2, { size: TYPE.title, weight: 700, color, max: r.w });
      return { bounds: t.rect, texts: [t], words: [{ text, limit: WORDS.title }], draw: (c, p) => drawLabel(c, t, p, (1 - p) * 12) };
    }, "title", false);
  }

  /** One line under everything, saying what the picture shows. */
  caption(text: string, o: Place = {}): string {
    const color = paint(o.color, "ink");
    return this.add("caption", arguments, { id: "caption", ...o }, 0.5, (r) => {
      const t = this.text(this.measure, text, r.x + r.w / 2, r.y + r.h / 2, { size: TYPE.caption, weight: 500, color, max: r.w });
      return { bounds: t.rect, texts: [t], words: [{ text, limit: WORDS.caption }], draw: (c, p) => drawLabel(c, t, p) };
    }, "caption", false);
  }

  /** A label. */
  label(text: string, o: Place & { size?: number; weight?: number } = {}): string {
    const color = paint(o.color, "ink");
    return this.add("label", arguments, o, 0.4, (r) => {
      const [cx, cy] = centre(r);
      const t = this.text(this.measure, text, cx, cy, { size: o.size ?? TYPE.label, weight: o.weight ?? 600, color, max: r.w });
      return { bounds: t.rect, texts: [t], words: [{ text, limit: WORDS.label }], draw: (c, p) => drawLabel(c, t, p) };
    }, "full");
  }

  /** A rounded box with a name in it, for a step, a stage or a system. */
  box(text: string, o: Place = {}): string {
    // A colour marks what the box stands for: a pale fill and a border in that colour, the name in ink.
    // An unknown colour keeps the plain box, as before boxes took colours, rather than failing the drawing.
    const accent = o.color === undefined || o.color === "box" ? null : (() => { try { return paint(o.color, "ink"); } catch { return null; } })();
    const fill = accent ? tint(accent, 0.86) : COLORS.box;
    return this.add("box", arguments, o, 0.45, (r) => {
      const [cx, cy] = centre(r);
      const t = this.text(this.measure, text, cx, cy, { size: TYPE.box, weight: 600, color: COLORS.ink, max: r.w - 28, on: fill });
      const w = Math.min(r.w, t.rect.w + 44);
      const h = Math.min(r.h, TYPE.box * 2.2);
      const b: Rect = { x: cx - w / 2, y: cy - h / 2, w, h };
      return {
        bounds: b, texts: [t], hull: corners(b), words: [{ text, limit: WORDS.box }],
        draw: (c, p) => {
          c.globalAlpha = p;
          c.beginPath();
          c.roundRect(b.x, b.y, b.w, b.h, 10);
          c.fillStyle = fill;
          c.fill();
          c.strokeStyle = accent ?? COLORS.ink;
          c.lineWidth = 2.5;
          c.stroke();
          drawLabel(c, t, p);
        },
      };
    }, "full");
  }

  /** An arrow between two parts (by id) or board points; `elbow` runs across then down, as in a flow chart. */
  arrow(from: Target, to: Target, o: Place & { label?: string; elbow?: boolean } = {}): string {
    const color = paint(o.color, "grey");
    if (typeof from === "string" && from === to) throw new Error(`an arrow needs two different ends, not ${from} to itself: point at one part with kit.leader`);
    return this.add("arrow", arguments, o, 0.5, () => {
      const [a, b] = [this.target(from).bounds, this.target(to).bounds];
      let pts: Pt[];
      if (o.elbow) {
        const [bx] = centre(b);
        const [, ay] = centre(a);
        const sx = bx >= a.x + a.w ? a.x + a.w : bx <= a.x ? a.x : bx;
        const down = b.y >= ay;
        pts = [[sx, ay], [bx, ay], [bx, down ? b.y - 10 : b.y + b.h + 10]];
        if (sx === bx) pts = [[bx, down ? a.y + a.h : a.y], pts[2]];
      } else {
        pts = [edgePoint(a, centre(b), 10), edgePoint(b, centre(a), 10)];
      }
      const texts: TextBox[] = [];
      if (o.label) {
        // Beside the line, far enough out along its normal that the text clears a slanted line too: at the
        // middle first, then a little either way along the line, upper side before lower; the first spot that is
        // off every solid part and every text already on the board (other arrows' labels included).
        const label = o.label;
        const solids = this.items.flatMap((i) => (i.built?.hull ? [i.built.hull] : []));
        const taken = this.items.flatMap((i) => i.built?.texts.map((t) => t.rect) ?? []);
        const spots: TextBox[] = [];
        for (const k of [0.5, 0.38, 0.62]) {
          const mid = partial(pts, k).pop() as Pt;
          const back = partial(pts, k - 0.05).pop() as Pt;
          const at = (dx: number, dy: number): TextBox => this.text(this.measure, label, mid[0] + dx, mid[1] + dy, { size: TYPE.arrow, weight: 600, color });
          const probe = at(0, 0);
          const len = Math.hypot(mid[0] - back[0], mid[1] - back[1]) || 1;
          let [nx, ny] = [-(mid[1] - back[1]) / len, (mid[0] - back[0]) / len];
          if (ny > 0 || (ny === 0 && nx < 0)) [nx, ny] = [-nx, -ny];
          const off = (probe.rect.w / 2) * Math.abs(nx) + (probe.rect.h / 2) * Math.abs(ny) + 6;
          spots.push(at(nx * off, ny * off), at(-nx * off, -ny * off));
        }
        const clearOfSolids = (t: TextBox): boolean => !solids.some((h) => hullHits(h, t.rect));
        texts.push(spots.find((t) => clearOfSolids(t) && !taken.some((r) => overlap(r, t.rect, -4)))
          ?? spots.find(clearOfSolids) ?? spots[0]);
      }
      return {
        bounds: ptsRect(pts), texts, words: o.label ? [{ text: o.label, limit: WORDS.arrow }] : undefined,
        path: { pts, ends: [from, to].filter((e): e is string => typeof e === "string").map((e) => this.split(e).id) },
        draw: (c, p) => {
          arrowLine(c, partial(pts, p), color, 3);
          for (const t of texts) drawLabel(c, t, p);
        },
      };
    }, null);
  }

  /** An x-y-z axis triad, to say which way is which in an oblique 3D drawing. */
  axes3d(o: Place = {}): string {
    return this.add("axes", arguments, o, 0.6, (r) => {
      const len = Math.min(90, Math.min(r.w, r.h) * 0.45);
      const [cx, cy] = centre(r);
      const origin: Pt = [cx - len * 0.45, cy + len * 0.45];
      const tips: [string, Pt][] = [
        ["x", [origin[0] + len, origin[1]]],
        ["y", [origin[0] + len * 0.8 * COS30, origin[1] - len * 0.8 * SIN30]],
        ["z", [origin[0], origin[1] - len]],
      ];
      const texts = tips.map(([n, [x, y]]) => {
        const dx = x - origin[0];
        const dy = y - origin[1];
        const d = Math.hypot(dx, dy);
        return this.text(this.measure, n, x + (dx / d) * 22, y + (dy / d) * 22, { size: 28, weight: 700 });
      });
      return {
        bounds: union([ptsRect([origin, ...tips.map((t) => t[1])]), ...texts.map((t) => t.rect)]), texts,
        anchors: Object.fromEntries(tips),
        draw: (c, p) => {
          for (const [, tip] of tips) arrowLine(c, partial([origin, tip], p), COLORS.ink, 3, 12);
          c.fillStyle = COLORS.ink;
          c.beginPath();
          c.arc(origin[0], origin[1], 4, 0, Math.PI * 2);
          c.fill();
          for (const t of texts) drawLabel(c, t, p);
        },
      };
    }, "full");
  }

  /** A solid block in oblique 3D (a trace, a plate, a chip): flat faces in three tones of one colour.
   *  `size` is its [width, height, depth] in any unit; it is scaled to fit its place. */
  block3d(o: Place & { size?: [number, number, number] } = {}, more: Place = {}): string {
    o = { ...o, ...more }; // models often pass the place as a second object
    const color = paint(o.color, "copper");
    const [sw, sh, sd] = o.size ?? [1, 0.25, 1.2];
    if (![sw, sh, sd].every((v) => Number.isFinite(v) && v > 0)) throw new Error("size must be three positive numbers [width, height, depth]");
    return this.add("block", arguments, o, 0.7, (r) => {
      const s = Math.min(r.w / (sw + sd * COS30), r.h / (sh + sd * SIN30));
      const [w, h, dx, dy] = [sw * s, sh * s, sd * s * COS30, -sd * s * SIN30];
      const ex = r.x + (r.w - (w + dx)) / 2;
      const ey = r.y + (r.h - (h - dy)) / 2;
      const [x0, y0] = [ex, ey - dy];
      const edges: Record<string, [Pt, Pt]> = {
        width: [[x0, y0 + h], [x0 + w, y0 + h]],
        height: [[x0, y0], [x0, y0 + h]],
        depth: [[x0, y0], [x0 + dx, y0 + dy]],
      };
      return {
        bounds: { x: ex, y: ey, w: w + dx, h: h - dy }, texts: [], edges,
        anchors: {
          top: [x0 + (w + dx) / 2, y0 + dy / 2],
          front: [x0 + w / 2, y0 + h / 2],
          side: [x0 + w + dx / 2, y0 + h / 2 + dy / 2],
          base: [x0 + w / 2, y0 + h],
        },
        hull: [[x0, y0 + h], [x0, y0], [x0 + dx, y0 + dy], [x0 + w + dx, y0 + dy], [x0 + w + dx, y0 + h + dy], [x0 + w, y0 + h]],
        draw: (c, p) => {
          const [ddx, ddy] = [dx * p, dy * p];
          const line = tint(color, -0.08);
          poly(c, [[x0, y0], [x0 + w, y0], [x0 + w + ddx, y0 + ddy], [x0 + ddx, y0 + ddy]], tint(color, 0.5), line);
          poly(c, [[x0 + w, y0], [x0 + w + ddx, y0 + ddy], [x0 + w + ddx, y0 + h + ddy], [x0 + w, y0 + h]], tint(color, 0.25), line);
          poly(c, [[x0, y0], [x0 + w, y0], [x0 + w, y0 + h], [x0, y0 + h]], tint(color, 0.38), line);
        },
      };
    }, "full");
  }

  /** A cross-section stack of bands, top to bottom, edge to edge (a board, the ground, an atmosphere).
   *  Each band: label (grey) and note (ink) at its left, a fill colour, and a weight for its share of height. */
  layers(bands: { label?: string; note?: string; color?: string; weight?: number }[], o: Place = {}): string {
    if (!Array.isArray(bands) || bands.length === 0 || bands.length > 8) throw new Error("layers takes 1 to 8 bands");
    const fills = bands.map((b) => paint(b.color, "substrate"));
    return this.add("layers", arguments, o, 0.6, (r) => {
      const weights = bands.map((b) => (Number.isFinite(b.weight) && (b.weight as number) > 0 ? (b.weight as number) : 1));
      const total = weights.reduce((s, v) => s + v, 0);
      let y = r.y;
      const rows = weights.map((wt) => { const row = { y, h: (r.h * wt) / total }; y += row.h; return row; });
      const texts: TextBox[] = [];
      bands.forEach((b, i) => {
        const cy = rows[i].y + rows[i].h / 2;
        let x = r.x + 16;
        if (b.label) {
          const t = this.text(this.measure, b.label, x, cy, { size: 30, weight: 700, color: COLORS.grey, align: "left", on: fills[i] });
          if (t.rect.h > rows[i].h) t.tooLong = true;
          texts.push(t);
          x = t.rect.x + t.rect.w + 18;
        }
        if (b.note) {
          const t = this.text(this.measure, b.note, x, cy, { size: 30, weight: 600, color: COLORS.ink, align: "left", on: fills[i] });
          if (t.rect.h > rows[i].h) t.tooLong = true;
          texts.push(t);
        }
      });
      return {
        bounds: { x: 0, y: r.y, w: this.dimensions.width, h: r.h }, texts, backdrop: true,
        anchors: {
          top: [this.dimensions.width / 2, r.y],
          bottom: [this.dimensions.width / 2, r.y + r.h],
          ...Object.fromEntries(rows.map((row, i): [string, Pt] => [`band${i + 1}`, [this.dimensions.width * 0.75, row.y + row.h / 2]])),
        },
        draw: (c, p) => {
          c.globalAlpha = p;
          rows.forEach((row, i) => {
            c.fillStyle = fills[i];
            c.fillRect(0, row.y, this.dimensions.width, row.h);
            line(c, [[0, row.y], [this.dimensions.width, row.y]], tint(COLORS.grey, 0.2), 2);
          });
          line(c, [[0, r.y + r.h], [this.dimensions.width, r.y + r.h]], tint(COLORS.grey, 0.2), 2);
          for (const t of texts) drawLabel(c, t, p);
        },
      };
    }, "full", false);
  }

  /** A note beside a part with a thin line to it. `name` goes first in the part's colour: "copper σ = 5.8×10^{7} S/m". */
  leader(text: string, target: Target, o: Place & { name?: string } = {}): string {
    const nameColor = paint(o.color, "ink");
    // With no place given, the note goes beside its target, wherever there is room.
    if (o.slot === undefined && o.at === undefined && o.near === undefined && typeof target === "string") o = { ...o, near: target };
    return this.add("leader", arguments, o, 0.5, (r) => {
      const to = centre(this.target(target).bounds);
      const [cx, cy] = centre(r);
      const size = TYPE.leader;
      // The note wraps into a short block beside its name, so a long note grows down, not across the board.
      const lines = wrapLines(this.measure, String(text).slice(0, 120), LEADER_WIDTH, size, 600);
      const shown = lines.length > 0 ? lines.slice(0, LEADER_LINES) : [""];
      const lh = size * LEADING;
      const top = cy - ((shown.length - 1) * lh) / 2;
      const name = o.name ? this.text(this.measure, o.name, 0, top, { size: size + 2, weight: 700, color: nameColor, align: "left" }) : null;
      const values = shown.map((s, i) => this.text(this.measure, s, 0, top + i * lh, { size, weight: 600, align: "left" }));
      const width = Math.max(0, ...values.map((v) => v.rect.w));
      const total = (name ? name.rect.w + 12 : 0) + width;
      let x = cx - total / 2;
      if (name) { name.rect.x = x; x += name.rect.w + 12; }
      for (const v of values) v.rect.x = x;
      const last = values[values.length - 1];
      if (last && (total > r.w || lines.length > LEADER_LINES || String(text).length > 120)) last.tooLong = true;
      const texts = name ? [name, ...values] : values;
      const from = edgePoint(union(texts.map((t) => t.rect)), to, 8);
      return {
        bounds: union(texts.map((t) => t.rect)), texts, words: [{ text, limit: WORDS.leader }],
        path: { pts: [from, to], ends: typeof target === "string" ? [this.split(target).id] : [] },
        draw: (c, p) => {
          line(c, partial([from, to], p), COLORS.grey, 2);
          for (const t of texts) drawLabel(c, t, p);
        },
      };
    }, "full");
  }

  /** A dimension line with end ticks along one edge of a part: width, height or depth of a block3d,
   *  or top, bottom, left, right of anything. */
  dimension(target: string, edge: string, text: string, o: Place = {}): string {
    const color = paint(o.color, "ink");
    return this.add("dimension", arguments, o, 0.5, () => {
      const t = this.target(target);
      const b = t.bounds;
      const sides: Record<string, [Pt, Pt]> = {
        top: [[b.x, b.y], [b.x + b.w, b.y]],
        bottom: [[b.x, b.y + b.h], [b.x + b.w, b.y + b.h]],
        left: [[b.x, b.y], [b.x, b.y + b.h]],
        right: [[b.x + b.w, b.y], [b.x + b.w, b.y + b.h]],
      };
      const seg = t.edges?.[edge] ?? sides[edge];
      if (!seg) throw new Error(`${target} has no edge "${edge}": use ${[...Object.keys(t.edges ?? {}), ...Object.keys(sides)].join(", ")}`);
      const [a, z] = seg;
      const len = Math.hypot(z[0] - a[0], z[1] - a[1]) || 1;
      let [nx, ny] = [-(z[1] - a[1]) / len, (z[0] - a[0]) / len];
      const [mx, my] = [(a[0] + z[0]) / 2, (a[1] + z[1]) / 2];
      const [cx, cy] = centre(b);
      if (nx * (mx - cx) + ny * (my - cy) < 0) [nx, ny] = [-nx, -ny];
      const off = 28;
      const p0: Pt = [a[0] + nx * off, a[1] + ny * off];
      const p1: Pt = [z[0] + nx * off, z[1] + ny * off];
      const tick = (p: Pt): Pt[] => [[p[0] - nx * 9, p[1] - ny * 9], [p[0] + nx * 9, p[1] + ny * 9]];
      const label = this.text(this.measure, text, mx + nx * (off + 30), my + ny * (off + 30), { size: 34, weight: 700, color });
      return {
        bounds: ptsRect([p0, p1]), texts: [label],
        draw: (c, p) => {
          const k = p / 2;
          const q0: Pt = [p0[0] + (p1[0] - p0[0]) * (0.5 - k), p0[1] + (p1[1] - p0[1]) * (0.5 - k)];
          const q1: Pt = [p0[0] + (p1[0] - p0[0]) * (0.5 + k), p0[1] + (p1[1] - p0[1]) * (0.5 + k)];
          line(c, [q0, q1], color, 2.5);
          if (p > 0.95) { line(c, tick(p0), color, 2.5); line(c, tick(p1), color, 2.5); }
          drawLabel(c, label, p);
        },
      };
    }, null);
  }

  /** A graph of y = fn(x) that traces itself in over `trace` seconds, with dots along it like samples. */
  plot(fn: (x: number) => number, o: Place & {
    x?: [number, number]; y?: [number, number]; dots?: number; ghost?: boolean;
    label?: string; xLabel?: string; yLabel?: string; trace?: number;
  } = {}): string {
    if (typeof fn !== "function") throw new Error("plot takes a function of x, like x => Math.sin(x)");
    const color = paint(o.color, "teal");
    const [x0, x1] = o.x ?? [0, 1];
    if (!(Number.isFinite(x0) && Number.isFinite(x1) && x1 > x0)) throw new Error("x must be [from, to] with to > from");
    const N = 160;
    const xs = Array.from({ length: N + 1 }, (_, i) => x0 + ((x1 - x0) * i) / N);
    const ys = xs.map((x) => {
      const y = Number(fn(x));
      if (!Number.isFinite(y)) throw new Error(`plot's function gave ${y} at x = ${x.toPrecision(4)}: keep it finite over x`);
      return y;
    });
    let [y0, y1] = o.y ?? [Math.min(0, ...ys), Math.max(0, ...ys)];
    if (!(y1 > y0)) [y0, y1] = [y0 - 1, y0 + 1];
    const pad = (y1 - y0) * 0.08;
    if (!o.y) [y0, y1] = [y0 - pad, y1 + pad];
    const dur = Number.isFinite(o.trace) ? Math.max(0.2, o.trace as number) : 2.5;
    return this.add("plot", arguments, o, dur, (r) => {
      const box: Rect = { x: r.x + 24, y: r.y + 40, w: r.w - 56, h: r.h - 64 };
      const X = (x: number): number => box.x + ((x - x0) / (x1 - x0)) * box.w;
      const Y = (y: number): number => box.y + box.h - ((y - y0) / (y1 - y0)) * box.h;
      const axisY = y0 <= 0 && y1 >= 0 ? Y(0) : box.y + box.h;
      const pts: Pt[] = xs.map((x, i) => [X(x), Y(ys[i])]);
      const every = o.dots && o.dots > 0 ? Math.max(1, Math.round(N / o.dots)) : 0;
      const texts: TextBox[] = [];
      if (o.label) texts.push(this.text(this.measure, o.label, box.x + 14, box.y - 18, { size: 28, weight: 700, color, align: "left", max: box.w }));
      if (o.xLabel) texts.push(this.text(this.measure, o.xLabel, box.x + box.w + 6, axisY + 26, { size: 26, weight: 600, align: "right" }));
      if (o.yLabel && !o.label) texts.push(this.text(this.measure, o.yLabel, box.x + 14, box.y - 18, { size: 26, weight: 600, align: "left" }));
      const top = ys.indexOf(Math.max(...ys));
      const low = ys.indexOf(Math.min(...ys));
      return {
        bounds: union([box, ...texts.map((t) => t.rect)]), texts,
        strokes: [pts, [[box.x, axisY], [box.x + box.w + 16, axisY]], [[box.x, box.y + box.h], [box.x, box.y - 12]]],
        anchors: {
          origin: [box.x, axisY],
          start: pts[0],
          end: pts[N],
          peak: pts[top],
          trough: pts[low],
        },
        draw: (c, p) => {
          const a = Math.min(1, p * 4);
          c.globalAlpha = a;
          arrowLine(c, [[box.x, axisY], [box.x + box.w + 16, axisY]], COLORS.ink, 2.5, 12);
          arrowLine(c, [[box.x, box.y + box.h], [box.x, box.y - 12]], COLORS.ink, 2.5, 12);
          if (o.ghost) line(c, pts, COLORS.rule, 5);
          c.globalAlpha = 1;
          const shown = Math.floor(N * p);
          line(c, pts.slice(0, shown + 1), color, 4);
          if (every) {
            c.fillStyle = color;
            for (let i = 0; i <= shown; i += every) { c.beginPath(); c.arc(pts[i][0], pts[i][1], 5, 0, Math.PI * 2); c.fill(); }
          }
          if (p < 1) {
            c.fillStyle = COLORS.ink;
            c.beginPath();
            c.arc(pts[shown][0], pts[shown][1], 8, 0, Math.PI * 2);
            c.fill();
          }
          for (const t of texts) drawLabel(c, t, a);
        },
      };
    }, "full");
  }

  /** A travelling wave along an axis; `pair` adds a second wave at right angles in oblique depth,
   *  as the electric and magnetic parts of light. Fills its slot and keeps moving. */
  wave(o: Place & { pair?: boolean; color2?: string; cycles?: number; speed?: number; label?: string; label2?: string } = {}): string {
    // Given no place, a wave takes the middle of the board and leaves room for its labels above and below.
    if (o.slot === undefined && o.at === undefined) o = { ...o, at: [0.5, 0.5], span: [1, 0.5] };
    const c1 = paint(o.color, "teal");
    const c2 = paint(o.color2, "gold");
    const cycles = Number.isFinite(o.cycles) ? Math.min(8, Math.max(0.5, o.cycles as number)) : 3;
    const speed = Number.isFinite(o.speed) ? (o.speed as number) : 1;
    return this.add("wave", arguments, o, 2, (r) => {
      const [x0, x1] = [r.x + 60, r.x + r.w - 40];
      const cy = r.y + r.h / 2;
      const amp = r.h * 0.34;
      const N = 140;
      const texts: TextBox[] = [];
      if (o.label) texts.push(this.text(this.measure, o.label, x0 - 30, cy - amp - 6, { size: 34, weight: 700, color: c1 }));
      if (o.pair && o.label2) texts.push(this.text(this.measure, o.label2, x0 - 30 - amp * 0.4, cy + amp * 0.55, { size: 34, weight: 700, color: c2 }));
      // Where the first crest and trough sit when the wave starts; it travels on from there.
      const crestX = x0 + (x1 - x0) / (4 * cycles);
      const troughX = x0 + (3 * (x1 - x0)) / (4 * cycles);
      const anchors: Record<string, Pt> = {
        crest: [crestX, cy - amp], trough: [troughX, cy + amp], start: [x0, cy], end: [x1, cy],
      };
      if (o.pair) Object.assign(anchors, { e: [crestX, cy - amp * 0.6], b: [crestX - amp * 0.4, cy + amp * 0.32] });
      return {
        bounds: r, texts, anchors,
        draw: (c, p, t) => {
          const reach = x0 + (x1 - x0) * p;
          const xs = Array.from({ length: N + 1 }, (_, i) => x0 + ((x1 - x0) * i) / N).filter((x) => x <= reach);
          const s = (x: number): number => Math.sin(((x - x0) / (x1 - x0)) * cycles * Math.PI * 2 - t * speed * 3);
          const e = xs.map((x): Pt => [x, cy - amp * s(x)]);
          const b = xs.map((x): Pt => [x - amp * 0.4 * s(x), cy + amp * 0.32 * s(x)]);
          if (o.pair) {
            xs.forEach((x, i) => { if (i % 4 === 0) line(c, [[x, cy], b[i]], tint(c2, 0.35), 2); });
            line(c, b, c2, 4);
          }
          arrowLine(c, [[x0 - 20, cy], [x1 + 30, cy]], COLORS.ink, 2.5, 14);
          xs.forEach((x, i) => { if (i % 4 === 0) line(c, [[x, cy], e[i]], tint(c1, 0.35), 2); });
          line(c, e, c1, 4);
          for (const tb of texts) drawLabel(c, tb, Math.min(1, p * 2));
        },
      };
    }, "full", false, true);
  }

  /** A point charge with its field lines growing out (+) or in (−). */
  charge(sign: "+" | "-", o: Place & { field?: boolean } = {}): string {
    if (sign !== "+" && sign !== "-") throw new Error('sign must be "+" or "-"');
    const color = paint(o.color, sign === "+" ? "teal" : "ink");
    return this.add("charge", arguments, o, 0.8, (r) => {
      const [cx, cy] = centre(r);
      const rad = Math.min(30, Math.min(r.w, r.h) / 6);
      const reach = Math.max(rad + 10, Math.min(r.w, r.h) / 2 - 6);
      const field = o.field !== false;
      return {
        bounds: field ? { x: cx - reach, y: cy - reach, w: reach * 2, h: reach * 2 } : { x: cx - rad, y: cy - rad, w: rad * 2, h: rad * 2 },
        texts: [],
        anchors: { center: [cx, cy], top: [cx, cy - rad], bottom: [cx, cy + rad], left: [cx - rad, cy], right: [cx + rad, cy] },
        draw: (c, p) => {
          if (field) {
            for (let i = 0; i < 12; i++) {
              const a = (i / 12) * Math.PI * 2;
              const [ux, uy] = [Math.cos(a), Math.sin(a)];
              const near: Pt = [cx + ux * (rad + 8), cy + uy * (rad + 8)];
              const far: Pt = [cx + ux * (rad + 8 + (reach - rad - 8) * p), cy + uy * (rad + 8 + (reach - rad - 8) * p)];
              arrowLine(c, sign === "+" ? [near, far] : [far, near], color, 2.5, 12);
            }
          }
          c.fillStyle = color;
          c.beginPath();
          c.arc(cx, cy, rad, 0, Math.PI * 2);
          c.fill();
          line(c, [[cx - rad * 0.5, cy], [cx + rad * 0.5, cy]], PAPER, rad * 0.18);
          if (sign === "+") line(c, [[cx, cy - rad * 0.5], [cx, cy + rad * 0.5]], PAPER, rad * 0.18);
        },
      };
    }, "full");
  }

  // ---- template boards: the model says what goes on the board, the kit composes all of it ----

  /** Sets a card's text in `r`: an optional number badge, the name in bold, then the note or bullet points below
   *  it (`top`, `middle`), or beside it (`row`). Text wraps and shrinks to fit; what still does not fit is flagged. */
  private setCard(r: Rect, e: Entry, o: CardOpts, on: string): CardSet {
    const m = this.measure;
    const pad = CARD_PAD;
    const badge = o.number === undefined ? null : { x: r.x + pad + 17, y: r.y + pad + 17, rad: 17 };
    const ink = { color: COLORS.ink, on };
    const body = e.points && e.points.length > 0 ? e.points : e.note ? [e.note] : [];
    const bullets = body === e.points;
    const nameStyle = { size: o.nameSize ?? 28, weight: 700, maxLines: 2, ...ink };
    const bodyStyle = { size: o.bodySize ?? 24, weight: 500, bullets, ...ink };
    const inner = r.h - 2 * pad;
    let name: Para;
    let note: Para;
    let used: number;
    if (o.layout === "row") {
      const nameW = o.nameW ?? Math.min(340, r.w * 0.3);
      name = setParas(m, [e.name], r.x + pad, 0, nameW, inner, nameStyle);
      note = setParas(m, body, r.x + pad + nameW + 32, 0, r.w - 2 * pad - nameW - 32, inner, bodyStyle);
      used = Math.max(name.h, note.h);
      for (const p of [name, note]) {
        const dy = r.y + (r.h - p.h) / 2;
        for (const t of p.texts) t.rect.y += dy;
        for (const d of p.dots) d[1] += dy;
      }
    } else {
      const nx = r.x + pad + (badge ? 2 * badge.rad + 12 : 0);
      // A name on one line, a little smaller, reads better than one broken in two.
      const oneLine = setParas(m, [e.name], nx, 0, r.x + r.w - pad - nx, inner, { ...nameStyle, maxLines: 1, min: 22 });
      name = oneLine.texts.some((t) => t.tooLong) ? setParas(m, [e.name], nx, 0, r.x + r.w - pad - nx, inner, nameStyle) : oneLine;
      // The name sits level with the badge when it is one line.
      const nameH = Math.max(name.h, badge ? 2 * badge.rad : 0);
      for (const t of name.texts) t.rect.y += (nameH - name.h) / 2;
      const gap = body.length > 0 ? 10 : 0;
      note = setParas(m, body, r.x + pad, nameH + gap, r.w - 2 * pad, inner - nameH - gap, bodyStyle);
      used = nameH + (body.length > 0 ? gap + note.h : 0);
      const dy = r.y + (o.layout === "middle" ? (r.h - used) / 2 : pad);
      for (const t of [...name.texts, ...note.texts]) t.rect.y += dy;
      for (const d of note.dots) d[1] += dy;
      if (badge) badge.y = dy + nameH / 2;
    }
    return {
      texts: [...name.texts, ...note.texts], dots: note.dots, badge, used,
      nameSize: name.texts[0]?.size ?? nameStyle.size,
      bodySize: note.texts[0]?.size ?? bodyStyle.size,
      nameWidth: Math.max(0, ...name.texts.map((t) => t.rect.w)),
    };
  }

  /** Card options that give every card in `list` the same text sizes in a card shaped like `r` (as large as the
   *  fullest card allows), and the card height that fits the fullest one. */
  private fitCards(list: Entry[], r: Rect, o: CardOpts): { o: CardOpts; h: number } {
    const probe = (opts: CardOpts): CardSet[] => list.map((e) => this.setCard(r, e, opts, PAPER));
    const first = probe(o);
    const nameSize = Math.min(...first.map((s) => s.nameSize));
    const fit: CardOpts = {
      ...o,
      nameSize,
      // Notes stay a step below the names, so the names still lead.
      bodySize: Math.max(MIN_TEXT, Math.min(nameSize - 4, ...first.map((s) => s.bodySize))),
      ...(o.layout === "row" ? { nameW: Math.min(340, Math.max(120, ...first.map((s) => s.nameWidth))) } : {}),
    };
    return { o: fit, h: Math.max(...probe(fit).map((s) => s.used)) + 2 * CARD_PAD };
  }

  /** A card at a fixed spot on the board, in its accent colour. */
  private card(id: string, r: Rect, e: Entry, o: CardOpts): string {
    const accent = paint(e.color ?? o.color, "teal");
    const fill = tint(accent, 0.86);
    return this.add("card", [id, r, e, o], { id }, 0.5, () => {
      const { texts, dots, badge } = this.setCard(r, e, o, fill);
      const num = badge ? this.text(this.measure, String(o.number), badge.x, badge.y, { size: 22, weight: 700, color: PAPER, on: accent }) : null;
      return {
        bounds: r, texts: num ? [num, ...texts] : texts, hull: corners(r),
        draw: (c, p) => {
          const dy = (1 - p) * 10;
          c.globalAlpha = p;
          c.beginPath();
          c.roundRect(r.x, r.y + dy, r.w, r.h, 14);
          c.fillStyle = fill;
          c.fill();
          c.strokeStyle = accent;
          c.lineWidth = 3;
          c.stroke();
          c.fillStyle = accent;
          if (badge) { c.beginPath(); c.arc(badge.x, badge.y + dy, badge.rad, 0, Math.PI * 2); c.fill(); }
          for (const [x, y] of dots) { c.beginPath(); c.arc(x, y + dy, 4.5, 0, Math.PI * 2); c.fill(); }
          if (num) drawLabel(c, num, p, dy);
          for (const t of texts) drawLabel(c, t, p, dy);
        },
      };
    }, null, false);
  }

  /** The title, then the cards `make` adds, then the caption: a whole board in one call. */
  board(b: Board, make: () => string[]): string[] {
    if (typeof b.title === "string" && b.title.trim()) this.title(b.title);
    const ids = make();
    if (typeof b.caption === "string" && b.caption.trim()) this.caption(b.caption);
    return ids;
  }

  /** A process in order: 2 to 6 numbered cards joined by arrows, in one row (or two rows that turn back for 5-6). */
  steps(o: Board & { steps: EntryIn[] }): string[] {
    const { list, board } = entries(o, "steps", 2, 6);
    return this.board(board, () => {
      const area = this.slots.full;
      const rows = list.length <= (area.w < 800 ? 2 : 4) ? 1 : 2;
      const per = Math.ceil(list.length / rows);
      const gap = 56;
      const rowGap = 64;
      const w = Math.min(420, (area.w - (per - 1) * gap) / per);
      const x0 = MARGIN + (area.w - (per * w + (per - 1) * gap)) / 2;
      const most = rows === 1 ? 340 : (area.h - rowGap) / 2;
      const fit = this.fitCards(list, { x: 0, y: 0, w, h: most }, { color: board.color ?? "teal", number: 1, layout: "top" });
      const h = Math.min(most, Math.max(120, fit.h));
      const top = area.y + (area.h - (rows * h + (rows - 1) * rowGap)) / 2;
      const ids: string[] = [];
      list.forEach((e, i) => {
        // The second row runs right to left, so every arrow is short and straight.
        const [row, k] = i < per ? [0, i] : [1, per - 1 - (i - per)];
        const id = this.card(`step${i + 1}`, { x: x0 + k * (w + gap), y: top + row * (h + rowGap), w, h }, e, { ...fit.o, number: i + 1 });
        const prev = ids[ids.length - 1];
        if (prev) this.arrow(prev, id, { id: `${prev}>${id}`, color: "ink" });
        ids.push(id);
      });
      return ids;
    });
  }

  /** A loop that repeats: 3 to 6 numbered cards around a ring, each arrow to the next and the last back to the first. */
  cycle(o: Board & { steps: EntryIn[]; center?: string }): string[] {
    const { list, board } = entries(o, "steps", 3, 6);
    return this.board(board, () => {
      const area = this.slots.full;
      const n = list.length;
      const w = Math.min(300, area.w / 3);
      const fit = this.fitCards(list, { x: 0, y: 0, w, h: 140 }, { color: board.color ?? "teal", number: 1, layout: "middle" });
      const h = Math.min(140, Math.max(84, fit.h));
      const [cx, cy] = centre(area);
      // The ring as wide and tall as the band allows, so neighbours keep room for their arrows.
      const [rx, ry] = [(area.w - w) / 2, (area.h - h) / 2 - 4];
      const ids = list.map((e, i) => {
        const a = -Math.PI / 2 + (i / n) * Math.PI * 2;
        const [x, y] = [cx + rx * Math.cos(a), cy + ry * Math.sin(a)];
        return this.card(`stage${i + 1}`, { x: x - w / 2, y: y - h / 2, w, h }, e, { ...fit.o, number: i + 1 });
      });
      ids.forEach((id, i) => {
        const next = ids[(i + 1) % n];
        this.arrow(id, next, { id: `${id}>${next}`, color: "ink" });
      });
      if (typeof board.center === "string" && board.center.trim()) {
        this.label(board.center, { id: "cycle-center", slot: "full", at: [0.5, 0.5], span: [0.4, 0.2], size: 30, weight: 700, color: board.color ?? "teal" });
      }
      return ids;
    });
  }

  /** Two things side by side: a card each, with a name and up to 6 points (or a note). */
  compare(o: Board & { left: EntryIn; right: EntryIn }): string[] {
    const board = (o ?? {}) as unknown as Board & Record<string, unknown>;
    const pair = Array.isArray(board.sides) ? board.sides : Array.isArray(board.items) ? board.items : [board.left, board.right];
    if (pair.length !== 2 || pair.some((v) => v === undefined)) {
      throw new Error("compare takes {title, left: {name, points: [...]}, right: {name, points: [...]}, caption}");
    }
    const sides = pair.map((v) => entry(v, "side"));
    return this.board(board, () => {
      const area = this.slots.full;
      const [l, r] = [this.slots["left-half"], this.slots["right-half"]];
      const fit = this.fitCards(sides, l, { color: "teal", layout: "top", nameSize: 36, bodySize: 28 });
      const h = Math.min(l.h, Math.max(200, fit.h));
      const y = area.y + (area.h - h) / 2;
      return [
        this.card("left", { ...l, y, h }, sides[0], { ...fit.o, color: "teal" }),
        this.card("right", { ...r, y, h }, sides[1], { ...fit.o, color: "copper" }),
      ];
    });
  }

  /** One thing and what it connects to: a centre card with 2 to 6 parts around it, an arrow to each (labelled by
   *  the part's `link`), pointing out from the centre, or in with `flow: 'in'`. */
  hub(o: Board & { center: EntryIn; parts: EntryIn[]; flow?: "out" | "in" }): string[] {
    const { list, board } = entries(o, "parts", 2, 6);
    const middle = entry(board.center, "center");
    return this.board(board, () => {
      const area = this.slots.full;
      const [cx, cy] = centre(area);
      const w = Math.min(300, (area.w - 2 * GAP) / 3);
      const hub = this.card("hub", { x: cx - w / 2, y: cy - 70, w, h: 140 }, middle, { color: board.color ?? "teal", layout: "middle", nameSize: 32 });
      const most = 136;
      const fit = this.fitCards(list, { x: 0, y: 0, w, h: most }, { color: "teal", layout: "middle" });
      const h = Math.min(most, Math.max(90, fit.h));
      const [top, bottom] = [area.y + h / 2, area.y + area.h - h / 2];
      const [left, right] = [area.x + w / 2, area.x + area.w - w / 2];
      const offset = area.h * 142 / 516;
      const corners: Pt[] = [[left, cy - offset], [right, cy - offset], [left, cy + offset], [right, cy + offset]];
      const spots: Record<number, Pt[]> = {
        2: [[left, cy], [right, cy]],
        3: [[left, cy], [right, cy], [cx, bottom]],
        4: corners,
        5: [...corners, [cx, top]],
        6: [...corners, [cx, top], [cx, bottom]],
      };
      const ids = list.map((e, i) => {
        const [x, y] = spots[list.length][i];
        const id = this.card(`part${i + 1}`, { x: x - w / 2, y: y - h / 2, w, h }, e, { ...fit.o, color: PALETTE[i % PALETTE.length] });
        const [a, b] = board.flow === "in" ? [id, hub] : [hub, id];
        this.arrow(a, b, { id: `${a}>${b}`, color: "ink", ...(e.link ? { label: e.link } : {}) });
        return id;
      });
      return [hub, ...ids];
    });
  }

  /** Layers from top to bottom (a software stack, the layers of a protocol, levels of a hierarchy): 2 to 7 bars,
   *  each with its name on the left and what it does on the right. */
  stack(o: Board & { layers: EntryIn[] }): string[] {
    const { list, board } = entries(o, "layers", 2, 7);
    return this.board(board, () => {
      const area = this.slots.full;
      const gap = 14;
      const most = (area.h - (list.length - 1) * gap) / list.length;
      const fit = this.fitCards(list, { x: MARGIN, y: 0, w: area.w, h: most }, { color: "teal", layout: "row" });
      const h = Math.min(most, Math.max(64, fit.h + 16));
      const top = area.y + (area.h - (list.length * h + (list.length - 1) * gap)) / 2;
      return list.map((e, i) => this.card(`layer${i + 1}`, { x: MARGIN, y: top + i * (h + gap), w: area.w, h }, e, {
        ...fit.o, color: board.color ?? PALETTE[i % PALETTE.length],
      }));
    });
  }
}

/** What element code sees as `kit`: the parts, and nothing that would change the board's clock or history. */
export function kitApi(kit: Kit): Record<string, unknown> {
  const parts = [
    "steps", "cycle", "compare", "hub", "stack",
    "title", "caption", "label", "box", "arrow", "axes3d", "block3d", "layers", "leader", "dimension", "plot", "wave", "charge",
  ] as const;
  return Object.freeze({
    ...Object.fromEntries(parts.map((name) => [name, (kit[name] as unknown as (...a: unknown[]) => unknown).bind(kit)])),
    slots: Object.keys(SLOTS),
    colors: Object.keys(COLORS),
  });
}
